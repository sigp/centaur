//! Shared workflow-run + leased-Hand inspection and watch-binding primitives.
//!
//! Used by both chat-ingress workflow controls (`mattermost_workflow`) and
//! admin-only workflow worker endpoints (`workflow_worker`) so attachability,
//! pinned lease-binding checks, bounded checkpoint parsing, and read-only
//! watch-mode PTY/output bridging never diverge.

use serde_json::Value;

macro_rules! bounded_checkpoint_lateral_sql {
    () => {
        "LEFT JOIN LATERAL (
            SELECT state, updated_at
            FROM absurd.c_centaur_workflows
            WHERE task_id = t.task_id
              AND checkpoint_name LIKE 'bounded:v1:%'
              AND status = 'committed'
            ORDER BY updated_at DESC
            LIMIT 1
        ) c ON true"
    };
}
pub(crate) use bounded_checkpoint_lateral_sql;

macro_rules! hand_box_columns_sql {
    () => {
        "id, state, profile, deadline, lease_expires_at, thread_key, principal, lease_id"
    };
}
pub(crate) use hand_box_columns_sql;

macro_rules! hand_box_order_sql {
    () => {
        "ORDER BY (state = 'deleting'), created_at DESC LIMIT 1"
    };
}
pub(crate) use hand_box_order_sql;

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

pub(crate) fn is_active_state(state: &str) -> bool {
    matches!(state, "pending" | "running" | "sleeping")
}

pub(crate) fn is_terminal_state(state: &str) -> bool {
    matches!(state, "completed" | "cancelled" | "failed")
}

pub(crate) fn effective_deadline(
    checkpoint: Option<&Value>,
    hand_deadline: Option<i64>,
    hand_lease_expires_at: Option<i64>,
) -> Option<i64> {
    [
        bounded_number(checkpoint, "deadline"),
        hand_deadline,
        hand_lease_expires_at,
    ]
    .into_iter()
    .flatten()
    .min()
}

pub(crate) fn next_check(wake: Option<i64>, checkpoint: Option<&Value>) -> Option<i64> {
    wake.or_else(|| bounded_number(checkpoint, "next_check"))
}

pub(crate) fn elapsed_seconds(started: i64, finished: Option<i64>, now: i64) -> i64 {
    (finished.unwrap_or(now) - started).max(0)
}

pub(crate) fn remaining_seconds(terminal: bool, deadline: Option<i64>, now: i64) -> Option<i64> {
    deadline.filter(|_| !terminal).map(|t| (t - now).max(0))
}

pub(crate) fn last_check_seconds(checked: Option<i64>, now: i64) -> Option<i64> {
    checked.map(|t| (now - t).max(0))
}

pub(crate) fn next_check_seconds(terminal: bool, next_check: Option<i64>, now: i64) -> Option<i64> {
    next_check
        .filter(|t| !terminal && *t > now)
        .map(|t| t - now)
}

/// Snapshot of a workflow run and its latest observed Hand box.
#[derive(Debug, Clone, Copy)]
pub(crate) struct HandSnapshot<'a> {
    pub(crate) workflow_state: &'a str,
    pub(crate) now: i64,
    pub(crate) checkpoint_deadline: Option<i64>,
    pub(crate) hand: Option<&'a str>,
    pub(crate) hand_state: Option<&'a str>,
    pub(crate) thread_key: Option<&'a str>,
    pub(crate) principal: Option<&'a str>,
    pub(crate) lease_id: Option<&'a str>,
    pub(crate) profile: Option<&'a str>,
    pub(crate) lease_expires_at: Option<i64>,
    pub(crate) deadline: Option<i64>,
}

/// Pinned identity of an already-leased workflow Hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct HandBinding {
    pub(crate) hand: String,
    pub(crate) lease_id: String,
    pub(crate) thread_key: String,
    pub(crate) principal: String,
    pub(crate) profile: Option<String>,
    pub(crate) requester: Option<String>,
}

/// Optional validated PTY parameters forwarded to the Hand `/pty` endpoint.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct WorkflowPtyOptions {
    pub(crate) cols: Option<u16>,
    pub(crate) rows: Option<u16>,
    pub(crate) cwd: Option<String>,
    pub(crate) requester: Option<String>,
}

impl HandSnapshot<'_> {
    pub(crate) fn is_attachable(&self, require_profile: bool) -> bool {
        let non_final = is_active_state(self.workflow_state);
        let hand_leased = self.hand_state == Some("leased")
            && self.hand.is_some_and(|id| !id.is_empty())
            && self.lease_id.is_some_and(|id| !id.is_empty())
            && self.thread_key.is_some_and(|tk| !tk.is_empty())
            && self.principal.is_some_and(|p| !p.is_empty());
        let lease_valid = self.lease_expires_at.is_some_and(|end| end > self.now);
        let profile_ok = !require_profile || self.profile.is_some();
        // Postgres enforces `(profile IS NULL AND deadline IS NULL) OR
        // (profile IS NOT NULL AND deadline IS NOT NULL)` on `hand_boxes`.
        let hand_deadline_valid = match self.profile {
            Some(_) => self.deadline.is_some_and(|end| end > self.now),
            None => self.deadline.is_none_or(|end| end > self.now),
        };
        let checkpoint_deadline_valid = self.checkpoint_deadline.is_none_or(|end| end > self.now);
        non_final
            && hand_leased
            && lease_valid
            && profile_ok
            && hand_deadline_valid
            && checkpoint_deadline_valid
    }

    pub(crate) fn is_attachable_for_owner(
        &self,
        expected_thread_key: &str,
        expected_principal: &str,
        requested_profile: Option<&str>,
        require_profile: bool,
    ) -> bool {
        self.is_attachable(require_profile)
            && self.thread_key == Some(expected_thread_key)
            && self.principal == Some(expected_principal)
            && requested_profile.is_none_or(|expected| self.profile == Some(expected))
    }

    pub(crate) fn matches_binding(&self, binding: &HandBinding, require_profile: bool) -> bool {
        self.is_attachable(require_profile)
            && self.hand == Some(binding.hand.as_str())
            && self.lease_id == Some(binding.lease_id.as_str())
            && self.thread_key == Some(binding.thread_key.as_str())
            && self.principal == Some(binding.principal.as_str())
            && self.profile == binding.profile.as_deref()
    }
}

/// Active watch-mode workflow binding re-verified while a PTY or output read is
/// in flight. Never provisions a Hand or extends a lease.
pub(crate) enum WorkflowWatch {
    Mattermost(crate::mattermost_workflow::LiveRun),
    Worker(crate::workflow_worker::LiveWorkerBinding),
    #[cfg(test)]
    Callback {
        binding: HandBinding,
        check: std::sync::Arc<dyn Fn() -> bool + Send + Sync>,
    },
}

impl WorkflowWatch {
    pub(crate) fn binding(&self) -> &HandBinding {
        match self {
            Self::Mattermost(run) => run.binding(),
            Self::Worker(worker) => worker.binding(),
            #[cfg(test)]
            Self::Callback { binding, .. } => binding,
        }
    }

    pub(crate) async fn current(&self) -> bool {
        match self {
            Self::Mattermost(run) => run.current().await,
            Self::Worker(worker) => worker.current().await,
            #[cfg(test)]
            Self::Callback { check, .. } => check(),
        }
    }
}
