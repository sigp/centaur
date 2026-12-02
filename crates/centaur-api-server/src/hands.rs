//! Turn-token-authenticated lease API for nanocode brain hands.

use std::sync::Arc;

use axum::{
    Json,
    extract::{Path, State},
    http::{HeaderMap, header},
};
use centaur_codemode_protocol::token::{
    HANDS_AUDIENCE, TurnClaims, TurnTokenSigner, TurnTokenVerifier, bearer,
};
use centaur_hands::{HandLease, HandPool, LeaseExpiry, LeaseRequest};
use centaur_session_core::ThreadKey;
use centaur_session_runtime::HandReleaser;
use serde_json::{Value, json};

use crate::{ApiError, AppState};

/// The hand pool plus the verifier for the hands tokens that authorize leases.
/// api-rs derives the verifier from its own signing key and binds it to the
/// `centaur-hands` audience, so a Code Mode turn token cannot lease a hand.
#[derive(Clone)]
pub struct HandsRuntime {
    pool: Arc<HandPool>,
    verifier: TurnTokenVerifier,
}

impl HandsRuntime {
    /// Build from api-rs's turn-token signer. The lease routes accept only
    /// tokens with the hands audience, never the Code Mode turn token.
    #[must_use]
    pub fn new(pool: Arc<HandPool>, signer: &TurnTokenSigner) -> Self {
        Self {
            pool,
            verifier: signer.verifier_for(HANDS_AUDIENCE),
        }
    }

    pub fn spawn_background(&self) {
        self.pool.clone().spawn_background();
    }

    pub async fn release_thread(
        &self,
        thread_key: &str,
    ) -> Result<Option<String>, centaur_hands::HandsError> {
        self.pool.release_thread(thread_key).await
    }

    fn claims(&self, headers: &HeaderMap) -> Result<TurnClaims, ApiError> {
        let value = headers
            .get(header::AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(|| ApiError::Unauthorized("a turn token is required".to_owned()))?;
        let token = bearer(value)
            .ok_or_else(|| ApiError::Unauthorized("a bearer turn token is required".to_owned()))?;
        self.verifier
            .verify(token)
            .map_err(|_| ApiError::Unauthorized("invalid turn token".to_owned()))
    }
}

/// Check out the token's thread's hand. Identity comes only from the token;
/// the request has no body.
pub(crate) async fn create_hand_lease(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Json<HandLease>, ApiError> {
    let hands = hands(&state)?;
    let claims = hands.claims(&headers)?;
    let lease = hands
        .pool
        .lease(LeaseRequest {
            thread_key: &claims.thread_key,
            principal: claims.principal(),
        })
        .await?;
    Ok(Json(lease))
}

/// Count a lease as used: push its expiry out. An expired or unknown lease is
/// 404 and stays gone.
pub(crate) async fn touch_hand_lease(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(lease_id): Path<String>,
) -> Result<Json<LeaseExpiry>, ApiError> {
    let hands = hands(&state)?;
    let claims = hands.claims(&headers)?;
    let expiry = hands
        .pool
        .touch(&lease_id, &claims.thread_key, claims.principal())
        .await?;
    Ok(Json(expiry))
}

#[async_trait::async_trait]
impl HandReleaser for HandsRuntime {
    async fn release_thread(&self, thread_key: &str) -> Result<Option<String>, String> {
        self.pool
            .release_thread(thread_key)
            .await
            .map_err(|error| error.to_string())
    }
}

/// Immediately retire and delete the thread's live hand lease, if any.
/// Protected by `GuardedRoutes` (`Capability::SessionsSandboxRelease`).
pub(crate) async fn release_hand_lease(
    State(state): State<AppState>,
    Path(raw_thread_key): Path<String>,
) -> Result<Json<Value>, ApiError> {
    if !state.hands_enabled() {
        return Err(ApiError::NotFound("hands are not enabled".to_owned()));
    }
    let thread_key = ThreadKey::try_from(raw_thread_key)?;
    let hands = hands(&state)?;
    let hand_id = hands.release_thread(thread_key.as_str()).await?;
    Ok(Json(json!({
        "ok": true,
        "released": hand_id.is_some(),
        "hand_id": hand_id,
    })))
}

/// The routes exist only when hands are enabled, so a missing runtime means
/// api-rs is still starting: a retryable 503, never a 404 that a caller could
/// read as "this lease is gone".
fn hands(state: &AppState) -> Result<HandsRuntime, ApiError> {
    state
        .hands()
        .ok_or_else(|| ApiError::ServiceUnavailable("api-rs is still starting".to_owned()))
}
