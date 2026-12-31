// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Ends the `db_background_tasks` rows that nothing is left to end
//! (`docs/specs/SPEC_BACKGROUND_TASK_STRUCTURED_FEED_AND_SWARM_OWNERSHIP_2026_09_27.md` §5, the liveness sweep;
//! `docs/retro/retro-agent-pane-progress-flicker-and-orphaned-background-tasks-2026-09-30.md` §5, fixes 4 and 5).
//!
//! A row ends from the CLI's own task feed (`background_task_feed`) or from the renderer's `<task-notification>`.
//! Neither speaks when the CLI dies mid-task, or drops a task without ending it from a feed that no longer holds a
//! record of it (a row older than this srv). Two cases remain, and a pass over the still-`running` rows settles both:
//!
//! - A row with a pid whose process is gone. The pid is checked against the row's start, so a pid the OS has since
//!   given to another program does not keep it alive (`pid_alive_since`). A task that really still runs keeps its pid,
//!   so a long `task dev` stays.
//! - A row with no pid that nothing has seen for [`ORPHAN_AFTER_MS`]. It can't be checked; it only has the CLI's word,
//!   and the word stopped. The dock reads such a row as unknown after two hours; this ends it after a day.
//!
//! Both end as `stopped` and only while still `running` (`background_task_end_if_running`), so a real outcome that
//! arrives during the pass stands. Pids here are the host's: a container pane's pid, from its own pid namespace, is
//! filed apart (`container_tool_chunk`) and checked inside its container (`background_task_container_sweep`).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use super::background_task_container_sweep::{sweep as container_sweep, ContainerProbe};
use super::background_task_feed::publish_background_task_updated;
use super::background_work::{has_wrapper, tree_members};
use super::mps::Broker;
use super::process_tracker::{registry, TrackedProcess, TrackingConfidence};
use super::reactive::registry::pid_alive_since;
use super::storage::background_tasks::{BackgroundTask, BackgroundTaskStatus};
use super::storage::store::Store;

/// How long after srv starts the first pass runs: rows left by the last run are cleared early, with the rest of the
/// start-up work out of the way.
const FIRST_AFTER: Duration = Duration::from_secs(30);
/// Between passes. A dead task's row reading running for a few more minutes costs nothing.
const EVERY: Duration = Duration::from_secs(5 * 60);
/// A `running` row with no pid is ended when it was last seen this long ago.
pub const ORPHAN_AFTER_MS: i64 = 24 * 60 * 60 * 1000;
/// How long [`after_a_stop`] waits for a process that was just ended to be gone, and how often it looks.
const GONE_WITHIN: Duration = Duration::from_secs(1);
const LOOK_EVERY: Duration = Duration::from_millis(50);
/// By pane: when its agent was last asked for a stop that ended its background work too ([`background_work_ended`]).
static ENDED_WITH_THE_AGENT: parking_lot::Mutex<BTreeMap<String, i64>> = parking_lot::Mutex::new(BTreeMap::new());

/// When `task`, still `running`, ended as far as anyone can tell, or `None` if it may still be running.
/// `alive(pid, started_at_ms)` is whether that process, started before the row, is still there.
fn ended_at(task: &BackgroundTask, now_ms: i64, alive: &impl Fn(u32, u64) -> bool) -> Option<i64> {
    match task.pid {
        Some(pid) => {
            // A pid that doesn't fit, or is not one, can't be looked up: leave the row to the other paths.
            let pid = u32::try_from(pid).ok().filter(|p| *p > 0)?;
            (!alive(pid, u64::try_from(task.started_at_ms).unwrap_or(0))).then_some(now_ms)
        }
        None => (now_ms.saturating_sub(task.last_seen_ms) > ORPHAN_AFTER_MS).then_some(task.last_seen_ms),
    }
}

/// One pass: end every `running` row that [`ended_at`] says is over. Returns the blocks whose rows changed.
fn sweep(store: &Store, now_ms: i64, alive: &impl Fn(u32, u64) -> bool) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    let running = match store.background_task_list_running() {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(target: "background_tasks", error = %e, "liveness sweep: could not list the running tasks");
            return changed;
        }
    };
    for task in running {
        let Some(at) = ended_at(&task, now_ms, alive) else { continue };
        if end(store, &task, at) {
            changed.insert(task.block_id);
        }
    }
    changed
}

