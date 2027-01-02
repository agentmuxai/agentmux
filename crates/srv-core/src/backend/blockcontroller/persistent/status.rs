// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Runtime status: the `BlockControllerRuntimeStatus` snapshot, its publication
//! to the frontend, the status heartbeat, and turn-activity marking.

use super::*;

impl super::super::resync_steps::LeftStopped for PersistentSubprocessController {
    fn left_stopped(&self) {
        Self::set_status(&mut self.inner.lock().unwrap(), STATUS_DONE);
        self.publish_runtime();
    }
}

impl PersistentSubprocessController {
    /// This generation's process ended because it was asked to (`stop_exit`, written by the kill arm).
    pub(crate) fn exit_was_asked_for(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.stop_exit.is_some_and(|(generation, _)| generation == inner.spawn_generation)
    }

    pub(super) fn set_status(inner: &mut PersistentInner, status: &str) {
        inner.proc_status = status.to_string();
        inner.status_version += 1;
        // The argv belongs to a live process; once it is gone there is nothing
        // to compare a selection against.
        if status != STATUS_RUNNING {
            inner.spawn_runtime = None;
            inner.effective_runtime = None;
        }
    }

    pub(super) fn get_status_snapshot(&self) -> BlockControllerRuntimeStatus {
        let inner = self.inner.lock().unwrap();
        super::super::agent_runtime_status(
            &self.block_id,
            inner.status_version,
            &inner.proc_status,
            inner.proc_exit_code,
            self.health_monitor.is_active_turn(),
        )
        .spawned_at(self.health_monitor.spawned_at_ms())
    }

    pub(super) fn publish_status(&self) {
        if let Some(ref broker) = self.broker {
            let status = self.get_status_snapshot();
            super::super::publish_controller_status(broker, &status);
            // Alongside every status change, so the two cannot disagree about
            // whether a process is running: what it was spawned with, and
            // whether a restart is already on its way.
            publish_runtime_event(&self.inner, broker, &self.block_id);
        }
    }

    /// Announce only what the process runs (or that none does), without
    /// repeating the controller status. For the paths that move the status off
    /// "running" without publishing it themselves (`stop`).
    pub(super) fn publish_runtime(&self) {
        if let Some(ref broker) = self.broker {
            publish_runtime_event(&self.inner, broker, &self.block_id);
        }
    }

    /// Periodic (low-frequency) republish of the current controllerstatus
    /// while a turn is active — a self-healing backstop independent of
    /// `publish_controller_status`'s `persist: 1` (which only helps a
    /// reconnecting subscriber) and the frontend's focus-triggered reconcile
    /// (which only fires on a background→foreground transition). If a single
    /// live push is missed for some other reason (e.g. a throttled/backgrounded
    /// renderer coalescing WS messages) while the window stays foregrounded
    /// and connected the whole time, nothing else corrects it until the turn
    /// actually ends. This shrinks that window from "forever" to at most one
    /// heartbeat interval. `HEARTBEAT_SECS` is well below the frontend's own
    /// `STUCK_THRESHOLD_MS` (45s, diagnostic-only) and `LIVENESS_RECOVERY_MS`
    /// (180s, force-recovery) so a missed push self-heals long before either
    /// of those fire. See REPORT_LOGIN_PERSIST_FAILURE_AND_STUCK_WORKING_2026_07_27.md
    /// §4 item 5. Builds the snapshot with `agent_runtime_status` rather than
    /// `get_status_snapshot`, since the spawned task only holds cloned `Arc`s,
    /// not `&self`.
    ///
    /// A latent duplicate-loop race is an existing, already-accepted
    /// contract (reagent P2 on the PR that introduced this function): if a
    /// turn ends and a new one starts again within one
    /// `HEARTBEAT_SECS` window, the old loop hasn't yet woken up to observe
    /// `is_active_turn() == false` and break, so both the old and new loop
    /// can run concurrently for that window. Harmless — `publish_status`
    /// republishing the same (or a slightly stale) snapshot twice is
    /// idempotent from the frontend's point of view — so this is accepted
    /// rather than fixed, matching the pre-existing pattern.
    pub(super) fn spawn_status_heartbeat(&self) {
        const HEARTBEAT_SECS: u64 = 20;
        self.spawn_status_heartbeat_with_interval(tokio::time::Duration::from_secs(HEARTBEAT_SECS));
    }

