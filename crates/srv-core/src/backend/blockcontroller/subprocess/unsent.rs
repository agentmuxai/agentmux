// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A message whose turn never started, because its container could not be readied. It is kept, not dropped: its
//! sender was already told it was delivered.
//!
//! It goes back to the front of the queue, and the queue is not drained (each message behind it would fail the same
//! way). Where only the sign-in is missing, the container is asked again until it is signed in, and the queue then
//! runs. Otherwise the next accepted message tries the start again, and the kept one runs before it.

use std::sync::Arc;
use std::time::Duration;

use super::{SignInCheck, SubprocessController, SubprocessSpawnConfig};
use crate::backend::blockcontroller::{core, is_closing};

/// How soon a container that is not signed in is asked again, and the longest the pause between asks grows to.
#[cfg(not(test))]
const FIRST_RECHECK: Duration = Duration::from_secs(5);
#[cfg(not(test))]
const LONGEST_RECHECK: Duration = Duration::from_secs(30);
#[cfg(test)]
const FIRST_RECHECK: Duration = Duration::from_millis(50);
#[cfg(test)]
const LONGEST_RECHECK: Duration = Duration::from_millis(200);

/// Whether the message has a disk copy: another sender's, owed its delivery.
fn has_kept_copy(config: &SubprocessSpawnConfig) -> bool {
    config.record.as_ref().is_some_and(|r| r.origin.copy.is_kept())
}

impl SubprocessController {
    /// A stop reached a turn before its CLI ran. A message with a disk copy is held with what the stop held, ahead
    /// of it: dropped, it would count as a failed try and start the agent again on a timer. A replace is not a stop.
    pub(super) fn hold_stopped(&self, config: &SubprocessSpawnConfig) {
        let mut inner = self.inner.lock().unwrap();
        if !inner.replaced && has_kept_copy(config) {
            inner.held_after_stop.push_front(config.clone());
        }
    }

    /// Stop during a compaction: nothing queued behind it runs now. A message with a disk copy is held, as a stop
    /// holds it; the rest is dropped. Returns how many were dropped.
    pub(super) fn drop_queue_holding_kept(&self) -> usize {
        let mut inner = self.inner.lock().unwrap();
        let queued = std::mem::take(&mut inner.pending_messages);
        let total = queued.len();
        let before = inner.held_after_stop.len();
        inner.held_after_stop.extend(queued.into_iter().filter(has_kept_copy));
        total - (inner.held_after_stop.len() - before)
    }

    /// Puts `config`, whose turn did not start, back at the front of the queue, and tells the pane it waits.
    pub(super) fn keep_unsent(&self, config: SubprocessSpawnConfig) {
        let message_id = config.message_id.clone();
        {
            let mut inner = self.inner.lock().unwrap();
            inner.pending_messages.push_front(config);
            inner.unsent_first = true;
        }
        tracing::info!(block_id = %self.block_id, "the turn did not start: its message is kept at the front of the queue");
        self.emit_message_queued(message_id.as_deref(), 0);
    }

    /// With the run lock just taken for `config`: the message to run, and the one that then waits behind it. A message
    /// kept from a start that failed runs first. It is taken out but `config` is not queued yet, so that a turn which
    /// still cannot start can put the kept one back ([`Self::put_back_kept`]) and leave nothing of `config` behind.
    pub(super) fn take_kept(&self, config: SubprocessSpawnConfig) -> (SubprocessSpawnConfig, Option<SubprocessSpawnConfig>) {
        let mut inner = self.inner.lock().unwrap();
        if !std::mem::take(&mut inner.unsent_first) {
            return (config, None);
        }
        match inner.pending_messages.pop_front() {
            Some(kept) => (kept, Some(config)),
            None => (config, None),
        }
    }

    /// Whether a message from a start that failed waits to run first.
    pub(super) fn keeps_a_message(&self) -> bool {
        self.inner.lock().unwrap().unsent_first
    }

    /// Puts a kept message back at the front, as it was.
    pub(super) fn put_back_kept(&self, kept: SubprocessSpawnConfig) {
        let mut inner = self.inner.lock().unwrap();
        inner.pending_messages.push_front(kept);
        inner.unsent_first = true;
    }

    /// The turn of a kept message is starting: `config` waits behind it.
    pub(super) fn queue_behind_kept(&self, config: SubprocessSpawnConfig) {
        let queued = {
            let mut inner = self.inner.lock().unwrap();
            self.insert_queued(&mut inner, config, "behind a message kept from a start that failed")
        };
        self.emit_message_queued(queued.0.as_deref(), queued.1);
    }

    /// Asks `signed_in` again and again while messages wait for it, then runs them. One watch a controller.
    pub(super) fn wait_for_sign_in(self: &Arc<Self>, signed_in: SignInCheck) {
        if std::mem::replace(&mut self.inner.lock().unwrap().sign_in_watch, true) {
            return;
        }
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut pause = FIRST_RECHECK;
            loop {
                tokio::time::sleep(pause).await;
                pause = (pause * 2).min(LONGEST_RECHECK);
                let Some(ctrl) = weak.upgrade() else { return };
                // Nothing left to send (a stop holds it, or a later turn took it), or the pane is going: nobody waits.
                let nothing_waits = ctrl.inner.lock().unwrap().pending_messages.is_empty();
                if nothing_waits || is_closing(&ctrl.block_id) {
                    ctrl.inner.lock().unwrap().sign_in_watch = false;
                    return;
                }
                if signed_in().await {
                    // Cleared first: a turn that is refused again at once must be able to start a watch of its own.
                    ctrl.inner.lock().unwrap().sign_in_watch = false;
                    if ctrl.run_kept() {
                        return;
                    }
                    if std::mem::replace(&mut ctrl.inner.lock().unwrap().sign_in_watch, true) {
                        return;
                    }
                }
            }
        });
    }

    /// The sign-in is there: the pane stops saying it is signed out, and what waited runs. `false` when it cannot start
    /// yet (the container is being updated): the message stays at the front, to be tried again.
    fn run_kept(&self) -> bool {
        core::persist_last_failure(&self.block_id, None, &self.mstore, &self.event_bus);
        // A turn that started meanwhile drains the queue itself.
        if self.turn_in_flight() {
            return true;
        }
        let Some(context) = self.container_context.lock().unwrap().clone() else { return true };
        let Some(ctrl) = self.self_ref.lock().unwrap().as_ref().and_then(std::sync::Weak::upgrade) else { return true };
        let next = {
            let mut inner = self.inner.lock().unwrap();
            inner.unsent_first = false;
            inner.pending_messages.pop_front()
        };
        let Some(next) = next else { return true };
        tracing::info!(block_id = %self.block_id, "the container is signed in: running what waited for it");
        let again = next.clone();
        match ctrl.spawn_container_turn(context.cm, context.container_name, context.base_cmd, next) {
            Ok(()) => true,
            Err(error) => {
                tracing::warn!(block_id = %self.block_id, error = %error, "the message that waited for a sign-in cannot start yet: kept");
                self.put_back_kept(again);
                false
            }
        }
    }
}
