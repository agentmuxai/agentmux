// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two kinds of message the persistent controller holds before it writes
//! them to the process: the human path's queue around a spawn
//! ([`QueuedMessage`]) and the deliveries waiting for the process to take a
//! write ([`Deferred`]). Each carries where the message came from, for the
//! record written when it is delivered. [`QueueDrainClaim`] says who may empty the first.

use super::PersistentInner;
use crate::backend::blockcontroller::waiting_typed::{text_of_line, typed_words_of_line};
use crate::backend::cli_native::sent::Unread;
use crate::backend::message_origin::RecordOrigin;
use crate::backend::reactive::queued_copy::Undelivered;

/// A single entry in `pending_send_messages`: the formatted stdin JSON
/// payload plus whether it's already been persisted to the blockfile.
/// codex P2 on PR #2360 (sixth review pass, round 7): a stale-resume
/// retry's redelivery has already been correctly persisted on its
/// original (failed) attempt — see `retry_after_resume_failure`'s own doc
/// comment — but the drain used to persist EVERY message it delivers
/// unconditionally, double-persisting a replayed retry batch into the
/// blockfile transcript.
#[derive(Clone, Debug)]
pub(super) struct QueuedMessage {
    /// Queue identity (issue #2365): assigned once from
    /// `PersistentInner::next_message_seq` at first enqueue and preserved
    /// verbatim across redelivery (`QueuedRetryEntry::seq` carries it
    /// through a stale-resume retry batch), so dedup / own-message /
    /// seed checks are exact identity — two genuinely different messages
    /// with identical text can never be conflated.
    pub(super) seq: u64,
    pub(super) json_str: String,
    pub(super) already_persisted: bool,
    /// Where the message came from, for the record written when it is
    /// delivered. `None` only for an `already_persisted` entry a failed resume
    /// had, whose record was written on its first attempt.
    pub(super) record: Option<RecordOrigin>,
}

impl QueuedMessage {
    pub(super) fn fresh(seq: u64, json_str: String, record: RecordOrigin) -> Self {
        // A queue holds it from here: without saying so, no disk copy is made of a message that starts a program.
        record.origin.copy.queued();
        Self { seq, json_str, already_persisted: false, record: Some(record) }
    }

    pub(super) fn already_persisted(seq: u64, json_str: String) -> Self {
        Self { seq, json_str, already_persisted: true, record: None }
    }
}

impl PartialEq<str> for QueuedMessage {
    fn eq(&self, other: &str) -> bool {
        self.json_str == other
    }
}

impl PartialEq<&str> for QueuedMessage {
    fn eq(&self, other: &&str) -> bool {
        self.json_str == *other
    }
}

impl PartialEq<String> for QueuedMessage {
    fn eq(&self, other: &String) -> bool {
        self.json_str == *other
    }
}

/// A message waiting in `PersistentInner::deferred_deliveries`: the encoded
/// stream-json stdin `line` and where the message came from, which the record
/// of it carries when it is written (`message_origin`).
#[derive(Clone, Debug)]
pub(super) struct Deferred {
    pub(super) line: String,
    pub(super) record: RecordOrigin,
    /// The sender's expiry, epoch ms (issue #3894): past it, the message is
    /// dropped at write time with one log line instead of written to the
    /// process — the wait for the process to take a write outlived the time
    /// the message was worth anything. `None` keeps today's behaviour: a
    /// queued message is always written.
    pub(super) expires_at_ms: Option<i64>,
    /// The `[AgentMux]` notes the message carries, with their keys: if the
    /// message is dropped, they are held again for the next one instead of
    /// going with it (issue #3894).
    pub(super) notes: Vec<(String, String)>,
}

impl std::ops::Deref for Deferred {
    type Target = str;
    fn deref(&self) -> &str {
        &self.line
    }
}

