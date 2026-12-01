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

/// Close the session `s` for `why`, now: the person is not asked to keep it (a tab the agent closes itself has that
/// window; a session has no window to ask in, and one that was kept would be asked about again every minute). The Audit
/// row is written once the pane is closed, with the site read before it goes.
async fn close_one(state: &AppState, s: &Session, why: &str) {
    // The person may have Showed it since the sweep listed it: it is a pane then, and stays.
    if !crate::server::pane_openers::is_background(&s.pane) {
        return;
    }
    let site = crate::server::browser_sessions::site_of(state, &s.pane);
    let opts = crate::sagas::close_pane::CloseOpts { frontend_waits: true, ..Default::default() };
    match crate::sagas::close_pane::run_with(state, vec![s.pane.clone()], opts).await {
        Ok(_) => crate::server::browser_sessions::audit_closed(state, &s.agent, &format!("close ({why})"), &s.pane, &site),
        Err(e) => tracing::warn!(pane = %s.pane, agent = %s.agent, "[browser-sessions] a session did not close ({why}): {e}"),
    }
}

/// The agent panes whose agent was stopped, whose sessions the next sweep closes.
static STOPPED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The agent in the pane `agent_block` was stopped: its sessions close with it, at once (the sweep is woken). A Stop docks
/// only the floating panes the person sees, so nothing else would end them. Not closed here: the teardown that calls this
/// is itself part of closing a pane, and a close from inside it would be a cycle.
pub(crate) fn close_for_stop(agent_block: &str) {
    if held_by(background_sessions(), agent_block).is_empty() {
        return;
    }
    STOPPED.lock().unwrap_or_else(|p| p.into_inner()).push(agent_block.to_string());
    crate::server::browser_owner::changed().notify_one();
}

/// The sessions of the agents stopped since the last sweep close.
async fn close_stopped(state: &AppState) {
    let stopped: Vec<String> = std::mem::take(&mut *STOPPED.lock().unwrap_or_else(|p| p.into_inner()));
    for agent_block in stopped {
        for s in held_by(background_sessions(), &agent_block) {
            close_one(state, &s, "its agent was stopped").await;
        }
    }
}

/// The sessions that are due to close: those of an agent that was stopped, and of one that has done nothing for an hour.
/// Called every minute and when an agent is stopped.
pub(crate) async fn close_due(state: &AppState) {
    close_stopped(state).await;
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
        // A turn still running (a long tool call writes nothing for a while) is not idle.
        if crate::backend::blockcontroller::get_block_controller_status(from).is_some_and(|status| status.turn_active) {
            continue;
        }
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
    // The ones left now: a session an agent opens while srv is starting is this run's, and stays.
    let left = background_sessions();
    tokio::spawn(async move {
        tokio::time::sleep(RESTART_CLOSE_DELAY).await;
        for s in left {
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
    fn a_stop_marks_only_an_agent_pane_that_holds_a_session() {
        crate::server::pane_openers::record_floating("bsc-s1", "alice", true, Some("bsc-agent"));
        close_for_stop("bsc-agent");
        close_for_stop("bsc-no-session");
        let marked = STOPPED.lock().unwrap_or_else(|p| p.into_inner()).clone();
        assert!(marked.contains(&"bsc-agent".to_string()));
        assert!(!marked.contains(&"bsc-no-session".to_string()));
        crate::server::pane_openers::forget("bsc-s1");
    }

    #[test]
    fn a_stop_takes_the_sessions_of_its_own_pane_only() {
        let all = vec![session("s1", Some("agent-a")), session("s2", Some("agent-b")), session("s3", None), session("s4", Some("agent-a"))];
        let panes: Vec<String> = held_by(all, "agent-a").into_iter().map(|s| s.pane).collect();
        assert_eq!(panes, ["s1", "s4"]);
    }
}
