// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent started that goes on without it: the programs a Shut down that keeps them leaves running, which the
//! question before it counts, and which the Fleet pane lists for an agent that is stopped or has no pane.
//!
//! On this computer they are read from the agent's process tracker, one per process tree:
//!
//! - **a call in the background**, which has a row in the registry of background tasks and `agentmux-bashwrap` in its tree;
//! - **a `Shell()` session**, which srv started for the agent;
//! - **another program**: one whose starter has gone (`npm run dev &`), and anything else of the first two kinds that no
//!   list has.
//!
//! What runs right under the agent's CLI and is none of these is the call it is waiting for: that ends with the CLI.
//!
//! A container's programs are on no tracker here. They are read inside it: what no longer belongs to a session that was
//! started in it (a turn, a terminal) has the container's first process as its parent.

use std::collections::HashSet;
use std::time::Duration;

use futures_util::StreamExt;

use crate::backend::background_task_container_sweep::Verdict;
use crate::backend::background_work::{has_wrapper, tree_label, tree_members};
use crate::backend::blockcontroller;
use crate::backend::container::ContainerManager;
use crate::backend::container_status::{hub, ContainerState};
use crate::backend::obj::Block;
use crate::backend::process_tracker::{TrackedProcess, TrackingConfidence};
use crate::backend::rpc_types::AgentLeftRunning;
use crate::server::agent_resources::{container_of, live_background_pids, BackgroundTaskEntry};
use crate::server::AppState;

/// How long a container has to say what runs in it.
const LOOK_LIMIT: Duration = Duration::from_secs(5);

/// The programs of one agent that go on without it, each by a name to show.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LeftRunning {
    /// Background calls, by what the agent said of them.
    pub calls: Vec<String>,
    /// `Shell()` sessions, by their command.
    pub shells: Vec<String>,
    /// Programs that are in no list of the agent's.
    pub others: Vec<String>,
}

impl LeftRunning {
    pub fn is_empty(&self) -> bool {
        self.calls.is_empty() && self.shells.is_empty() && self.others.is_empty()
    }

    pub fn names(self) -> Vec<String> {
        [self.calls, self.shells, self.others].concat()
    }
}

/// What the tracker and the lists say of one agent, for [`sort`].
struct Seen<'a> {
    members: &'a [TrackedProcess],
    /// The agent's own processes that run.
    cli: HashSet<u32>,
    /// What srv ran for the agent besides.
    adopted: HashSet<u32>,
    /// The background tasks recorded as running.
    tasks: &'a [BackgroundTaskEntry],
    /// The process ids among them that still are that task.
    task_pids: HashSet<u32>,
    shells: Vec<String>,
    confidence: TrackingConfidence,
}

/// Tells the agent's process trees apart, one program each.
fn sort(seen: Seen) -> LeftRunning {
    let mut calls: Vec<String> = Vec::new();
    // A task without a process id: the call was moved to the background, or has not said it yet.
    let mut unplaced: Vec<&str> = Vec::new();
    for task in seen.tasks {
        match task.pid.and_then(|p| u32::try_from(p).ok()) {
            Some(pid) if seen.task_pids.contains(&pid) => calls.push(task.label.clone()),
            Some(_) => {}
            None => unplaced.push(&task.label),
        }
    }
    if seen.confidence == TrackingConfidence::None {
        // Nothing can be looked at: the lists are all there is.
        calls.extend(unplaced.into_iter().map(String::from));
        return LeftRunning { calls, shells: seen.shells, others: Vec::new() };
    }

    let holds = |tree: &[&TrackedProcess], pids: &HashSet<u32>| tree.iter().any(|p| pids.contains(&p.pid));
    let under_cli = |tree: &[&TrackedProcess]| tree[0].parent_pid.is_some_and(|parent| seen.cli.contains(&parent));
    let mut wrapped = Vec::new();
    let mut waited_for = Vec::new();
    let mut from_srv = Vec::new();
    let mut others = Vec::new();
    for tree in tree_members(seen.members) {
        if holds(&tree, &seen.task_pids) {
            continue;
        } else if holds(&tree, &seen.adopted) {
            from_srv.push(tree);
        } else if has_wrapper(&tree) {
            wrapped.push(tree);
        } else if under_cli(&tree) {
            waited_for.push(tree);
        } else {
            others.push(tree);
        }
    }
    // A task without a process id is one of the calls that run; with none left for it, it has ended.
    let taken = unplaced.len().min(wrapped.len());
    let taken_unwrapped = (unplaced.len() - taken).min(waited_for.len());
    calls.extend(unplaced.into_iter().take(taken + taken_unwrapped).map(String::from));
    // A wrapped call beyond those is what the agent waits for, unless the agent is gone.
    others.extend(wrapped.into_iter().skip(taken).filter(|tree| !under_cli(tree)));
    others.extend(from_srv.into_iter().skip(seen.shells.len()));
    LeftRunning { calls, shells: seen.shells, others: others.iter().map(|tree| tree_label(tree)).collect() }
}

