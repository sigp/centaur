//! Fork addition: the Mattermost proxy under `/api/mattermost`.
//!
//! Agents never hold the Mattermost bot token. They call these routes with
//! their sandbox token, and api-rs forwards the call to Mattermost as the bot
//! after checking the token's `mattermost` channel lists. A channel is allowed
//! when it is in the matching list. A public channel the bot has joined is
//! also open to History and Download, but never to Upload (every route that
//! writes). Every route that returns channel content checks the channel before
//! it returns anything.

use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    io,
    sync::{LazyLock, Mutex, OnceLock},
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    body::{Body, Bytes},
    extract::{DefaultBodyLimit, Path, Query},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use futures_util::{StreamExt, TryStreamExt, stream};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::{
    ApiError,
    console::sandbox::{
        SandboxJwtConfig, SandboxMattermostClaims, bearer_token, verify_sandbox_token,
    },
    routes::{AppState, non_empty_env, positive_env_u64},
};

mod catalog;
#[cfg(test)]
mod tests;

pub use catalog::spawn_mattermost_channel_catalog_refresh;

const DEFAULT_MAX_UPLOAD_BYTES: u64 = 100 * 1024 * 1024;
const HTTP_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const HTTP_READ_TIMEOUT: Duration = Duration::from_secs(60);
const CHANNEL_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
const CHANNEL_CACHE_MAX_ENTRIES: usize = 4096;
const MAX_PER_PAGE: u32 = 200;
const MAX_USER_IDS: usize = 200;
const MAX_FILE_IDS: usize = 10;
const MAX_FILENAME_LEN: usize = 255;
const SEARCH_CHECK_CONCURRENCY: usize = 8;
/// The query parameters `GET /posts/{id}/thread` passes through.
const THREAD_QUERY_KEYS: [&str; 8] = [
    "perPage",
    "fromPost",
    "fromCreateAt",
    "fromUpdateAt",
    "direction",
    "skipFetchThreads",
    "collapsedThreads",
    "collapsedThreadsExtended",
];

pub(super) fn http_client() -> &'static reqwest::Client {
    static CLIENT: LazyLock<reqwest::Client> = LazyLock::new(|| {
        reqwest::Client::builder()
            .connect_timeout(HTTP_CONNECT_TIMEOUT)
            .read_timeout(HTTP_READ_TIMEOUT)
            .build()
            .expect("reqwest client configuration is valid")
    });
    &CLIENT
}

pub(crate) fn mattermost_proxy_router() -> Router<AppState> {
    Router::new()
        .route("/api/mattermost/users/me", get(get_me))
        .route("/api/mattermost/users/ids", post(get_users_by_ids))
        .route("/api/mattermost/users/{user_id}", get(get_user))
        .route("/api/mattermost/teams", get(get_teams))
        .route(
            "/api/mattermost/teams/{team_id}/channels/name/{channel_name}",
            get(get_channel_by_name),
        )
        .route(
            "/api/mattermost/teams/{team_id}/posts/search",
            post(search_posts),
        )
        .route("/api/mattermost/channels", get(get_channels))
        .route("/api/mattermost/channels/{channel_id}", get(get_channel))
        .route(
            "/api/mattermost/channels/{channel_id}/posts",
            get(get_channel_posts),
        )
        .route("/api/mattermost/posts", post(create_post))
        .route("/api/mattermost/posts/{post_id}", get(get_post))
        .route("/api/mattermost/posts/{post_id}/thread", get(get_thread))
        .route(
            "/api/mattermost/files",
            post(upload_file).layer(DefaultBodyLimit::disable()),
        )
        .route("/api/mattermost/files/{file_id}/info", get(get_file_info))
        .route("/api/mattermost/files/{file_id}", get(download_file))
}

// ---------------------------------------------------------------------------
// Configuration and upstream calls
// ---------------------------------------------------------------------------

/// How api-rs reaches Mattermost as the bot.
#[derive(Clone, Debug)]
pub(super) struct MattermostProxyConfig {
    base_url: String,
    bot_token: String,
    max_upload_bytes: u64,
}

impl MattermostProxyConfig {
    /// `None` unless both the server URL and the bot token are set.
    fn new(
        base_url: Option<String>,
        bot_token: Option<String>,
        max_upload_bytes: u64,
    ) -> Option<Self> {
        Some(Self {
            base_url: base_url?.trim_end_matches('/').to_owned(),
            bot_token: bot_token?,
            max_upload_bytes,
        })
    }

    pub(super) fn from_env() -> Option<Self> {
        Self::new(
            non_empty_env(centaur_console_db::mattermost_channels::BASE_URL_ENV),
            non_empty_env(centaur_console_db::mattermost_channels::BOT_TOKEN_ENV),
            positive_env_u64(
                "MATTERMOST_PROXY_MAX_UPLOAD_BYTES",
                DEFAULT_MAX_UPLOAD_BYTES,
            ),
        )
    }

