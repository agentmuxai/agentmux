// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An OAuth session under an id the caller chose. The Accounts panel names a connect before srv has made it, so its
//! Cancel can reach a start that has not answered: the cancel is kept, and the flow that asks for that id starts cancelled.

use std::time::Instant;

use super::{OAuthSession, OAuthSessionManager, OAuthStatus, StopSignal, SESSION_RETENTION};

/// Whether `id` has the form of a session id: `oauth-` and a UUID.
fn is_session_id(id: &str) -> bool {
    id.strip_prefix("oauth-").is_some_and(|u| u.len() == 36 && uuid::Uuid::parse_str(u).is_ok())
}

impl OAuthSessionManager {
    /// A new session under the id the caller asked for, when that id is well formed and free, else under one of srv's own.
    /// An id that was cancelled before it got here ([`Self::cancel_ahead`]) is handed out cancelled, its stop signal set.
    pub(super) fn new_session_as(&self, requested: Option<&str>, status: OAuthStatus) -> (String, StopSignal) {
        let mut guard = self.sessions.lock().unwrap();
        // Prune stale entries so the global map can't grow unbounded over the
        // process lifetime (terminal + timed-out sessions are GC'd here).
        guard.retain(|_, s| s.started_at.elapsed() < SESSION_RETENTION);
        let requested = requested.filter(|id| is_session_id(id));
        if let Some(id) = requested {
            if let Some(s) = guard.get_mut(id) {
                if s.ahead {
                    s.ahead = false;
                    return (id.to_string(), StopSignal(s.stop.subscribe()));
                }
            }
        }
        let id = match requested.filter(|id| !guard.contains_key(*id)) {
            Some(id) => id.to_string(),
            None => format!("oauth-{}", uuid::Uuid::new_v4()),
        };
        let (stop, rx) = tokio::sync::watch::channel(false);
        guard.insert(id.clone(), OAuthSession { status, started_at: Instant::now(), committing: false, stop, ahead: false });
        (id, StopSignal(rx))
    }

    /// [`Self::cancel`], and for a session srv has not made yet: the cancel is kept, so the flow that asks for `id` never runs.
    /// For the panel's Cancel, which can come while its start is still on the way.
    pub fn cancel_ahead(&self, id: &str) -> bool {
        {
            let mut guard = self.sessions.lock().unwrap();
            if !guard.contains_key(id) && is_session_id(id) {
                let (stop, _) = tokio::sync::watch::channel(true);
                let status = OAuthStatus::Failed { error: "cancelled".into() };
                guard.insert(id.to_string(), OAuthSession { status, started_at: Instant::now(), committing: false, stop, ahead: true });
                return true;
            }
        }
        self.cancel(id)
    }
}