    /// Interval parameterized out of `spawn_status_heartbeat` so a test can
    /// drive it with a short interval instead of waiting out `HEARTBEAT_SECS`.
    pub(super) fn spawn_status_heartbeat_with_interval(&self, heartbeat_interval: tokio::time::Duration) {
        let inner = Arc::clone(&self.inner);
        let block_id = self.block_id.clone();
        let broker = self.broker.clone();
        let health_monitor = Arc::clone(&self.health_monitor);
        tokio::spawn(async move {
            let Some(broker) = broker else { return };
            let mut interval = tokio::time::interval(heartbeat_interval);
            interval.tick().await; // first tick is immediate; publish_status() already ran at turn start
            loop {
                interval.tick().await;
                let still_active = health_monitor.is_active_turn();
                let status = {
                    let g = inner.lock().unwrap();
                    super::super::agent_runtime_status(
                        &block_id,
                        g.status_version,
                        &g.proc_status,
                        g.proc_exit_code,
                        still_active,
                    )
                    .spawned_at(health_monitor.spawned_at_ms())
                };
                super::super::publish_controller_status(&broker, &status);
                // Publish the final `turn_active: false` snapshot BEFORE
                // exiting, not just break silently — reagent P1: this
                // heartbeat exists specifically to backstop a missed live
                // turn-end push (the exact stuck-"Working"-forever bug this
                // PR fixes). Breaking without this last publish meant the
                // one case it's most needed for — the terminal push being
                // the one that got dropped — was the one case it didn't
                // help.
                if !still_active {
                    break;
                }
            }
        });
    }

    /// The CLI started a pass by itself and the tracker has marked it active
    /// (`mark_turn_active_from_cli`): publish the flip and keep the status
    /// heartbeat going for it, as for a pass srv started.
    pub(super) fn cli_started_pass(&self) {
        self.spawn_status_heartbeat();
        self.publish_status();
    }

    /// Marks a turn active (re-arming the status heartbeat only if it was
    /// previously idle) and publishes the resulting status flip. Shared by
    /// `send_message` and `retry_after_resume_failure` — both represent "a
    /// user message is about to be delivered," just via different spawn
    /// paths. The heartbeat is re-armed conditionally: a mid-turn steering
    /// send already has one running, so re-spawning on every call would
    /// leak duplicate heartbeat tasks.
    pub(super) fn mark_turn_active_and_publish(&self) {
        let was_active = self.health_monitor.mark_turn_active_for_queued();
        if !was_active {
            self.spawn_status_heartbeat();
        }
        self.publish_status();
    }
}

/// Announce what the process runs, from state the caller already holds locked.
/// `restart_pending` covers both a restart deferred to the end of the turn and
/// one already committed.
pub(super) fn announce_runtime(broker: &crate::backend::mps::Broker, block_id: &str, inner: &PersistentInner) {
    crate::backend::agent_runtime::publish_agent_runtime(
        broker,
        block_id,
        inner.spawn_runtime.as_ref(),
        inner.restart_when_idle || inner.restart_pending,
        inner.effective_runtime.as_ref(),
    );
}

/// [`announce_runtime`], taking the lock itself. EVERY path that moves the
/// status off "running" must call one of the two: the menu judges its
/// selection against the LAST announcement, so a process that ended without
/// one would go on being judged (ReAgent P1 on #4149).
pub(super) fn publish_runtime_event(
    inner: &Mutex<PersistentInner>,
    broker: &crate::backend::mps::Broker,
    block_id: &str,
) {
    announce_runtime(broker, block_id, &inner.lock().unwrap());
}

#[cfg(any(test, feature = "test-support"))]
pub mod lease_hooks;