    fn request(&self, method: reqwest::Method, path: &str) -> reqwest::RequestBuilder {
        http_client()
            .request(method, format!("{}/api/v4{path}", self.base_url))
            .bearer_auth(&self.bot_token)
    }

    pub(super) async fn get(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Value, ApiError> {
        let mut path = path.to_owned();
        for (index, (name, value)) in query.iter().enumerate() {
            path.push(if index == 0 { '?' } else { '&' });
            path.push_str(&format!("{name}={}", urlencoding::encode(value)));
        }
        send_json(self.request(reqwest::Method::GET, &path)).await
    }

    async fn post_json(&self, path: &str, body: &Value) -> Result<Value, ApiError> {
        send_json(self.request(reqwest::Method::POST, path).json(body)).await
    }
}

fn mattermost_proxy_config() -> Result<&'static MattermostProxyConfig, ApiError> {
    static CELL: OnceLock<MattermostProxyConfig> = OnceLock::new();
    if let Some(config) = CELL.get() {
        return Ok(config);
    }
    let config = MattermostProxyConfig::from_env().ok_or_else(|| {
        ApiError::ServiceUnavailable(
            "Mattermost is not configured: MATTERMOST_BASE_URL and MATTERMOST_BOT_TOKEN are required"
                .to_owned(),
        )
    })?;
    Ok(CELL.get_or_init(|| config))
}

async fn send_json(request: reqwest::RequestBuilder) -> Result<Value, ApiError> {
    let response = request
        .send()
        .await
        .map_err(|error| ApiError::Internal(format!("Mattermost request failed: {error}")))?;
    let status = response.status();
    let body = response
        .bytes()
        .await
        .map_err(|error| ApiError::Internal(format!("Mattermost response failed: {error}")))?;
    if !status.is_success() {
        return Err(upstream_error(status, &body));
    }
    serde_json::from_slice(&body)
        .map_err(|_| ApiError::Internal("Mattermost returned a body that is not JSON".to_owned()))
}

