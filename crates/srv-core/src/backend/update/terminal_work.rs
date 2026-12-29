// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The commands that run in terminal panes, which a restart ends with their shells. What an agent left running is named by
//! `background_work`, from the agent's own tracker; off Windows a terminal has none, so its shell's children are looked up
//! in the process table. A shell that waits at its prompt is no work.

use std::collections::HashSet;

use agentmux_procstats::ProcInfo;

use crate::backend::background_work::{describe, image_of, trees};
use crate::backend::blockcontroller::{get_all_controllers, STATUS_RUNNING};
use crate::backend::notify::pane_label::one_line;
use crate::backend::obj::{meta_get_string, Block, MetaMapType};
use crate::backend::process_tracker::{registry, TrackedProcess, TrackingConfidence};

/// Why a person's press of Upgrade & restart is held (`WaitingOn.why`): a command still runs in a terminal pane.
pub(super) const WHY: &str = "terminal_work";

/// Shells, and what opens one as somebody else.
const SHELLS: [&str; 15] = ["bash", "sh", "dash", "zsh", "fish", "ksh", "tcsh", "nu", "cmd", "powershell", "pwsh", "sudo", "doas", "login", "su"];
/// A pane's program that is only the way to a shell elsewhere: this computer's process table ends there.
const REMOTE: [&str; 4] = ["ssh", "wsl", "docker", "podman"];
/// Beside a shell for as long as it runs: a console's host and a prompt's helper.
const HELPERS: [&str; 3] = ["conhost", "openconsole", "gitstatusd"];

/// A terminal pane whose process runs.
struct Terminal {
    label: String,
    pid: u32,
    program: String,
    /// The pane runs a command of its own, not a shell to type in.
    own_command: bool,
}

/// What a restart ends in the terminal panes, a line each, and a line for what can't be seen. Blocking: reads the process table.
pub(super) fn lines(now_ms: u64) -> Vec<String> {
    let terminals = open_terminals();
    if terminals.is_empty() {
        return Vec::new();
    }
    let table = agentmux_procstats::snapshot().map_err(|e| tracing::warn!(error = %e, "upgrade: couldn't read what runs in terminals"));
    lines_of(&terminals, table.ok().as_deref(), now_ms)
}

/// Whether a command still runs in a terminal pane. Blocking: reads the process table.
pub(super) fn runs() -> bool {
    let terminals = open_terminals();
    !terminals.is_empty() && runs_in(&terminals, agentmux_procstats::snapshot().ok().as_deref())
}

/// Whether a command in `terminals` still runs, as far as the process `table` shows: what cannot be seen is said beside
/// the restart ([`lines_of`]) and holds nothing.
fn runs_in(terminals: &[Terminal], table: Option<&[ProcInfo]>) -> bool {
    table.is_some_and(|table| terminals.iter().any(|t| !t.is_remote() && !t.work(table).is_empty()))
}

impl Terminal {
    fn is_remote(&self) -> bool {
        !self.own_command && REMOTE.contains(&self.program.as_str())
    }

    /// The processes of this pane in `table` that are work.
    fn work(&self, table: &[ProcInfo]) -> Vec<TrackedProcess> {
        let mut tree: Vec<&ProcInfo> = table.iter().filter(|p| p.pid == self.pid).collect();
        let mut i = 0;
        while i < tree.len() {
            let parent = tree[i];
            tree.extend(table.iter().filter(|p| p.is_child_of(parent)));
            i += 1;
        }
        work_in(tree.into_iter().map(tracked_process).collect(), self.pid, self.own_command)
    }
}

fn open_terminals() -> Vec<Terminal> {
    let store = super::unsaved_files::store();
    let agents: HashSet<String> = crate::backend::reactive::get_global_handler().list_agents().into_iter().map(|a| a.block_id).collect();
    // Where a terminal has a tracker, what runs in an agent's is named already.
    let tracked = |block: &str| agents.contains(block) && registry::global().is_some_and(|r| r.confidence_of(block) != TrackingConfidence::None);
    let terminal = |(block, controller): (String, std::sync::Arc<dyn crate::backend::blockcontroller::Controller>)| {
        let status = controller.get_runtime_status();
        // A durable pane's shell goes on, on its own computer.
        let ends = status.shellprocstatus == STATUS_RUNNING && !status.is_agent_pane && !status.durable && !tracked(&block);
        let pid = status.shellprocpid.filter(|_| ends)?;
        let meta = store.as_ref().and_then(|s| s.get::<Block>(&block).ok().flatten()).map(|b| b.meta).unwrap_or_default();
        Some(Terminal { label: label(&meta), pid, program: image_of(&status.shellprocname), own_command: !meta_get_string(&meta, "cmd", "").is_empty() })
    };
    let mut found: Vec<Terminal> = get_all_controllers().into_iter().filter_map(terminal).collect();
    found.sort_by(|a, b| (&a.label, a.pid).cmp(&(&b.label, b.pid)));
    found
}

