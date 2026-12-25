// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Reclaim the data dir from an srv that an earlier launcher left behind.
//!
//! srv takes an exclusive `flock` on `<data_dir>/srv.lock` and writes its PID
//! into it (`crates/srv-core/src/backend/base.rs`, `acquire_data_dir_lock`). If an
//! srv outlives its launcher, every later launch's srv fails on that lock and
//! the app cannot be opened (2026-10-11: macOS "Quit & Reopen" left one
//! behind). An srv still holding the lock whose launcher is gone (it was
//! reparented to launchd/init) is stale: stop it, and start fresh.
//!
//! Only a process that is an `agentmux-srv` binary is stopped, and never one
//! started headless (`--headless` / `AGENTMUX_HEADLESS=1`), which runs on its
//! own by design (the caller is told, [`Reclaim::HeadlessRunning`], so it can say so
//! and not try to start a second srv on the same folder), and never one whose parent is still an AgentMux launcher:
//! winning the single-instance socket isn't proof enough on its own, since two
//! local builds of one checkout can share a data dir with different sockets.

use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::time::{Duration, Instant};

/// Name of srv's data-dir lock file. Mirrors `SRV_DATA_LOCK_FILE` in
/// `crates/srv-core/src/backend/base.rs`.
const SRV_LOCK_FILE: &str = "srv.lock";

/// How long a stale srv gets to exit after SIGTERM (it closes its agents
/// first) before its whole process group is killed.
const TERM_GRACE: Duration = Duration::from_secs(10);

/// What [`reclaim_stale_srv_lock`] found.
#[derive(Debug, PartialEq, Eq)]
pub enum Reclaim {
    /// Nobody holds the lock, or a stale srv was stopped: the srv spawn that follows can take it.
    Free,
    /// An srv started headless holds it (process `pid`). It runs on its own by design and is not stopped; a second srv
    /// on this folder would fail on the lock.
    HeadlessRunning { pid: i32 },
    /// Something holds the lock that is not stopped (another instance's srv, another program, one that would not stop):
    /// the srv spawn that follows fails on the lock and says so.
    Left,
}

/// The title and the words for a person who opens AgentMux while an srv started headless holds its folder: it is running,
/// without a window; here is how to use it, and how to get the app window instead. Not the splash's bare "interrupted".
/// `stable_exe` is what started this launcher: the portable tarball's start script has no `open` or `stop` of its own.
pub fn headless_running_words(pid: i32, stable_exe: Option<&Path>) -> (&'static str, String) {
    let tarball = stable_exe.and_then(Path::file_name).is_some_and(|name| name == "agentmux.sh");
    let what_to_do = if tarball {
        format!("To use the app window instead, stop it with `kill {pid}` in a terminal, then open AgentMux again.")
    } else {
        "Open it in your browser with `agentmux open` in a terminal.\n\nTo use the app window instead, stop it with `agentmux stop`, then open AgentMux again.".to_string()
    };
    (
        "AgentMux is already running",
        format!("AgentMux is already running without a window on this computer (process {pid}).\n\n{what_to_do}"),
    )
}

/// [`headless_running_words`] for this launch. What started it was noted, and its name taken out of the environment,
/// before anything else ran (`autostart::take_stable_exe_env`), so it is asked for there.
fn headless_running_words_here(pid: i32) -> (&'static str, String) {
    headless_running_words(pid, crate::autostart::stable_target().ok().as_deref())
}

/// [`reclaim_stale_srv_lock`], and when a server started headless runs this folder: say what is running and how to use it
/// or replace it, and stop. A second srv would fail on the folder's lock, and the splash would end on a bare "interrupted".
/// The single-instance socket goes before the box, so a launch made while it is up is not handed to this one.
pub fn reclaim_or_say_headless_running(data_dir: &Path, socket_path: &str) {
    if let Reclaim::HeadlessRunning { pid } = reclaim_stale_srv_lock(data_dir) {
        let (title, body) = headless_running_words_here(pid);
        crate::log(&format!("a headless srv (pid {pid}) holds the data dir; told the person and exiting"));
        let _ = std::fs::remove_file(socket_path);
        tell_the_person(title, &body);
        std::process::exit(0);
    }
}