/// Maps a failed Mattermost answer to an error without echoing anything but
/// Mattermost's own message.
fn upstream_error(status: StatusCode, body: &[u8]) -> ApiError {
    let message = serde_json::from_slice::<Value>(body)
        .ok()
        .and_then(|value| {
            value
                .get("message")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .filter(|message| !message.is_empty())
        .unwrap_or_else(|| format!("status {}", status.as_u16()));
    match status.as_u16() {
        404 => ApiError::NotFound(format!("Mattermost: {message}")),
        403 => ApiError::Forbidden(format!(
            "Mattermost bot is not permitted to do that: {message}"
        )),
        400 | 422 => ApiError::BadRequest(format!("Mattermost: {message}")),
        413 => ApiError::PayloadTooLarge(format!("Mattermost: {message}")),
        429 | 502 | 503 | 504 => ApiError::ServiceUnavailable(format!("Mattermost: {message}")),
        _ => ApiError::Internal(format!("Mattermost request failed: {message}")),
    }
}

// ---------------------------------------------------------------------------
// Authorization
// ---------------------------------------------------------------------------

/// The Mattermost channel lists of the sandbox token. The unified guard has
/// already authenticated and live-checked the token; this re-reads its claims.
fn authorize(headers: &HeaderMap) -> Result<SandboxMattermostClaims, ApiError> {
    let token = bearer_token(headers)
        .ok_or_else(|| ApiError::Unauthorized("missing bearer token".to_owned()))?;
    let config = SandboxJwtConfig::from_env().ok_or_else(|| {
        ApiError::ServiceUnavailable("CENTAUR_JWT_SIGNING_SECRET is not configured".to_owned())
    })?;
    let claims = verify_sandbox_token(token, &config)
        .ok_or_else(|| ApiError::Unauthorized("invalid JWT".to_owned()))?;
    Ok(claims.mattermost)
}

fn context(
    headers: &HeaderMap,
) -> Result<(&'static MattermostProxyConfig, SandboxMattermostClaims), ApiError> {
    let config = mattermost_proxy_config()?;
    Ok((config, authorize(headers)?))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Permission {
    History,
    Upload,
    Download,
}

impl Permission {
    fn allowed_channels(self, claims: &SandboxMattermostClaims) -> &[String] {
        match self {
            Self::History => &claims.history_channels,
            Self::Upload => &claims.upload_channels,
            Self::Download => &claims.download_channels,
        }
    }

    fn forbidden_message(self) -> &'static str {
        match self {
            Self::History => {
                "sandbox token is not authorized to read history from this Mattermost channel"
            }
            Self::Upload => "sandbox token is not authorized to upload to this Mattermost channel",
            Self::Download => {
                "sandbox token is not authorized to download from this Mattermost channel"
            }
        }
    }
}

/// What default access needs to know about a channel.
#[derive(Clone, Debug)]
struct ChannelAccess {
    channel_type: String,
    bot_is_member: bool,
}

impl ChannelAccess {
    /// Public channels the bot has joined are open to reading and downloading
    /// only. Writing always needs a claim in `upload_channels`.
    fn default_access(&self, permission: Permission) -> bool {
        permission != Permission::Upload && self.channel_type == "O" && self.bot_is_member
    }
}

type ChannelCache = Mutex<HashMap<(String, String), (Instant, ChannelAccess)>>;

fn channel_cache() -> &'static ChannelCache {
    static CACHE: LazyLock<ChannelCache> = LazyLock::new(Default::default);
    &CACHE
}

fn cache_get(config: &MattermostProxyConfig, channel_id: &str) -> Option<ChannelAccess> {
    let cache = channel_cache().lock().unwrap_or_else(|e| e.into_inner());
    let (stored, access) = cache.get(&(config.base_url.clone(), channel_id.to_owned()))?;
    (stored.elapsed() < CHANNEL_CACHE_TTL).then(|| access.clone())
}

fn cache_put(config: &MattermostProxyConfig, channel_id: &str, access: &ChannelAccess) {
    let mut cache = channel_cache().lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= CHANNEL_CACHE_MAX_ENTRIES {
        cache.retain(|_, (stored, _)| stored.elapsed() < CHANNEL_CACHE_TTL);
        if cache.len() >= CHANNEL_CACHE_MAX_ENTRIES {
            cache.clear();
        }
    }
    cache.insert(
        (config.base_url.clone(), channel_id.to_owned()),
        (Instant::now(), access.clone()),
    );
}

/// The access facts of a channel Mattermost returned. Only a public channel
/// needs a second call, to learn whether the bot has joined it.
async fn access_from_channel(
    config: &MattermostProxyConfig,
    channel: &Value,
) -> Result<ChannelAccess, ApiError> {
    let id = channel_id_of(channel)?;
    let channel_type = str_field(channel, "type").unwrap_or_default().to_owned();
    let bot_is_member = if channel_type == "O" {
        match config.get(&format!("/channels/{id}/members/me"), &[]).await {
            Ok(_) => true,
            Err(ApiError::NotFound(_) | ApiError::Forbidden(_)) => false,
            Err(error) => return Err(error),
        }
    } else {
        false
    };
    let access = ChannelAccess {
        channel_type,
        bot_is_member,
    };
    cache_put(config, id, &access);
    Ok(access)
}

/// `None` when Mattermost does not show the bot the channel at all.
async fn channel_access(
    config: &MattermostProxyConfig,
    channel_id: &str,
) -> Result<Option<ChannelAccess>, ApiError> {
    if let Some(access) = cache_get(config, channel_id) {
        return Ok(Some(access));
    }
    match config.get(&format!("/channels/{channel_id}"), &[]).await {
        Ok(channel) => access_from_channel(config, &channel).await.map(Some),
        Err(ApiError::NotFound(_) | ApiError::Forbidden(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

async fn may_access(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    channel_id: &str,
    permission: Permission,
) -> Result<bool, ApiError> {
    if permission
        .allowed_channels(claims)
        .iter()
        .any(|allowed| allowed == channel_id)
    {
        return Ok(true);
    }
    Ok(channel_access(config, channel_id)
        .await?
        .is_some_and(|access| access.default_access(permission)))
}

async fn ensure_allowed(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    channel_id: &str,
    permission: Permission,
) -> Result<(), ApiError> {
    if may_access(config, claims, channel_id, permission).await? {
        Ok(())
    } else {
        Err(ApiError::Forbidden(
            permission.forbidden_message().to_owned(),
        ))
    }
}

// ---------------------------------------------------------------------------
// Validation helpers
// ---------------------------------------------------------------------------

/// Mattermost ids are 26 lowercase letters and digits.
fn is_valid_id(id: &str) -> bool {
    id.len() == 26
        && id
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

fn validate_id(kind: &str, id: &str) -> Result<(), ApiError> {
    if is_valid_id(id) {
        Ok(())
    } else {
        Err(ApiError::BadRequest(format!(
            "invalid Mattermost {kind} ID"
        )))
    }
}

fn validate_channel_name(name: &str) -> Result<(), ApiError> {
    if !name.is_empty()
        && name.len() <= 64
        && name.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'-' | b'_')
        })
    {
        Ok(())
    } else {
        Err(ApiError::BadRequest(
            "invalid Mattermost channel name".to_owned(),
        ))
    }
}

fn validate_filename(filename: &str) -> Result<(), ApiError> {
    let trimmed = filename.trim();
    if trimmed.is_empty()
        || filename.len() > MAX_FILENAME_LEN
        || filename
            .chars()
            .any(|ch| ch.is_control() || matches!(ch, '/' | '\\' | '"'))
    {
        return Err(ApiError::BadRequest("invalid filename".to_owned()));
    }
    Ok(())
}

fn str_field<'a>(value: &'a Value, key: &str) -> Option<&'a str> {
    value.get(key).and_then(Value::as_str)
}

/// The id of a Mattermost object, which must look like one before it goes into
/// another URL.
fn channel_id_of(channel: &Value) -> Result<&str, ApiError> {
    str_field(channel, "id")
        .filter(|id| is_valid_id(id))
        .ok_or_else(|| ApiError::Internal("Mattermost returned a channel without an ID".to_owned()))
}

fn post_channel_id(post: &Value) -> Result<&str, ApiError> {
    str_field(post, "channel_id")
        .filter(|id| is_valid_id(id))
        .ok_or_else(|| {
            ApiError::Internal("Mattermost returned a post without a channel".to_owned())
        })
}

fn content_length(headers: &HeaderMap) -> Result<u64, ApiError> {
    headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok())
        .ok_or_else(|| ApiError::BadRequest("Content-Length header is required".to_owned()))
}

