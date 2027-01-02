// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How often a delivered message could not be written to the record that keeps it from being delivered again, since this AgentMux
//! started: a number for `App health`.

use std::sync::atomic::{AtomicU64, Ordering};

static FAILED_WRITES: AtomicU64 = AtomicU64::new(0);

/// A delivery could not be written down.
pub fn write_failed() {
    FAILED_WRITES.fetch_add(1, Ordering::Relaxed);
}

pub fn failed_writes() -> u64 {
    FAILED_WRITES.load(Ordering::Relaxed)
}
