// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a process was started by the person at this Linux machine, by what its parents and its control group show. It is
//! taken for theirs only on something that shows it, never because nothing speaks against it:
//!
//! - a login: a parent that is the system's own ssh or login program, or that is the process a person's login session was
//!   opened for (a console, ssh, a desktop that runs inside its session), by the login service's own record. That keeps the
//!   server's own processes told apart from the person's login;
//! - the desktop: a parent that is the desktop's shell, or a terminal or code editor installed for the whole machine, with the
//!   process on a terminal;
//! - tmux, whose server leaves its parents behind: the caller asks the same of the clients attached to that server
//!   ([`tmux_server`], [`clients_of`]);
//! - a container: the process was started from outside it (`docker exec`);
//! - a system with no systemd, and WSL: a parent run by root (WSL's own), with the process on a terminal and not run by root.
//!
//! What these leave out is not shown to be the person's, a command started through the user's service manager and anything
//! below an AgentMux server included: the caller knows this server's own terminal panes.
//!
//! The decision is [`shows_person`], over what [`read`] gathered, so its tests need no desktop.

use std::path::{Path, PathBuf};

use crate::server::local_session::Proof;

#[path = "unix_peers.rs"]
mod unix_peers;

/// What is read about one process of a chain.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Seen {
    pid: u32,
    /// The parent's pid as the kernel gives it: 0 when the parent is outside this pid namespace (or there is none).
    ppid: u32,
    /// The kernel's name for it.
    name: String,
    /// Run by root.
    root: bool,
    /// It has a controlling terminal.
    tty: bool,
    /// Its cgroup v2 path.
    cgroup: String,
    /// The system's record of the login session it is in says that a person is logged in to it, and that this process, run by
    /// root, is the one the session was opened for.
    logged_in: bool,
    /// Its program is the desktop's shell, installed for the machine.
    desktop_shell: bool,
    /// Its program is a terminal or a code editor, installed for the machine.
    terminal: bool,
}

/// What is known of the machine and of this server.
#[derive(Debug, Clone, Default)]
pub(super) struct Here {
    /// This server's own pid and cgroup path; 0 and none when the process that asks is no server.
    srv: u32,
    srv_cgroup: String,
    /// Login sessions have control groups here (systemd, and not WSL, whose shells start outside a session).
    sessions: bool,
}

/// What in `chain` (a process and its parents, nearest first) shows that the person started its first process.
pub(super) fn shown(chain: &[u32], here: &Here) -> Option<Proof> {
    shows_person(&read(chain), here)
}

/// Whether an ssh server is above the first process of `chain`.
pub(super) fn through_ssh(chain: &[u32]) -> bool {
    read(chain).iter().skip(1).any(|p| login_program(&p.name) == Some(Proof::Ssh))
}

/// Whether `chain` runs below an AgentMux server.
pub(super) fn below_any_server(chain: &[u32], here: &Here) -> bool {
    below_a_server(&read(chain), here)
}

/// The tmux server `chain` runs under. None when it runs under none, or below an AgentMux server.
pub(super) fn tmux_server(chain: &[u32], here: &Here) -> Option<u32> {
    tmux_server_of(&read(chain), here)
}

/// The clients on a terminal that are attached to the tmux server `chain` runs under, each with its own chain. Attached is
/// connected to that very server, as the kernel has it: a client of another tmux says nothing of this one.
pub(super) fn clients_of(server: u32, chain: &[u32]) -> Vec<Vec<u32>> {
    let Ok(connected) = unix_peers::connected() else { return Vec::new() };
    let served = unix_peers::sockets_of(server);
    let all = agentmux_procstats::snapshot().unwrap_or_default();
    all.iter()
        .filter(|p| is_tmux(&p.name) && !chain.contains(&p.pid) && has_terminal(p.pid))
        .filter(|p| unix_peers::is_client_of(&unix_peers::sockets_of(p.pid), &served, &connected))
        .map(|p| super::with_ancestors(p.pid))
        .collect()
}

fn has_terminal(pid: u32) -> bool {
    std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|s| parse_stat(&s)).is_some_and(|(_, _, tty)| tty)
}