fn ensure_upload_size(len: u64, max: u64) -> Result<(), ApiError> {
    if len == 0 {
        return Err(ApiError::BadRequest(
            "file body must not be empty".to_owned(),
        ));
    }
    if len > max {
        return Err(ApiError::PayloadTooLarge(format!(
            "file body exceeds {max} byte limit"
        )));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Permalink previews
// ---------------------------------------------------------------------------

/// The channels of the permalink previews in `post`, nested previews included.
fn permalink_channels(post: &Value, out: &mut BTreeSet<String>) {
    let embeds = post.pointer("/metadata/embeds").and_then(Value::as_array);
    for embed in embeds.into_iter().flatten() {
        if str_field(embed, "type") != Some("permalink") {
            continue;
        }
        if let Some(channel_id) = embed
            .pointer("/data/channel_id")
            .and_then(Value::as_str)
            .filter(|id| is_valid_id(id))
        {
            out.insert(channel_id.to_owned());
        }
        if let Some(inner) = embed.pointer("/data/post") {
            permalink_channels(inner, out);
        }
    }
}

/// Removes the permalink previews of `post` whose channel is not in `readable`.
/// Mattermost renders a preview from the bot's view, so it can carry text from
/// a channel the token was not granted.
fn strip_permalinks(post: &mut Value, readable: &BTreeSet<String>) {
    let Some(embeds) = post
        .pointer_mut("/metadata/embeds")
        .and_then(Value::as_array_mut)
    else {
        return;
    };
    embeds.retain(|embed| {
        str_field(embed, "type") != Some("permalink")
            || embed
                .pointer("/data/channel_id")
                .and_then(Value::as_str)
                .is_some_and(|id| readable.contains(id))
    });
    for embed in embeds.iter_mut() {
        if let Some(inner) = embed.pointer_mut("/data/post") {
            strip_permalinks(inner, readable);
        }
    }
}

/// The posts in a Mattermost answer: the post itself, or the `posts` map of a
/// list, thread or search result.
fn answer_posts(answer: &mut Value) -> Vec<&mut Value> {
    if answer.get("posts").is_some_and(Value::is_object) {
        return match answer.get_mut("posts") {
            Some(Value::Object(posts)) => posts.values_mut().collect(),
            _ => Vec::new(),
        };
    }
    if answer.get("channel_id").is_some() {
        return vec![answer];
    }
    Vec::new()
}

/// The channels in `channels` that the token may read history from.
async fn readable_channels(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    channels: BTreeSet<String>,
) -> Result<BTreeSet<String>, ApiError> {
    let verdicts: Vec<(String, bool)> = stream::iter(channels)
        .map(|channel_id| async move {
            let allowed = may_access(config, claims, &channel_id, Permission::History).await;
            allowed.map(|allowed| (channel_id, allowed))
        })
        .buffer_unordered(SEARCH_CHECK_CONCURRENCY)
        .try_collect()
        .await?;
    Ok(verdicts
        .into_iter()
        .filter_map(|(id, allowed)| allowed.then_some(id))
        .collect())
}

/// Drops the permalink previews in `answer` that point into channels the token
/// may not read. Run on every answer that carries posts before it is returned.
async fn scrub_permalinks(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    answer: &mut Value,
) -> Result<(), ApiError> {
    let mut channels = BTreeSet::new();
    for post in answer_posts(answer) {
        permalink_channels(post, &mut channels);
    }
    if channels.is_empty() {
        return Ok(());
    }
    let readable = readable_channels(config, claims, channels).await?;
    for post in answer_posts(answer) {
        strip_permalinks(post, &readable);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Users and teams
// ---------------------------------------------------------------------------

async fn get_me(headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let (config, _) = context(&headers)?;
    Ok(Json(config.get("/users/me", &[]).await?))
}

async fn get_teams(headers: HeaderMap) -> Result<Json<Value>, ApiError> {
    let (config, _) = context(&headers)?;
    Ok(Json(config.get("/users/me/teams", &[]).await?))
}

async fn get_user(
    headers: HeaderMap,
    Path(user_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (config, _) = context(&headers)?;
    Ok(Json(get_user_impl(config, &user_id).await?))
}

async fn get_user_impl(config: &MattermostProxyConfig, user_id: &str) -> Result<Value, ApiError> {
    validate_id("user", user_id)?;
    config.get(&format!("/users/{user_id}"), &[]).await
}

async fn get_users_by_ids(
    headers: HeaderMap,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let (config, _) = context(&headers)?;
    Ok(Json(get_users_by_ids_impl(config, &body).await?))
}

async fn get_users_by_ids_impl(
    config: &MattermostProxyConfig,
    body: &Value,
) -> Result<Value, ApiError> {
    let ids = body
        .as_array()
        .ok_or_else(|| ApiError::BadRequest("body must be an array of user IDs".to_owned()))?;
    if ids.len() > MAX_USER_IDS {
        return Err(ApiError::BadRequest(format!(
            "at most {MAX_USER_IDS} user IDs are allowed"
        )));
    }
    for id in ids {
        validate_id("user", id.as_str().unwrap_or_default())?;
    }
    config.post_json("/users/ids", body).await
}

// ---------------------------------------------------------------------------
// Channels
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct ChannelsQuery {
    #[serde(default)]
    team_id: Option<String>,
    #[serde(default)]
    query: Option<String>,
    #[serde(default)]
    history_only: bool,
}

async fn get_channels(
    headers: HeaderMap,
    Query(query): Query<ChannelsQuery>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(list_channels(config, &claims, &query).await?))
}

fn channel_item(
    claims: &SandboxMattermostClaims,
    channel: &Value,
    access: &ChannelAccess,
) -> Option<Value> {
    let id = str_field(channel, "id")?;
    let allowed = |permission: Permission| {
        permission
            .allowed_channels(claims)
            .iter()
            .any(|allowed| allowed == id)
            || access.default_access(permission)
    };
    let text = |key: &str| str_field(channel, key).unwrap_or_default();
    Some(json!({
        "id": id,
        "team_id": text("team_id"),
        "name": text("name"),
        "display_name": text("display_name"),
        "type": text("type"),
        "purpose": text("purpose"),
        "header": text("header"),
        "can_read_history": allowed(Permission::History),
        "can_upload": allowed(Permission::Upload),
        "can_download": allowed(Permission::Download),
    }))
}

/// The channels the bot belongs to plus the ones the token names, kept when
/// the token may use them in some way.
async fn list_channels(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    query: &ChannelsQuery,
) -> Result<Value, ApiError> {
    if let Some(team_id) = query.team_id.as_deref() {
        validate_id("team", team_id)?;
    }
    let team_ids: Vec<String> = match query.team_id.as_deref() {
        Some(team_id) => vec![team_id.to_owned()],
        None => config
            .get("/users/me/teams", &[])
            .await?
            .as_array()
            .map(|teams| {
                teams
                    .iter()
                    .filter_map(|team| str_field(team, "id").filter(|id| is_valid_id(id)))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default(),
    };

    // Channels the bot belongs to: the bot is a member of every one of them.
    let mut channels: BTreeMap<String, (Value, ChannelAccess)> = BTreeMap::new();
    for team_id in &team_ids {
        let listed = config
            .get(&format!("/users/me/teams/{team_id}/channels"), &[])
            .await?;
        for channel in listed.as_array().into_iter().flatten() {
            let Ok(id) = channel_id_of(channel) else {
                continue;
            };
            let access = ChannelAccess {
                channel_type: str_field(channel, "type").unwrap_or_default().to_owned(),
                bot_is_member: true,
            };
            cache_put(config, id, &access);
            channels.insert(id.to_owned(), (channel.clone(), access));
        }
    }

    // Channels the token names that the bot does not list, such as a
    // conversation with one person.
    let claimed: BTreeSet<&String> = claims
        .history_channels
        .iter()
        .chain(&claims.upload_channels)
        .chain(&claims.download_channels)
        .filter(|id| is_valid_id(id))
        .collect();
    for id in claimed {
        if channels.contains_key(id) {
            continue;
        }
        let channel = match config.get(&format!("/channels/{id}"), &[]).await {
            Ok(channel) => channel,
            Err(ApiError::NotFound(_) | ApiError::Forbidden(_)) => continue,
            Err(error) => return Err(error),
        };
        if query
            .team_id
            .as_deref()
            .is_some_and(|team_id| str_field(&channel, "team_id") != Some(team_id))
        {
            continue;
        }
        let access = access_from_channel(config, &channel).await?;
        channels.insert(id.clone(), (channel, access));
    }

    let needle = query
        .query
        .as_deref()
        .map(str::trim)
        .filter(|needle| !needle.is_empty())
        .map(str::to_lowercase);
    let mut items: Vec<Value> = channels
        .values()
        .filter(|(channel, _)| {
            needle.as_deref().is_none_or(|needle| {
                ["name", "display_name"].iter().any(|key| {
                    str_field(channel, key).is_some_and(|text| text.to_lowercase().contains(needle))
                })
            })
        })
        .filter_map(|(channel, access)| channel_item(claims, channel, access))
        .filter(|item| {
            let flag = |key: &str| item[key].as_bool().unwrap_or(false);
            if query.history_only {
                flag("can_read_history")
            } else {
                flag("can_read_history") || flag("can_upload") || flag("can_download")
            }
        })
        .collect();
    items.sort_by_key(|item| {
        (
            str_field(item, "display_name")
                .unwrap_or_default()
                .to_lowercase(),
            str_field(item, "id").unwrap_or_default().to_owned(),
        )
    });
    Ok(json!({ "channels": items }))
}

async fn get_channel(
    headers: HeaderMap,
    Path(channel_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(get_channel_impl(config, &claims, &channel_id).await?))
}

async fn get_channel_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    channel_id: &str,
) -> Result<Value, ApiError> {
    validate_id("channel", channel_id)?;
    ensure_allowed(config, claims, channel_id, Permission::History).await?;
    config.get(&format!("/channels/{channel_id}"), &[]).await
}

async fn get_channel_by_name(
    headers: HeaderMap,
    Path((team_id, channel_name)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(
        get_channel_by_name_impl(config, &claims, &team_id, &channel_name).await?,
    ))
}

async fn get_channel_by_name_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    team_id: &str,
    channel_name: &str,
) -> Result<Value, ApiError> {
    validate_id("team", team_id)?;
    validate_channel_name(channel_name)?;
    let channel = config
        .get(
            &format!("/teams/{team_id}/channels/name/{channel_name}"),
            &[],
        )
        .await?;
    let channel_id = channel_id_of(&channel)?;
    ensure_allowed(config, claims, channel_id, Permission::History).await?;
    Ok(channel)
}

// ---------------------------------------------------------------------------
// Posts
// ---------------------------------------------------------------------------

#[derive(Debug, Default, Deserialize)]
struct PostsQuery {
    #[serde(default)]
    page: Option<u32>,
    #[serde(default)]
    per_page: Option<u32>,
    #[serde(default)]
    since: Option<u64>,
    #[serde(default)]
    before: Option<String>,
    #[serde(default)]
    after: Option<String>,
}

async fn get_channel_posts(
    headers: HeaderMap,
    Path(channel_id): Path<String>,
    Query(query): Query<PostsQuery>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(
        get_channel_posts_impl(config, &claims, &channel_id, &query).await?,
    ))
}

async fn get_channel_posts_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    channel_id: &str,
    query: &PostsQuery,
) -> Result<Value, ApiError> {
    validate_id("channel", channel_id)?;
    let mut upstream: Vec<(&str, String)> = Vec::new();
    if let Some(page) = query.page {
        upstream.push(("page", page.to_string()));
    }
    if let Some(per_page) = query.per_page {
        if per_page == 0 || per_page > MAX_PER_PAGE {
            return Err(ApiError::BadRequest(format!(
                "per_page must be between 1 and {MAX_PER_PAGE}"
            )));
        }
        upstream.push(("per_page", per_page.to_string()));
    }
    if let Some(since) = query.since {
        upstream.push(("since", since.to_string()));
    }
    for (name, value) in [("before", &query.before), ("after", &query.after)] {
        if let Some(post_id) = value {
            validate_id("post", post_id)?;
            upstream.push((name, post_id.clone()));
        }
    }
    ensure_allowed(config, claims, channel_id, Permission::History).await?;
    let mut answer = config
        .get(&format!("/channels/{channel_id}/posts"), &upstream)
        .await?;
    scrub_permalinks(config, claims, &mut answer).await?;
    Ok(answer)
}

async fn get_post(
    headers: HeaderMap,
    Path(post_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(get_post_impl(config, &claims, &post_id).await?))
}

/// The post, once its channel allows history. The post is fetched first because
/// its channel is only known from Mattermost, and it is withheld on refusal.
async fn get_post_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    post_id: &str,
) -> Result<Value, ApiError> {
    validate_id("post", post_id)?;
    let mut post = config.get(&format!("/posts/{post_id}"), &[]).await?;
    ensure_allowed(config, claims, post_channel_id(&post)?, Permission::History).await?;
    scrub_permalinks(config, claims, &mut post).await?;
    Ok(post)
}

async fn get_thread(
    headers: HeaderMap,
    Path(post_id): Path<String>,
    Query(query): Query<Vec<(String, String)>>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(
        get_thread_impl(config, &claims, &post_id, &query).await?,
    ))
}

