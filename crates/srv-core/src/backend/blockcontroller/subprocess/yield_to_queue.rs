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
//! A turn that is still working (no `result` yet) is not ended for an ordinary message: it ends by itself, and the queue
//! runs after it. The one exception is an urgent message (its jekt marker says `PRIORITY=urgent`) behind a turn that has
//! written nothing for [`SILENCE`]: the model is waiting in a long command or a watch, and a leader's answer would sit
//! unread for as long as it runs, so the exec is ended the same way and the message runs next, with a note. A stop stays a
//! stop: it keeps what was queued (`hold_queue_for_stop`) and ends the turn with a failure.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{is_agentmux_compaction, SubprocessControllerInner, SubprocessSpawnConfig, TurnActivityTracker};

/// How long a message waits behind a pass that is over before the exec is ended: a turn with nothing in the
/// background exits within moments of its `result`, and one whose CLI starts its next pass itself (a finished
/// background task's notice) is working again, so neither is cut short.
pub(super) const GRACE: Duration = Duration::from_secs(20);

/// How long a turn that is still working must have written nothing, with an urgent message waiting behind it, before the
/// exec is ended for the message. A turn between steps writes every few seconds; this long without a line means a command
/// or a watch the model is waiting in.
pub(super) const SILENCE: Duration = Duration::from_secs(300);

/// How long the ended exec is given to exit after the TERM, and then after a KILL. The next turn resumes the same session, so
/// it starts only once the first process is gone: two writers fork the session's history.
const EXIT_WAITS: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(5)];

/// How the wait for an ended exec to be gone goes on while the daemon cannot say whether it is.
#[derive(Clone, Copy)]
pub(super) struct GoneWaits {
    /// The first pause between asks; it doubles after each failed one.
    pub(super) first: Duration,
    /// The longest pause between asks.
    pub(super) longest: Duration,
    /// After this long of failed asks the pane is told the session is still held.
    pub(super) note_after: Duration,
    /// After this long of failed asks the wait ends: a daemon that has not answered for this long has lost the exec with its
    /// container, and a session held forever is worse than the risk.
    pub(super) give_up_after: Duration,
}

const GONE_WAITS: GoneWaits = GoneWaits {
    first: Duration::from_secs(2),
    longest: Duration::from_secs(30),
    note_after: Duration::from_secs(60),
    give_up_after: Duration::from_secs(600),
};

/// What the controller tells the model when it ended its background command to deliver a message.
const NOTE: &str = "Your last reply ended while a command you sent to the background was still running. AgentMux ended your turn so that this message could reach you. The command may still be running, but nothing reads its output any more, and it may have been stopped: run it again with its output sent to a file if you still need its result.";

/// What the controller tells the model when it ended a turn that sat in a long command so that an urgent message could reach it.
const URGENT_NOTE: &str = "Your turn had written nothing for a while, waiting in a command or a watch, and an urgent message was waiting for you. AgentMux ended the turn so that this message could reach you. The command may still be running, but nothing reads its output any more, and it may have been stopped: run it again with its output sent to a file if you still need its result.";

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
    /// [`SILENCE`], shorter in tests.
    pub(super) silence: Duration,
    /// Whether an urgent message may end a turn that is still working. Off: ending it stops the long command the model is
    /// waiting in, and nothing hands its result to the resumed turn (#50031). Tests turn it on.
    pub(super) urgent_yield: bool,
    /// How long the ended exec is given to exit on a TERM, then on a KILL, before the queue is held instead of run.
    pub(super) exit_waits: [Duration; 2],
    /// The wait for the ended exec to be gone when the daemon cannot say.
    pub(super) gone: GoneWaits,
}

impl Default for Pass {
    fn default() -> Self {
        Self { over: false, epoch: 0, yield_requested: false, grace: GRACE, silence: SILENCE, urgent_yield: false, exit_waits: EXIT_WAITS, gone: GONE_WAITS }
    }
}

impl Pass {
    /// The waits for an ended exec to be gone, as `(first, longest, note after, give up after)`; for tests, which use short ones.
    #[cfg(test)]
    pub(super) fn set_gone_waits(&mut self, (first, longest, note_after, give_up_after): (Duration, Duration, Duration, Duration)) {
        self.gone = GoneWaits { first, longest, note_after, give_up_after };
    }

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
    // Before the lock: what it runs asks this controller for its status.
    crate::backend::reactive::held_notes::before_take(block_id);
    let kill_tx = {
        let mut g = inner.lock().unwrap();
        if !g.pass.over || g.pass.epoch != epoch || g.pending_messages.is_empty() {
            return;
        }
        let Some(kill_tx) = end_exec(&mut g, block_id, "background-ended", NOTE) else { return };
        kill_tx
    };
    tracing::info!(block_id = %block_id, "a message waited behind a command in the background: ending the exec to deliver it");
    let _ = kill_tx.send(false);
}