/// Print the words for a terminal, and show them where a desktop launch can see them.
fn tell_the_person(title: &str, body: &str) {
    eprintln!("{body}");
    crate::install_gate::show_start_failure(title, body);
}

/// Whether an `agentmux-srv` was started headless (Headless or Web: no launcher, no window host), from its arguments and its
/// arguments with its environment (`ps` without and with `e`); either one that could not be read counts as not. The rules are
/// srv's own (`agentmux_common::server_kind::from_launch`), over the words `ps` shows.
fn started_headless(args: Option<&str>, with_env: Option<&str>) -> bool {
    let words: Vec<&str> = args.map(|c| c.split_whitespace().collect()).unwrap_or_default();
    let env_word = |name: &str| with_env.and_then(|c| c.split_whitespace().find_map(|w| w.strip_prefix(name)?.strip_prefix('=')));
    agentmux_common::server_kind::from_launch(&words, env_word("AGENTMUX_HEADLESS"), env_word(agentmux_common::server_kind::ENV))
        .is_ok_and(|kind| kind.is_hostless())
}

/// Whether the srv with this process id wrote, beside the lock, that it has no launcher. A headless srv that refuses other
/// programs its memory (Linux) also refuses its environment, so an environment-only start is read as a desktop srv from `ps`
/// alone, and the srv's own word is what says otherwise.
fn recorded_headless(data_dir: &Path, pid: i32) -> bool {
    std::fs::read_to_string(data_dir.join(agentmux_common::server_kind::KIND_FILE))
        .is_ok_and(|text| agentmux_common::server_kind::record_says_hostless(&text, i64::from(pid)))
}