async fn get_thread_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    post_id: &str,
    query: &[(String, String)],
) -> Result<Value, ApiError> {
    validate_id("post", post_id)?;
    let mut upstream: Vec<(&str, String)> = Vec::new();
    for (key, value) in query {
        let key = THREAD_QUERY_KEYS
            .iter()
            .find(|allowed| **allowed == key)
            .ok_or_else(|| ApiError::BadRequest(format!("unsupported query parameter {key}")))?;
        if value.is_empty()
            || value.len() > 40
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
        {
            return Err(ApiError::BadRequest(format!("invalid value for {key}")));
        }
        upstream.push((key, value.clone()));
    }
    // The thread's posts share the root post's channel, so the root post's
    // channel decides before any thread content is fetched.
    let post = config.get(&format!("/posts/{post_id}"), &[]).await?;
    ensure_allowed(config, claims, post_channel_id(&post)?, Permission::History).await?;
    let mut answer = config
        .get(&format!("/posts/{post_id}/thread"), &upstream)
        .await?;
    scrub_permalinks(config, claims, &mut answer).await?;
    Ok(answer)
}

async fn search_posts(
    headers: HeaderMap,
    Path(team_id): Path<String>,
    Json(body): Json<Value>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(
        search_posts_impl(config, &claims, &team_id, &body).await?,
    ))
}

