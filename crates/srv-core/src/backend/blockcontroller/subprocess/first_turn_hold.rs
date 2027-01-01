// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container agent's first turn starts with its Session Context block.
//!
//! The pane sends the block (identity, accounts, peers: `sendStartupSequence.ts`) as the agent's opening
//! turn once the agent is ready. A worker's brief comes from its leader, through `SendMessage`, as soon as
//! the worker is open, which is usually earlier. A container turn runs for as long as the model works and
//! takes one message per exec, so the block then waited behind the brief, and with it the agent's whole
//! first turn (task #48930, part 1).
//!
//! Here a message that is not typed in a pane waits a short while on a fresh container agent for the block
//! to arrive, and runs right after it. If the block does not come within [`WAIT`] (a pane that is not
//! open, an agent with no startup payload) the message runs as it would have.

use std::time::Duration;

use super::{SubprocessController, SubprocessControllerInner, SubprocessSpawnConfig};

/// How long a message waits for the Session Context block before it runs without it.
#[cfg(not(test))]
pub(super) const WAIT: Duration = Duration::from_secs(30);
#[cfg(test)]
pub(super) const WAIT: Duration = Duration::from_millis(600);

/// The block's first line, as `buildStartupPayload.ts` writes it. Other code that recognises the block
/// (the transcript preview, the work phrase) matches the same text.
const SESSION_CONTEXT_HEAD: &str = "# Session Context";

/// Where a controller is in waiting for its first turn's Session Context block.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) enum SessionContextGate {
    /// Nothing waits: a host agent, a resumed session, or a controller nobody asked to wait.
    #[default]
    Off,
    /// A fresh container agent whose first turn has not been accepted.
    Open,
    /// A message waits, with a timer that releases it.
    Waiting,
    /// A turn was accepted (or the wait ended): never waits again.
    Closed,
}

pub(super) fn is_session_context(message: &str) -> bool {
    message.trim_start().starts_with(SESSION_CONTEXT_HEAD)
}

/// An interrupt (or a stop) while a message waits for the Session Context block: the wait is over and what waited is
/// held, as a stop holds what is queued behind a turn, to run behind the next turn that is accepted. Without it the timer
/// would start the message after the interrupt was accepted.
pub(super) fn cancel_wait(inner: &mut SubprocessControllerInner, block_id: &str) {
    if inner.session_context_gate != SessionContextGate::Waiting {
        return;
    }
    inner.session_context_gate = SessionContextGate::Closed;
    tracing::info!(block_id = %block_id, held = inner.pending_messages.len(), "interrupted while waiting for the Session Context block: the message is held, not run");
    let queued = std::mem::take(&mut inner.pending_messages);
    inner.held_after_stop.extend(queued);
}

impl SubprocessController {
    /// The adapter of a container agent says its first turn should start with the Session Context block.
    /// Repeated calls (one per accepted message) change nothing once the wait is over.
    pub fn expect_session_context(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.session_context_gate == SessionContextGate::Off {
            inner.session_context_gate = SessionContextGate::Open;
        }
    }

    /// Takes `config` to wait for the Session Context block, or gives it back to run now. Giving it back
    /// closes the gate: the first turn that is accepted is never held again.
    pub(super) fn hold_for_session_context(&self, config: SubprocessSpawnConfig) -> Option<SubprocessSpawnConfig> {
        // A message the pane typed (it carries the pane's id) is the person's: never delayed.
        let waits = config.message_id.is_none() && !is_session_context(&config.message);
        let ctrl = self.self_ref.lock().unwrap().as_ref().and_then(std::sync::Weak::upgrade);
        // The gate and the queue change under one lock: a gate that says a message waits, with the queue still empty, would
        // let the block's turn run and finish in between, and the message would be queued behind nothing.
        let (arm_timer, queued) = {
            let mut inner = self.inner.lock().unwrap();
            match inner.session_context_gate {
                SessionContextGate::Off | SessionContextGate::Closed => return Some(config),
                SessionContextGate::Open | SessionContextGate::Waiting => {}
            }
            let fresh = inner.session_id.is_none() && config.session_id.as_deref().unwrap_or("").is_empty();
            // Nothing could run a waiting message later without a runtime and a handle to this controller.
            let can_wait = ctrl.is_some() && tokio::runtime::Handle::try_current().is_ok();
            if !fresh || !waits || !can_wait {
                // The block itself, a message from the pane, or a session that already has its context.
                inner.session_context_gate = SessionContextGate::Closed;
                return Some(config);
            }
            let first = inner.session_context_gate == SessionContextGate::Open;
            inner.session_context_gate = SessionContextGate::Waiting;
            (first, self.insert_queued(&mut inner, config, "waiting for the Session Context block"))
        };
        self.emit_message_queued(queued.0.as_deref(), queued.1);
        if let (true, Some(ctrl)) = (arm_timer, ctrl) {
            tokio::spawn(async move {
                tokio::time::sleep(WAIT).await;
                ctrl.release_after_wait();
            });
        }
        None
    }

    /// After [`WAIT`], run the first message that is still waiting, unless the block came and a turn runs.
    fn release_after_wait(&self) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.session_context_gate != SessionContextGate::Waiting {
                return;
            }
            inner.session_context_gate = SessionContextGate::Closed;
        }
        tracing::info!(block_id = %self.block_id, "no Session Context block came: running the message that waited for it");
        let Some(context) = self.container_context.lock().unwrap().clone() else { return };
        let next = super::pop_runnable(&mut self.inner.lock().unwrap().pending_messages);
        let Some(ctrl) = self.self_ref.lock().unwrap().as_ref().and_then(std::sync::Weak::upgrade) else { return };
        ctrl.start_queued(
            next,
            |config| ctrl.spawn_container_turn(context.cm.clone(), context.container_name.clone(), context.base_cmd.clone(), config),
            |e| {
                tracing::warn!(block_id = %self.block_id, error = %e, "failed to start the message that waited for the Session Context block");
                SubprocessController::publish_queued_spawn_error(&self.block_id, e, &self.broker, &self.filestore, &self.mstore);
            },
        );
    }
}
