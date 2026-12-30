// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Claude CLI's own structured task feed → `db_background_tasks`.
//!
//! The CLI reports every task it runs on the agent's stdout as `system` lines:
//!
//! - `task_started` — `task_id`, `tool_use_id`, `description`, `task_type`
//!   (`local_bash`, `local_agent`, `local_workflow`), `is_backgrounded`, and
//!   `owned_by_subagent` when a subagent launched it.
//! - `task_updated` — `task_id` plus a `patch`: `{is_backgrounded: true}` when a
//!   running command is moved to the background, `{status, end_time}` when it
//!   ends (`completed`, `failed`, `killed`).
//! - `task_notification` — `task_id`, `tool_use_id`, final `status`
//!   (`completed`, `failed`, `stopped`) and a `summary`. With the `reason` `unfinished_at_resume` it is no
//!   end: a CLI that was started again says it of every call the one before it had not seen end.
//!
//! These arrive on the PARENT agent's stream even for tasks a subagent owns.
//! Before this module nothing read them: the registry learned about a
//! background task only from the renderer spotting the "Command running in
//! background with ID:" result text, and learned it had ended only from a
//! `<task-notification>` user message in the same pane. A subagent's task gets
//! the first but never the second, so its row stayed `running` forever; a
//! top-level task's result now carries empty `stdout` plus a structured
//! `backgroundTaskId`, so the text match missed it entirely. See
//! docs/specs/SPEC_BACKGROUND_TASK_STRUCTURED_FEED_AND_SWARM_OWNERSHIP_2026_09_27.md.
//!
//! Scope: backgrounded `local_bash` tasks only, which is what the registry has
//! always held. Subagents (`local_agent`) are Swarm's subagent watcher's job.
//! The renderer's existing observe/complete pushes still run; every write here
//! is the same idempotent `background_task_observe`/`background_task_complete`
//! call, so whichever arrives first wins and the other is a no-op or a refresh.

use std::collections::HashMap;

use serde_json::Value;

use super::mps::Broker;
use super::storage::background_tasks::BackgroundTaskStatus;
use super::storage::store::Store;

/// One task-feed line, reduced to what the registry needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TaskFeedEvent {
    /// A shell task started. `backgrounded` is false for an ordinary
    /// foreground Bash call, which can still be backgrounded later.
    Started {
        task_id: String,
        tool_use_id: String,
        label: String,
        backgrounded: bool,
    },
    /// A running task was moved to the background.
    Backgrounded { task_id: String },
    /// A task ended. `tool_use_id` is absent on `task_updated` lines, which
    /// carry only the `task_id`.
    Ended {
        task_id: String,
        tool_use_id: Option<String>,
        status: BackgroundTaskStatus,
    },
    /// The CLI was started again and does not know what became of a call of the one before it, which may still run.
    LostSight { tool_use_id: String },
    /// `background_tasks_changed`: the CLI's full list of live tasks.
    Snapshot { live: Vec<String> },
    /// A turn boundary (`result`, or a new session segment's `init`), where
    /// tasks that left the snapshot without an end event are settled.
    Boundary,
}

fn str_field<'a>(v: &'a Value, key: &str) -> Option<&'a str> {
    v.get(key).and_then(Value::as_str).filter(|s| !s.is_empty())
}

/// Terminal statuses as the CLI spells them. Anything unrecognised ends the
/// task as `stopped` rather than leaving it `running` — the same lenient rule
/// the renderer's `parseTaskNotification` applies.
fn terminal_status(s: &str) -> BackgroundTaskStatus {
    match s {
        "completed" => BackgroundTaskStatus::Done,
        "failed" => BackgroundTaskStatus::Error,
        _ => BackgroundTaskStatus::Stopped,
    }
}