/// Mattermost's search result with only the posts whose channels allow
/// history. A result that is not shaped like a search result is an error,
/// never passed through unfiltered.
async fn search_posts_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    team_id: &str,
    body: &Value,
) -> Result<Value, ApiError> {
    validate_id("team", team_id)?;
    if !body.is_object() {
        return Err(ApiError::BadRequest(
            "body must be a JSON object".to_owned(),
        ));
    }
    let mut result = config
        .post_json(&format!("/teams/{team_id}/posts/search"), body)
        .await?;
    let malformed =
        || ApiError::Internal("Mattermost returned an unexpected search result".to_owned());
    let object = result.as_object_mut().ok_or_else(malformed)?;
    let posts = match object.get("posts") {
        Some(Value::Object(posts)) => posts.clone(),
        Some(Value::Null) | None => Map::new(),
        Some(_) => return Err(malformed()),
    };

    let channels: BTreeSet<String> = posts
        .values()
        .filter_map(|post| str_field(post, "channel_id"))
        .filter(|id| is_valid_id(id))
        .map(str::to_owned)
        .collect();
    let readable = readable_channels(config, claims, channels).await?;

    let kept: Map<String, Value> = posts
        .into_iter()
        .filter(|(_, post)| str_field(post, "channel_id").is_some_and(|id| readable.contains(id)))
        .collect();
    if let Some(order) = object.get_mut("order").and_then(Value::as_array_mut) {
        order.retain(|id| id.as_str().is_some_and(|id| kept.contains_key(id)));
    }
    if let Some(matches) = object.get_mut("matches").and_then(Value::as_object_mut) {
        matches.retain(|id, _| kept.contains_key(id));
    }
    if object.contains_key("posts") {
        object.insert("posts".to_owned(), Value::Object(kept));
    }
    scrub_permalinks(config, claims, &mut result).await?;
    Ok(result)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct CreatePostRequest {
    channel_id: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    root_id: Option<String>,
    #[serde(default)]
    file_ids: Option<Vec<String>>,
}

async fn create_post(headers: HeaderMap, Json(body): Json<Value>) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(create_post_impl(config, &claims, body).await?))
}