/// End the row of `task` as stopped, unless it has ended by now. Returns whether it did.
fn end(store: &Store, task: &BackgroundTask, at: i64) -> bool {
    match store.background_task_end_if_running(&task.id, BackgroundTaskStatus::Stopped, at) {
        Ok(ended) => {
            if ended {
                tracing::info!(target: "background_tasks", block_id = %task.block_id, node_id = %task.id, pid = ?task.pid,
                    "liveness sweep: a background task nothing reports on any more is stopped");
            }
            ended
        }
        Err(e) => {
            tracing::warn!(target: "background_tasks", node_id = %task.id, error = %e, "liveness sweep: could not end a task");
            false
        }
    }
}

/// The agent in `block_id` is stopped, by a stop that was asked for at `asked_at_ms` and ends its background work too. What
/// its CLI said last may not be read yet: a call that is recorded from it later has ended as well
/// ([`ended_with_its_cli`]). Call it before the time is taken that [`after_a_stop`] is given, so that no row is made
/// between the two.
pub fn background_work_ended(block_id: &str, asked_at_ms: i64) {
    ENDED_WITH_THE_AGENT.lock().insert(block_id.to_string(), asked_at_ms);
}

/// Whether the background work of the CLI that started in `block_id` at `started_at_ms` was ended with it. Never so for a
/// CLI that was started after the stop was asked for.
pub fn ended_with_its_cli(block_id: &str, started_at_ms: i64) -> bool {
    ENDED_WITH_THE_AGENT.lock().get(block_id).is_some_and(|asked_at_ms| started_at_ms < *asked_at_ms)
}

/// Whether a call in `block_id` that ran from `started_at_ms` to `ended_at_ms` was ended by a stop: it ran when a stop was
/// asked for that ends the agent's background work too.
pub(crate) fn ended_by_a_stop(block_id: &str, started_at_ms: i64, ended_at_ms: i64) -> bool {
    ENDED_WITH_THE_AGENT.lock().get(block_id).is_some_and(|asked_at_ms| (started_at_ms..ended_at_ms).contains(asked_at_ms))
}

/// The agent in `block_id` was stopped at `stopped_at_ms` and its background work ended with it: ends the rows of what is
/// gone now, so its pane does not list them until the next pass. A row that began later is a new CLI's. A row without a pid
/// (the call was moved to the background, or ended before it could say its pid) can't be checked, and ends if `all_ended`:
/// everything the agent had started was ended, wherever it ran. BLOCKING.
pub fn after_a_stop(store: &Store, broker: &Broker, block_id: &str, stopped_at_ms: i64, all_ended: bool) {
    if sweep_stopped(store, block_id, stopped_at_ms, all_ended, GONE_WITHIN, &pid_alive_since) {
        publish_background_task_updated(broker, block_id);
    }
}

/// Ends the rows of `block_id` from before `stopped_at_ms` whose process is gone, and waits up to `patience` for those
/// that still are to go. Those without a pid end if `all_ended`. Returns whether one changed.
fn sweep_stopped(store: &Store, block_id: &str, stopped_at_ms: i64, all_ended: bool, patience: Duration, alive: &impl Fn(u32, u64) -> bool) -> bool {
    let until = Instant::now() + patience;
    let mut changed = false;
    loop {
        let rows = match store.background_task_list_for_block(block_id) {
            Ok(rows) => rows,
            Err(e) => {
                tracing::warn!(target: "background_tasks", block_id, error = %e, "after a stop: could not list the pane's tasks");
                return changed;
            }
        };
        let mut still_there = false;
        for task in rows {
            if task.status != BackgroundTaskStatus::Running || task.started_at_ms > stopped_at_ms {
                continue;
            }
            let now_ms = agentmux_common::time::now_ms();
            if task.pid.is_none() {
                changed |= all_ended && end(store, &task, now_ms);
                continue;
            }
            match ended_at(&task, now_ms, alive) {
                Some(at) => changed |= end(store, &task, at),
                None => still_there = true,
            }
        }
        if !still_there || Instant::now() >= until {
            return changed;
        }
        std::thread::sleep(LOOK_EVERY);
    }
}

