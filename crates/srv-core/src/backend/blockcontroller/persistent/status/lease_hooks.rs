// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the tests of the layer above (`server::agent_move_here`) need from a persistent pane: to
//! make it hold an agent's lease and to see how it is asked to stop. A child of the controller's
//! module tree, so it reaches the controller's private state without widening it.

use super::super::*;

/// The stop request a pane given a lease by `hold_lease_for_test` receives.
pub struct StopRequest(tokio::sync::oneshot::Receiver<KillRequest>);

impl StopRequest {
    /// Waits for the request; whether it was a graceful stop (stdin closed, then a deadline) and not a kill.
    pub async fn was_graceful(self) -> bool {
        matches!(self.0.await, Ok(KillRequest::Graceful(_)))
    }
}

impl PersistentSubprocessController {
    /// For the tests of the layer above (`server::agent_move_here`): make this pane hold `held` as if
    /// its process were running, and hand back what its stop request will say.
    pub fn hold_lease_for_test(&self, held: crate::backend::agent_admission::HeldAgentLease) -> StopRequest {
        let (kill_tx, kill_rx) = tokio::sync::oneshot::channel::<KillRequest>();
        let mut g = self.inner.lock().unwrap();
        g.agent_lease = Some(Arc::new(held));
        g.kill_tx = Some(kill_tx);
        StopRequest(kill_rx)
    }

    /// This pane's real process holds `held`. One started for an agent without a row carries no agent id and takes none.
    pub fn give_lease_for_test(&self, held: crate::backend::agent_admission::HeldAgentLease) {
        self.inner.lock().unwrap().agent_lease = Some(Arc::new(held));
    }

    /// The process this pane stood for has exited: its lease is dropped, and its queue is cleared, as a stop clears it.
    pub fn drop_lease_for_test(&self) {
        let mut inner = self.inner.lock().unwrap();
        inner.agent_lease = None;
        inner.pending_send_messages.clear();
    }

    /// `message`, sent by the person while this pane's process was starting: it waits in the queue.
    pub fn queue_for_test(&self, message: &str) {
        let mut inner = self.inner.lock().unwrap();
        let seq = inner.take_next_message_seq();
        let record = RecordOrigin::new(MessageOrigin::user());
        inner.pending_send_messages.push_back(QueuedMessage::fresh(seq, Self::encode_user_message(message), record));
    }

    /// `message` from another agent, with a note of srv's behind it, while this pane's process can't take a write: it is deferred.
    pub fn defer_for_test(&self, message: &str, from: &str, note: &str) {
        let line = Self::encode_user_message(&format!("{message}\n\n{note}"));
        let record = RecordOrigin { notes: vec![note.to_string()], ..RecordOrigin::new(MessageOrigin::from_sender(from)) };
        let deferred = Deferred { line, record, expires_at_ms: None, notes: vec![("a-key".to_string(), note.to_string())] };
        self.inner.lock().unwrap().deferred_deliveries.push_back(deferred);
    }

    /// For the tests of the layer above (`server::http_viewer_input`): make this pane's process take messages, as a
    /// running one does. The lines written to its stdin arrive on the receiver, which the test keeps.
    pub fn take_stdin_for_test(&self) -> mpsc::Receiver<String> {
        let (tx, rx) = mpsc::channel::<String>(64);
        self.inner.lock().unwrap().stdin_tx = Some(tx);
        rx
    }

    /// For the tests of the note to a lead (`leader_waiting`): this pane's process is starting (`true`), so a message waits in the
    /// queue, or it has started.
    pub fn starting_for_test(&self, starting: bool) {
        self.inner.lock().unwrap().spawning_in_progress = starting;
    }
}