/// The decision for one chain.
fn shows_person(chain: &[Seen], here: &Here) -> Option<Proof> {
    let (sender, top) = (chain.first()?, chain.last()?);
    if below_a_server(chain, here) {
        return None;
    }
    // Started from outside this container. A parent that has exited leaves pid 1, never 0.
    if top.ppid == 0 && top.pid != 1 {
        return Some(Proof::OutsideContainer);
    }
    let parents = &chain[1..];
    if sender.tty && parents.iter().any(|p| p.terminal) {
        return Some(Proof::Terminal);
    }
    if parents.iter().any(|p| p.desktop_shell) {
        return Some(Proof::Desktop);
    }
    // A parent run by root shows that somebody logged in only for a process root does not run: where root runs everything, any
    // program can have such a parent, by any name.
    if let Some(proof) = parents.iter().filter(|p| p.root && !sender.root).find_map(|p| login_program(&p.name)) {
        return Some(proof);
    }
    if !here.sessions {
        return (sender.tty && !sender.root && parents.iter().any(|p| p.root && p.pid != 1)).then_some(Proof::Login);
    }
    chain.iter().any(|p| p.logged_in).then_some(Proof::Login)
}

/// The programs that let a person in over the network or from a console. Only one that root runs counts, for a process it does not.
fn login_program(name: &str) -> Option<Proof> {
    match name {
        "sshd" | "sshd-session" | "dropbear" | "tailscaled" => Some(Proof::Ssh),
        "login" => Some(Proof::Login),
        _ => None,
    }
}

/// Whether the chain runs below an AgentMux server, this one or another: whoever started the server did not start what runs
/// below it.
fn below_a_server(chain: &[Seen], here: &Here) -> bool {
    chain.iter().any(|p| p.pid == here.srv) || of_another_server(chain, here)
}

/// Whether the chain runs below another AgentMux server on this machine: its panes and its agents look alike from here.
/// The process itself is not told by its name, which `agentmux-srv open` and the server's other commands share.
fn of_another_server(chain: &[Seen], here: &Here) -> bool {
    chain.iter().skip(1).any(|p| p.pid != here.srv && p.name.starts_with("agentmux-srv"))
        || chain.iter().filter_map(|p| server_group(&p.cgroup)).any(|group| Some(group) != server_group(&here.srv_cgroup))
}

/// The control group an AgentMux server made for itself and its agents, in a cgroup path.
fn server_group(cgroup: &str) -> Option<&str> {
    cgroup.split('/').find(|part| part.starts_with("agentmux-srv-") && part.ends_with(".scope"))
}

/// The login session a cgroup path is in: `/user.slice/user-<uid>.slice/session-<id>.scope`. Not a group of that name inside
/// the user's own service manager, where the user may name groups.
fn login_session(cgroup: &str) -> Option<&str> {
    let mut parts = cgroup.split('/').filter(|p| !p.is_empty());
    let (slice, user, session) = (parts.next()?, parts.next()?, parts.next()?);
    let named = |s: &str, before: &str, after: &str| s.strip_prefix(before).and_then(|s| s.strip_suffix(after)).is_some_and(|id| !id.is_empty());
    (slice == "user.slice" && named(user, "user-", ".slice") && named(session, "session-", ".scope")).then_some(session)
}

/// The system's record of a login session, which root writes; empty when there is none.
fn session_record(session: &str) -> String {
    let id = session.strip_prefix("session-").and_then(|s| s.strip_suffix(".scope")).unwrap_or_default();
    std::fs::read_to_string(Path::new("/run/systemd/sessions").join(id)).unwrap_or_default()
}

/// Whether a session's record says that a person logged in to it. Other sessions are for work in the background, a greeter, a
/// lock screen, a user's service manager, or a login that is not complete yet. No record, or none that can be read, is no login.
fn is_a_persons_login(record: &str) -> bool {
    record.lines().find_map(|l| l.strip_prefix("CLASS=")).is_some_and(|class| matches!(class, "user" | "user-early" | "user-light" | "user-early-light"))
}