/// Pure parse of one stdout line. `None` for anything that isn't a task-feed
/// line about a shell task.
pub(crate) fn parse(line: &Value) -> Option<TaskFeedEvent> {
    match str_field(line, "type")? {
        "system" => {}
        "result" => return Some(TaskFeedEvent::Boundary),
        _ => return None,
    }
    match str_field(line, "subtype")? {
        "init" => return Some(TaskFeedEvent::Boundary),
        "background_tasks_changed" => {
            let live = line
                .get("tasks")
                .and_then(Value::as_array)?
                .iter()
                .filter_map(|t| str_field(t, "task_id").map(str::to_string))
                .collect();
            return Some(TaskFeedEvent::Snapshot { live });
        }
        _ => {}
    }
    let task_id = str_field(line, "task_id")?.to_string();
    match str_field(line, "subtype")? {
        "task_started" => {
            if str_field(line, "task_type")? != "local_bash" {
                return None;
            }
            let tool_use_id = str_field(line, "tool_use_id")?.to_string();
            let label = str_field(line, "description").unwrap_or("Bash").to_string();
            let backgrounded = line
                .get("is_backgrounded")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            Some(TaskFeedEvent::Started {
                task_id,
                tool_use_id,
                label,
                backgrounded,
            })
        }
        "task_updated" => {
            let patch = line.get("patch")?;
            if let Some(status) = str_field(patch, "status") {
                if matches!(status, "completed" | "failed" | "killed" | "stopped") {
                    return Some(TaskFeedEvent::Ended {
                        task_id,
                        tool_use_id: None,
                        status: terminal_status(status),
                    });
                }
                return None;
            }
            if patch.get("is_backgrounded").and_then(Value::as_bool) == Some(true) {
                return Some(TaskFeedEvent::Backgrounded { task_id });
            }
            None
        }
        "task_notification" => {
            let status = terminal_status(str_field(line, "status").unwrap_or(""));
            let tool_use_id = str_field(line, "tool_use_id").map(str::to_string);
            if str_field(line, "reason") == Some("unfinished_at_resume") {
                return tool_use_id.map(|tool_use_id| TaskFeedEvent::LostSight { tool_use_id });
            }
            Some(TaskFeedEvent::Ended {
                task_id,
                tool_use_id,
                status,
            })
        }
        _ => None,
    }
}

/// A shell task seen starting on this stream, remembered until it ends so a
/// later `task_updated` (which names only the `task_id`) can be applied.
#[derive(Debug, Clone)]
struct Pending {
    tool_use_id: String,
    label: String,
    started_at_ms: i64,
    backgrounded: bool,
    /// The Agent call whose subagent issued this Bash call; `None` for the
    /// agent's own.
    owner: Option<String>,
    /// Listed in at least one `background_tasks_changed` snapshot. Only then
    /// does its absence from a later one mean anything: most shell tasks are
    /// never listed at all.
    in_snapshot: bool,
    /// Left the snapshot, with no end event yet, at this time. A task that
    /// ends normally leaves the snapshot one line before its end event, so
    /// this alone can't end it; it is settled at the next snapshot or turn
    /// boundary if the end event still hasn't come.
    vanished_at_ms: Option<i64>,
}

/// Bound on `TaskFeed::owners`. Entries are normally consumed by the
/// `task_started` that follows within the same message; this only guards
/// against a stream shape where that never happens.
const MAX_UNCLAIMED_OWNERS: usize = 4096;

/// Per-stream state: one per stdout reader. Holds only shell tasks that have
/// started and not yet ended, plus the owners of subagent Bash calls whose
/// `task_started` hasn't arrived yet, so it stays small.
#[derive(Debug, Default)]
pub(crate) struct TaskFeed {
    pending: HashMap<String, Pending>,
    owners: HashMap<String, String>,
    /// When its CLI started.
    cli_started_at_ms: i64,
}

impl TaskFeed {
    /// The feed of a CLI that has just been started.
    pub(crate) fn of_a_cli_started_at(cli_started_at_ms: i64) -> Self {
        Self { cli_started_at_ms, ..Self::default() }
    }