#[cfg(test)]
impl From<String> for Deferred {
    /// A test's queued line, from the human.
    fn from(line: String) -> Self {
        Deferred {
            line,
            record: RecordOrigin::new(
                crate::backend::message_origin::MessageOrigin::user(),
            ),
            expires_at_ms: None,
            notes: Vec::new(),
        }
    }
}

/// Which exclusivity claim a queue-drain task runs under — the spawn
/// claim (`spawning_in_progress`, the post-spawn drain) or the retry
/// flush claim (`drain_claim`, issue #2367). The task must release
/// exactly the claim its initiator took, and nothing else.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum QueueDrainClaim {
    SpawnClaim,
    RetryFlush,
}

/// The pane had a turn open, also one the program started itself: what was just written joined it or waits behind it.
pub(super) fn mark_behind(written: &[Deferred], was_active: bool) {
    if was_active {
        written.iter().for_each(|queued| queued.record.origin.copy.own_turn(false));
    }
}

impl PersistentInner {
    /// The person pressed Stop. While the program starts, what waits for that start ends as stopped too.
    pub(super) fn stopped_by_signal(&mut self) {
        if self.spawning_in_progress || !self.sent.has_begun_a_turn() {
            let queued = self.pending_send_messages.iter().filter_map(|m| m.record.as_ref());
            let all = queued.chain(self.deferred_deliveries.iter().map(|d| &d.record));
            all.for_each(|record| record.origin.copy.undelivered(Undelivered::Stopped));
        }
        self.sent.stopped();
    }

    /// A job's interrupt, for its run `run_id`. While the program starts, only that run's message ends as stopped; what
    /// anyone else was queued or written goes back to the hold.
    pub(super) fn stopped_for_job(&mut self, run_id: &str) {
        if !self.spawning_in_progress && self.sent.has_begun_a_turn() {
            return self.sent.stopped();
        }
        let queued = self.pending_send_messages.iter().filter_map(|m| m.record.as_ref());
        let all = queued.chain(self.deferred_deliveries.iter().map(|d| &d.record));
        all.filter(|record| record.origin.copy.job_run().as_deref() == Some(run_id))
            .for_each(|record| record.origin.copy.undelivered(Undelivered::Stopped));
        self.sent.stopped_by_job(run_id);
    }

    /// The job runs whose message waits for this program or is with it.
    pub(super) fn job_runs_in_hand(&self) -> Vec<String> {
        let queued = self.pending_send_messages.iter().filter_map(|m| m.record.as_ref());
        let all = queued.chain(self.deferred_deliveries.iter().map(|d| &d.record));
        all.filter_map(|record| record.origin.copy.job_run()).chain(self.sent.job_runs()).collect()
    }

    /// A person stopped the agent: a job's waiting message ends as stopped, or its run stays open until a later start.
    pub(super) fn end_waiting_jobs(&mut self) {
        let queued = self.pending_send_messages.iter().filter_map(|m| m.record.as_ref());
        let all = queued.chain(self.deferred_deliveries.iter().map(|d| &d.record));
        all.filter(|record| record.origin.copy.job_run().is_some())
            .for_each(|record| record.origin.copy.undelivered(Undelivered::Stopped));
        self.sent.stop_waiting_jobs();
    }

    /// Whether anything waits in the deferred queue. What does, says when it is written (`reactive::queued_copy`).
    pub(super) fn still_queued(&self) -> bool {
        // The newest is what was just added, or was told already.
        self.deferred_deliveries.back().inspect(|newest| newest.record.origin.copy.queued()).is_some()
    }

    /// The first queued message that still counts: one given up, or past its time, while it waited is the hold's from here.
    pub(super) fn next_queued(&mut self) -> Option<QueuedMessage> {
        let over = |m: &QueuedMessage| m.record.as_ref().is_some_and(|r| r.origin.copy.is_over());
        std::iter::from_fn(|| self.pending_send_messages.pop_front()).find(|m| !over(m))
    }