/// Whether `pid`, in `cgroup`, is the process that a person's login session was opened for, by the session's record. What opens
/// one (ssh, the console's login, the desktop's login screen) is run by root.
fn opened_a_login(pid: u32, root: bool, cgroup: &str, record_of: impl Fn(&str) -> String) -> bool {
    let opened_it = |record: String| is_a_persons_login(&record) && is_open(&record) && is_opened_for(&record, pid);
    root && login_session(cgroup).map(record_of).is_some_and(opened_it)
}

/// Whether a session's record says that the login goes on. A session whose login has ended is `closing` for as long as anything
/// is left in it.
fn is_open(record: &str) -> bool {
    record.lines().find_map(|l| l.strip_prefix("STATE=")).is_some_and(|state| matches!(state, "opening" | "online" | "active"))
}

/// Whether a session's record says that it was opened for process `pid`.
fn is_opened_for(record: &str, pid: u32) -> bool {
    record.lines().find_map(|l| l.strip_prefix("LEADER=")).and_then(|leader| leader.parse().ok()) == Some(pid)
}

/// Whether a process name is tmux's (its server is `tmux: server`, a client `tmux: client`).
fn is_tmux(name: &str) -> bool {
    name == "tmux" || name.starts_with("tmux:")
}

/// The tmux server a chain runs under. None for what runs below an AgentMux server: the person may be attached to the tmux they
/// started that server in.
fn tmux_server_of(chain: &[Seen], here: &Here) -> Option<u32> {
    if below_a_server(chain, here) {
        return None;
    }
    chain.iter().skip(1).find(|p| is_tmux(&p.name)).map(|p| p.pid)
}

impl Here {
    /// For a server that asks.
    pub(super) fn of_this_server() -> Self {
        let own = std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default();
        Here { srv: std::process::id(), srv_cgroup: cgroup_in(&own).unwrap_or_default(), sessions: has_login_sessions() }
    }

    /// For a command that asks about itself while no server runs: neither it nor its control group is a server's.
    pub(super) fn with_no_server() -> Self {
        Here { sessions: has_login_sessions(), ..Here::default() }
    }
}

pub(super) fn has_login_sessions() -> bool {
    let release = std::fs::read_to_string("/proc/sys/kernel/osrelease").unwrap_or_default();
    !release.to_ascii_lowercase().contains("microsoft") && Path::new("/run/systemd/system").is_dir()
}

/// What is read about each process of `chain`; one that exited meanwhile is left out.
fn read(chain: &[u32]) -> Vec<Seen> {
    let apps = InstalledApps::read(&APP_DIRS.map(Path::new));
    chain.iter().filter_map(|pid| read_one(*pid, &apps)).collect()
}

fn read_one(pid: u32, apps: &InstalledApps) -> Option<Seen> {
    let text = |file: &str| std::fs::read_to_string(format!("/proc/{pid}/{file}")).ok();
    let (name, ppid, tty) = parse_stat(&text("stat")?)?;
    let cgroup = text("cgroup").and_then(|c| cgroup_in(&c)).unwrap_or_default();
    let program = std::fs::read_link(format!("/proc/{pid}/exe")).ok().map(present_path).filter(|p| only_root_writes(p));
    let root = text("status").and_then(|s| real_uid(&s)) == Some(0);
    Some(Seen {
        pid,
        ppid,
        name,
        tty,
        root,
        logged_in: opened_a_login(pid, root, &cgroup, session_record),
        cgroup,
        desktop_shell: program.as_deref().is_some_and(is_desktop_shell),
        terminal: program.as_deref().is_some_and(|p| is_terminal_server(p) || apps.has(p)),
    })
}

/// The name, the parent and whether there is a controlling terminal, from `/proc/<pid>/stat`. The name is in parentheses and
/// may hold any character, so the fields are counted from the last one.
fn parse_stat(stat: &str) -> Option<(String, u32, bool)> {
    let (open, close) = (stat.find('(')?, stat.rfind(')')?);
    let mut rest = stat.get(close + 1..)?.split_whitespace();
    let ppid = rest.nth(1)?.parse().ok()?;
    // state, ppid, pgrp, session, tty_nr
    let tty: i64 = rest.nth(2)?.parse().ok()?;
    Some((stat.get(open + 1..close)?.to_string(), ppid, tty != 0))
}

