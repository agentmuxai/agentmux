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

impl SubprocessController {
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

    /// Called with the run lock just taken for `config`: a message kept from a start that failed runs first, and
    /// `config` waits behind it. `config` itself when nothing was kept.
    pub(super) fn kept_goes_first(&self, config: SubprocessSpawnConfig) -> SubprocessSpawnConfig {
        let (first, queued) = {
            let mut inner = self.inner.lock().unwrap();
            if !std::mem::take(&mut inner.unsent_first) {
                return config;
            }
            let Some(first) = inner.pending_messages.pop_front() else { return config };
            let queued = self.insert_queued(&mut inner, config, "behind a message kept from a start that failed");
            (first, queued)
        };
        self.emit_message_queued(queued.0.as_deref(), queued.1);
        first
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
                    ctrl.inner.lock().unwrap().sign_in_watch = false;
                    ctrl.run_kept();
                    return;
                }
            }
        });
    }

    /// The sign-in is there: the pane stops saying it is signed out, and what waited runs.
    fn run_kept(&self) {
        core::persist_last_failure(&self.block_id, None, &self.mstore, &self.event_bus);
        // A turn that started meanwhile drains the queue itself.
        if self.turn_in_flight() {
            return;
        }
        let Some(context) = self.container_context.lock().unwrap().clone() else { return };
        let next = {
            let mut inner = self.inner.lock().unwrap();
            inner.unsent_first = false;
            inner.pending_messages.pop_front()
        };
        let Some(ctrl) = self.self_ref.lock().unwrap().as_ref().and_then(std::sync::Weak::upgrade) else { return };
        tracing::info!(block_id = %self.block_id, "the container is signed in: running what waited for it");
        ctrl.start_queued(
            next,
            |config| ctrl.spawn_container_turn(context.cm.clone(), context.container_name.clone(), context.base_cmd.clone(), config),
            |e| {
                tracing::warn!(block_id = %self.block_id, error = %e, "failed to start the message that waited for a sign-in");
                SubprocessController::publish_queued_spawn_error(&self.block_id, e, &self.broker, &self.filestore, &self.mstore);
            },
        );
    }
}