/// The CLI in `block_id` was started again and has lost sight of the call `id`: ends its row if the call is over, and leaves
/// it when it still runs. Returns whether it ended. BLOCKING.
pub(crate) fn ended_out_of_sight(store: &Store, block_id: &str, id: &str, now_ms: i64) -> bool {
    lost_sight(store, block_id, id, now_ms, &pid_alive_since, || {
        let tracked = registry::global().filter(|r| r.confidence_of(block_id) != TrackingConfidence::None)?;
        Some(tracked.list_block(block_id))
    })
}

/// [`ended_out_of_sight`], with what the agent has started as `members`, `None` when that can't be looked up. A call
/// without a pid runs while there is a command of the agent's that is no other call's.
fn lost_sight(store: &Store, block_id: &str, id: &str, now_ms: i64, alive: &impl Fn(u32, u64) -> bool, members: impl FnOnce() -> Option<Vec<TrackedProcess>>) -> bool {
    let mut rows = store.background_task_list_for_block(block_id).unwrap_or_default();
    rows.retain(|t| t.status == BackgroundTaskStatus::Running);
    let Some(task) = rows.iter().find(|t| t.id == id) else { return false };
    let over = if task.pid.is_some() {
        ended_at(task, now_ms, alive).is_some()
    } else {
        let of_another = |p: &TrackedProcess| rows.iter().any(|t| t.pid == Some(i64::from(p.pid)));
        members().is_some_and(|all| !tree_members(&all).iter().any(|tree| has_wrapper(tree) && !tree.iter().any(|p| of_another(p))))
    };
    over && end(store, task, now_ms)
}

/// How long a container's report of a call's process id and description is kept: far longer than a task that
/// is still worth checking, short enough that the table does not grow with every Bash call.
const CONTAINER_REPORT_KEPT_MS: i64 = 7 * 24 * 60 * 60 * 1000;

/// Starts the sweep: a first pass soon after srv starts, then every [`EVERY`]. `containers` checks a container
/// pane's rows inside its container (`background_task_container_sweep`); with none, they are left to the
/// restart path and the day's wait.
pub fn start(store: Arc<Store>, broker: Arc<Broker>, containers: Option<Arc<dyn ContainerProbe>>) {
    tokio::spawn(async move {
        tokio::time::sleep(FIRST_AFTER).await;
        let mut tick = tokio::time::interval(EVERY);
        loop {
            tick.tick().await;
            let host = Arc::clone(&store);
            // The store and the process table are blocking reads.
            let mut changed = tokio::task::spawn_blocking(move || sweep(&host, agentmux_common::time::now_ms(), &pid_alive_since)).await.unwrap_or_default();
            if let Some(probe) = &containers {
                changed.extend(sweep_containers(&store, probe.as_ref()).await);
            }
            for block_id in changed {
                publish_background_task_updated(&broker, &block_id);
            }
        }
    });
}

