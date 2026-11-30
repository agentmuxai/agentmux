// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When a background browser session closes by itself (docs/specs/SPEC_BACKGROUND_BROWSER_SESSIONS_2026_11_28.md §4
//! item 9): its agent was stopped, the agent has done nothing for an hour, or the app restarted. A session has no
//! window the person sees, so one nobody closes would hold a page, its memory and its sign-in for as long as the app
//! runs. A pane the person Showed is a pane, not a session, and none of this touches it.

use crate::backend::obj::Block;
use crate::server::pane_openers::{background_sessions, Session};
use crate::server::AppState;

/// How long the agent can do nothing before its sessions close: its transcript has not been written for this long.
pub(crate) const IDLE_LIMIT_MS: u64 = 60 * 60 * 1000;

/// How long after srv starts the sessions the last run left are closed: the workspace is loaded by then.
const RESTART_CLOSE_DELAY: std::time::Duration = std::time::Duration::from_secs(10);

/// Whether an agent last active at `last_ms` has been idle for the limit at `now_ms`.
pub(crate) fn idle_for_the_limit(last_ms: u64, now_ms: u64) -> bool {
    now_ms.saturating_sub(last_ms) >= IDLE_LIMIT_MS
}

/// The sessions held by the agent pane `agent_block`.
fn held_by(sessions: Vec<Session>, agent_block: &str) -> Vec<Session> {
    sessions.into_iter().filter(|s| s.from_block.as_deref() == Some(agent_block)).collect()
}

/// Close the session `s` for `why`: its Audit row first (the site is read from the pane), then the pane, as the agent
/// that opened it closes one.
async fn close_one(state: &AppState, s: &Session, why: &str) {
    crate::server::browser_sessions::audit(state, &s.agent, &format!("close ({why})"), &s.pane);
    let reason = format!("its background session closed: {why}");
    let (code, body) = crate::server::app_api::pane::close_pane_as(state, &s.agent, &s.pane, Some(&reason), "Background session").await;
    if !code.is_success() {
        tracing::warn!(pane = %s.pane, agent = %s.agent, %code, body = %body, "[browser-sessions] a session did not close ({why})");
    }
}

/// The agent in the pane `agent_block` was stopped: its sessions close (a Stop docks the agent's floating panes, and a
/// session must not turn into a docked pane the person never asked for).
pub(crate) async fn close_for_stop(state: &AppState, agent_block: &str) {
    for s in held_by(background_sessions(), agent_block) {
        close_one(state, &s, "its agent was stopped").await;
    }
}

/// The sessions of an agent that has done nothing for an hour close. Called every minute.
pub(crate) async fn close_idle(state: &AppState) {
    let now = agentmux_common::time::now_ms_u64();
    for s in background_sessions() {
        let Some(from) = s.from_block.as_deref() else { continue };
        let block = match state.mstore.get::<Block>(from) {
            Ok(Some(block)) => block,
            // Its agent's pane is gone: no one is left to hold the session.
            Ok(None) => {
                close_one(state, &s, "its agent's pane is gone").await;
                continue;
            }
            // The store failed to answer: nothing says the pane is gone.
            Err(_) => continue,
        };
        // No transcript: nothing says it is idle, so the session stays until the agent is stopped.
        let Some(last) = crate::server::restart_resume::last_active_ms(state, &s.agent, &block) else { continue };
        if idle_for_the_limit(last, now) {
            close_one(state, &s, "its agent was idle for an hour").await;
        }
    }
}

/// The sessions the last run left close: a session is not restored.
pub(crate) fn close_left_by_the_last_run(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        tokio::time::sleep(RESTART_CLOSE_DELAY).await;
        for s in background_sessions() {
            close_one(&state, &s, "the app restarted").await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(pane: &str, from: Option<&str>) -> Session {
        Session { pane: pane.to_string(), agent: "alice".to_string(), from_block: from.map(str::to_string) }
    }

    #[test]
    fn idle_only_from_the_limit_on() {
        let hour = IDLE_LIMIT_MS;
        assert!(!idle_for_the_limit(1_000, 1_000 + hour - 1));
        assert!(idle_for_the_limit(1_000, 1_000 + hour));
        // A clock that went back is not idle.
        assert!(!idle_for_the_limit(5_000, 1_000));
    }

    #[test]
    fn a_stop_takes_the_sessions_of_its_own_pane_only() {
        let all = vec![session("s1", Some("agent-a")), session("s2", Some("agent-b")), session("s3", None), session("s4", Some("agent-a"))];
        let panes: Vec<String> = held_by(all, "agent-a").into_iter().map(|s| s.pane).collect();
        assert_eq!(panes, ["s1", "s4"]);
    }
}