    /// Apply one parsed stdout line. Returns true when the registry changed,
    /// in which case `background-task-updated` has been published.
    pub(crate) fn apply(
        &mut self,
        store: &Store,
        broker: Option<&Broker>,
        block_id: &str,
        line: &Value,
        now_ms: i64,
    ) -> bool {
        self.note_owner(line);
        let Some(event) = parse(line) else {
            return false;
        };
        let changed = match event {
            TaskFeedEvent::Started {
                task_id,
                tool_use_id,
                label,
                backgrounded,
            } => {
                let owner = self.owners.remove(&tool_use_id);
                let observed = backgrounded
                    && observe(
                        store,
                        block_id,
                        &tool_use_id,
                        &label,
                        owner.as_deref(),
                        now_ms,
                        now_ms,
                    );
                self.pending.insert(
                    task_id,
                    Pending {
                        tool_use_id,
                        label,
                        started_at_ms: now_ms,
                        backgrounded,
                        owner,
                        in_snapshot: false,
                        vanished_at_ms: None,
                    },
                );
                observed
            }
            TaskFeedEvent::Backgrounded { task_id } => match self.pending.get_mut(&task_id) {
                Some(p) if !p.backgrounded => {
                    p.backgrounded = true;
                    // Started when the CLI first reported it; seen now.
                    observe(
                        store,
                        block_id,
                        &p.tool_use_id,
                        &p.label,
                        p.owner.as_deref(),
                        p.started_at_ms,
                        now_ms,
                    )
                }
                _ => false,
            },
            TaskFeedEvent::Ended {
                task_id,
                tool_use_id,
                status,
            } => {
                let pending = self.pending.remove(&task_id);
                // Only a task that was ever backgrounded can have a row. A
                // `task_notification` carries its own tool_use_id, which also
                // covers a task that started before this reader did (an
                // srv restart); completing a row that doesn't exist is a no-op.
                let id = tool_use_id
                    .or_else(|| pending.filter(|p| p.backgrounded).map(|p| p.tool_use_id));
                match id {
                    Some(id) => complete_if_running(store, block_id, &id, status, now_ms),
                    None => false,
                }
            }
            TaskFeedEvent::LostSight { tool_use_id } => super::background_task_sweep::ended_out_of_sight(store, block_id, &tool_use_id, now_ms),
            TaskFeedEvent::Snapshot { live } => {
                // Settle what already vanished in an earlier snapshot and is
                // still missing, before marking what vanished in this one.
                let changed = self.settle_vanished(store, block_id, Some(live.as_slice()));
                self.mark_vanished(&live, now_ms);
                changed
            }
            TaskFeedEvent::Boundary => self.settle_vanished(store, block_id, None),
        };
        if changed {
            self.end_what_ended_with_the_cli(store, block_id, now_ms);
            if let Some(broker) = broker {
                publish_background_task_updated(broker, block_id);
            }
        }
        changed
    }

    /// Notes which tasks the snapshot `live` lists, and which it no longer does.
    fn mark_vanished(&mut self, live: &[String], now_ms: i64) {
        for (task_id, p) in self.pending.iter_mut() {
            if live.contains(task_id) {
                p.in_snapshot = true;
                p.vanished_at_ms = None;
            } else if p.in_snapshot && p.vanished_at_ms.is_none() {
                p.vanished_at_ms = Some(now_ms);
            }
        }
    }

    /// The agent was stopped and its background work ended with it, but the CLI had said this before: what it reported as
    /// running is over. After the row is made, so that either this or the stop's own look at the rows finds it.
    fn end_what_ended_with_the_cli(&self, store: &Store, block_id: &str, now_ms: i64) {
        if super::background_task_sweep::ended_with_its_cli(block_id, self.cli_started_at_ms) {
            for p in self.pending.values().filter(|p| p.backgrounded) {
                complete_if_running(store, block_id, &p.tool_use_id, BackgroundTaskStatus::Stopped, now_ms);
            }
        }
    }

    /// End every task that left the snapshot and got no end event since: the
    /// CLI stopped tracking it without saying so (a subagent's task, dropped
    /// when the CLI started a new session segment, per the 2026-09-30 retro).
    /// With `still_live`, a vanished task listed again is kept. The row ends
    /// `stopped`, at the time it left the snapshot.
    fn settle_vanished(
        &mut self,
        store: &Store,
        block_id: &str,
        still_live: Option<&[String]>,
    ) -> bool {
        let settled: Vec<String> = self
            .pending
            .iter()
            .filter(|(task_id, p)| {
                p.vanished_at_ms.is_some() && !still_live.is_some_and(|live| live.contains(task_id))
            })
            .map(|(task_id, _)| task_id.clone())
            .collect();
        let mut changed = false;
        for task_id in settled {
            let Some(p) = self.pending.remove(&task_id) else {
                continue;
            };
            if p.backgrounded {
                let at = p.vanished_at_ms.unwrap_or_default();
                changed |= complete_if_running(
                    store,
                    block_id,
                    &p.tool_use_id,
                    BackgroundTaskStatus::Stopped,
                    at,
                );
            }
        }
        changed
    }