/// The background tasks of `block_id` recorded as running, and the commands of its `Shell()` sessions. BLOCKING.
fn lists(state: &AppState, block_id: &str) -> (Vec<BackgroundTaskEntry>, Vec<String>) {
    let tasks = state.mstore.background_task_list_for_block(block_id).unwrap_or_default().into_iter();
    let tasks = tasks
        .filter(|t| t.ended_at_ms.is_none())
        .map(|t| BackgroundTaskEntry { id: t.id, label: t.label, pid: t.pid, started_at_ms: t.started_at_ms, last_seen_ms: t.last_seen_ms })
        .collect();
    let shells = state.shell_sessions.list_active().into_iter().filter(|s| s.block_id == block_id).map(|s| s.cmd).collect();
    (tasks, shells)
}

/// The programs of the agent in `block_id` on this computer, whose processes are `members`. BLOCKING.
fn on_this_computer(state: &AppState, block_id: &str, members: &[TrackedProcess]) -> LeftRunning {
    let (tasks, shells) = lists(state, block_id);
    sort(Seen {
        members,
        cli: state.process_tracker.roots(block_id).0.into_iter().map(|k| k.pid).collect(),
        adopted: state.process_tracker.adopted_running(block_id).into_iter().collect(),
        task_pids: live_background_pids(&tasks).into_iter().collect(),
        tasks: &tasks,
        shells,
        confidence: state.process_tracker.confidence_of(block_id),
    })
}

/// The programs of the agent in `block_id` that are seen to run now, by name; none for an agent in a container. BLOCKING.
pub fn seen_running(state: &AppState, block_id: &str) -> Vec<String> {
    if state.mstore.get::<Block>(block_id).ok().flatten().as_ref().and_then(container_of).is_some() {
        return Vec::new();
    }
    if state.process_tracker.confidence_of(block_id) != TrackingConfidence::None {
        return on_this_computer(state, block_id, &state.process_tracker.list_block_now(block_id)).names();
    }
    // Nothing can be looked at but the process ids the calls have reported.
    let (mut tasks, shells) = lists(state, block_id);
    let live = live_background_pids(&tasks);
    tasks.retain(|t| t.pid.and_then(|p| u32::try_from(p).ok()).is_some_and(|p| live.contains(&p)));
    tasks.into_iter().map(|t| t.label).chain(shells).collect()
}