async fn create_post_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    body: Value,
) -> Result<Value, ApiError> {
    let request: CreatePostRequest = serde_json::from_value(body).map_err(|error| {
        ApiError::BadRequest(format!(
            "body must be {{channel_id, message, root_id?, file_ids?}}: {error}"
        ))
    })?;
    validate_id("channel", &request.channel_id)?;
    let root_id = request.root_id.as_deref().filter(|id| !id.is_empty());
    if let Some(root_id) = root_id {
        validate_id("post", root_id)?;
    }
    let file_ids = request.file_ids.unwrap_or_default();
    if file_ids.len() > MAX_FILE_IDS {
        return Err(ApiError::BadRequest(format!(
            "at most {MAX_FILE_IDS} file IDs are allowed"
        )));
    }
    for file_id in &file_ids {
        validate_id("file", file_id)?;
    }
    if request.message.trim().is_empty() && file_ids.is_empty() {
        return Err(ApiError::BadRequest(
            "message or file_ids is required".to_owned(),
        ));
    }
    ensure_allowed(config, claims, &request.channel_id, Permission::Upload).await?;

    // A reply and its attachments must belong to the channel being posted to,
    // or the grant on this channel would reach content in another one.
    if let Some(root_id) = root_id {
        let root = config.get(&format!("/posts/{root_id}"), &[]).await?;
        if post_channel_id(&root)? != request.channel_id {
            return Err(ApiError::BadRequest(
                "root_id is not a post in channel_id".to_owned(),
            ));
        }
    }
    for file_id in &file_ids {
        let info = config.get(&format!("/files/{file_id}/info"), &[]).await?;
        if str_field(&info, "channel_id") != Some(request.channel_id.as_str()) {
            return Err(ApiError::BadRequest(
                "file_ids must be files uploaded to channel_id".to_owned(),
            ));
        }
    }

    let mut post = Map::new();
    post.insert("channel_id".to_owned(), json!(request.channel_id));
    post.insert("message".to_owned(), json!(request.message));
    if let Some(root_id) = root_id {
        post.insert("root_id".to_owned(), json!(root_id));
    }
    if !file_ids.is_empty() {
        post.insert("file_ids".to_owned(), json!(file_ids));
    }
    let mut created = config.post_json("/posts", &Value::Object(post)).await?;
    scrub_permalinks(config, claims, &mut created).await?;
    Ok(created)
}

// ---------------------------------------------------------------------------
// Files
// ---------------------------------------------------------------------------