/// One container pass, then forget what containers reported long ago.
async fn sweep_containers(store: &Arc<Store>, probe: &dyn ContainerProbe) -> BTreeSet<String> {
    let now_ms = agentmux_common::time::now_ms();
    let changed = container_sweep(store, now_ms, probe).await;
    let store = Arc::clone(store);
    let _ = tokio::task::spawn_blocking(move || store.background_container_calls_prune(now_ms - CONTAINER_REPORT_KEPT_MS)).await;
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    const NOW: i64 = 10 * ORPHAN_AFTER_MS;

    fn store() -> Store {
        Store::open(std::path::Path::new(":memory:")).unwrap()
    }

    fn row(store: &Store, id: &str, block: &str, started: i64, seen: i64, pid: Option<i64>) {
        store.background_task_observe(id, block, "task dev", started, seen).unwrap();
        if let Some(pid) = pid {
            store.background_task_set_pid(id, pid).unwrap();
        }
    }

    fn status(store: &Store, id: &str) -> (BackgroundTaskStatus, Option<i64>) {
        let t = store.background_task_get(id).unwrap().unwrap();
        (t.status, t.ended_at_ms)
    }

    #[test]
    fn a_task_whose_process_is_gone_is_stopped_and_one_still_there_stays() {
        let s = store();
        row(&s, "dead", "b1", NOW - 5000, NOW - 1000, Some(111));
        row(&s, "live", "b2", NOW - 5000, NOW - 1000, Some(222));
        let changed = sweep(&s, NOW, &|pid, _| pid == 222);
        assert_eq!(changed.into_iter().collect::<Vec<_>>(), vec!["b1".to_string()]);
        assert_eq!(status(&s, "dead"), (BackgroundTaskStatus::Stopped, Some(NOW)));
        assert_eq!(status(&s, "live"), (BackgroundTaskStatus::Running, None));
    }

    #[test]
    fn the_pid_is_checked_against_when_the_row_started() {
        let s = store();
        row(&s, "t", "b1", NOW - 5000, NOW - 1000, Some(111));
        let seen = std::cell::Cell::new(None);
        sweep(&s, NOW, &|pid, started| {
            seen.set(Some((pid, started)));
            true
        });
        assert_eq!(seen.get(), Some((111, (NOW - 5000) as u64)));
    }

    #[test]
    fn a_row_with_no_pid_is_left_for_a_day_and_then_ended_at_its_last_sighting() {
        let s = store();
        row(&s, "recent", "b1", NOW - 3 * 60 * 60 * 1000, NOW - ORPHAN_AFTER_MS, None);
        row(&s, "orphan", "b2", NOW - 3 * ORPHAN_AFTER_MS, NOW - ORPHAN_AFTER_MS - 1, None);
        let changed = sweep(&s, NOW, &|_, _| panic!("no pid to look up"));
        assert_eq!(changed.into_iter().collect::<Vec<_>>(), vec!["b2".to_string()]);
        assert_eq!(status(&s, "recent").0, BackgroundTaskStatus::Running);
        assert_eq!(status(&s, "orphan"), (BackgroundTaskStatus::Stopped, Some(NOW - ORPHAN_AFTER_MS - 1)));
    }

    #[test]
    fn a_row_that_already_ended_is_not_touched() {
        let s = store();
        row(&s, "done", "b1", NOW - 5000, NOW - 1000, Some(111));
        s.background_task_complete("done", BackgroundTaskStatus::Done, NOW - 500).unwrap();
        assert!(sweep(&s, NOW, &|_, _| false).is_empty());
        assert_eq!(status(&s, "done"), (BackgroundTaskStatus::Done, Some(NOW - 500)));
    }

    #[test]
    fn a_pid_that_cannot_be_looked_up_leaves_the_row_alone() {
        let s = store();
        row(&s, "zero", "b1", NOW - 5000, NOW - 1000, Some(0));
        row(&s, "huge", "b1", NOW - 5000, NOW - 1000, Some(i64::from(u32::MAX) + 1));
        assert!(sweep(&s, NOW, &|_, _| false).is_empty());
    }

    #[test]
    fn a_stop_ends_the_rows_of_what_it_ended_in_its_own_pane() {
        let s = store();
        row(&s, "ended", "b1", NOW - 5000, NOW - 1000, Some(1));
        row(&s, "no-pid", "b1", NOW - 5000, NOW - 1000, None);
        row(&s, "newer", "b1", NOW + 1, NOW + 1, Some(2));
        row(&s, "elsewhere", "b2", NOW - 5000, NOW - 1000, Some(3));
        assert!(sweep_stopped(&s, "b1", NOW, false, Duration::ZERO, &|_, _| false));
        assert_eq!(status(&s, "ended").0, BackgroundTaskStatus::Stopped);
        for id in ["no-pid", "newer", "elsewhere"] {
            assert_eq!(status(&s, id), (BackgroundTaskStatus::Running, None), "{id}");
        }
        assert!(!sweep_stopped(&s, "b1", NOW, false, Duration::ZERO, &|_, _| false), "nothing is left to end");
    }

    /// A call that was moved to the background never says its pid, and one the stop came upon as it began had no time to.
    #[test]
    fn a_stop_that_ended_everything_ends_the_rows_without_a_pid_too() {
        let s = store();
        row(&s, "no-pid", "b1", NOW, NOW, None);
        row(&s, "newer", "b1", NOW + 1, NOW + 1, None);
        row(&s, "elsewhere", "b2", NOW - 5000, NOW - 1000, None);
        assert!(sweep_stopped(&s, "b1", NOW, true, Duration::ZERO, &|_, _| panic!("no pid to look up")));
        assert_eq!(status(&s, "no-pid").0, BackgroundTaskStatus::Stopped);
        for id in ["newer", "elsewhere"] {
            assert_eq!(status(&s, id), (BackgroundTaskStatus::Running, None), "{id}");
        }
    }

    #[test]
    fn only_a_cli_from_before_the_stop_had_its_background_work_ended() {
        background_work_ended("ended-with-its-cli", 2_000);
        assert!(ended_with_its_cli("ended-with-its-cli", 1_999));
        assert!(!ended_with_its_cli("ended-with-its-cli", 2_000), "it may be a new one");
        assert!(!ended_with_its_cli("another-pane", 1_999));
    }

    #[test]
    fn a_stop_waits_for_a_process_that_is_about_to_go_but_not_for_long_for_one_that_stays() {
        let s = store();
        row(&s, "going", "b1", NOW - 5000, NOW - 1000, Some(1));
        row(&s, "staying", "b1", NOW - 5000, NOW - 1000, Some(2));
        let looks = std::cell::Cell::new(0);
        let alive = |pid, _| {
            looks.set(looks.get() + 1);
            pid == 2 || looks.get() < 3
        };
        assert!(sweep_stopped(&s, "b1", NOW, true, LOOK_EVERY * 4, &alive));
        assert_eq!(status(&s, "going").0, BackgroundTaskStatus::Stopped);
        assert_eq!(status(&s, "staying"), (BackgroundTaskStatus::Running, None));
    }

    fn process(pid: u32, parent: u32, exe: &str) -> TrackedProcess {
        TrackedProcess { pid, command: String::new(), rss_bytes: 0, started_at_ms: 0, parent_pid: Some(parent), exe: exe.into() }
    }

    /// A call that was moved to the background has no pid: it runs while a command of the agent's runs that is no other call's.
    #[test]
    fn a_call_without_a_pid_that_the_cli_lost_sight_of_ends_only_when_no_command_is_left_for_it() {
        let declared = [process(10, 1, "agentmux-bashwrap"), process(11, 10, "bash")];
        let moved = [process(20, 1, "agentmux-bashwrap"), process(21, 20, "bash")];
        let left_behind = [process(30, 1, "node")];
        let ends = |members: Option<Vec<TrackedProcess>>| {
            let s = store();
            row(&s, "declared", "b1", NOW - 5000, NOW - 1000, Some(10));
            row(&s, "moved", "b1", NOW - 5000, NOW - 1000, None);
            let ended = lost_sight(&s, "b1", "moved", NOW, &|_, _| true, || members);
            assert_eq!(ended, status(&s, "moved").0 == BackgroundTaskStatus::Stopped);
            ended
        };
        assert!(!ends(Some([&declared[..], &moved[..]].concat())));
        assert!(ends(Some([&declared[..], &left_behind[..]].concat())), "the declared call's command is not the moved one's");
        assert!(ends(Some(Vec::new())));
        assert!(!ends(None), "nothing can be looked at");
    }

    #[test]
    fn a_block_with_several_ended_rows_is_reported_once() {
        let s = store();
        row(&s, "a", "b1", NOW - 5000, NOW - 1000, Some(1));
        row(&s, "b", "b1", NOW - 5000, NOW - 1000, Some(2));
        assert_eq!(sweep(&s, NOW, &|_, _| false).len(), 1);
    }
}
