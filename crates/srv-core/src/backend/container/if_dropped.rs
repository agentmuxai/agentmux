// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A drop guard that runs its callback unless disarmed.

use std::sync::atomic::{AtomicBool, Ordering};

/// Runs `f` when dropped unless [disarmed](Self::disarm): closes a pane row
/// whose work was cancelled (a stop drops the start-up future mid-way).
pub struct IfDropped<F: Fn()> {
    armed: AtomicBool,
    f: F,
}

impl<F: Fn()> IfDropped<F> {
    pub fn new(f: F) -> Self {
        Self { armed: AtomicBool::new(true), f }
    }

    pub fn disarm(&self) {
        self.armed.store(false, Ordering::Relaxed);
    }
}

impl<F: Fn()> Drop for IfDropped<F> {
    fn drop(&mut self) {
        if self.armed.load(Ordering::Relaxed) {
            (self.f)();
        }
    }
}
