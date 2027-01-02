// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Gives a running agent that has a conversation and no usable title one, in its block's `term:ambient_summary`. Otherwise only a
//! person's message makes a title, so an agent driven by messages or tools could go without for as long as it ran
//! (SPEC_AMBIENT_SWARM_SUMMARY_HARDENING_2026_10_02.md §2.1, §5.6, §5.7).
//!
//! Each try is a paid model call, so they are few: only with new output that the digest can read, at most [`MAX_ATTEMPTS`] that
//! complete while the title stays empty, longer waits after each that fails ([`backoff_ticks`]), and one at a time for each
//! block. No conversation, no call. An agent on its own model server or route is left out
//! ([`crate::ambient::cli::recovery_skips`]). The calls have a purpose of their own at the Ambient Model Call gateway, apart from
//! the pane's title request.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::time::interval;

use crate::ambient::digest;
use crate::ambient::tasks::Recovery;
use crate::ambient::title::{store_title, Replace, META_TITLE};
use crate::ambient::validate::is_usable_title;
use crate::backend::blockcontroller::core::broadcast_block_update;
use crate::backend::blockcontroller::{get_block_controller_status, STATUS_RUNNING};
use crate::backend::eventbus::EventBus;
use crate::backend::obj::{self, Block};
use crate::backend::storage::filestore::FileStore;
use crate::backend::storage::store::Store;

use super::get_global_handler;

/// How often to sweep registered agents.
const SWEEP_INTERVAL_SECS: u64 = 20;

/// Completed attempts per block while its title stays empty. Bounded, as the
/// `lys` design bounds its retries (spec section 3, research point 2).
pub(crate) const MAX_ATTEMPTS: u32 = 3;

/// Word budget for a recovered title: within the range the pane's own request
/// uses (5 to 12, by pane width), so a recovered title looks like any other.
const WORD_TARGET: u32 = 8;

/// Per-block state the sweep keeps between ticks.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attempts {
    /// Completed (billed) attempts since the title was last seen non-empty.
    pub count: u32,
    /// The `output` size at the last completed attempt.
    pub last_size: Option<i64>,
    /// Calls that failed in a row, since one last completed.
    pub failures: u32,
    /// The first tick a block whose call failed may be tried again.
    pub retry_at_tick: u64,
}

impl Attempts {
    /// A call failed, and the sweep is at `tick` as it ends: wait longer than after the last failure before the next try. The wait runs from the end of the call, not from the tick that started it, which a call that queued or ran long may be many ticks behind.
    fn failed(&mut self, tick: u64) {
        self.failures += 1;
        self.retry_at_tick = tick + backoff_ticks(self.failures);
    }

    /// A call completed with the output at `size`; returns the attempts used. The failure streak ends.
    fn completed(&mut self, size: i64) -> u32 {
        self.count += 1;
        self.last_size = Some(size);
        self.failures = 0;
        self.retry_at_tick = 0;
        self.count
    }
}

/// How many ticks to wait after `failures` failed calls in a row: three (a minute), doubling, at most 90 (half an hour).
pub(crate) fn backoff_ticks(failures: u32) -> u64 {
    if failures == 0 {
        return 0;
    }
    (3u64 << (failures - 1).min(5)).min(90)
}

/// A call for `block_id` failed: start its wait from the sweep's tick now (`clock`), not from the tick the call was dispatched at.
fn record_failure(attempts: &Mutex<HashMap<String, Attempts>>, block_id: &str, clock: &AtomicU64) {
    let now = clock.load(Ordering::Relaxed);
    attempts.lock().unwrap().entry(block_id.to_string()).or_default().failed(now);
}

/// Why a block is not attempted at `tick`, or `None` to attempt it. Pure, so the
/// cost rules are testable without a model, a store or a clock.
pub(crate) fn skip_reason(has_title: bool, attempts: Attempts, output_size: i64, tick: u64) -> Option<&'static str> {
    if has_title {
        return Some("has a title");
    }
    if attempts.count >= MAX_ATTEMPTS {
        return Some("attempts exhausted");
    }
    if tick < attempts.retry_at_tick {
        return Some("backing off after a failed call");
    }
    if attempts.last_size == Some(output_size) {
        return Some("no new output");
    }
    None
}

