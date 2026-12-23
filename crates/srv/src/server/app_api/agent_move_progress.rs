// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How far each move running here has come, for whoever watches it (`Agents move_status`, the window's panels). A large
//! history takes long, with the agent stopped, and at times nothing is sent for minutes (`agent_move_pace`): both are said.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use serde_json::{json, Value};

struct Progress {
    sent: u64,
    total: u64,
    /// When the next part goes, while the move waits for the other computer to keep up.
    goes_on: Option<Instant>,
}

static MOVES: LazyLock<Mutex<HashMap<String, Progress>>> = LazyLock::new(Default::default);

fn moves() -> MutexGuard<'static, HashMap<String, Progress>> {
    MOVES.lock().unwrap_or_else(|e| e.into_inner())
}

/// The agent `uid` has `sent` of its `total` parts at the other computer, and the next one goes after `wait`.
pub(super) fn note(uid: &str, sent: u64, total: u64, wait: Duration, now: Instant) {
    let goes_on = (!wait.is_zero()).then(|| now + wait);
    moves().insert(uid.to_string(), Progress { sent, total, goes_on });
}

pub(super) fn forget(uid: &str) {
    moves().remove(uid);
}

/// What is said of the running move of `uid`.
pub(super) fn told(uid: &str, now: Instant) -> Value {
    let moves = moves();
    let Some(p) = moves.get(uid) else {
        return json!({ "stage": "asking", "note": "it is being handed over, or the person at the other computer has not decided yet" });
    };
    let percent = p.sent * 100 / p.total.max(1);
    let mut told = json!({ "stage": "sending", "sent": p.sent, "total": p.total, "percent": percent, "note": format!("{} of {} parts are sent ({percent}%)", p.sent, p.total) });
    // A second is the least that is said: the wait is not over yet.
    if let Some(left) = p.goes_on.map(|at| at.saturating_duration_since(now)).filter(|left| !left.is_zero()) {
        let secs = left.as_secs().max(1);
        told["waits_secs"] = json!(secs);
        told["note"] = json!(format!("{} of {} parts are sent ({percent}%); it waits about {secs} s so the other computer can keep up, then goes on by itself", p.sent, p.total));
    }
    told
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_says_how_far_it_is_and_why_it_waits_while_it_does() {
        let now = Instant::now();
        assert_eq!(told("uid-progress", now)["stage"], "asking");

        note("uid-progress", 2_000, 8_000, Duration::from_secs(90), now);
        let waiting = told("uid-progress", now + Duration::from_secs(30));
        assert_eq!((waiting["percent"].as_u64(), waiting["waits_secs"].as_u64()), (Some(25), Some(60)), "{waiting}");
        assert!(waiting["note"].as_str().unwrap().contains("so the other computer can keep up"), "{waiting}");

        // The wait is over, or there was none: nothing is said of one.
        assert_eq!(told("uid-progress", now + Duration::from_secs(90)).get("waits_secs"), None);
        note("uid-progress", 2_001, 8_000, Duration::ZERO, now);
        assert_eq!(told("uid-progress", now).get("waits_secs"), None);

        forget("uid-progress");
        assert_eq!(told("uid-progress", now)["stage"], "asking");
    }
}
