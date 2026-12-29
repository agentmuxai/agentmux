// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A chat bridge's message that can't be delivered right now. The bridges only log a refusal, so a message refused for
//! a reason that passes (the account's sign-in being renewed, no controller yet, a full queue) is kept here and tried
//! again until the agent takes it. One line per agent, in arrival order: a later message goes behind the ones waiting.
//! Kept in memory only, so a restart drops what waits. The held table is not used: a replay from it would show a
//! message with no proof of its sender at a higher tier.

use std::collections::{HashMap, VecDeque};
use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use agentmux_common::jekt_windows::HELD_TTL_MS;

use crate::backend::reactive::handler::ReactiveHandler;
use crate::backend::reactive::types::{InjectionRequest, InjectionResponse};
use crate::backend::storage::jekt_held::HELD_PER_TARGET;

const FIRST_RETRY: Duration = Duration::from_millis(500);
const LONGEST_RETRY: Duration = Duration::from_secs(30);

type Line = VecDeque<(Instant, InjectionRequest)>;

/// Who waits, by the agent addressed. A line that is here has a task trying it, and is never empty.
static WAITING: LazyLock<Mutex<HashMap<String, Line>>> = LazyLock::new(Default::default);

fn waiting() -> MutexGuard<'static, HashMap<String, Line>> {
    WAITING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Whether a refusal passes by itself, so the message is worth keeping. Not "agent not found": a message for an agent
/// that isn't running is refused, so it never reaches one started hours later.
fn passes(error: &str) -> bool {
    crate::backend::reactive::is_transient_delivery_error(error) && !error.starts_with("agent not found")
}

/// Delivers `req`, or keeps it when the refusal [`passes`]. A kept message answers as accepted and deferred.
pub(crate) fn inject_or_keep(handler: &'static ReactiveHandler, req: InjectionRequest) -> InjectionResponse {
    let target = req.target_agent.clone();
    if let Some(line) = waiting().get_mut(&target) {
        return join(line, req);
    }
    let resp = handler.inject_message(req.clone());
    if !resp.error.as_deref().is_some_and(passes) {
        return resp;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        return resp;
    };
    let mut all = waiting();
    let line = all.entry(target.clone()).or_default();
    let first = line.is_empty();
    let answer = join(line, req);
    if first {
        runtime.spawn(try_again(handler, target));
    }
    answer
}

/// Puts `req` at the end of `line`, up to the number the held table keeps for one agent.
fn join(line: &mut Line, req: InjectionRequest) -> InjectionResponse {
    let kept = line.len() < HELD_PER_TARGET as usize;
    let resp = InjectionResponse {
        deferred: kept.then_some(true),
        success: kept,
        request_id: req.request_id.clone().unwrap_or_default(),
        block_id: None,
        error: (!kept).then(|| "delivery queue is full".to_string()),
        timestamp: agentmux_common::time::now_ms_u64(),
        effective_tier: None,
        requires_stop: None,
        channel_verified: None,
    };
    if kept {
        tracing::info!(target = %req.target_agent, request_id = %resp.request_id, "chat bridge: message kept, delivered once the agent can take it");
        line.push_back((Instant::now(), req));
    }
    resp
}

/// Tries the first in the line until it is taken, then the next. Ends when the line is empty.
async fn try_again(handler: &'static ReactiveHandler, target: String) {
    let longest = Duration::from_millis(HELD_TTL_MS as u64);
    let mut pause = FIRST_RETRY;
    loop {
        tokio::time::sleep(pause).await;
        loop {
            let Some((since, req)) = waiting().get(&target).and_then(|line| line.front().cloned()) else {
                return;
            };
            let resp = handler.inject_message(req);
            match resp.error.as_deref() {
                _ if resp.success => pause = FIRST_RETRY,
                Some(error) if passes(error) && since.elapsed() < longest => break,
                error => tracing::warn!(target = %target, error = ?error, "chat bridge: a waiting message could not be delivered, dropped"),
            }
            let mut all = waiting();
            if let Some(line) = all.get_mut(&target) {
                line.pop_front();
                if line.is_empty() {
                    all.remove(&target);
                    return;
                }
            }
        }
        pause = (pause * 2).min(LONGEST_RETRY);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_refusal_that_passes_keeps_a_message() {
        let renewing = crate::identity::resolver::SpawnGateError::SignInRenewing.to_string();
        assert!(passes(&renewing), "{renewing}");
        assert!(passes("rate limit exceeded"));
        for final_answer in ["agent not found: x", "identity spawn gate: no credentials for claude", ""] {
            assert!(!passes(final_answer), "{final_answer}");
        }
    }

    #[test]
    fn a_message_for_an_agent_that_is_not_there_is_refused_and_not_kept() {
        let handler = Box::leak(Box::new(ReactiveHandler::new()));
        let req = InjectionRequest { target_agent: "bridge-wait-nobody".to_string(), message: "hi".to_string(), ..Default::default() };
        let resp = inject_or_keep(handler, req);
        assert!(!resp.success);
        assert!(!waiting().contains_key("bridge-wait-nobody"));
    }
}
