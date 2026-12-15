// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! When the person last typed to an agent, for the Dreams schedule (SPEC_DREAMS_V2 §7.3): a background pass waits while they
//! are using the machine. It is the one signal srv has of that: the AgentMux window's own composer input, proven by the
//! host (`composer_origin`). A person reading, browsing or working in another program is not seen, so the schedule's other
//! rules (the local night, the host's load) carry the rest. Kept in memory only; nothing is recorded or sent.

use std::sync::atomic::{AtomicI64, Ordering};

/// No input since srv started.
const NEVER: i64 = i64::MIN;

static LAST_TYPED_MS: AtomicI64 = AtomicI64::new(NEVER);

/// The person just typed to an agent.
pub(crate) fn note(now_ms: i64) {
    LAST_TYPED_MS.store(now_ms, Ordering::Relaxed);
}

/// When the person last typed to an agent since srv started, `None` if they have not.
pub(crate) fn last_typed_ms() -> Option<i64> {
    match LAST_TYPED_MS.load(Ordering::Relaxed) {
        NEVER => None,
        at => Some(at),
    }
}