/// What goes on when the agent in `block_id` is stopped and its programs are kept, looked up now.
pub async fn of(state: &AppState, block_id: &str) -> LeftRunning {
    let (st, id) = (state.clone(), block_id.to_string());
    let read = tokio::task::spawn_blocking(move || {
        let container = st.mstore.get::<Block>(&id).ok().flatten().as_ref().and_then(container_of);
        match container {
            Some(container) => (Some((container, lists(&st, &id), container_tasks(&st, &id))), LeftRunning::default()),
            None => (None, on_this_computer(&st, &id, &st.process_tracker.list_block_now(&id))),
        }
    })
    .await
    .unwrap_or_default();
    match read {
        (Some((container, (tasks, shells), placed)), _) => {
            let manager = state.container_manager.get().await;
            in_container(manager.as_ref(), &container, &tasks, shells, &placed).await
        }
        (None, here) => here,
    }
}

/// The background tasks of `block_id` that reported a process id in the agent's container. BLOCKING.
fn container_tasks(state: &AppState, block_id: &str) -> Vec<(String, u32, i64)> {
    let rows = state.mstore.background_container_running().unwrap_or_default().into_iter();
    rows.filter(|t| t.block_id == block_id).filter_map(|t| Some((t.id, u32::try_from(t.pid).ok()?, t.started_at_ms))).collect()
}

/// Prints one line for each process of the container, as `/proc` has it.
const LIST_PROCESSES: &str = "cat /proc/[0-9]*/stat 2>/dev/null";

async fn in_container(
    manager: Option<&ContainerManager>,
    container: &str,
    tasks: &[BackgroundTaskEntry],
    shells: Vec<String>,
    placed: &[(String, u32, i64)],
) -> LeftRunning {
    // Without an answer the lists are all there is.
    let listed = || LeftRunning { calls: tasks.iter().map(|t| t.label.clone()).collect(), shells: shells.clone(), others: Vec::new() };
    let Some(manager) = manager else { return listed() };
    let mut gone: HashSet<&str> = HashSet::new();
    for (id, pid, started_at_ms) in placed {
        match crate::backend::container_task_probe::probe(manager, container, *pid, *started_at_ms).await {
            Verdict::Alive | Verdict::Unknown => {}
            Verdict::Gone => {
                gone.insert(id);
            }
            Verdict::ContainerDown => return LeftRunning { shells, ..Default::default() },
        }
    }
    let Some(printed) = printed_by(manager, container, LIST_PROCESSES).await else { return listed() };
    let running: Vec<&BackgroundTaskEntry> = tasks.iter().filter(|t| !gone.contains(t.id.as_str())).collect();
    let pids = placed.iter().filter(|(id, ..)| !gone.contains(id.as_str())).map(|(_, pid, _)| *pid).collect();
    let unplaced = running.iter().filter(|t| !placed.iter().any(|(id, ..)| *id == t.id)).count();
    LeftRunning { calls: running.iter().map(|t| t.label.clone()).collect(), shells, others: left_in_container(&printed, &pids, unplaced) }
}

/// What `script` prints in `container`; `None` when it can't be asked, or doesn't answer in time.
async fn printed_by(manager: &ContainerManager, container: &str, script: &str) -> Option<String> {
    let argv = ["sh", "-c", script].map(String::from);
    let ask = async {
        let mut output = manager.exec(container, &argv, None, &[], false).await.ok()?.output;
        let mut printed = String::new();
        while let Some(Ok(chunk)) = output.next().await {
            printed.push_str(&String::from_utf8_lossy(&chunk.into_bytes()));
        }
        Some(printed)
    };
    tokio::time::timeout(LOOK_LIMIT, ask).await.ok().flatten().filter(|p| !p.is_empty())
}

