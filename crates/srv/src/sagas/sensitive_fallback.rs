// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A request nobody reviewed (`SPEC_SUPER_AGENT_2026_10_25.md` §6). The request still gets its
//! countdown; only the agent in front is missing. When no super agent holds the seat or runs
//! here for a few seconds, or the one that does hasn't answered in two minutes, the countdown
//! starts anyway with twice the usual window (at most the longest), the banner says no super
//! agent reviewed it, and the person's veto is the only check.
//!
//! A request that AgentMux asks again after a restart comes through here too: the super agent is
//! told of it again once it is up, and then has as long to answer as for a new one.

// The watcher is started only outside tests, so the constants and `watch` look unused there.
#![cfg_attr(test, allow(dead_code))]

use std::time::Duration;

use crate::backend::sensitive_ops;
use crate::backend::sensitive_requests::{self as requests, Request, Status};
use crate::sagas::sensitive_window as window;
use crate::server::AppState;
use agentmux_common::time::now_ms;

/// How long a super agent has to answer before the request goes ahead without it.
const ASK_WAIT: Duration = Duration::from_secs(120);
/// How long there may be no super agent running here before it does. Covers a restart.
const ABSENT_GRACE: Duration = Duration::from_secs(10);
const POLL: Duration = Duration::from_secs(2);
/// How long the super agent may take to come back after AgentMux restarted, before a request that is asked again goes ahead
/// without it.
#[cfg(not(test))]
const COMES_BACK: Duration = Duration::from_secs(120);

#[derive(Clone, Copy)]
pub struct Timing {
    pub poll: Duration,
    pub absent_grace: Duration,
    pub ask_wait: Duration,
}

pub const TIMING: Timing = Timing { poll: POLL, absent_grace: ABSENT_GRACE, ask_wait: ASK_WAIT };

/// Watch a request just filed, and send it to the countdown if no super agent reviews it.
/// Tests drive `watch_with` directly: a watcher started by every filed request would answer
/// the ones that test the super agent's side.
pub fn watch(state: &AppState, request_id: &str) {
    #[cfg(not(test))]
    {
        let (state, id) = (state.clone(), request_id.to_string());
        tokio::spawn(async move { watch_with(&state, &id, TIMING, reviewer_here).await });
    }
    #[cfg(test)]
    let _ = (state, request_id);
}

/// AgentMux asks the request again after a restart: tell the super agent of it when it is up, and watch it as one just filed.
pub fn watch_again(state: &AppState, request_id: &str) {
    #[cfg(not(test))]
    {
        let (state, id) = (state.clone(), request_id.to_string());
        let tell = crate::server::sensitive_handlers::tell_the_super_agent_again;
        tokio::spawn(async move { watch_again_with(&state, &id, TIMING, COMES_BACK, reviewer_here, tell).await });
    }
    #[cfg(test)]
    let _ = (state, request_id);
}

/// `tell` says whether the super agent was told.
pub async fn watch_again_with(state: &AppState, request_id: &str, timing: Timing, comes_back: Duration, reviewer: impl Fn(&AppState) -> bool, tell: impl Fn(&AppState, &Request) -> bool) {
    let started = tokio::time::Instant::now();
    while started.elapsed() < comes_back {
        match requests::registry().look(request_id) {
            Ok(Some(r)) if r.status == Status::Asked => {
                if reviewer(state) && tell(state, &r) {
                    break;
                }
            }
            Ok(_) => return,
            Err(e) => tracing::warn!(request_id, error = %e, "sensitive request: its record could not be read; looking again"),
        }
        tokio::time::sleep(timing.poll).await;
    }
    watch_with(state, request_id, timing, reviewer).await;
}

/// Whether a super agent holds the seat and runs in this AgentMux.
fn reviewer_here(state: &AppState) -> bool {
    let defs = state.mstore.agent_def_list().unwrap_or_default();
    crate::backend::agent_seat::super_holder(&state.mstore, &defs).is_some_and(|uid| crate::backend::reactive::get_global_handler().has_uid_registration(&uid))
}