#[derive(Debug, Deserialize)]
struct UploadQuery {
    channel_id: String,
    filename: String,
}

async fn upload_file(
    headers: HeaderMap,
    Query(query): Query<UploadQuery>,
    body: Body,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    let length = content_length(&headers)?;
    Ok(Json(
        upload_file_impl(config, &claims, &query, length, body).await?,
    ))
}

async fn upload_file_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    query: &UploadQuery,
    length: u64,
    body: Body,
) -> Result<Value, ApiError> {
    validate_id("channel", &query.channel_id)?;
    validate_filename(&query.filename)?;
    ensure_upload_size(length, config.max_upload_bytes)?;
    ensure_allowed(config, claims, &query.channel_id, Permission::Upload).await?;

    let boundary = format!("centaur-{}", uuid::Uuid::new_v4().simple());
    let prefix = format!(
        "--{boundary}\r\nContent-Disposition: form-data; name=\"channel_id\"\r\n\r\n{}\r\n\
         --{boundary}\r\nContent-Disposition: form-data; name=\"files\"; filename=\"{}\"\r\n\
         Content-Type: application/octet-stream\r\n\r\n",
        query.channel_id,
        query.filename.trim(),
    );
    let suffix = format!("\r\n--{boundary}--\r\n");
    let total = prefix.len() as u64 + length + suffix.len() as u64;
    let parts = stream::once(async move { Ok::<Bytes, io::Error>(Bytes::from(prefix)) })
        .chain(body.into_data_stream().map_err(io::Error::other))
        .chain(stream::once(async move {
            Ok::<Bytes, io::Error>(Bytes::from(suffix))
        }));
    send_json(
        config
            .request(reqwest::Method::POST, "/files")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={boundary}"),
            )
            .header(header::CONTENT_LENGTH, total)
            .body(reqwest::Body::wrap_stream(parts)),
    )
    .await
}

/// The channel a file belongs to: its own `channel_id`, else the channel of the
/// post it is attached to. A file with neither cannot be placed, so it is
/// refused.
async fn file_channel(config: &MattermostProxyConfig, info: &Value) -> Result<String, ApiError> {
    if let Some(channel_id) = str_field(info, "channel_id").filter(|id| !id.is_empty()) {
        return if is_valid_id(channel_id) {
            Ok(channel_id.to_owned())
        } else {
            Err(ApiError::Internal(
                "Mattermost returned a file with an invalid channel".to_owned(),
            ))
        };
    }
    if let Some(post_id) = str_field(info, "post_id").filter(|id| !id.is_empty()) {
        validate_id("post", post_id)?;
        let post = config.get(&format!("/posts/{post_id}"), &[]).await?;
        return Ok(post_channel_id(&post)?.to_owned());
    }
    Err(ApiError::Forbidden(
        Permission::Download.forbidden_message().to_owned(),
    ))
}

async fn authorized_file_info(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    file_id: &str,
) -> Result<Value, ApiError> {
    validate_id("file", file_id)?;
    let info = config.get(&format!("/files/{file_id}/info"), &[]).await?;
    let channel_id = file_channel(config, &info).await?;
    ensure_allowed(config, claims, &channel_id, Permission::Download).await?;
    Ok(info)
}

async fn get_file_info(
    headers: HeaderMap,
    Path(file_id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let (config, claims) = context(&headers)?;
    Ok(Json(authorized_file_info(config, &claims, &file_id).await?))
}

async fn download_file(
    headers: HeaderMap,
    Path(file_id): Path<String>,
) -> Result<Response, ApiError> {
    let (config, claims) = context(&headers)?;
    download_file_impl(config, &claims, &file_id).await
}

async fn download_file_impl(
    config: &MattermostProxyConfig,
    claims: &SandboxMattermostClaims,
    file_id: &str,
) -> Result<Response, ApiError> {
    authorized_file_info(config, claims, file_id).await?;
    let upstream = config
        .request(reqwest::Method::GET, &format!("/files/{file_id}"))
        .send()
        .await
        .map_err(|error| ApiError::Internal(format!("Mattermost file download failed: {error}")))?;
    let status = upstream.status();
    if !status.is_success() {
        let body = upstream.bytes().await.unwrap_or_default();
        return Err(upstream_error(status, &body));
    }
    let copied: Vec<(header::HeaderName, HeaderValue)> = [
        header::CONTENT_TYPE,
        header::CONTENT_DISPOSITION,
        header::CONTENT_LENGTH,
    ]
    .into_iter()
    .filter_map(|name| {
        upstream
            .headers()
            .get(&name)
            .map(|value| (name, value.clone()))
    })
    .collect();
    let mut response = Body::from_stream(upstream.bytes_stream()).into_response();
    let headers = response.headers_mut();
    for (name, value) in copied {
        headers.insert(name, value);
    }
    headers.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    if !headers.contains_key(header::CONTENT_DISPOSITION) {
        headers.insert(
            header::CONTENT_DISPOSITION,
            HeaderValue::from_static("attachment"),
        );
    }
    Ok(response)
}