    /// A subagent's own stream lines carry `parent_tool_use_id` = the Agent
    /// call that spawned it (also that subagent's `meta.json` `toolUseId`).
    /// Remember it for each Bash call such a line issues; the call's
    /// `task_started`, which follows in the same message, claims it.
    fn note_owner(&mut self, line: &Value) {
        if str_field(line, "type") != Some("assistant") {
            return;
        }
        let Some(parent) = str_field(line, "parent_tool_use_id") else {
            return;
        };
        let Some(blocks) = line.pointer("/message/content").and_then(Value::as_array) else {
            return;
        };
        for block in blocks {
            if str_field(block, "type") == Some("tool_use")
                && str_field(block, "name") == Some("Bash")
            {
                if let Some(id) = str_field(block, "id") {
                    if self.owners.len() >= MAX_UNCLAIMED_OWNERS {
                        self.owners.clear();
                    }
                    self.owners.insert(id.to_string(), parent.to_string());
                }
            }
        }
    }
}

/// Complete `tool_use_id`'s row if it is still running. The CLI usually
/// reports an end twice (`task_updated`, then `task_notification`); only a
/// still-running row is completed, so the first end time stands and
/// subscribers hear it once.
fn complete_if_running(
    store: &Store,
    block_id: &str,
    tool_use_id: &str,
    status: BackgroundTaskStatus,
    at_ms: i64,
) -> bool {
    let running = matches!(store.background_task_get(tool_use_id),
        Ok(Some(row)) if row.status == BackgroundTaskStatus::Running);
    if !running {
        return false;
    }
    match store.background_task_complete(tool_use_id, status, at_ms) {
        Ok(changed) => changed,
        Err(e) => {
            tracing::warn!(target: "background_tasks", block_id, node_id = %tool_use_id, error = %e,
                "failed to complete a background task from the CLI's task feed");
            false
        }
    }
}

/// Create the row if needed, then record the CLI's description as its label
/// (replacing the renderer's generic "Bash" if it got there first) and its
/// owner.
fn observe(
    store: &Store,
    block_id: &str,
    tool_use_id: &str,
    label: &str,
    owner: Option<&str>,
    started_at_ms: i64,
    seen_at_ms: i64,
) -> bool {
    let result = store
        .background_task_observe(tool_use_id, block_id, label, started_at_ms, seen_at_ms)
        .and_then(|()| {
            store
                .background_task_describe(tool_use_id, label, owner)
                .map(|_| ())
        });
    match result {
        Ok(()) => {
            // The pid is published when the command starts, before this row can exist: apply it if it came first.
            super::background_task_pid::apply_stashed(store, tool_use_id, seen_at_ms);
            true
        }
        Err(e) => {
            tracing::warn!(target: "background_tasks", block_id, node_id = %tool_use_id, error = %e,
                "failed to record a background task from the CLI's task feed");
            false
        }
    }
}