    /// Before a new process takes the place of one: what that one was given and never began with goes in front of the queue, as it
    /// was sent before what waits there. Not after a stop, which ends it. Not again what is queued already: the same message (a
    /// resume that failed is tried again with all it had), or the person's Retry of it.
    pub(super) fn give_unread_again(&mut self) {
        if self.stop_watch.stopped_since_install() {
            return;
        }
        let words = |line: &str, record: &RecordOrigin| typed_words_of_line(line, &record.notes, Some(&record.origin)).or_else(|| text_of_line(line));
        let mut unread: Vec<Unread> = Vec::new();
        self.sent.take_unread(&mut unread, |u| Some(u.clone()));
        let now_ms = agentmux_common::time::now_ms();
        unread.retain(|u| u.expires_at_ms.is_none_or(|at| at > now_ms));
        for queued in &mut self.pending_send_messages {
            // A resume that failed queued it again without saying whose it is, and without that it is not kept as it goes.
            if queued.record.is_none() {
                queued.record = unread.iter().find(|u| u.seq == queued.seq).map(|u| u.record.clone());
            }
            unread.retain(|u| u.seq != queued.seq);
            let Some(record) = queued.record.as_ref().filter(|record| record.resend) else { continue };
            let again = words(&queued.json_str, record);
            if let Some(at) = unread.iter().rposition(|u| words(&u.line, &u.record) == again) {
                unread.remove(at);
            }
        }
        // Once: a message that ends every process that reads it would otherwise come back with every start. A process ended for
        // a restart did not end on its message: what it held neither uses that once up nor is stopped by it.
        if !self.sent.ended_for_restart() {
            unread.retain(|u| self.sent.give_again_once(u.seq));
        }
        for u in unread.into_iter().rev() {
            let again = QueuedMessage { seq: u.seq, json_str: u.line, already_persisted: true, record: Some(u.record) };
            self.pending_send_messages.push_front(again);
        }
    }

    /// The process is ending because it was asked to: what was queued when a stop asked goes with it, and so does the claim it was
    /// started under. What was sent since waits for the next start (a restart ends no queue), and a claim on that start is not
    /// this process's to release.
    pub(super) fn end_queue_with_process(&mut self) {
        let last = self.stop_watch.last_before_stop;
        self.pending_send_messages.retain(|m| m.seq > last);
        if !self.stop_watch.next_start_claimed() {
            self.spawning_in_progress = false;
        }
    }
}

impl QueueDrainClaim {
    /// The drain that began when `starts` starts had been claimed is over, with messages `left` and no process to give them to, or
    /// none. Whether its caller has something to do about those: with `respawns` it starts a process for them and keeps the
    /// claim. Nothing, when a message has claimed the next start or a restart is due: that one delivers them.
    pub(super) fn end(self, inner: &mut PersistentInner, starts: u64, respawns: bool, left: bool) -> bool {
        if self == QueueDrainClaim::SpawnClaim && inner.stop_watch.starts != starts {
            return false;
        }
        let left = left && inner.config_restart_generation.is_none();
        if !(left && respawns) {
            self.release(inner);
        }
        left
    }

    pub(super) fn release(self, inner: &mut PersistentInner) {
        match self {
            QueueDrainClaim::SpawnClaim => inner.spawning_in_progress = false,
            QueueDrainClaim::RetryFlush => inner.drain_claim = false,
        }
    }
}

impl super::PersistentSubprocessController {
    /// [`Controller::interrupt_for_job`](super::super::Controller): marked before the process is ended.
    pub(super) fn stop_for_job(&self, run_id: &str) -> Result<(), String> {
        self.inner.lock().unwrap().stopped_for_job(run_id);
        self.stop_process(true)
    }

    /// [`Controller::end_waiting_jobs`](super::super::Controller): the runs are told before any message ends, so that
    /// what an ending wakes already finds the stop on its run.
    pub(super) fn stop_job_messages(&self, tell: &dyn Fn(&[String])) {
        let held = self.inner.lock().unwrap().job_runs_in_hand();
        tell(&held);
        self.inner.lock().unwrap().end_waiting_jobs();
    }
}