/// The pane by its title, the person's own or the one its tab shows.
fn label(meta: &MetaMapType) -> String {
    let titles = ["frame:title", crate::backend::agent_line::META_OSC_TITLE].map(|key| one_line(&meta_get_string(meta, key, ""), 40));
    titles.into_iter().find(|t| !t.is_empty()).map_or_else(|| "Terminal".to_string(), |t| format!("Terminal \"{t}\""))
}

fn lines_of(terminals: &[Terminal], table: Option<&[ProcInfo]>, now_ms: u64) -> Vec<String> {
    let Some(table) = table else {
        return vec!["Terminals: AgentMux can't see whether a command runs in them. Check them first.".to_string()];
    };
    let mut out = Vec::new();
    for terminal in terminals {
        let (label, program) = (&terminal.label, &terminal.program);
        if terminal.is_remote() {
            out.push(format!("{label}: connected through `{program}`. AgentMux can't see what runs there."));
            continue;
        }
        out.extend(trees(label, "", &terminal.work(table)).iter().map(|w| describe(w, now_ms)));
    }
    out
}

fn tracked_process(p: &ProcInfo) -> TrackedProcess {
    let command = agentmux_procstats::command_line_of(p.key()).filter(|c| !c.trim().is_empty()).unwrap_or_else(|| p.name.clone());
    TrackedProcess { pid: p.pid, command, rss_bytes: 0, started_at_ms: p.started_at_ms.unwrap_or(0), parent_pid: p.ppid, exe: p.name.clone() }
}

/// What of a pane's processes, parents before children, is work: not the pane's own shell, not what belongs beside a shell.
fn work_in(all: Vec<TrackedProcess>, root: u32, own_command: bool) -> Vec<TrackedProcess> {
    let mut shell: Vec<&TrackedProcess> = all.iter().filter(|p| p.pid == root && !own_command).collect();
    for p in &all {
        if shell.iter().any(|s| p.parent_pid == Some(s.pid) && starts_again(s, p)) {
            shell.push(p);
        }
    }
    let shell: HashSet<u32> = shell.iter().map(|p| p.pid).collect();
    let helper = |p: &TrackedProcess| HELPERS.iter().any(|h| p.exe.to_ascii_lowercase().starts_with(h));
    all.iter().filter(|p| !shell.contains(&p.pid) && !helper(p) && !is_no_work(p)).cloned().collect()
}

/// Whether `child` only starts its parent's program once more with the same arguments, as Git's `bin\bash.exe` does with
/// `usr\bin\bash.exe`: the two are one shell.
fn starts_again(parent: &TrackedProcess, child: &TrackedProcess) -> bool {
    image_of(&parent.exe) == image_of(&child.exe) && args_of(&parent.command) == args_of(&child.command)
}

/// A command line without its program.
fn args_of(command: &str) -> &str {
    let args = match command.strip_prefix('"').and_then(|rest| rest.split_once('"')) {
        Some((_, args)) => args,
        None => command.split_once(char::is_whitespace).map_or("", |(_, args)| args),
    };
    args.trim()
}

/// Whether `p` is a shell with nothing to run, started with options alone and not with a script or a command, or the
/// `agentmux update` that asks for this very list.
fn is_no_work(p: &TrackedProcess) -> bool {
    let image = image_of(&p.exe);
    let args = args_of(&p.command);
    let option = |arg: &str| arg.starts_with(['-', '+']) || (image == "cmd" && arg.starts_with('/'));
    let idle_shell = SHELLS.contains(&image.as_str()) && (image == "su" || args.split_whitespace().all(option));
    idle_shell || (image == "agentmux" && args.starts_with("update"))
}

#[cfg(test)]
#[path = "terminal_work_tests.rs"]
mod tests;