/// Notify subscribers that `block_id`'s `db_background_tasks` state changed
/// (observed, pid recorded, or completed), so the frontend can re-query
/// `COMMAND_LIST_BACKGROUND_TASKS` instead of polling. Live-only (`persist:
/// 0`) — a late subscriber gets the current state via the mount-time list
/// query, not event replay. Deliberately carries no task data itself (just an
/// invalidation signal): the list query is the single source of truth for the
/// actual rows. See
/// docs/specs/SPEC_BACKGROUND_TASK_DASHBOARD_INTELLIGENCE_2026_08_20.md §3.2.
pub fn publish_background_task_updated(broker: &Broker, block_id: &str) {
    broker.publish_event::<crate::backend::mps_events::BackgroundTaskUpdated>(&crate::backend::mps_events::BlockRefEvent { block_id: block_id.to_string() }, vec![format!("block:{block_id}")], 0);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn store() -> Store {
        Store::open(std::path::Path::new(":memory:")).unwrap()
    }

    // Shapes copied from a real Claude CLI stream (2026-09-26), trimmed of
    // uuid/session_id.
    fn started(task_id: &str, tool: &str, bg: bool, subagent: bool) -> Value {
        json!({"type":"system","subtype":"task_started","task_id":task_id,"owned_by_subagent":subagent,
               "tool_use_id":tool,"description":"Background wait for agents","is_backgrounded":bg,"task_type":"local_bash"})
    }
    fn notification(task_id: &str, tool: &str, status: &str) -> Value {
        json!({"type":"system","subtype":"task_notification","task_id":task_id,"tool_use_id":tool,"status":status,
               "output_file":"/tmp/x.output","summary":"Background command \"Background wait for agents\" completed (exit code 0)"})
    }
    fn updated(task_id: &str, patch: Value) -> Value {
        json!({"type":"system","subtype":"task_updated","task_id":task_id,"patch":patch})
    }

    #[test]
    fn parses_a_backgrounded_shell_start() {
        assert_eq!(
            parse(&started("b6p74mfn6", "toolu_1", true, true)),
            Some(TaskFeedEvent::Started {
                task_id: "b6p74mfn6".into(),
                tool_use_id: "toolu_1".into(),
                label: "Background wait for agents".into(),
                backgrounded: true,
            })
        );
    }

    #[test]
    fn ignores_subagent_tasks_and_non_task_lines() {
        let agent = json!({"type":"system","subtype":"task_started","task_id":"a1","tool_use_id":"toolu_a",
                           "description":"Map code","task_type":"local_agent","is_backgrounded":true});
        assert_eq!(parse(&agent), None);
        // `init` isn't a task line, but it is a turn boundary: see
        // `TaskFeedEvent::Boundary`.
        assert_eq!(
            parse(&json!({"type":"system","subtype":"init","session_id":"s"})),
            Some(TaskFeedEvent::Boundary)
        );
        assert_eq!(parse(&json!({"type":"assistant","message":{}})), None);
        assert_eq!(parse(&updated("t", json!({"status":"running"}))), None);
    }

    #[test]
    fn maps_every_terminal_status() {
        for (cli, want) in [
            ("completed", BackgroundTaskStatus::Done),
            ("failed", BackgroundTaskStatus::Error),
            ("stopped", BackgroundTaskStatus::Stopped),
            ("something-new", BackgroundTaskStatus::Stopped),
        ] {
            match parse(&notification("t", "toolu_x", cli)) {
                Some(TaskFeedEvent::Ended { status, .. }) => assert_eq!(status, want, "{cli}"),
                other => panic!("{cli}: {other:?}"),
            }
        }
        assert!(matches!(
            parse(&updated("t", json!({"status":"killed","end_time":1}))),
            Some(TaskFeedEvent::Ended {
                status: BackgroundTaskStatus::Stopped,
                tool_use_id: None,
                ..
            })
        ));
    }

    /// The stuck-row incident: a subagent's background task starts and ends on
    /// the parent stream, and the row must end with it.
    #[test]
    fn a_subagent_owned_background_task_is_recorded_then_completed() {
        let store = store();
        let mut feed = TaskFeed::default();
        assert!(feed.apply(
            &store,
            None,
            "blk",
            &started("b6p74mfn6", "toolu_1", true, true),
            1_000
        ));
        let row = store.background_task_get("toolu_1").unwrap().unwrap();
        assert_eq!(
            (row.status, row.label.as_str(), row.block_id.as_str()),
            (
                BackgroundTaskStatus::Running,
                "Background wait for agents",
                "blk"
            )
        );

        assert!(feed.apply(
            &store,
            None,
            "blk",
            &notification("b6p74mfn6", "toolu_1", "completed"),
            181_000
        ));
        let row = store.background_task_get("toolu_1").unwrap().unwrap();
        assert_eq!(
            (row.status, row.ended_at_ms),
            (BackgroundTaskStatus::Done, Some(181_000))
        );
    }

    /// The stop comes while the CLI's report of a call it has just started is still on its way here.
    #[test]
    fn a_call_reported_before_a_stop_and_read_after_it_has_ended_and_a_new_clis_call_runs() {
        let store = store();
        let block = "read-after-the-stop";
        let (mut old, mut new) = (TaskFeed::of_a_cli_started_at(1_000), TaskFeed::of_a_cli_started_at(2_010));
        assert!(old.apply(&store, None, block, &started("t1", "before", true, false), 1_900));
        crate::backend::background_task_sweep::background_work_ended(block, 2_000);
        assert!(old.apply(&store, None, block, &started("t2", "read-late", true, false), 2_020));
        assert!(!old.apply(&store, None, block, &started("t3", "moved-late", false, false), 2_020));
        assert!(old.apply(&store, None, block, &updated("t3", json!({"is_backgrounded": true})), 2_021));
        assert!(new.apply(&store, None, block, &started("t4", "new", true, false), 2_030));
        let status = |id: &str| store.background_task_get(id).unwrap().unwrap().status;
        for id in ["read-late", "moved-late"] {
            assert_eq!(status(id), BackgroundTaskStatus::Stopped, "{id}");
        }
        assert_eq!(status("new"), BackgroundTaskStatus::Running);
    }

    #[test]
    fn a_foreground_call_never_gets_a_row() {
        let store = store();
        let mut feed = TaskFeed::default();
        assert!(!feed.apply(
            &store,
            None,
            "blk",
            &started("t1", "toolu_fg", false, false),
            1
        ));
        assert!(!feed.apply(
            &store,
            None,
            "blk",
            &notification("t1", "toolu_fg", "completed"),
            2
        ));
        assert!(store.background_task_get("toolu_fg").unwrap().is_none());
        assert!(feed.pending.is_empty(), "ended tasks are forgotten");
    }

    #[test]
    fn a_command_moved_to_the_background_gets_a_row_and_its_end_by_task_id() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("t2", "toolu_mv", false, false),
            10,
        );
        assert!(feed.apply(
            &store,
            None,
            "blk",
            &updated("t2", json!({"is_backgrounded": true})),
            20
        ));
        let row = store.background_task_get("toolu_mv").unwrap().unwrap();
        // Started when the CLI first reported it, seen when it was backgrounded.
        assert_eq!(
            (row.status, row.started_at_ms, row.last_seen_ms),
            (BackgroundTaskStatus::Running, 10, 20)
        );

        // task_updated names only the task_id; the feed resolves it.
        assert!(feed.apply(
            &store,
            None,
            "blk",
            &updated("t2", json!({"status":"failed","end_time":30})),
            30
        ));
        assert_eq!(
            store
                .background_task_get("toolu_mv")
                .unwrap()
                .unwrap()
                .status,
            BackgroundTaskStatus::Error
        );
    }

    /// A subagent's Bash call, as the parent stream carries it (shape from a
    /// real recording, trimmed).
    fn subagent_bash_call(tool: &str, parent: &str) -> Value {
        json!({"type":"assistant","parent_tool_use_id":parent,
               "message":{"role":"assistant","content":[
                   {"type":"tool_use","id":tool,"name":"Bash",
                    "input":{"command":"sleep 180; echo waited","run_in_background":true}}]}})
    }

    #[test]
    fn a_subagent_task_records_the_agent_call_that_owns_it() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &subagent_bash_call("toolu_1", "toolu_agent"),
            1,
        );
        feed.apply(
            &store,
            None,
            "blk",
            &started("b1", "toolu_1", true, true),
            2,
        );
        let row = store.background_task_get("toolu_1").unwrap().unwrap();
        assert_eq!(row.owner_tool_use_id.as_deref(), Some("toolu_agent"));
        assert!(
            feed.owners.is_empty(),
            "the owner is claimed by its task_started"
        );
    }

    #[test]
    fn the_agents_own_task_has_no_owner() {
        let store = store();
        let mut feed = TaskFeed::default();
        let own = json!({"type":"assistant","parent_tool_use_id":null,
                         "message":{"content":[{"type":"tool_use","id":"toolu_own","name":"Bash","input":{}}]}});
        feed.apply(&store, None, "blk", &own, 1);
        feed.apply(
            &store,
            None,
            "blk",
            &started("b2", "toolu_own", true, false),
            2,
        );
        assert_eq!(
            store
                .background_task_get("toolu_own")
                .unwrap()
                .unwrap()
                .owner_tool_use_id,
            None
        );
    }

    #[test]
    fn the_owner_survives_a_later_move_to_the_background() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &subagent_bash_call("toolu_mv", "toolu_agent"),
            1,
        );
        feed.apply(
            &store,
            None,
            "blk",
            &started("b3", "toolu_mv", false, true),
            2,
        );
        feed.apply(
            &store,
            None,
            "blk",
            &updated("b3", json!({"is_backgrounded": true})),
            3,
        );
        assert_eq!(
            store
                .background_task_get("toolu_mv")
                .unwrap()
                .unwrap()
                .owner_tool_use_id
                .as_deref(),
            Some("toolu_agent")
        );
    }

    /// The renderer's own push can create the row first, labelled with the
    /// tool name; the CLI's description replaces it.
    #[test]
    fn the_clis_description_replaces_a_generic_label() {
        let store = store();
        store
            .background_task_observe("toolu_1", "blk", "Bash", 1, 1)
            .unwrap();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("b1", "toolu_1", true, false),
            2,
        );
        assert_eq!(
            store.background_task_get("toolu_1").unwrap().unwrap().label,
            "Background wait for agents"
        );
    }

    /// A task that started before this reader existed (srv restart) still ends:
    /// `task_notification` carries its own tool_use_id.
    #[test]
    fn a_notification_completes_a_row_this_reader_never_saw_start() {
        let store = store();
        store
            .background_task_observe("toolu_old", "blk", "task dev", 5, 5)
            .unwrap();
        let mut feed = TaskFeed::default();
        assert!(feed.apply(
            &store,
            None,
            "blk",
            &notification("gone", "toolu_old", "stopped"),
            99
        ));
        assert_eq!(
            store
                .background_task_get("toolu_old")
                .unwrap()
                .unwrap()
                .status,
            BackgroundTaskStatus::Stopped
        );
    }

    /// What the CLI prints as it is started again, for a call it had not seen end (2.1.354).
    fn unfinished(tool: &str) -> Value {
        json!({"type":"system","subtype":"task_notification","task_id":"b00mm13zx","tool_use_id":tool,"status":"stopped",
               "reason":"unfinished_at_resume","output_file":"","summary":"Background shell command didn't finish before the previous session ended"})
    }

    /// The agent was stopped and started again while its background calls went on.
    #[test]
    fn a_call_that_still_runs_when_the_agent_starts_again_stays_running() {
        let store = store();
        let now = agentmux_common::time::now_ms();
        for (id, pid) in [("runs", std::process::id()), ("gone", u32::MAX - 1)] {
            store.background_task_observe(id, "blk", "task dev", now, now).unwrap();
            store.background_task_set_pid(id, i64::from(pid)).unwrap();
        }
        let mut feed = TaskFeed::default();
        assert!(!feed.apply(&store, None, "blk", &unfinished("runs"), now + 10));
        assert!(feed.apply(&store, None, "blk", &unfinished("gone"), now + 10));
        let ended = |id: &str| store.background_task_get(id).unwrap().unwrap().ended_at_ms;
        assert_eq!((ended("runs"), ended("gone")), (None, Some(now + 10)));
    }

    // --- `background_tasks_changed` snapshots -------------------------------
    //
    // The retro in docs/retro/retro-agent-pane-progress-flicker-and-orphaned-
    // background-tasks-2026-09-30.md: the CLI dropped a subagent's two
    // background tasks with no end event; their only trace was leaving the
    // snapshot. Measured on real streams, a task that ends normally also leaves
    // the snapshot one line BEFORE its end event, so leaving alone can't mean
    // "stopped": it is settled at the next snapshot or turn boundary.

    fn snapshot(task_ids: &[&str]) -> Value {
        let tasks: Vec<Value> = task_ids
            .iter()
            .map(|t| json!({"task_id": t, "task_type": "local_bash", "description": "x"}))
            .collect();
        json!({"type":"system","subtype":"background_tasks_changed","tasks":tasks})
    }
    fn init() -> Value {
        json!({"type":"system","subtype":"init","cwd":"/w","tools":[]})
    }
    fn result() -> Value {
        json!({"type":"result","subtype":"success","is_error":false})
    }
    fn status_of(store: &Store, tool: &str) -> BackgroundTaskStatus {
        store.background_task_get(tool).unwrap().unwrap().status
    }

    /// Opaz, 2026-09-29 09:44 UTC: in the snapshot, then gone from it, never
    /// an end event, then the CLI starts a new session segment.
    #[test]
    fn a_task_dropped_from_the_snapshot_without_an_end_event_is_stopped_at_the_next_boundary() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("brsbiubq6", "toolu_orphan", true, true),
            10,
        );
        feed.apply(
            &store,
            None,
            "blk",
            &snapshot(&["aead97a", "brsbiubq6"]),
            20,
        );
        feed.apply(&store, None, "blk", &snapshot(&["aead97a"]), 30);
        assert_eq!(
            status_of(&store, "toolu_orphan"),
            BackgroundTaskStatus::Running,
            "not settled yet"
        );

        assert!(feed.apply(&store, None, "blk", &init(), 40));
        let row = store.background_task_get("toolu_orphan").unwrap().unwrap();
        assert_eq!(
            (row.status, row.ended_at_ms),
            (BackgroundTaskStatus::Stopped, Some(30))
        );
        assert!(feed.pending.is_empty());
    }

    /// The normal shape: the snapshot drops the task, and its end event
    /// follows on the next line. The real status must win.
    #[test]
    fn a_normal_end_right_after_the_snapshot_keeps_its_real_status() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("bzs6opq7c", "toolu_ok", true, false),
            10,
        );
        feed.apply(&store, None, "blk", &snapshot(&["bzs6opq7c"]), 20);
        feed.apply(&store, None, "blk", &snapshot(&[]), 30);
        feed.apply(
            &store,
            None,
            "blk",
            &updated("bzs6opq7c", json!({"status":"completed","end_time":31})),
            31,
        );
        feed.apply(&store, None, "blk", &result(), 40);
        let row = store.background_task_get("toolu_ok").unwrap().unwrap();
        assert_eq!(
            (row.status, row.ended_at_ms),
            (BackgroundTaskStatus::Done, Some(31))
        );
    }

    #[test]
    fn a_later_snapshot_also_settles_a_vanished_task() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("t1", "toolu_a", true, false),
            10,
        );
        feed.apply(&store, None, "blk", &snapshot(&["t1"]), 20);
        feed.apply(&store, None, "blk", &snapshot(&[]), 30);
        assert!(feed.apply(&store, None, "blk", &snapshot(&[]), 40));
        assert_eq!(status_of(&store, "toolu_a"), BackgroundTaskStatus::Stopped);
    }

    #[test]
    fn a_task_back_in_the_next_snapshot_is_not_settled() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("t1", "toolu_a", true, false),
            10,
        );
        feed.apply(&store, None, "blk", &snapshot(&["t1"]), 20);
        feed.apply(&store, None, "blk", &snapshot(&[]), 30);
        feed.apply(&store, None, "blk", &snapshot(&["t1"]), 40);
        feed.apply(&store, None, "blk", &result(), 50);
        assert_eq!(status_of(&store, "toolu_a"), BackgroundTaskStatus::Running);
    }

    /// Most shell tasks never appear in a snapshot at all (measured: 124 of
    /// 163). A snapshot that doesn't list a task it never listed says nothing
    /// about it.
    #[test]
    fn a_task_never_listed_in_a_snapshot_is_left_alone() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("t1", "toolu_a", true, false),
            10,
        );
        feed.apply(&store, None, "blk", &snapshot(&["other"]), 20);
        feed.apply(&store, None, "blk", &init(), 30);
        assert_eq!(status_of(&store, "toolu_a"), BackgroundTaskStatus::Running);
    }

    #[test]
    fn a_vanished_foreground_task_is_forgotten_without_a_row() {
        let store = store();
        let mut feed = TaskFeed::default();
        feed.apply(
            &store,
            None,
            "blk",
            &started("t1", "toolu_fg", false, false),
            10,
        );
        feed.apply(&store, None, "blk", &snapshot(&["t1"]), 20);
        feed.apply(&store, None, "blk", &snapshot(&[]), 30);
        assert!(!feed.apply(&store, None, "blk", &result(), 40));
        assert!(store.background_task_get("toolu_fg").unwrap().is_none());
        assert!(feed.pending.is_empty());
    }
}