/// Wait until the request is answered, or no one is left to answer it, then act.
/// `reviewer` says whether a super agent is there to answer.
///
/// Nobody else ends a request that isn't answered, so a read or a write that fails never ends the watch: it looks again.
pub async fn watch_with(state: &AppState, request_id: &str, timing: Timing, reviewer: impl Fn(&AppState) -> bool) {
    let started = tokio::time::Instant::now();
    let mut absent_since: Option<tokio::time::Instant> = None;
    loop {
        let asked = match requests::registry().look(request_id) {
            Ok(Some(r)) if r.status == Status::Asked => Some(r),
            Ok(_) => return,
            Err(e) => {
                tracing::warn!(request_id, error = %e, "sensitive request: its record could not be read; looking again");
                None
            }
        };
        if reviewer(state) {
            absent_since = None;
        } else {
            absent_since.get_or_insert_with(tokio::time::Instant::now);
        }
        let absent = absent_since.is_some_and(|t| t.elapsed() >= timing.absent_grace);
        let waited = absent || started.elapsed() >= timing.ask_wait;
        if waited && asked.is_some_and(|r| go_ahead(state, r, absent)) {
            return;
        }
        tokio::time::sleep(timing.poll).await;
    }
}

/// The countdown for a request no super agent reviewed, or its end when nothing can run it. `false` when that could not be
/// written, or it was answered meanwhile: how it stands has to be looked at again.
fn go_ahead(state: &AppState, request: Request, no_reviewer: bool) -> bool {
    let why = if no_reviewer { "no super agent is running" } else { "the super agent didn't answer in time" };
    if !window::has_runner(&request.op) {
        // Nothing here can do it: say so, rather than count down to nothing.
        if let Err(e) = requests::registry().finish(&request.id, Status::Expired, now_ms()) {
            tracing::warn!(request_id = %request.id, error = %e, "sensitive request: nothing can run it, and its end could not be recorded; looking again");
            return false;
        }
        window::audit_step(state, "no super agent", &request, "sensitive.fallback", false, Some("nothing can run it from here"), "expired");
        if !crate::server::app_api::desktop::settled(&request, crate::server::app_api::desktop_group::Settled::Ended) {
            window::tell_askers(&request, &format!("[AgentMux] Nobody reviewed your request to {} ({why}), and this AgentMux can't run it, so it ended.", request.summary));
        }
        return true;
    }
    let request = match requests::registry().fallback(&request.id, now_ms()) {
        Ok(request) => request,
        Err(e) => {
            tracing::info!(request_id = %request.id, error = %e, "sensitive request: not sent to its countdown now; looking again");
            return false;
        }
    };
    let window_secs = sensitive_ops::spec(&request.op).map_or(sensitive_ops::MAX_WINDOW_SECS, |s| s.fallback_window_secs_for(&request.facts));
    // One whose countdown can't be opened has ended, and its agents were told.
    let counting = match window::open_when_seen(state, &request, Duration::from_secs(window_secs)) {
        Ok(view) => view.is_some(),
        Err(e) => {
            tracing::warn!(request_id = %request.id, error = %e, "sensitive request: the fallback countdown did not start");
            window::audit_step(state, "no super agent", &request, "sensitive.fallback", false, Some(&e), "failed");
            crate::server::app_api::desktop::settled(&request, crate::server::app_api::desktop_group::Settled::Ended);
            return true;
        }
    };
    window::audit_step(state, "no super agent", &request, "sensitive.fallback", true, None, &format!("countdown {window_secs} s, no super agent reviewed it"));
    if !crate::server::app_api::desktop::holds_progress_notes(&request) {
        window::tell_askers(&request, &format!("[AgentMux] Nobody reviewed your request to {} ({why}). {}", request.summary, window::what_next(window_secs, counting)));
    }
    true
}

#[cfg(test)]
#[path = "sensitive_fallback_tests.rs"]
mod tests;
