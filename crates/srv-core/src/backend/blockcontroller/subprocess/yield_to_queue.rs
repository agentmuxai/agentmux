// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A container turn whose CLI has answered (its `result` is out) but whose exec lives on, because the model sent a
//! command to the background (a build, a CI watch), still holds the container: every message sent meanwhile is queued
//! behind it, and a person or a leader waits for as long as the command runs. A native agent takes such a message at
//! its next step. Here the exec cannot take it (one process per session: a second writer forks the session file), so
//! when a message has waited [`GRACE`] behind a pass that is over, the exec is ended the way a stop ends it, and the
//! queue then runs on its own: the next turn resumes the session with the waiting message, and the first of them tells
//! the agent that its background command was ended.
//!
//! A turn that is still working (no `result` yet) is never ended for a message: it ends by itself, and the queue runs
//! after it. A stop stays a stop: it keeps what was queued (`hold_queue_for_stop`) and ends the turn with a failure.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{is_agentmux_compaction, SubprocessControllerInner};

/// How long a message waits behind a pass that is over before the exec is ended: a turn with nothing in the
/// background exits within moments of its `result`, and one whose CLI starts its next pass itself (a finished
/// background task's notice) is working again, so neither is cut short.
pub(super) const GRACE: Duration = Duration::from_secs(20);

/// How long the ended exec is given to exit after the TERM, and then after a KILL. The next turn resumes the same session, so
/// it starts only once the first process is gone: two writers fork the session's history.
const EXIT_WAITS: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(5)];

/// What the controller tells the model when it ended its background command to deliver a message.
const NOTE: &str = "Your last reply ended while a command you sent to the background was still running. AgentMux ended it so that this message could reach you; start it again if you still need it.";

/// Where the running container turn is, for [`watch`].
pub(super) struct Pass {
    /// The CLI's `result` came and the exec is still alive.
    pub(super) over: bool,
    /// Counts the passes that ended, so a timer for one pass does not act on a later one.
    epoch: u64,
    /// The exec is being ended for a waiting message, not by a stop: the turn then counts as completed.
    pub(super) yield_requested: bool,
    /// [`GRACE`], shorter in tests.
    pub(super) grace: Duration,
    /// How long the ended exec is given to exit on a TERM, then on a KILL, before the queue is held instead of run.
    pub(super) exit_waits: [Duration; 2],
}

impl Default for Pass {
    fn default() -> Self {
        Self { over: false, epoch: 0, yield_requested: false, grace: GRACE, exit_waits: EXIT_WAITS }
    }
}

impl Pass {
    /// A new turn: nothing of the last one carries over.
    pub(super) fn begin_turn(&mut self) {
        self.over = false;
        self.yield_requested = false;
    }

    /// The CLI's `result` came.
    pub(super) fn ended(&mut self) {
        self.over = true;
        self.epoch += 1;
    }
}

/// If a message is waiting behind a pass that is over, end the exec for it once it has waited [`Pass::grace`] and the pass
/// is still the same one. Called when a message is queued and when a pass ends.
pub(super) fn watch(inner: &Arc<Mutex<SubprocessControllerInner>>, block_id: &str) {
    let (epoch, grace) = {
        let g = inner.lock().unwrap();
        if !g.pass.over || g.pending_messages.is_empty() {
            return;
        }
        (g.pass.epoch, g.pass.grace)
    };
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let (inner, block_id) = (inner.clone(), block_id.to_string());
    runtime.spawn(async move {
        tokio::time::sleep(grace).await;
        end_exec_for_queue(&inner, &block_id, epoch);
    });
}

fn end_exec_for_queue(inner: &Arc<Mutex<SubprocessControllerInner>>, block_id: &str, epoch: u64) {
    let kill_tx = {
        let mut g = inner.lock().unwrap();
        if !g.pass.over || g.pass.epoch != epoch || g.pending_messages.is_empty() {
            return;
        }
        let Some(kill_tx) = g.kill_tx.take() else { return };
        g.pass.yield_requested = true;
        // The note is held in any case; it goes with the first message that is not an AgentMux compaction (which takes no
        // notes), or stays held for the next message there is.
        crate::backend::reactive::held_notes::hold(block_id, "background-ended", NOTE);
        if let Some(first) = g.pending_messages.iter_mut().find(|m| !is_agentmux_compaction(m)) {
            let (full, attached) = crate::backend::reactive::held_notes::attach(block_id, &first.message);
            first.message = full;
            attached.delivered();
        }
        kill_tx
    };
    tracing::info!(block_id = %block_id, "a message waited behind a command in the background: ending the exec to deliver it");
    let _ = kill_tx.send(false);
}