/// If `<data_dir>/srv.lock` is held, stop the stale srv holding it. Returns
/// once the lock is free, or the holder can't be stopped (the srv spawn that
/// follows then fails and reports it as before), or says that a headless srv
/// holds it.
pub fn reclaim_stale_srv_lock(data_dir: &Path) -> Reclaim {
    let lock_path = data_dir.join(SRV_LOCK_FILE);
    if lock_is_free(&lock_path) {
        return Reclaim::Free;
    }
    // srv records its PID in the lock file; one from a release before that
    // left it empty, so fall back to asking lsof who has the file open.
    let recorded = std::fs::read_to_string(&lock_path)
        .ok()
        .and_then(|s| s.trim().parse::<i32>().ok())
        .filter(|pid| *pid > 1);
    let Some(pid) = recorded.or_else(|| lock_holder_via_lsof(&lock_path)) else {
        crate::log(&format!(
            "stale-srv: {} is held but its holder can't be identified; leaving it",
            lock_path.display()
        ));
        return Reclaim::Left;
    };
    // `comm` is the executable as one field (a full path on macOS, which can
    // hold spaces: `/Volumes/AgentMux 3/...`; the first 15 characters of the
    // name on Linux). Only its file name ever goes into the log: another
    // process' arguments and environment can hold secrets.
    let Some(comm) = ps_field(pid, "comm=", false) else {
        crate::log(&format!("stale-srv: lock names pid {pid}, which isn't running; leaving it"));
        return Reclaim::Left;
    };
    let exe_name = Path::new(&comm)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !exe_name.starts_with("agentmux-srv") {
        crate::log(&format!("stale-srv: lock names pid {pid} ({exe_name}), which isn't agentmux-srv; leaving it"));
        return Reclaim::Left;
    }
    if started_headless(ps_field(pid, "command=", false).as_deref(), ps_field(pid, "command=", true).as_deref()) || recorded_headless(data_dir, pid) {
        crate::log(&format!("stale-srv: pid {pid} is a headless srv using this data dir; leaving it"));
        return Reclaim::HeadlessRunning { pid };
    }

    // Only an srv whose launcher is really gone: winning this launcher's
    // single-instance socket doesn't prove nobody else owns the data dir (two
    // local builds of one checkout have different socket hashes but the same
    // data dir). An orphan is reparented to launchd/init (PPID 1); one whose
    // parent is still an AgentMux process belongs to a running app.
    let ppid = ps_field(pid, "ppid=", false).and_then(|p| p.trim().parse::<i32>().ok());
    if let Some(ppid) = ppid.filter(|p| *p > 1) {
        let parent = ps_field(ppid, "comm=", false)
            .and_then(|c| Path::new(&c).file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        if parent.to_ascii_lowercase().contains("agentmux") {
            crate::log(&format!(
                "stale-srv: srv pid {pid} still has its launcher (pid {ppid}, {parent}); another instance owns this data dir, leaving it"
            ));
            return Reclaim::Left;
        }
    }

    crate::log(&format!(
        "stale-srv: srv pid {pid} still holds {} with no launcher; stopping it so this launch can start",
        lock_path.display()
    ));
    unsafe { libc::kill(pid, libc::SIGTERM) };
    if wait_for_free(&lock_path, TERM_GRACE) {
        crate::log(&format!("stale-srv: pid {pid} exited after SIGTERM; lock is free"));
        kill_orphaned_agents(data_dir, pid);
        return Reclaim::Free;
    }
    // srv leads its own process group (srv_spawner's process_group(0)); take
    // what else is in it down with it.
    let target = if unsafe { libc::getpgid(pid) } == pid { -pid } else { pid };
    unsafe { libc::kill(target, libc::SIGKILL) };
    if wait_for_free(&lock_path, Duration::from_secs(3)) {
        crate::log(&format!("stale-srv: pid {pid} killed; lock is free"));
        kill_orphaned_agents(data_dir, pid);
        Reclaim::Free
    } else {
        crate::log(&format!("stale-srv: lock still held after killing pid {pid}"));
        Reclaim::Left
    }
}

/// The stale srv is gone; its agent CLIs lead their own process groups and
/// are still running unless it closed them. End them (`agent_roots`).
fn kill_orphaned_agents(data_dir: &Path, pid: i32) {
    let Ok(pid) = u32::try_from(pid) else { return };
    if let Some(done) = agentmux_common::agent_roots::kill_orphans(data_dir, pid) {
        crate::log(&format!(
            "stale-srv: ended its agent CLIs: {} agent cgroup(s), {} CLI process group(s); {} had already exited",
            done.cgroups, done.groups, done.gone
        ));
    }
}

/// True when nobody holds the lock (or the file doesn't exist). Takes and
/// immediately releases the lock; the srv spawned next takes it for real.
fn lock_is_free(lock_path: &Path) -> bool {
    let Ok(file) = std::fs::OpenOptions::new().read(true).open(lock_path) else {
        return true;
    };
    let fd = file.as_raw_fd();
    if unsafe { libc::flock(fd, libc::LOCK_EX | libc::LOCK_NB) } == 0 {
        unsafe { libc::flock(fd, libc::LOCK_UN) };
        true
    } else {
        false
    }
}

fn wait_for_free(lock_path: &Path, within: Duration) -> bool {
    let deadline = Instant::now() + within;
    while Instant::now() < deadline {
        if lock_is_free(lock_path) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    lock_is_free(lock_path)
}

/// The process that has `lock_path` open, for a lock file without a recorded
/// PID: an agentmux-srv among the holders if there is one, else the first.
/// The checks in [`reclaim_stale_srv_lock`] still apply to it.
fn lock_holder_via_lsof(lock_path: &Path) -> Option<i32> {
    let pids: Vec<i32> = processes_with_file_open(lock_path)
        .into_iter()
        .filter(|pid| *pid > 1 && *pid != std::process::id() as i32)
        .collect();
    pids.iter()
        .copied()
        .find(|pid| {
            ps_field(*pid, "comm=", false)
                .and_then(|c| Path::new(&c).file_name().map(|n| n.to_string_lossy().starts_with("agentmux-srv")))
                .unwrap_or(false)
        })
        .or_else(|| pids.first().copied())
}

/// PIDs with `path` open. macOS: `lsof -t`, part of the base system.
#[cfg(not(target_os = "linux"))]
fn processes_with_file_open(path: &Path) -> Vec<i32> {
    let Ok(out) = std::process::Command::new("/usr/sbin/lsof")
        .arg("-t")
        .arg("--")
        .arg(path)
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter_map(|l| l.trim().parse::<i32>().ok())
        .collect()
}

/// PIDs with `path` open. Linux: read `/proc/<pid>/fd` directly, since
/// `lsof` isn't installed everywhere (the AppImage doesn't bundle it and the
/// packages declare no dependencies). Only this user's processes are
/// readable, which is all an srv we could stop can be.
#[cfg(target_os = "linux")]
fn processes_with_file_open(path: &Path) -> Vec<i32> {
    let Ok(target) = std::fs::canonicalize(path) else {
        return Vec::new();
    };
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    procs
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse::<i32>().ok())
        .filter(|pid| {
            std::fs::read_dir(format!("/proc/{pid}/fd"))
                .map(|fds| fds.flatten().any(|fd| std::fs::read_link(fd.path()).is_ok_and(|l| l == target)))
                .unwrap_or(false)
        })
        .collect()
}

/// One `ps` field for `pid` (`ww`: untruncated; `with_env`: append the
/// process' environment, `ps e`), or `None` if it isn't running. Never log
/// the result: it can hold another process' secrets.
fn ps_field(pid: i32, field: &str, with_env: bool) -> Option<String> {
    let flags = if with_env { "eww" } else { "ww" };
    let out = std::process::Command::new("/bin/ps")
        .args([flags, "-o", field, "-p", &pid.to_string()])
        .output()
        .ok()?;
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (out.status.success() && !s.is_empty()).then_some(s)
}

#[cfg(test)]
mod tests {
    #[cfg(target_os = "linux")]
    #[test]
    fn a_running_headless_server_is_said_in_a_box_not_only_printed() {
        if crate::install_gate::box_probe::inside() {
            let (title, body) = headless_running_words(4242, None);
            tell_the_person(title, &body);
            return;
        }
        let test = concat!(module_path!(), "::a_running_headless_server_is_said_in_a_box_not_only_printed");
        let (shown, start_window_closed) = crate::install_gate::box_probe::shown_by(test, &[]);
        assert!(shown.contains("--title=AgentMux is already running") && shown.contains("without a window"), "{shown}");
        assert!(start_window_closed);
    }

    use super::*;

    #[test]
    fn a_srv_that_wrote_that_it_has_no_launcher_is_not_taken_for_a_stale_desktop_one() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!recorded_headless(dir.path(), 4242), "no file");
        std::fs::write(dir.path().join(agentmux_common::server_kind::KIND_FILE), "4242 hostless").unwrap();
        assert!(recorded_headless(dir.path(), 4242));
        assert!(!recorded_headless(dir.path(), 4243), "a record of another process says nothing");
    }

    #[test]
    fn a_missing_or_unheld_lock_is_free() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join(SRV_LOCK_FILE);
        assert!(lock_is_free(&lock), "missing file");
        std::fs::write(&lock, "12345").unwrap();
        assert!(lock_is_free(&lock), "file nobody holds");
    }

    #[test]
    fn a_held_lock_is_not_free_and_is_left_alone_without_a_live_srv() {
        let dir = tempfile::tempdir().unwrap();
        let lock = dir.path().join(SRV_LOCK_FILE);
        let holder = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .open(&lock)
            .unwrap();
        assert_eq!(unsafe { libc::flock(holder.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) }, 0);
        assert!(!lock_is_free(&lock));

        // The lock names this test process, which isn't agentmux-srv: nothing
        // may be signalled, and the lock stays held.
        std::fs::write(&lock, std::process::id().to_string()).unwrap();
        assert_eq!(reclaim_stale_srv_lock(dir.path()), Reclaim::Left);
        assert!(!lock_is_free(&lock));
    }

    #[test]
    fn a_free_lock_is_free() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(reclaim_stale_srv_lock(dir.path()), Reclaim::Free);
    }

    #[test]
    fn an_srv_started_headless_is_told_from_either_its_arguments_or_its_environment() {
        assert!(started_headless(Some("/x/agentmux-srv --headless --web-port 7380"), None));
        assert!(started_headless(None, Some("/x/agentmux-srv HOME=/h AGENTMUX_HEADLESS=1 PATH=/bin")));
        assert!(started_headless(None, Some("/x/agentmux-srv AGENTMUX_HEADLESS=true")));
        assert!(!started_headless(Some("/x/agentmux-srv --wavedata /d"), Some("/x/agentmux-srv HOME=/h AGENTMUX_HEADLESS=0")));
        assert!(!started_headless(None, None), "nothing read is not headless");
        // A workspace (the `web` server kind) starts without a launcher too, by the flag or the variable.
        assert!(started_headless(Some("/x/agentmux-srv --server-kind web"), None));
        assert!(started_headless(None, Some("/x/agentmux-srv AGENTMUX_SERVER_KIND=web HOME=/h")));
        assert!(!started_headless(Some("/x/agentmux-srv --headless --server-kind desktop"), None), "a contradiction never starts");
    }

    #[test]
    fn the_words_for_a_running_headless_srv_say_what_it_is_and_what_to_do() {
        let (title, body) = headless_running_words(4242, None);
        assert_eq!(title, "AgentMux is already running");
        assert!(body.contains("without a window") && body.contains("4242"), "{body}");
        assert!(body.contains("`agentmux open`") && body.contains("`agentmux stop`"), "{body}");
        assert!(!body.to_lowercase().contains("interrupted"));
    }

    /// The portable tarball's `agentmux` command is its start script, which has no `stop` or `open`: naming them would
    /// only bring this box back.
    #[test]
    fn a_tarball_install_is_told_a_command_that_stops_the_server() {
        let script = Path::new("/home/person/.local/share/agentmux/AgentMux/agentmux.sh");
        let (_, body) = headless_running_words(4242, Some(script));
        assert!(body.contains("`kill 4242`"), "{body}");
        assert!(!body.contains("agentmux stop") && !body.contains("agentmux open"), "{body}");
        let (_, other) = headless_running_words(4242, Some(Path::new("/home/person/AgentMux.AppImage")));
        assert!(other.contains("`agentmux stop`"), "{other}");
    }

    /// The same, as a launch learns it: from the environment at startup, which is then emptied. Runs again in a process of
    /// its own, since what startup notes is the whole launcher's.
    #[test]
    fn a_tarball_start_is_still_known_after_startup_took_its_name_from_the_environment() {
        const ALONE: &str = "AGENTMUX_TEST_TARBALL_BOX";
        if std::env::var_os(ALONE).is_none() {
            let dir = tempfile::tempdir().unwrap();
            let script = dir.path().join("agentmux.sh");
            std::fs::write(&script, "#!/bin/sh\n").unwrap();
            let test = concat!(module_path!(), "::a_tarball_start_is_still_known_after_startup_took_its_name_from_the_environment");
            let out = std::process::Command::new(std::env::current_exe().unwrap())
                .args([test.split_once("::").unwrap().1, "--exact"])
                .env(ALONE, "1")
                .env("AGENTMUX_STABLE_EXE", &script)
                .output()
                .unwrap();
            let said = String::from_utf8_lossy(&out.stdout);
            assert!(out.status.success() && said.contains("1 passed"), "{said}");
            return;
        }
        crate::autostart::take_stable_exe_env();
        let (_, body) = headless_running_words_here(4242);
        assert!(body.contains("`kill 4242`"), "{body}");
    }
}
