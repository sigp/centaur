//! Narrow projection for a verified chat ingress. Looking never touches a Hand,
//! opens an execution, reads a transcript, or grants workflow-list access.
use axum::{Extension, Json, extract::State};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgPool;

use crate::{
    ApiError, AppState,
    auth::{AuthenticatedCaller, CallerClass},
};

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Action {
    Status,
    Stop,
    Attention,
    Runs,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Command {
    action: Action,
    workflow_name: String,
    channel_id: String,
    root_id: Option<String>,
    user_id: Option<String>,
    expected_run: Option<String>,
}

pub(crate) fn is_bot(caller: &AuthenticatedCaller) -> bool {
    caller.class() == CallerClass::Ingress && caller.identity() == "mattermostbot"
}

fn platform_id(value: &str) -> bool {
    value.len() == 26
        && value
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

impl Command {
    fn validate(&self) -> Result<(), ApiError> {
        let scope = match self.action {
            Action::Attention | Action::Runs => self.root_id.is_none() && self.user_id.is_none(),
            Action::Status | Action::Stop => {
                self.root_id.as_deref().is_some_and(platform_id)
                    && self.user_id.as_deref().is_some_and(platform_id)
            }
        };
        if !scope || !platform_id(&self.channel_id) || self.workflow_name.is_empty() {
            return Err(ApiError::BadRequest("Invalid workflow origin".into()));
        }
        Ok(())
    }
}

#[derive(sqlx::FromRow)]
struct Observation {
    task_id: String,
    root_id: String,
    author: String,
    channel_terminal: bool,
    channel_controls: bool,
    run_id: String,
    state: String,
    outcome: Option<String>,
    now: i64,
    started: i64,
    finished: Option<i64>,
    wake: Option<i64>,
    checkpoint: Option<Value>,
    checked: Option<i64>,
    hand: Option<String>,
    hand_state: Option<String>,
    thread_key: Option<String>,
    principal: Option<String>,
    lease_id: Option<String>,
    profile: Option<String>,
    expires: Option<i64>,
    starts: i32,
}

// The idempotency key and the original input must both match. Follow the
// task across retries. Only the workflow-owned thread can supply a Hand here.
async fn lookup(pool: &PgPool, cmd: &Command) -> Result<Vec<Observation>, ApiError> {
    sqlx::query_as::<_, Observation>(r#"
        SELECT t.params #>> '{input,mattermost,root_id}' AS root_id,
               t.params #>> '{input,mattermost,user_id}' AS author,
               coalesce(t.params #>> '{input,mattermost,terminal_access}' = 'channel', false) AS channel_terminal,
               coalesce(t.params #>> '{input,mattermost,control_access}' = 'channel', false) AS channel_controls,
               t.task_id::text AS task_id, r.run_id::text AS run_id, t.state,
               t.completed_payload #>> '{output,status}' AS outcome,
               extract(epoch FROM now())::bigint AS now,
               extract(epoch FROM t.enqueue_at)::bigint AS started,
               extract(epoch FROM coalesce(t.cancelled_at,r.completed_at,r.failed_at))::bigint AS finished,
               CASE WHEN t.state = 'sleeping' THEN extract(epoch FROM r.available_at)::bigint END AS wake,
               c.state AS checkpoint, extract(epoch FROM c.updated_at)::bigint AS checked,
               h.id AS hand, h.state AS hand_state, h.thread_key, h.principal, h.lease_id, coalesce(h.profile,c.state->>'profile') AS profile,
               extract(epoch FROM least(h.deadline, h.lease_expires_at))::bigint AS expires,
               coalesce(u.starts,0) AS starts
        FROM absurd.t_centaur_workflows t
        JOIN absurd.r_centaur_workflows r ON r.run_id=t.last_attempt_run AND r.task_id=t.task_id
        LEFT JOIN LATERAL (
            SELECT state, updated_at FROM absurd.c_centaur_workflows
            WHERE task_id=t.task_id AND checkpoint_name LIKE 'bounded:v1:%' AND status='committed'
            ORDER BY updated_at DESC LIMIT 1
        ) c ON true
        LEFT JOIN LATERAL (
            SELECT id,state,profile,deadline,lease_expires_at,thread_key,principal,lease_id FROM hand_boxes
            WHERE thread_key='wf:' || replace(t.task_id::text,'-','') || ':agent:' || (t.params->>'workflow_name')
            ORDER BY (state='deleting'),created_at DESC LIMIT 1
        ) h ON true
        LEFT JOIN hand_profile_usage u ON u.profile=coalesce(h.profile,c.state->>'profile')
             AND u.day=(now() AT TIME ZONE 'UTC')::date
        WHERE t.task_name='centaur.workflow' AND t.params->>'workflow_name'=$1
          AND t.params #>> '{input,mattermost,channel_id}'=$2
          AND t.idempotency_key='mattermost.workflow:' || (t.params #>> '{input,mattermost,root_id}')
          AND t.params #>> '{input,mattermost,user_id}' IS NOT NULL
          AND (($3::text IS NOT NULL AND t.idempotency_key='mattermost.workflow:' || $3)
               OR ($3 IS NULL AND (t.state IN ('pending','running','sleeping') OR h.id IS NOT NULL
                 OR ($4 AND (t.enqueue_at > now() - interval '7 days'
                   OR EXISTS (SELECT FROM visible_run_artifacts a WHERE a.scope = 'workflow:' || t.task_id::text))))))
        ORDER BY t.enqueue_at DESC
        LIMIT CASE WHEN $4 THEN 64 ELSE NULL END
        "#)
        .bind(&cmd.workflow_name).bind(&cmd.channel_id).bind(&cmd.root_id).bind(cmd.action == Action::Runs)
        .fetch_all(pool).await.map_err(|e| ApiError::Internal(e.to_string()))
}

pub(crate) fn label(value: Option<&str>) -> Option<&str> {
    value.filter(|s| {
        !s.is_empty()
            && s.len() <= 128
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"._-/:".contains(&b))
    })
}

pub(crate) fn bounded_phase(checkpoint: Option<&Value>) -> Option<&str> {
    checkpoint?.get("phase")?.as_str().filter(|s| {
        matches!(
            *s,
            "STARTING" | "PROVISIONING" | "CONTINUE" | "WAIT" | "DONE" | "BLOCKED" | "LIMITED"
        )
    })
}

pub(crate) fn bounded_outcome(outcome: Option<&str>) -> Option<&str> {
    outcome.filter(|s| matches!(*s, "done" | "limited" | "blocked"))
}

pub(crate) fn bounded_number(checkpoint: Option<&Value>, key: &str) -> Option<i64> {
    checkpoint?.get(key)?.as_i64().filter(|v| *v >= 0)
}

impl Observation {
    // The ingress verifies current membership. Sharing must also have been
    // enabled at launch, so a policy change cannot expose an existing worker.
    fn permits(&self, cmd: &Command, access: HandAccess) -> bool {
        cmd.user_id.as_ref() == Some(&self.author)
            || self.channel_controls
            || (access == HandAccess::Terminal && self.channel_terminal)
    }

    fn attachable(&self) -> bool {
        matches!(self.state.as_str(), "running" | "sleeping" | "pending")
            && self.hand_state.as_deref() == Some("leased")
            && self.deadline().is_some_and(|end| end > self.now)
            && self.expires.is_some_and(|end| end > self.now)
            && self.profile.is_some()
            && self.thread_key.is_some()
            && self.principal.is_some()
            && self.lease_id.is_some()
    }

    fn terminal(&self) -> bool {
        matches!(self.state.as_str(), "completed" | "cancelled" | "failed")
    }

    fn number(&self, key: &str) -> Option<i64> {
        bounded_number(self.checkpoint.as_ref(), key)
    }

    fn deadline(&self) -> Option<i64> {
        self.number("deadline")
            .into_iter()
            .chain(self.expires)
            .min()
    }

    fn next_check(&self) -> Option<i64> {
        self.wake.or_else(|| self.number("next_check"))
    }

    fn attention(&self) -> Option<&'static str> {
        // Allow cleanup and queue jitter. A planned sleep is never a missed
        // heartbeat. After wake, allow a full 15-minute turn plus five minutes.
        if self.terminal() {
            return (self.hand.is_some() && self.finished.is_some_and(|t| self.now - t > 300))
                .then_some("cleanup");
        }
        if self.deadline().is_some_and(|t| self.now - t > 300) {
            return Some("expired");
        }
        let last = self.checked.unwrap_or(self.started);
        if self.hand.is_none()
            && self.checkpoint.as_ref().and_then(|c| c["phase"].as_str()) == Some("WAIT")
            && self.now - last > 300
        {
            return Some("worker_missing");
        }
        let expected = self.next_check().unwrap_or(last).max(last);
        (self.now - expected > 1200).then_some("stalled")
    }

    fn status(&self, daily_limit: Option<i32>) -> Value {
        let cp = self.checkpoint.as_ref().unwrap_or(&Value::Null);
        let phase = bounded_phase(self.checkpoint.as_ref());
        let outcome = bounded_outcome(self.outcome.as_deref());
        let end = self.finished.unwrap_or(self.now);
        json!({
            "run_id": self.run_id, "state": self.state, "outcome": outcome,
            "phase": phase, "model": label(cp["model"].as_str()),
            "elapsed_seconds": (end - self.started).max(0),
            "last_check_seconds": self.checked.map(|t| (self.now - t).max(0)),
            "next_check_seconds": self.next_check().filter(|t| !self.terminal() && *t > self.now).map(|t| t - self.now),
            "remaining_seconds": self.deadline().filter(|_| !self.terminal()).map(|t| (t - self.now).max(0)),
            "turns": self.number("turns"), "max_turns": self.number("max_turns"),
            "hand": label(self.hand.as_deref()), "hand_state": self.hand_state,
            "profile": label(self.profile.as_deref()),
            "starts_left": daily_limit.map(|n| (n - self.starts).max(0)),
            "attention": self.attention()
        })
    }
}

async fn one(pool: &PgPool, cmd: &Command) -> Result<Observation, ApiError> {
    let row = lookup(pool, cmd)
        .await?
        .pop()
        .ok_or_else(|| ApiError::NotFound("No matching workflow in this thread".into()))?;
    if cmd
        .expected_run
        .as_ref()
        .is_some_and(|id| id != &row.run_id)
    {
        return Err(ApiError::NotFound("This workflow attempt has ended".into()));
    }
    // Only the gateway's confirmed, attempt-bound stop can use shared rights.
    if cmd.action == Action::Stop
        && Some(&row.author) != cmd.user_id.as_ref()
        && !(row.channel_controls && cmd.expected_run.is_some())
    {
        return Err(ApiError::Forbidden("Workflow cancellation denied".into()));
    }
    Ok(row)
}

pub(crate) async fn command(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    Json(cmd): Json<Command>,
) -> Result<Json<Value>, ApiError> {
    if !is_bot(&caller) {
        return Err(ApiError::Forbidden("Mattermost ingress required".into()));
    }
    cmd.validate()?;
    let pool = state.pool()?;
    if cmd.action == Action::Runs {
        let runs: Vec<_> = lookup(&pool, &cmd)
            .await?
            .into_iter()
            .filter(|r| platform_id(&r.root_id) && platform_id(&r.author))
            .map(|r| {
                let limit = r
                    .profile
                    .as_deref()
                    .and_then(|p| state.hands()?.profile_daily_limit(p));
                json!({"root_id":r.root_id,"author":r.author,"started":r.started,
                    "attachable":r.attachable(),"channel_terminal":r.channel_terminal,
                    "channel_controls":r.channel_controls,"status":r.status(limit)})
            })
            .collect();
        return Ok(Json(json!({"runs":runs})));
    }
    if cmd.action == Action::Attention {
        let alerts: Vec<_> = lookup(&pool, &cmd)
            .await?
            .into_iter()
            .filter_map(|row| {
                let reason = row.attention()?;
                platform_id(&row.root_id).then(|| {
                    json!({
                        "root_id": row.root_id, "run_id": row.run_id, "reason": reason
                    })
                })
            })
            .collect();
        return Ok(Json(json!({"alerts": alerts})));
    }
    let mut row = one(&pool, &cmd).await?;
    if cmd.action == Action::Stop && !row.terminal() {
        state.workflows()?.cancel_run(&row.run_id).await?;
        row = one(&pool, &cmd).await?;
    }
    let limit = row
        .profile
        .as_deref()
        .and_then(|p| state.hands()?.profile_daily_limit(p));
    Ok(Json(row.status(limit)))
}

/// The ingress binds these IDs to a verified human, never to a caller-supplied
/// principal or thread. Recheck the concrete attempt and lease while connected.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Attach {
    workflow_name: String,
    channel_id: String,
    root_id: String,
    user_id: String,
    run_id: String,
    hand: String,
}

#[derive(Clone, Copy, PartialEq)]
enum HandAccess {
    Terminal,
    Output,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Files {
    workflow_name: String,
    channel_id: String,
    root_id: String,
    user_id: String,
    run_id: String,
    id: Option<String>,
}

/// A completed task needs no Hand. Membership is checked by the verified
/// ingress on every request, and the original author is checked again here.
pub(crate) async fn artifacts(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    method: axum::http::Method,
    axum::extract::Query(req): axum::extract::Query<Files>,
) -> Result<axum::response::Response, ApiError> {
    if !is_bot(&caller) {
        return Err(ApiError::Forbidden("Mattermost ingress required".into()));
    }
    let cmd = Command {
        action: Action::Status,
        workflow_name: req.workflow_name,
        channel_id: req.channel_id,
        root_id: Some(req.root_id),
        user_id: Some(req.user_id),
        expected_run: Some(req.run_id),
    };
    cmd.validate()?;
    let pool = state.pool()?;
    let row = one(&pool, &cmd).await?;
    if Some(&row.author) != cmd.user_id.as_ref() {
        return Err(ApiError::Forbidden("Workflow owner required".into()));
    }
    state
        .workflow_files(
            &row.task_id,
            req.id.as_deref(),
            method == axum::http::Method::DELETE,
        )
        .await
}

pub(crate) struct LiveRun {
    pool: PgPool,
    cmd: Command,
    pub(crate) hand: String,
    pub(crate) lease: String,
    pub(crate) principal: String,
    pub(crate) thread: String,
    pub(crate) profile: String,
    author: String,
    access: HandAccess,
}

impl LiveRun {
    pub(crate) fn requester(&self) -> Option<&str> {
        self.cmd.user_id.as_deref()
    }

    async fn resolve(pool: PgPool, req: Attach, access: HandAccess) -> Result<Self, ApiError> {
        let cmd = Command {
            action: Action::Status,
            workflow_name: req.workflow_name,
            channel_id: req.channel_id,
            root_id: Some(req.root_id),
            user_id: Some(req.user_id),
            expected_run: Some(req.run_id),
        };
        cmd.validate()?;
        let row = one(&pool, &cmd).await?;
        if !row.permits(&cmd, access) {
            return Err(ApiError::Forbidden("Workflow access denied".into()));
        }
        if !row.attachable() || row.hand.as_ref() != Some(&req.hand) {
            return Err(ApiError::NotFound("Original worker unavailable".into()));
        }
        let missing = || ApiError::NotFound("Missing worker binding".into());
        Ok(Self {
            pool,
            cmd,
            hand: req.hand,
            lease: row.lease_id.ok_or_else(missing)?,
            thread: row.thread_key.ok_or_else(missing)?,
            principal: row.principal.ok_or_else(missing)?,
            profile: row.profile.ok_or_else(missing)?,
            author: row.author,
            access,
        })
    }

    pub(crate) async fn current(&self) -> bool {
        one(&self.pool, &self.cmd).await.is_ok_and(|row| {
            row.permits(&self.cmd, self.access)
                && row.attachable()
                && row.hand.as_ref() == Some(&self.hand)
                && row.lease_id.as_ref() == Some(&self.lease)
                && row.author == self.author
                && row.principal.as_ref() == Some(&self.principal)
                && row.profile.as_ref() == Some(&self.profile)
                && row.thread_key.as_ref() == Some(&self.thread)
        })
    }
}

pub(crate) async fn output(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    axum::extract::Query(req): axum::extract::Query<Attach>,
) -> Result<Json<Value>, ApiError> {
    if !is_bot(&caller) {
        return Err(ApiError::Forbidden("Mattermost ingress required".into()));
    }
    let run = LiveRun::resolve(state.pool()?, req, HandAccess::Output).await?;
    crate::hands::workflow_output(state, run).await
}

pub(crate) async fn attach(
    State(state): State<AppState>,
    Extension(caller): Extension<AuthenticatedCaller>,
    axum::extract::Query(req): axum::extract::Query<Attach>,
    ws: axum::extract::WebSocketUpgrade,
) -> Result<axum::response::Response, ApiError> {
    if !is_bot(&caller) {
        return Err(ApiError::Forbidden("Mattermost ingress required".into()));
    }
    let run = LiveRun::resolve(state.pool()?, req, HandAccess::Terminal).await?;
    crate::hands::watch_workflow(state, run, ws).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use centaur_session_sqlx::{PgSessionStore, TextSearchBackend};

    #[tokio::test]
    async fn observes_only_the_original_thread_and_follows_durable_state() {
        let Ok(url) = std::env::var("SESSION_RUNTIME_TEST_DATABASE_URL") else {
            eprintln!("skipping: SESSION_RUNTIME_TEST_DATABASE_URL not set");
            return;
        };
        let pool = PgPool::connect(&url).await.unwrap();
        PgSessionStore::new(pool.clone())
            .run_migrations(TextSearchBackend::Postgres)
            .await
            .unwrap();
        let root = uuid::Uuid::new_v4().simple().to_string()[..26].to_string();
        let channel = "c".repeat(26);
        let author = "a".repeat(26);
        let mut cmd = Command {
            workflow_name: "test_command".into(),
            channel_id: channel.clone(),
            root_id: Some(root.clone()),
            action: Action::Status,
            user_id: Some("b".repeat(26)),
            expected_run: None,
        };
        cmd.validate().unwrap();
        let (task, run): (String, String) = sqlx::query_as(
            "SELECT task_id::text, run_id::text FROM absurd.spawn_task('centaur_workflows', 'centaur.workflow', $1, $2)"
        ).bind(json!({"workflow_name":cmd.workflow_name,"input":{"goal":"private",
            "mattermost":{"root_id":root, "channel_id":channel, "user_id":author}}}))
          .bind(json!({"idempotency_key":format!("mattermost.workflow:{root}")}))
          .fetch_one(&pool).await.unwrap();
        let row = one(&pool, &cmd).await.unwrap();
        assert_eq!(row.run_id, run);
        let deadline = row.now + 3600;
        sqlx::query("INSERT INTO absurd.c_centaur_workflows (task_id,checkpoint_name,state,updated_at)
            VALUES ($1::text::uuid,'bounded:v1:trial:5:WAIT',$2,now()-interval '30 minutes')")
            .bind(&task).bind(json!({"phase":"WAIT","turns":5,"max_turns":12,"model":"test-model",
                "profile":"test-profile","deadline":deadline,"next_check":row.now+900,"private":"private"}))
            .execute(&pool).await.unwrap();
        let hand = format!("hand-{root}");
        sqlx::query(
            "INSERT INTO hand_boxes (id, state, thread_key, lease_expires_at)
            VALUES ($1,'leased',$2,now()+interval '15 minutes')",
        )
        .bind(&hand)
        .bind(format!("wf:{}:agent:test_command", task.replace('-', "")))
        .execute(&pool)
        .await
        .unwrap();
        let request = |user_id: String, id: String| Attach {
            channel_id: channel.clone(),
            workflow_name: "test_command".into(),
            root_id: root.clone(),
            user_id,
            run_id: run.clone(),
            hand: id,
        };
        assert!(
            LiveRun::resolve(
                pool.clone(),
                request(author.clone(), hand.clone()),
                HandAccess::Terminal
            )
            .await
            .is_err()
        );
        sqlx::query("UPDATE hand_boxes SET principal='prn_test',lease_id=$2,deadline=now()+interval '1 hour',profile='test-profile' WHERE id=$1")
            .bind(&hand).bind(format!("lease-{root}")).execute(&pool).await.unwrap();
        assert!(matches!(
            LiveRun::resolve(
                pool.clone(),
                request("b".repeat(26), hand.clone()),
                HandAccess::Terminal
            )
            .await,
            Err(ApiError::Forbidden(_))
        ));
        assert!(
            LiveRun::resolve(
                pool.clone(),
                request(author.clone(), "replacement".into()),
                HandAccess::Terminal
            )
            .await
            .is_err()
        );
        let live = LiveRun::resolve(
            pool.clone(),
            request(author.clone(), hand.clone()),
            HandAccess::Terminal,
        )
        .await
        .unwrap();
        assert!(live.current().await);
        let member = "b".repeat(26);
        sqlx::query("UPDATE absurd.t_centaur_workflows SET params=jsonb_set(params, '{input,mattermost,terminal_access}', to_jsonb('channel'::text)) WHERE task_id=$1::text::uuid")
            .bind(&task).execute(&pool).await.unwrap();
        let shared = LiveRun::resolve(
            pool.clone(),
            request(member.clone(), hand.clone()),
            HandAccess::Terminal,
        )
        .await
        .unwrap();
        assert_eq!(shared.requester(), Some(member.as_str()));
        assert!(shared.current().await);
        assert!(matches!(
            LiveRun::resolve(
                pool.clone(),
                request(member.clone(), hand.clone()),
                HandAccess::Output
            )
            .await,
            Err(ApiError::Forbidden(_))
        ));
        assert!(
            LiveRun::resolve(
                pool.clone(),
                request(author.clone(), hand.clone()),
                HandAccess::Output
            )
            .await
            .is_ok()
        );
        let mut other_channel = request(member.clone(), hand.clone());
        other_channel.channel_id = "d".repeat(26);
        assert!(
            LiveRun::resolve(pool.clone(), other_channel, HandAccess::Terminal)
                .await
                .is_err()
        );
        let mut stale = request(member.clone(), hand.clone());
        stale.run_id = "stale".into();
        assert!(
            LiveRun::resolve(pool.clone(), stale, HandAccess::Terminal)
                .await
                .is_err()
        );
        let list = Command {
            action: Action::Runs,
            workflow_name: cmd.workflow_name.clone(),
            channel_id: channel.clone(),
            root_id: None,
            user_id: None,
            expected_run: None,
        };
        assert!(
            lookup(&pool, &list)
                .await
                .unwrap()
                .iter()
                .any(|r| r.run_id == run)
        );
        let view = one(&pool, &cmd).await.unwrap().status(Some(4));
        assert_eq!(view["hand"], hand);
        assert_eq!(view["model"], "test-model");
        assert_eq!(view["starts_left"], 4);
        assert_eq!(view["turns"], 5);
        assert!(view["remaining_seconds"].as_i64().unwrap() <= 900);
        assert!(!view.to_string().contains("private"));
        assert!(view["attention"].is_null()); // healthy long sleep
        cmd.channel_id = "d".repeat(26);
        assert!(matches!(one(&pool, &cmd).await, Err(ApiError::NotFound(_))));
        cmd.channel_id = channel.clone();
        cmd.root_id = Some("e".repeat(26));
        assert!(matches!(one(&pool, &cmd).await, Err(ApiError::NotFound(_))));
        cmd.root_id = Some(root.clone());
        cmd.workflow_name = "wrong".into();
        assert!(matches!(one(&pool, &cmd).await, Err(ApiError::NotFound(_))));
        cmd.workflow_name = "test_command".into();
        cmd.action = Action::Stop;
        assert!(matches!(
            one(&pool, &cmd).await,
            Err(ApiError::Forbidden(_))
        ));
        cmd.expected_run = Some(run.clone());
        assert!(matches!(
            one(&pool, &cmd).await,
            Err(ApiError::Forbidden(_))
        ));
        sqlx::query("UPDATE absurd.t_centaur_workflows SET params=jsonb_set(params, '{input,mattermost,control_access}', to_jsonb('channel'::text)) WHERE task_id=$1::text::uuid")
            .bind(&task).execute(&pool).await.unwrap();
        let output = LiveRun::resolve(
            pool.clone(),
            request(member.clone(), hand.clone()),
            HandAccess::Output,
        )
        .await
        .unwrap();
        assert_eq!(output.requester(), Some(member.as_str()));
        assert!(output.current().await);
        assert_eq!(one(&pool, &cmd).await.unwrap().author, author);
        cmd.expected_run = Some("stale".into());
        assert!(matches!(one(&pool, &cmd).await, Err(ApiError::NotFound(_))));
        cmd.expected_run = None;
        assert!(matches!(
            one(&pool, &cmd).await,
            Err(ApiError::Forbidden(_))
        ));
        cmd.user_id = Some(author);
        let mut row = one(&pool, &cmd).await.unwrap();
        row.now += 1300;
        assert_eq!(row.attention(), Some("expired"));
        row.expires = None;
        row.now += 900;
        assert_eq!(row.attention(), Some("stalled"));
        sqlx::query("SELECT absurd.cancel_task('centaur_workflows',$1::text::uuid)")
            .bind(&task)
            .execute(&pool)
            .await
            .unwrap();
        let mut cancelled = one(&pool, &cmd).await.unwrap();
        assert!(cancelled.terminal());
        assert!(!live.current().await);
        assert!(!shared.current().await);
        assert!(!output.current().await);
        assert_eq!(cancelled.state, "cancelled");
        assert_eq!(cancelled.attention(), None);
        cancelled.now += 301;
        assert_eq!(cancelled.attention(), Some("cleanup"));
        sqlx::query("DELETE FROM hand_boxes WHERE id=$1")
            .bind(&hand)
            .execute(&pool)
            .await
            .unwrap();
        assert!(one(&pool, &cmd).await.unwrap().hand.is_none());
    }
}
