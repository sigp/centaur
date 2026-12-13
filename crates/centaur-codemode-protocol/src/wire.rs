//! HTTP bodies between the brain and the executor.
//!
//! Every request carries the turn token as `Authorization: Bearer <token>`;
//! the executor refuses anything without a valid one. A W3C `traceparent`
//! header, when present, parents the cell's spans.
//!
//! | Route | Body | Result |
//! |---|---|---|
//! | `POST /v1/exec` | [`ExecRequest`] | the cell response: `{ok, result?, error?, logs, calls, ms}` |
//! | `POST /v1/search` | [`SearchRequest`] | `{results, catalog_revision}` |
//! | `POST /v1/load` | [`LoadRequest`] | `{tool, description, brief}`, or `404` |
//!
//! `401` means a missing, invalid or expired turn token; `503 {"error":
//! "busy", "retryable": true}` means the executor is at capacity.

use std::fmt;

use serde::{Deserialize, Serialize};

pub const EXEC_PATH: &str = "/v1/exec";
pub const SEARCH_PATH: &str = "/v1/search";
pub const LOAD_PATH: &str = "/v1/load";

/// A leased hand attached to one cell.
///
/// The bearer token is redacted from [`fmt::Debug`] and lives only for the
/// duration of the cell.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HandTarget {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifacts: Option<ArtifactTarget>,
    pub url: String,
    pub token: String,
}

/// Host-only authority. Never serialize into the cell or log the turn token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtifactTarget {
    pub endpoint: String,
    pub token: String,
    pub lease: String,
}

impl fmt::Debug for HandTarget {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("HandTarget")
            .field("url", &self.url)
            .field("token", &"[redacted]")
            .finish()
    }
}

/// Run one cell.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecRequest {
    /// The body of an async function.
    pub code: String,
    /// Identifies the cell in logs; the brain uses the model's tool call id.
    pub cell_id: String,
    /// Optional leased hand exposed as `tools.hand.*` inside the cell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand: Option<HandTarget>,
    /// Optional verified upstream turn token (`aud = "centaur-upstream"`),
    /// exposed to connectors (`ctx.env.CENTAUR_TURN_TOKEN`). Redacted from [`fmt::Debug`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_token: Option<String>,
    /// Optional verified hand upstream turn token (`aud = "centaur-hand-upstream"`),
    /// forwarded exclusively to leased hands (`X-Centaur-Turn-Token`). Redacted from [`fmt::Debug`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hand_upstream_token: Option<String>,
}

impl fmt::Debug for ExecRequest {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ExecRequest")
            .field("code", &self.code)
            .field("cell_id", &self.cell_id)
            .field("hand", &self.hand)
            .field(
                "upstream_token",
                &self.upstream_token.as_ref().map(|_| "[redacted]"),
            )
            .field(
                "hand_upstream_token",
                &self.hand_upstream_token.as_ref().map(|_| "[redacted]"),
            )
            .finish()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SearchRequest {
    pub query: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoadRequest {
    pub tool: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hand_target_debug_redacts_token_and_exec_request_skips_none() {
        let target = HandTarget {
            artifacts: None,
            url: "http://10.0.0.5:7070".to_owned(),
            token: "secret-hand-token".to_owned(),
        };
        let debug = format!("{target:?}");
        assert!(debug.contains("http://10.0.0.5:7070"));
        assert!(!debug.contains("secret-hand-token"));

        let without = ExecRequest {
            code: "return 1".to_owned(),
            cell_id: "c1".to_owned(),
            hand: None,
            upstream_token: None,
            hand_upstream_token: None,
        };
        let json = serde_json::to_string(&without).unwrap();
        assert!(!json.contains("hand"), "{json}");
        assert!(!json.contains("upstream_token"), "{json}");
        assert!(!json.contains("hand_upstream_token"), "{json}");

        let with = ExecRequest {
            code: "return 1".to_owned(),
            cell_id: "c1".to_owned(),
            hand: Some(target.clone()),
            upstream_token: Some("secret-upstream-jwt".to_owned()),
            hand_upstream_token: Some("secret-hand-jwt".to_owned()),
        };
        let req_debug = format!("{with:?}");
        assert!(!req_debug.contains("secret-upstream-jwt"));
        assert!(!req_debug.contains("secret-hand-jwt"));
        assert!(req_debug.contains("[redacted]"));
        let encoded = serde_json::to_string(&with).unwrap();
        let decoded: ExecRequest = serde_json::from_str(&encoded).unwrap();
        assert_eq!(decoded, with);
    }
}
