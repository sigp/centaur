use std::sync::{Arc, Mutex};

use axum::{
    Router,
    body::{Body, Bytes, to_bytes},
    extract::State,
    http::{HeaderMap, Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
use serde_json::{Value, json};

use super::*;

fn mid(prefix: &str) -> String {
    format!("{prefix:z<26}")
}

struct Fake {
    /// `METHOD path` of every call, in order.
    calls: Mutex<Vec<String>>,
    /// The body of the last `POST /files`.
    upload: Mutex<Vec<u8>>,
    /// The body of the last `POST /posts`.
    created: Mutex<Option<Value>>,
}

impl Fake {
    fn called(&self, needle: &str) -> bool {
        self.calls
            .lock()
            .unwrap()
            .iter()
            .any(|call| call.contains(needle))
    }
}

fn channel(id: &str, kind: &str, team: &str) -> Value {
    json!({"id": id, "type": kind, "team_id": team, "name": id, "display_name": id,
           "purpose": "p", "header": "h"})
}

fn post(id: &str, channel_id: &str) -> Value {
    json!({"id": id, "channel_id": channel_id, "message": format!("secret of {id}")})
}

fn team() -> String {
    mid("team")
}

fn private_listed() -> String {
    mid("privlisted")
}
fn private_other() -> String {
    mid("privother")
}
fn public_member() -> String {
    mid("pubmember")
}
fn public_stranger() -> String {
    mid("pubstranger")
}
fn direct() -> String {
    mid("direct")
}

fn channel_for(id: &str) -> Option<Value> {
    let team = team();
    match id {
        _ if id == private_listed() => Some(channel(id, "P", &team)),
        _ if id == private_other() => Some(channel(id, "P", &team)),
        _ if id == public_member() => Some(channel(id, "O", &team)),
        _ if id == public_stranger() => Some(channel(id, "O", &team)),
        _ if id == direct() => Some(channel(id, "D", "")),
        _ => None,
    }
}

fn post_for(id: &str) -> Option<Value> {
    [
        ("postlisted", private_listed()),
        ("postother", private_other()),
        ("postpublic", public_member()),
        ("poststranger", public_stranger()),
        ("postdirect", direct()),
    ]
    .into_iter()
    .find(|(name, _)| mid(name) == id)
    .map(|(_, channel_id)| post(id, &channel_id))
}

fn file_for(id: &str) -> Option<Value> {
    let info = |channel_id: Option<String>, post_id: Option<String>| {
        json!({"id": id, "name": "report.txt", "channel_id": channel_id.unwrap_or_default(),
               "post_id": post_id.unwrap_or_default()})
    };
    match id {
        _ if id == mid("filelisted") => Some(info(Some(private_listed()), None)),
        _ if id == mid("fileother") => Some(info(Some(private_other()), None)),
        _ if id == mid("filebypost") => Some(info(None, Some(mid("postpublic")))),
        _ if id == mid("filebyotherpost") => Some(info(None, Some(mid("postother")))),
        _ if id == mid("filenowhere") => Some(info(None, None)),
        _ => None,
    }
}

/// A post whose previews quote a forbidden channel, an allowed one, a link
/// preview, and a nested quote of the forbidden channel inside the allowed one.
fn post_with_previews(id: &str, channel_id: &str) -> Value {
    let permalink = |target: String, nested: Option<Value>| {
        let mut inner =
            json!({"id": mid("quoted"), "channel_id": target, "message": "quoted text"});
        if let Some(nested) = nested {
            inner["metadata"] = json!({"embeds": [nested]});
        }
        json!({"type": "permalink", "url": "u",
               "data": {"post_id": mid("quoted"), "channel_id": target, "post": inner}})
    };
    let forbidden = permalink(private_other(), None);
    let nested = permalink(public_member(), Some(forbidden.clone()));
    json!({"id": id, "channel_id": channel_id, "message": "m",
    "metadata": {"embeds": [
        forbidden,
        nested,
        {"type": "opengraph", "url": "https://example.com"},
        {"type": "permalink", "data": {"channel_id": "not-an-id"}},
    ]}})
}

fn json_response(status: StatusCode, body: Value) -> Response {
    (status, axum::Json(body)).into_response()
}

fn not_found() -> Response {
    json_response(StatusCode::NOT_FOUND, json!({"message": "not found"}))
}

async fn fake_handler(
    State(fake): State<Arc<Fake>>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> Response {
    fake.calls
        .lock()
        .unwrap()
        .push(format!("{method} {}", uri.path()));
    if headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        != Some("Bearer test-token")
    {
        return json_response(StatusCode::UNAUTHORIZED, json!({"message": "bad token"}));
    }
    let path = uri
        .path()
        .strip_prefix("/api/v4")
        .unwrap_or_default()
        .to_owned();
    let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
    let json_body = || serde_json::from_slice::<Value>(&body).unwrap_or(Value::Null);
    match (method.as_str(), parts.as_slice()) {
        ("GET", ["users", "me"]) => json_response(StatusCode::OK, json!({"id": mid("bot")})),
        ("GET", ["users", "me", "teams"]) => {
            json_response(StatusCode::OK, json!([{"id": team(), "name": "team"}]))
        }
        ("GET", ["users", "me", "teams", _, "channels"]) => json_response(
            StatusCode::OK,
            json!([
                channel(&public_member(), "O", &team()),
                channel(&private_other(), "P", &team()),
            ]),
        ),
        ("GET", ["users", id]) => json_response(StatusCode::OK, json!({"id": id})),
        ("POST", ["users", "ids"]) => json_response(StatusCode::OK, json_body()),
        ("GET", ["channels", id]) => match channel_for(id) {
            Some(channel) => json_response(StatusCode::OK, channel),
            None => not_found(),
        },
        ("GET", ["channels", id, "members", "me"]) => {
            if *id == public_member() || *id == private_listed() {
                json_response(StatusCode::OK, json!({"channel_id": id}))
            } else {
                not_found()
            }
        }
        ("GET", ["channels", id, "posts"]) => {
            let post_id = mid("withpreviews");
            json_response(
                StatusCode::OK,
                json!({"order": [post_id], "posts": {post_id.clone(): post_with_previews(&post_id, id)},
                       "channel": id, "query": uri.query()}),
            )
        }
        ("GET", ["teams", _, "channels", "name", name]) => match channel_for(&mid(name)) {
            Some(channel) => json_response(StatusCode::OK, channel),
            None => not_found(),
        },
        ("GET", ["posts", id]) => match post_for(id) {
            Some(post) => json_response(StatusCode::OK, post),
            None => not_found(),
        },
        ("GET", ["posts", id, "thread"]) => json_response(
            StatusCode::OK,
            json!({"order": [id], "posts": {*id: post_for(id).unwrap()}}),
        ),
        ("POST", ["posts"]) => {
            let sent = json_body();
            *fake.created.lock().unwrap() = Some(sent.clone());
            let channel_id = sent["channel_id"].as_str().unwrap_or_default().to_owned();
            json_response(
                StatusCode::CREATED,
                post_with_previews(&mid("created"), &channel_id),
            )
        }
        ("POST", ["teams", _, "posts", "search"]) => {
            let ids = [
                mid("postother"),
                mid("postlisted"),
                mid("postpublic"),
                mid("poststranger"),
                mid("postdirect"),
            ];
            let posts: Map<String, Value> = ids
                .iter()
                .map(|id| (id.clone(), post_for(id).unwrap()))
                .collect();
            let matches: Map<String, Value> =
                ids.iter().map(|id| (id.clone(), json!(["term"]))).collect();
            json_response(
                StatusCode::OK,
                json!({"order": ids, "posts": posts, "matches": matches}),
            )
        }
        ("POST", ["files"]) => {
            *fake.upload.lock().unwrap() = body.to_vec();
            json_response(
                StatusCode::CREATED,
                json!({"file_infos": [{"id": mid("uploaded")}]}),
            )
        }
        ("GET", ["files", id, "info"]) => match file_for(id) {
            Some(info) => json_response(StatusCode::OK, info),
            None => not_found(),
        },
        ("GET", ["files", id]) if file_for(id).is_some() => (
            [
                (header::CONTENT_TYPE, "text/plain"),
                (
                    header::CONTENT_DISPOSITION,
                    "attachment; filename=\"report.txt\"",
                ),
            ],
            "file contents",
        )
            .into_response(),
        _ => not_found(),
    }
}

async fn spawn_fake() -> (
    MattermostProxyConfig,
    Arc<Fake>,
    tokio::task::JoinHandle<()>,
) {
    let fake = Arc::new(Fake {
        calls: Mutex::default(),
        upload: Mutex::default(),
        created: Mutex::default(),
    });
    let app = Router::new()
        .fallback(fake_handler)
        .with_state(fake.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    let config = MattermostProxyConfig::new(
        Some(format!("http://{address}")),
        Some("test-token".to_owned()),
        1024,
    )
    .unwrap();
    (config, fake, server)
}

fn grants(history: &[String], upload: &[String], download: &[String]) -> SandboxMattermostClaims {
    SandboxMattermostClaims {
        history_channels: history.to_vec(),
        upload_channels: upload.to_vec(),
        download_channels: download.to_vec(),
    }
}

fn assert_forbidden(result: Result<impl std::fmt::Debug, ApiError>, message: &str) {
    match result {
        Err(ApiError::Forbidden(actual)) => assert_eq!(actual, message),
        other => panic!("expected a 403 {message:?}, got {other:?}"),
    }
}

const NO_HISTORY: &str =
    "sandbox token is not authorized to read history from this Mattermost channel";
const NO_UPLOAD: &str = "sandbox token is not authorized to upload to this Mattermost channel";
const NO_DOWNLOAD: &str =
    "sandbox token is not authorized to download from this Mattermost channel";

#[test]
fn unconfigured_proxy_has_no_config() {
    assert!(MattermostProxyConfig::new(None, Some("token".to_owned()), 1).is_none());
    assert!(MattermostProxyConfig::new(Some("http://mm".to_owned()), None, 1).is_none());
    let config =
        MattermostProxyConfig::new(Some("http://mm/".to_owned()), Some("t".to_owned()), 1).unwrap();
    assert_eq!(config.base_url, "http://mm");
}

#[test]
fn ids_are_26_lowercase_alphanumerics() {
    assert!(is_valid_id(&mid("abc")));
    assert!(!is_valid_id("short"));
    assert!(!is_valid_id(&mid("ABC")));
    assert!(!is_valid_id(&format!("{}/", "a".repeat(25))));
    assert!(!is_valid_id(&format!("{}..", "a".repeat(24))));
}

#[tokio::test]
async fn a_listed_private_channel_is_allowed_and_an_unlisted_one_is_not() {
    let (config, fake, server) = spawn_fake().await;
    let claims = grants(&[private_listed()], &[], &[]);

    let posts = get_channel_posts_impl(&config, &claims, &private_listed(), &PostsQuery::default())
        .await
        .unwrap();
    assert_eq!(posts["channel"], json!(private_listed()));
    // A listed channel needs no lookup of the channel itself.
    let lookup = format!("GET /api/v4/channels/{}", private_listed());
    assert!(!fake.calls.lock().unwrap().contains(&lookup));

    assert_forbidden(
        get_channel_posts_impl(&config, &claims, &private_other(), &PostsQuery::default()).await,
        NO_HISTORY,
    );
    assert!(!fake.called(&format!("/channels/{}/posts", private_other())));
    // The list grants only the permission it is listed under.
    assert_forbidden(
        ensure_allowed(&claims, &private_listed(), Permission::Upload),
        NO_UPLOAD,
    );
    assert_forbidden(
        ensure_allowed(&claims, &private_listed(), Permission::Download),
        NO_DOWNLOAD,
    );
    server.abort();
}

#[tokio::test]
async fn bot_membership_never_grants_public_channel_access() {
    let (config, fake, server) = spawn_fake().await;
    let empty = grants(&[], &[], &[]);
    let id = public_member();
    assert_forbidden(get_channel_impl(&config, &empty, &id).await, NO_HISTORY);
    assert_forbidden(
        ensure_allowed(&empty, &id, Permission::Download),
        NO_DOWNLOAD,
    );
    assert_forbidden(ensure_allowed(&empty, &id, Permission::Upload), NO_UPLOAD);
    let listed = list_channels(&config, &empty, &ChannelsQuery::default())
        .await
        .unwrap();
    assert_eq!(listed["channels"], json!([]));
    assert!(fake.calls.lock().unwrap().is_empty());

    let reader = grants(&[public_member()], &[], &[]);
    get_channel_impl(&config, &reader, &id).await.unwrap();
    assert_forbidden(
        ensure_allowed(&reader, &id, Permission::Download),
        NO_DOWNLOAD,
    );
    let listed = list_channels(&config, &reader, &ChannelsQuery::default())
        .await
        .unwrap();
    assert_eq!(listed["channels"][0]["can_read_history"], true);
    assert_eq!(listed["channels"][0]["can_download"], false);
    assert_eq!(listed["channels"][0]["can_upload"], false);
    server.abort();
}

#[tokio::test]
async fn private_unknown_and_direct_channels_are_refused_without_a_grant() {
    let (config, _fake, server) = spawn_fake().await;
    let claims = grants(&[], &[], &[]);

    for channel_id in [private_other(), direct(), mid("nosuchchannel")] {
        assert_forbidden(
            get_channel_impl(&config, &claims, &channel_id).await,
            NO_HISTORY,
        );
    }
    // A granted direct channel is allowed.
    let granted = grants(&[direct()], &[], &[]);
    get_channel_impl(&config, &granted, &direct())
        .await
        .unwrap();
    server.abort();
}

#[tokio::test]
async fn a_channel_by_name_is_checked_after_it_is_resolved() {
    let (config, _fake, server) = spawn_fake().await;
    let claims = grants(&[private_listed()], &[], &[]);

    let found = get_channel_by_name_impl(&config, &claims, &team(), &private_listed())
        .await
        .unwrap();
    assert_eq!(found["id"], json!(private_listed()));
    assert_forbidden(
        get_channel_by_name_impl(&config, &claims, &team(), &private_other()).await,
        NO_HISTORY,
    );
    assert!(matches!(
        get_channel_by_name_impl(&config, &claims, &team(), "Bad/Name").await,
        Err(ApiError::BadRequest(_))
    ));
    server.abort();
}

#[tokio::test]
async fn a_post_and_its_thread_check_the_channel_before_returning_content() {
    let (config, fake, server) = spawn_fake().await;
    let claims = grants(&[private_listed()], &[], &[]);

    let allowed = get_post_impl(&config, &claims, &mid("postlisted"))
        .await
        .unwrap();
    assert_eq!(allowed["channel_id"], json!(private_listed()));
    let thread = get_thread_impl(
        &config,
        &claims,
        &mid("postlisted"),
        &[("perPage".to_owned(), "50".to_owned())],
    )
    .await
    .unwrap();
    assert_eq!(thread["order"], json!([mid("postlisted")]));

    assert_forbidden(
        get_post_impl(&config, &claims, &mid("postother")).await,
        NO_HISTORY,
    );
    assert_forbidden(
        get_thread_impl(&config, &claims, &mid("postother"), &[]).await,
        NO_HISTORY,
    );
    assert!(!fake.called(&format!("/posts/{}/thread", mid("postother"))));
    server.abort();
}

#[tokio::test]
async fn thread_queries_are_limited_to_known_parameters() {
    let (config, fake, server) = spawn_fake().await;
    let claims = grants(&[private_listed()], &[], &[]);

    for query in [("evil", "1"), ("perPage", "1/../../x"), ("perPage", "")] {
        let result = get_thread_impl(
            &config,
            &claims,
            &mid("postlisted"),
            &[(query.0.to_owned(), query.1.to_owned())],
        )
        .await;
        assert!(matches!(result, Err(ApiError::BadRequest(_))), "{query:?}");
    }
    assert!(fake.calls.lock().unwrap().is_empty());
    server.abort();
}

#[tokio::test]
async fn search_keeps_only_posts_from_channels_with_history_access() {
    let (config, _fake, server) = spawn_fake().await;
    let claims = grants(&[private_listed()], &[], &[]);

    let result = search_posts_impl(&config, &claims, &team(), &json!({"terms": "secret"}))
        .await
        .unwrap();

    // The joined public channel has no grant.
    let expected = [mid("postlisted")];
    let mut order: Vec<String> = serde_json::from_value(result["order"].clone()).unwrap();
    order.sort();
    assert_eq!(order, expected);
    let mut kept: Vec<&String> = result["posts"].as_object().unwrap().keys().collect();
    kept.sort();
    assert_eq!(kept, expected.iter().collect::<Vec<_>>());
    let mut matched: Vec<&String> = result["matches"].as_object().unwrap().keys().collect();
    matched.sort();
    assert_eq!(matched, expected.iter().collect::<Vec<_>>());
    let text = result.to_string();
    for hidden in ["postpublic", "postother", "poststranger", "postdirect"] {
        assert!(!text.contains(hidden), "{hidden} leaked");
    }
    server.abort();
}

#[tokio::test]
async fn search_rejects_a_body_that_is_not_an_object() {
    let (config, fake, server) = spawn_fake().await;
    let result = search_posts_impl(&config, &grants(&[], &[], &[]), &team(), &json!(["x"])).await;
    assert!(matches!(result, Err(ApiError::BadRequest(_))));
    assert!(fake.calls.lock().unwrap().is_empty());
    server.abort();
}

#[tokio::test]
async fn file_info_and_download_check_the_files_channel() {
    let (config, fake, server) = spawn_fake().await;
    let claims = grants(&[], &[], &[private_listed()]);

    let info = authorized_file_info(&config, &claims, &mid("filelisted"))
        .await
        .unwrap();
    assert_eq!(info["name"], "report.txt");
    assert_forbidden(
        authorized_file_info(&config, &claims, &mid("fileother")).await,
        NO_DOWNLOAD,
    );

    let response = download_file_impl(&config, &claims, &mid("filelisted"))
        .await
        .unwrap();
    assert_eq!(response.headers()[header::CONTENT_TYPE], "text/plain");
    assert_eq!(
        response.headers()[header::CONTENT_DISPOSITION],
        "attachment; filename=\"report.txt\""
    );
    assert_eq!(
        response.headers()[header::X_CONTENT_TYPE_OPTIONS],
        "nosniff"
    );
    assert_eq!(
        to_bytes(response.into_body(), usize::MAX).await.unwrap(),
        "file contents"
    );

    assert_forbidden(
        download_file_impl(&config, &claims, &mid("fileother"))
            .await
            .map(|_| ()),
        NO_DOWNLOAD,
    );
    // Only the info route may have been called for the refused file.
    assert!(
        !fake
            .calls
            .lock()
            .unwrap()
            .iter()
            .any(|call| call == &format!("GET /api/v4/files/{}", mid("fileother")))
    );
    server.abort();
}

#[tokio::test]
async fn a_file_without_a_channel_uses_its_post_and_otherwise_is_refused() {
    let (config, _fake, server) = spawn_fake().await;
    let claims = grants(&[], &[], &[]);

    // The post is in a public channel the bot belongs to.
    assert_forbidden(
        authorized_file_info(&config, &claims, &mid("filebypost")).await,
        NO_DOWNLOAD,
    );
    let claims = grants(&[], &[], &[public_member()]);
    authorized_file_info(&config, &claims, &mid("filebypost"))
        .await
        .unwrap();
    assert_forbidden(
        authorized_file_info(&config, &claims, &mid("filebyotherpost")).await,
        NO_DOWNLOAD,
    );
    assert_forbidden(
        authorized_file_info(&config, &claims, &mid("filenowhere")).await,
        NO_DOWNLOAD,
    );
    server.abort();
}

#[tokio::test]
async fn posting_needs_the_upload_grant() {
    let (config, fake, server) = spawn_fake().await;
    let history_only = grants(&[private_listed()], &[], &[]);
    let body = json!({"channel_id": private_listed(), "message": "hi"});

    assert_forbidden(
        create_post_impl(&config, &history_only, body.clone()).await,
        NO_UPLOAD,
    );
    assert!(fake.created.lock().unwrap().is_none());

    let uploader = grants(&[], &[private_listed()], &[]);
    create_post_impl(&config, &uploader, body).await.unwrap();
    assert_eq!(
        fake.created.lock().unwrap().clone().unwrap(),
        json!({"channel_id": private_listed(), "message": "hi"})
    );

    // A public channel the bot belongs to still needs an upload claim.
    let public_body = json!({"channel_id": public_member(), "message": "hi"});
    assert_forbidden(
        create_post_impl(&config, &grants(&[], &[], &[]), public_body.clone()).await,
        NO_UPLOAD,
    );
    create_post_impl(&config, &grants(&[], &[public_member()], &[]), public_body)
        .await
        .unwrap();
    server.abort();
}

#[tokio::test]
async fn posting_rejects_other_fields_and_cross_channel_references() {
    let (config, fake, server) = spawn_fake().await;
    let uploader = grants(&[], &[private_listed()], &[]);

    for body in [
        json!({"channel_id": private_listed(), "message": "hi", "props": {"x": 1}}),
        json!({"channel_id": "bad", "message": "hi"}),
        json!({"channel_id": private_listed(), "message": "hi", "root_id": "bad"}),
        json!({"channel_id": private_listed()}),
        json!({"channel_id": private_listed(), "message": "hi", "file_ids": ["bad"]}),
    ] {
        let result = create_post_impl(&config, &uploader, body.clone()).await;
        assert!(matches!(result, Err(ApiError::BadRequest(_))), "{body}");
    }
    // A reply to a post in another channel is refused.
    let result = create_post_impl(
        &config,
        &uploader,
        json!({"channel_id": private_listed(), "message": "hi", "root_id": mid("postother")}),
    )
    .await;
    assert!(matches!(result, Err(ApiError::BadRequest(_))));
    // So is attaching a file uploaded to another channel.
    let result = create_post_impl(
        &config,
        &uploader,
        json!({"channel_id": private_listed(), "message": "hi", "file_ids": [mid("fileother")]}),
    )
    .await;
    assert!(matches!(result, Err(ApiError::BadRequest(_))));
    assert!(fake.created.lock().unwrap().is_none());

    // A reply in the same channel and a file uploaded there are accepted.
    create_post_impl(
        &config,
        &uploader,
        json!({"channel_id": private_listed(), "message": "hi", "root_id": mid("postlisted"),
               "file_ids": [mid("filelisted")]}),
    )
    .await
    .unwrap();
    assert_eq!(
        fake.created.lock().unwrap().clone().unwrap()["file_ids"],
        json!([mid("filelisted")])
    );
    server.abort();
}

#[tokio::test]
async fn uploading_needs_the_upload_grant_and_sends_a_multipart_body() {
    let (config, fake, server) = spawn_fake().await;
    let query = UploadQuery {
        channel_id: private_listed(),
        filename: "note.txt".to_owned(),
    };
    let download_only = grants(&[], &[], &[private_listed()]);
    assert_forbidden(
        upload_file_impl(&config, &download_only, &query, 5, Body::from("hello")).await,
        NO_UPLOAD,
    );
    assert!(!fake.called("POST /api/v4/files"));

    let uploader = grants(&[], &[private_listed()], &[]);
    let response = upload_file_impl(&config, &uploader, &query, 5, Body::from("hello"))
        .await
        .unwrap();
    assert_eq!(response["file_infos"][0]["id"], json!(mid("uploaded")));
    let sent = String::from_utf8(fake.upload.lock().unwrap().clone()).unwrap();
    assert!(sent.contains(&format!(
        "name=\"channel_id\"\r\n\r\n{}\r\n",
        private_listed()
    )));
    assert!(sent.contains("name=\"files\"; filename=\"note.txt\""));
    assert!(sent.contains("\r\n\r\nhello\r\n--"));

    let public_query = UploadQuery {
        channel_id: public_member(),
        filename: "note.txt".to_owned(),
    };
    assert_forbidden(
        upload_file_impl(
            &config,
            &grants(&[], &[], &[]),
            &public_query,
            5,
            Body::from("hello"),
        )
        .await,
        NO_UPLOAD,
    );
    upload_file_impl(
        &config,
        &grants(&[], &[public_member()], &[]),
        &public_query,
        5,
        Body::from("hello"),
    )
    .await
    .unwrap();
    server.abort();
}

#[tokio::test]
async fn uploads_validate_size_and_filename_before_any_upstream_call() {
    let (config, fake, server) = spawn_fake().await;
    let uploader = grants(&[], &[private_listed()], &[]);
    let query = |filename: &str| UploadQuery {
        channel_id: private_listed(),
        filename: filename.to_owned(),
    };

    for (name, length) in [
        ("note.txt", 0),
        ("note.txt", 1025),
        ("a\"b.txt", 1),
        ("a/b.txt", 1),
        ("", 1),
    ] {
        let result =
            upload_file_impl(&config, &uploader, &query(name), length, Body::from("x")).await;
        assert!(
            matches!(
                result,
                Err(ApiError::BadRequest(_) | ApiError::PayloadTooLarge(_))
            ),
            "{name:?} {length}"
        );
    }
    assert!(fake.calls.lock().unwrap().is_empty());
    server.abort();
}

#[tokio::test]
async fn channel_listing_shows_usable_channels_with_their_permissions() {
    let (config, _fake, server) = spawn_fake().await;
    // The bot lists a joined public channel and a private channel the token
    // does not name; the token names a private channel and a direct channel.
    let claims = grants(&[private_listed()], &[direct()], &[private_listed()]);

    let result = list_channels(&config, &claims, &ChannelsQuery::default())
        .await
        .unwrap();
    let items = result["channels"].as_array().unwrap();
    let by_id = |id: &str| items.iter().find(|item| item["id"] == json!(id));

    assert!(by_id(&public_member()).is_none());
    let listed = by_id(&private_listed()).unwrap();
    assert_eq!(listed["can_read_history"], true);
    assert_eq!(listed["can_upload"], false);
    assert_eq!(listed["can_download"], true);
    let dm = by_id(&direct()).unwrap();
    assert_eq!(dm["can_upload"], true);
    assert_eq!(dm["can_read_history"], false);
    // The bot's private channel without a grant is not usable, so it is hidden.
    assert!(by_id(&private_other()).is_none());

    let history = list_channels(
        &config,
        &claims,
        &ChannelsQuery {
            history_only: true,
            ..Default::default()
        },
    )
    .await
    .unwrap();
    let ids: Vec<&str> = history["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, [private_listed().as_str()]);
    assert!(!ids.contains(&direct().as_str()));

    let named = list_channels(
        &config,
        &claims,
        &ChannelsQuery {
            query: Some("PRIVLISTED".to_owned()),
            ..Default::default()
        },
    )
    .await
    .unwrap();
    assert_eq!(named["channels"].as_array().unwrap().len(), 1);
    server.abort();
}

#[tokio::test]
async fn ids_are_validated_before_an_upstream_url_is_built() {
    let (config, fake, server) = spawn_fake().await;
    let claims = grants(&[public_member()], &[], &[]);

    for bad in ["../users/me", "UPPERCASEUPPERCASEUPPERCA", "short", ""] {
        assert!(matches!(
            get_channel_impl(&config, &claims, bad).await,
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            get_post_impl(&config, &claims, bad).await,
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            authorized_file_info(&config, &claims, bad).await,
            Err(ApiError::BadRequest(_))
        ));
        assert!(matches!(
            get_user_impl(&config, bad).await,
            Err(ApiError::BadRequest(_))
        ));
    }
    assert!(matches!(
        get_users_by_ids_impl(&config, &json!([mid("ok"), "bad"])).await,
        Err(ApiError::BadRequest(_))
    ));
    let too_many: Vec<String> = (0..=MAX_USER_IDS).map(|n| format!("{n:a<26}")).collect();
    assert!(matches!(
        get_users_by_ids_impl(&config, &json!(too_many)).await,
        Err(ApiError::BadRequest(_))
    ));
    assert!(fake.calls.lock().unwrap().is_empty());

    let query = PostsQuery {
        before: Some("bad".to_owned()),
        ..Default::default()
    };
    assert!(matches!(
        get_channel_posts_impl(&config, &claims, &public_member(), &query).await,
        Err(ApiError::BadRequest(_))
    ));
    let query = PostsQuery {
        per_page: Some(MAX_PER_PAGE + 1),
        ..Default::default()
    };
    assert!(matches!(
        get_channel_posts_impl(&config, &claims, &public_member(), &query).await,
        Err(ApiError::BadRequest(_))
    ));
    server.abort();
}

#[tokio::test]
async fn users_and_ids_pass_through_without_a_channel_check() {
    let (config, _fake, server) = spawn_fake().await;
    assert_eq!(
        get_user_impl(&config, &mid("someone")).await.unwrap()["id"],
        json!(mid("someone"))
    );
    let ids = json!([mid("a"), mid("b")]);
    assert_eq!(get_users_by_ids_impl(&config, &ids).await.unwrap(), ids);
    server.abort();
}

#[tokio::test]
async fn upstream_errors_keep_their_meaning_without_leaking_the_token() {
    let (config, _fake, server) = spawn_fake().await;
    let wrong = MattermostProxyConfig {
        bot_token: "wrong-token".to_owned(),
        ..config.clone()
    };
    let error = get_user_impl(&wrong, &mid("someone")).await.unwrap_err();
    assert!(matches!(error, ApiError::Internal(_)));
    assert!(!error.to_string().contains("wrong-token"));
    assert!(matches!(
        get_post_impl(&config, &grants(&[], &[], &[]), &mid("nosuchpost")).await,
        Err(ApiError::NotFound(_))
    ));
    server.abort();
}

/// The preview types and target channels left in a post.
fn previews(post: &Value) -> Vec<(String, String)> {
    post["metadata"]["embeds"]
        .as_array()
        .unwrap()
        .iter()
        .map(|embed| {
            (
                embed["type"].as_str().unwrap().to_owned(),
                embed["data"]["channel_id"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
            )
        })
        .collect()
}

#[tokio::test]
async fn permalink_previews_into_forbidden_channels_are_removed() {
    let (config, fake, server) = spawn_fake().await;
    let reader = grants(
        &[private_listed(), public_member()],
        &[private_listed()],
        &[],
    );

    // The channel posts keep the preview of the readable channel and the link
    // preview, and lose the forbidden and malformed permalinks.
    let answer =
        get_channel_posts_impl(&config, &reader, &private_listed(), &PostsQuery::default())
            .await
            .unwrap();
    let post = &answer["posts"][mid("withpreviews")];
    assert_eq!(
        previews(post),
        [
            ("permalink".to_owned(), public_member()),
            ("opengraph".to_owned(), String::new()),
        ]
    );
    // A forbidden preview nested in an allowed one goes too.
    assert_eq!(
        post["metadata"]["embeds"][0]["data"]["post"]["metadata"]["embeds"],
        json!([])
    );
    assert!(!answer.to_string().contains(&private_other()));

    // The same for a created post.
    let created = create_post_impl(
        &config,
        &reader,
        json!({"channel_id": private_listed(), "message": "hi"}),
    )
    .await
    .unwrap();
    assert_eq!(
        previews(&created),
        [
            ("permalink".to_owned(), public_member()),
            ("opengraph".to_owned(), String::new()),
        ]
    );
    assert!(!created.to_string().contains(&private_other()));

    assert!(fake.called("/posts"));
    server.abort();
}

#[test]
fn a_single_post_and_a_post_map_are_both_scrubbed() {
    let mut single = post_with_previews(&mid("a"), &private_listed());
    assert_eq!(answer_posts(&mut single).len(), 1);
    let mut list = json!({"posts": {mid("a"): single, mid("b"): {"id": mid("b")}}});
    assert_eq!(answer_posts(&mut list).len(), 2);
    scrub_permalinks(&grants(&[private_listed()], &[], &[]), &mut list);
    assert!(!list.to_string().contains(&public_member()));
    assert!(!list.to_string().contains(&private_other()));
}