/// The names of the programs in a container that no session holds, from the `stat` line of each of its processes: those
/// whose parent is the container's first process. Without the trees that hold one of `task_pids`, and without `unplaced`
/// more that `agentmux-bashwrap` runs: background calls whose process id is not known.
///
/// What the container itself was started with is not the agent's: an agent's image runs `tini`, and that a `sleep` which
/// keeps the container up. It is in the session of the first process; all that is run in a container gets one of its own.
fn left_in_container(stats: &str, task_pids: &HashSet<u32>, unplaced: usize) -> Vec<String> {
    let seen: Vec<InContainer> = stats.lines().filter_map(process_of).collect();
    let own_session = seen.iter().find(|p| p.process.pid == 1).map(|p| p.session);
    let members: Vec<TrackedProcess> = seen.into_iter().filter(|p| Some(p.session) != own_session).map(|p| p.process).collect();
    let mut unplaced = unplaced;
    let trees = tree_members(&members).into_iter().filter(|tree| tree[0].parent_pid == Some(1));
    trees
        .filter(|tree| !tree.iter().any(|p| task_pids.contains(&p.pid)))
        .filter(|tree| {
            let a_task = unplaced > 0 && has_wrapper(tree);
            unplaced -= usize::from(a_task);
            !a_task
        })
        .map(|tree| tree_label(&tree))
        .collect()
}

struct InContainer {
    process: TrackedProcess,
    session: u32,
}

/// A process from its `/proc/<pid>/stat` line, `pid (name) state parent group session …`. Not one that has ended and only
/// waits to be collected.
fn process_of(stat: &str) -> Option<InContainer> {
    let (pid, rest) = stat.split_once(" (")?;
    // A name can have brackets of its own.
    let (name, rest) = rest.rsplit_once(") ")?;
    let mut fields = rest.split(' ');
    let (state, parent, _group, session) = (fields.next()?, fields.next()?, fields.next()?, fields.next()?);
    let pid = pid.trim().parse().ok()?;
    // The kernel keeps 15 characters of a name.
    let name = if name == "agentmux-bashwr" { "agentmux-bashwrap" } else { name };
    let process = TrackedProcess {
        pid,
        command: name.to_string(),
        exe: name.to_string(),
        parent_pid: parent.parse().ok(),
        rss_bytes: 0,
        started_at_ms: 0,
    };
    (!matches!(state, "Z" | "X")).then_some(InContainer { process, session: session.parse().ok()? })
}

/// Whether the agent of `block` was stopped, and nothing has started it since.
pub fn is_stopped(block: &Block) -> bool {
    use crate::server::app_api::agent_attach::{desired_of, DESIRED_STOPPED};
    desired_of(block).as_deref() == Some(DESIRED_STOPPED)
        && !blockcontroller::get_controller(&block.oid).is_some_and(|c| c.get_runtime_status().turn_active)
}

/// For the Fleet pane: of the agents in `block_ids`, those that are stopped or have no pane and left something running that
/// is in no other list of theirs. BLOCKING.
///
/// It is asked often, and for many agents: none of them has the computer's processes read just for itself
/// ([`AgentProcessRegistry::list_block`]), and for one that runs nothing no list is looked up either.
///
/// [`AgentProcessRegistry::list_block`]: crate::backend::process_tracker::registry::AgentProcessRegistry::list_block
pub fn unlisted(state: &AppState, block_ids: &[String]) -> Vec<AgentLeftRunning> {
    let running_containers: HashSet<String> = hub()
        .map(|hub| hub.list().containers.into_iter().filter(|c| c.state == ContainerState::Running).map(|c| c.name).collect())
        .unwrap_or_default();
    let of_one = |block_id: &String| {
        let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
        let stopped = is_stopped(&block);
        if !stopped && !crate::server::app_api::agent_block::is_parked(&block) {
            return None;
        }
        let container = container_of(&block);
        let in_container = stopped && container.as_ref().is_some_and(|c| running_containers.contains(c));
        // The host's processes of a container agent are only what talks to its container.
        let members = if container.is_some() { Vec::new() } else { state.process_tracker.list_block(block_id) };
        let programs = if members.is_empty() { Vec::new() } else { on_this_computer(state, block_id, &members).others };
        (stopped || in_container || !programs.is_empty())
            .then(|| AgentLeftRunning { block_id: block_id.clone(), stopped, programs, container: in_container })
    };
    block_ids.iter().filter_map(of_one).collect()
}

#[cfg(test)]
#[path = "left_running_tests.rs"]
mod tests;