/// Mark the exec as ended for the queue, and hold `note` for the first message that can carry it. The note is held in any
/// case; it goes with the first message that is not an AgentMux compaction (which takes no notes), or stays held for the
/// next message there is.
fn end_exec(g: &mut SubprocessControllerInner, block_id: &str, key: &str, note: &str) -> Option<tokio::sync::oneshot::Sender<bool>> {
    let kill_tx = g.kill_tx.take()?;
    g.pass.yield_requested = true;
    crate::backend::reactive::held_notes::hold(block_id, key, note);
    if let Some(first) = g.pending_messages.iter_mut().find(|m| !is_agentmux_compaction(m)) {
        let (full, attached) = crate::backend::reactive::held_notes::attach_under_lock(block_id, &first.message);
        first.message = full;
        // It has not started: what waits for the note runs when its prompt is given.
        attached.queued();
    }
    Some(kill_tx)
}

/// Whether this message is an urgent jekt: the marker on its first line (the one line only AgentMux writes) says so.
pub(super) fn is_urgent(config: &SubprocessSpawnConfig) -> bool {
    let first = config.message.trim_start().lines().next().unwrap_or("");
    first.starts_with("[JEKT:") && first.split_whitespace().any(|word| word == "PRIORITY=urgent")
}

/// If an urgent message is waiting behind a turn that is still working, end the exec for it once the turn has written
/// nothing for [`Pass::silence`]. Called when a message is queued; a pass that ends first is left to [`watch`].
pub(super) fn watch_urgent(inner: &Arc<Mutex<SubprocessControllerInner>>, block_id: &str, health: &Arc<TurnActivityTracker>) {
    let silence = {
        let g = inner.lock().unwrap();
        if !g.pass.urgent_yield || g.pass.over || !g.pending_messages.iter().any(is_urgent) {
            return;
        }
        g.pass.silence
    };
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let (inner, block_id, health) = (inner.clone(), block_id.to_string(), health.clone());
    runtime.spawn(async move {
        let mut wait = silence;
        loop {
            tokio::time::sleep(wait).await;
            match urgent_wait_left(&inner, &health, silence) {
                None => return,
                Some(left) if left.is_zero() => return end_exec_for_urgent(&inner, &block_id),
                Some(left) => wait = left,
            }
        }
    });
}

/// How much longer the turn must stay silent before the urgent message behind it ends it; `None` when nothing is left to
/// do (the message ran, the pass is over, there is no exec, or the turn has written nothing that can be timed).
fn urgent_wait_left(inner: &Arc<Mutex<SubprocessControllerInner>>, health: &TurnActivityTracker, silence: Duration) -> Option<Duration> {
    let g = inner.lock().unwrap();
    if g.pass.over || g.kill_tx.is_none() || !g.pending_messages.iter().any(is_urgent) {
        return None;
    }
    // The later of the last line and the turn's start: a stamp left by an earlier turn is not this turn's silence.
    let last = health.last_output_ms().into_iter().chain(health.spawned_at_ms()).max()?;
    let quiet = Duration::from_millis(u64::try_from(agentmux_common::time::now_ms() - last).unwrap_or(0));
    Some(silence.saturating_sub(quiet))
}

fn end_exec_for_urgent(inner: &Arc<Mutex<SubprocessControllerInner>>, block_id: &str) {
    crate::backend::reactive::held_notes::before_take(block_id);
    let kill_tx = {
        let mut g = inner.lock().unwrap();
        if g.pass.over || !g.pending_messages.iter().any(is_urgent) {
            return;
        }
        let Some(kill_tx) = end_exec(&mut g, block_id, "urgent-ended", URGENT_NOTE) else { return };
        kill_tx
    };
    tracing::info!(block_id = %block_id, "an urgent message waited behind a silent turn: ending the exec to deliver it");
    let _ = kill_tx.send(false);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    /// Notes go onto a message that still waits for its turn: nothing has reached the agent until that turn is given its prompt.
    #[test]
    fn a_note_on_a_waiting_message_counts_as_delivered_only_when_its_prompt_is_given() {
        use crate::backend::reactive::held_notes;
        let block = "blk-yield-note";
        let c = super::super::SubprocessController::new("tab".into(), block.into(), None, None, None, None, None, Arc::from("boot"));
        let seen = Arc::new(AtomicBool::new(false));
        let flag = seen.clone();
        held_notes::when_delivered(block, "ended", "[AgentMux] the note", move || flag.store(true, Ordering::SeqCst));
        let (kill_tx, _kill_rx) = tokio::sync::oneshot::channel();
        let waiting = {
            let mut g = c.inner.lock().unwrap();
            g.kill_tx = Some(kill_tx);
            g.pending_messages.push_back(SubprocessSpawnConfig { message: "waiting".into(), ..Default::default() });
            assert!(end_exec(&mut g, block, "ended", "[AgentMux] the note").is_some());
            g.pending_messages.front().unwrap().message.clone()
        };
        assert!(waiting.contains("the note"));
        assert!(!seen.load(Ordering::SeqCst), "its turn has not started");
        c.user_record_sink(false, None).write(&waiting);
        assert!(seen.load(Ordering::SeqCst), "given");
    }
}