/// Run the recovery sweep. Never returns.
pub async fn run_agent_summary_loop(mstore: Arc<Store>, filestore: Arc<FileStore>, event_bus: Arc<EventBus>) {
    let mut ticker = interval(Duration::from_secs(SWEEP_INTERVAL_SECS));
    let attempts: Arc<Mutex<HashMap<String, Attempts>>> = Arc::new(Mutex::new(HashMap::new()));
    // One call per block at a time: a slow call (up to the CLI timeout) must not
    // be dispatched again by the next tick. Every insert has a matching remove.
    let in_flight: Arc<Mutex<HashSet<String>>> = Arc::new(Mutex::new(HashSet::new()));
    // The sweep count: the gateway's generation only has to increase per (block, purpose), and a call that ends later reads it to start its failure wait.
    let clock = Arc::new(AtomicU64::new(0));

    loop {
        ticker.tick().await;
        let tick = clock.fetch_add(1, Ordering::Relaxed) + 1;

        let agents = get_global_handler().list_agents();
        let registered: HashSet<String> = agents.iter().map(|a| a.block_id.clone()).collect();
        attempts.lock().unwrap().retain(|block_id, _| registered.contains(block_id));

        for agent in agents {
            let block_id = agent.block_id.clone();

            let Some(status) = get_block_controller_status(&block_id) else {
                continue;
            };
            if status.shellprocstatus != STATUS_RUNNING || !status.is_agent_pane {
                continue;
            }
            let Ok(Some(block)) = mstore.get::<Block>(&block_id) else {
                continue;
            };
            let has_title = is_usable_title(&obj::meta_get_string(&block.meta, META_TITLE, ""));
            if has_title {
                // A title exists: the budget starts over if it is ever lost.
                attempts.lock().unwrap().remove(&block_id);
                continue;
            }
            // None for an agent on a model server of its own (no ambient call is made) or on a model route: nothing to try, nothing to count as failed.
            let readable = digest::reads_output_format(&obj::meta_get_string(&block.meta, "agentOutputFormat", ""));
            if !readable || crate::ambient::cli::recovery_skips(&block.meta) {
                continue;
            }
            // The agent's own zone when it has content (the copy the pane reads),
            // else the block's: the size is the "changed since" gate.
            let Some((output_size, _)) =
                crate::backend::transcript::source::TranscriptSource::resolve(&filestore, &mstore, &block_id).stat()
            else {
                continue;
            };
            let state = attempts.lock().unwrap().get(&block_id).copied().unwrap_or_default();
            if skip_reason(false, state, output_size, tick).is_some() {
                continue;
            }
            if !in_flight.lock().unwrap().insert(block_id.clone()) {
                continue;
            }

            let mstore = mstore.clone();
            let filestore = filestore.clone();
            let event_bus = event_bus.clone();
            let (attempts, in_flight, clock) = (attempts.clone(), in_flight.clone(), clock.clone());

            tokio::spawn(async move {
                let result =
                    crate::ambient::tasks::generate_recovered_title(&mstore, &filestore, &block_id, tick, WORD_TARGET)
                        .await;
                in_flight.lock().unwrap().remove(&block_id);

                // `NotRun`: nothing ran (no conversation in the digest, no CLI path, superseded): not an
                // attempt, and a later tick may try again. `Failed`: the block waits before its next try.
                let generated = match result {
                    Recovery::NotRun => return,
                    Recovery::Failed => return record_failure(&attempts, &block_id, &clock),
                    Recovery::Done(generated) => generated,
                };
                let attempt = attempts.lock().unwrap().entry(block_id.clone()).or_default().completed(output_size);

                let Some(title) = generated.text else {
                    tracing::info!(
                        block_id = %block_id,
                        attempt,
                        max = MAX_ATTEMPTS,
                        "ambient: title recovery produced nothing usable (abstained or rejected)"
                    );
                    return;
                };
                // The pane's own request can win the race; it is the better source.
                match store_title(&mstore, &block_id, &title, Replace::IfEmpty, None, || true) {
                    Ok(true) => {
                        tracing::info!(block_id = %block_id, attempt, title = %title, "ambient: recovered a missing session title");
                        broadcast_block_update(&mstore, &event_bus, &block_id);
                    }
                    Ok(false) => {
                        tracing::debug!(block_id = %block_id, "ambient: a title appeared while recovery ran; kept it");
                    }
                    Err(e) => {
                        tracing::warn!(block_id = %block_id, error = %e, "ambient: could not store a recovered title");
                    }
                }
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tried(count: u32, last_size: i64) -> Attempts {
        Attempts { count, last_size: Some(last_size), ..Attempts::default() }
    }

    #[test]
    fn an_agent_with_a_title_costs_nothing() {
        assert_eq!(skip_reason(true, Attempts::default(), 100, 1), Some("has a title"));
    }

    #[test]
    fn an_untitled_agent_is_tried_once_per_growth_of_its_output() {
        assert_eq!(skip_reason(false, Attempts::default(), 100, 1), None, "first try");
        assert_eq!(skip_reason(false, tried(1, 100), 100, 1), Some("no new output"));
        assert_eq!(skip_reason(false, tried(1, 100), 250, 1), None, "new output, try again");
    }

    #[test]
    fn attempts_are_bounded_while_the_title_stays_empty() {
        assert_eq!(skip_reason(false, tried(MAX_ATTEMPTS - 1, 1), 2, 1), None);
        assert_eq!(skip_reason(false, tried(MAX_ATTEMPTS, 1), 2, 1), Some("attempts exhausted"));
    }

    #[test]
    fn a_failed_call_waits_longer_each_time_up_to_half_an_hour() {
        let waits: Vec<u64> = (0..9).map(backoff_ticks).collect();
        assert_eq!(waits, vec![0, 3, 6, 12, 24, 48, 90, 90, 90]);
        assert_eq!(backoff_ticks(u32::MAX), 90, "a long streak does not overflow");
    }

    #[test]
    fn a_block_whose_call_failed_is_not_tried_again_until_its_wait_is_over() {
        let failed = Attempts { failures: 1, retry_at_tick: 10 + backoff_ticks(1), ..Attempts::default() };
        assert_eq!(skip_reason(false, failed, 100, 11), Some("backing off after a failed call"));
        assert_eq!(skip_reason(false, failed, 100, 12), Some("backing off after a failed call"));
        assert_eq!(skip_reason(false, failed, 100, 13), None, "three ticks (a minute) later");
        // New output does not shorten the wait: it was the CLI that failed, not the conversation.
        assert_eq!(skip_reason(false, failed, 9_999, 11), Some("backing off after a failed call"));
    }

    #[test]
    fn the_wait_starts_when_the_failed_call_ends_not_when_it_was_dispatched() {
        let attempts = Mutex::new(HashMap::new());
        // Dispatched at tick 10; it queued and ran for four ticks, and fails at tick 14.
        let clock = AtomicU64::new(10);
        clock.store(14, Ordering::Relaxed);
        record_failure(&attempts, "b", &clock);
        let state = attempts.lock().unwrap().get("b").copied().unwrap();
        assert_eq!(state.failures, 1);
        assert_eq!(state.retry_at_tick, 14 + backoff_ticks(1));
        // The next sweep after the failure is no retry; the full first wait still applies.
        assert_eq!(skip_reason(false, state, 100, 15), Some("backing off after a failed call"));
        assert_eq!(skip_reason(false, state, 100, 16), Some("backing off after a failed call"));
        assert_eq!(skip_reason(false, state, 100, 17), None);
        // A second failure in a row waits longer, again from its own end.
        clock.store(30, Ordering::Relaxed);
        record_failure(&attempts, "b", &clock);
        assert_eq!(attempts.lock().unwrap().get("b").unwrap().retry_at_tick, 30 + backoff_ticks(2));
    }
}