/// The real uid in `/proc/<pid>/status`. Not the owner of `/proc/<pid>`, which is root for a process that hides its memory.
fn real_uid(status: &str) -> Option<u32> {
    status.lines().find_map(|l| l.strip_prefix("Uid:"))?.split_whitespace().next()?.parse().ok()
}

/// The cgroup path in `/proc/<pid>/cgroup`: the v2 one, or systemd's own on a system that has only v1.
fn cgroup_in(text: &str) -> Option<String> {
    let path = |after: &str| text.lines().find_map(|l| l.split_once(after)).map(|(_, path)| path.to_string());
    path(":name=systemd:").or_else(|| text.lines().find_map(|l| l.strip_prefix("0::")).map(str::to_string))
}

/// Where a program is now, when a package upgrade replaced the file it was started from.
fn present_path(exe: PathBuf) -> PathBuf {
    match exe.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
        Some(path) => PathBuf::from(path),
        None => exe,
    }
}

/// Whether root alone can change the file at `path`.
fn only_root_writes(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.uid() == 0 && m.mode() & 0o022 == 0)
}

fn file_name(path: &Path) -> &str {
    path.file_name().and_then(|n| n.to_str()).unwrap_or_default()
}

/// The desktops that start an app as their own child.
fn is_desktop_shell(program: &Path) -> bool {
    ["gnome-shell", "plasmashell", "cinnamon", "budgie-panel"].contains(&file_name(program))
}

/// GNOME Terminal's shells belong to its server, which no desktop entry names.
fn is_terminal_server(program: &Path) -> bool {
    file_name(program) == "gnome-terminal-server"
}

/// Where a machine's desktop entries are, the ones root installs.
const APP_DIRS: [&str; 3] = ["/usr/share/applications", "/usr/local/share/applications", "/var/lib/snapd/desktop/applications"];

/// The programs of the terminals and code editors installed for the whole machine, by their desktop entries.
#[derive(Debug, Default)]
struct InstalledApps {
    programs: Vec<PathBuf>,
}

impl InstalledApps {
    fn read(dirs: &[&Path]) -> Self {
        let entries = dirs.iter().filter_map(|d| std::fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path());
        let programs = entries
            .filter(|p| p.extension().is_some_and(|x| x == "desktop") && only_root_writes(p))
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .filter_map(|text| terminal_program(&text))
            .filter_map(|program| resolve(&program))
            .collect();
        InstalledApps { programs }
    }

    fn has(&self, program: &Path) -> bool {
        let program = std::fs::canonicalize(program).unwrap_or_else(|_| program.to_path_buf());
        self.programs.contains(&program)
    }
}

/// The program a desktop entry starts, when the entry is a terminal's or a code editor's with a window of its own.
fn terminal_program(entry: &str) -> Option<String> {
    let main = entry.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    let (mut exec, mut kind, mut in_terminal) = (None, false, false);
    for line in main {
        let Some((key, value)) = line.split_once('=') else { continue };
        match key.trim() {
            "Exec" => exec = Some(value.trim()),
            "Categories" => kind = value.split(';').any(|c| matches!(c.trim(), "TerminalEmulator" | "IDE")),
            "Terminal" => in_terminal = value.trim() == "true",
            _ => {}
        }
    }
    if !kind || in_terminal {
        return None;
    }
    let program = exec?.split_whitespace().next()?.trim_matches('"');
    (!program.is_empty()).then(|| program.to_string())
}

/// The file a desktop entry's program is.
fn resolve(program: &str) -> Option<PathBuf> {
    if program.starts_with('/') {
        return std::fs::canonicalize(program).ok();
    }
    ["/usr/bin", "/usr/local/bin", "/bin"].iter().find_map(|dir| std::fs::canonicalize(Path::new(dir).join(program)).ok())
}

#[cfg(test)]
#[path = "tests/person_run_tests.rs"]
mod tests;
