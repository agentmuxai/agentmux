// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether the terminal window a sign-in runs in (`cli_login::open_login_terminal`) is still open.
//!
//! The window is opened fire-and-forget, so nothing said when the person closed it: the pane kept
//! "Waiting for you to finish logging in" until its five minutes ran out. The panel asks
//! `get_cli_login_status`, which reports `terminal_open` from here.
//!
//! - Windows: the console is opened by a `cmd /c start /wait` that stays alive until the console closes, so that
//!   process is kept and asked.
//! - macOS and Linux: the shell in the window writes its pid to a file as its first act, and the pid is asked
//!   whether it is still there. A terminal emulator that hands the window to a server process (gnome-terminal)
//!   makes the process we spawn exit at once, so its own exit says nothing.
//!
//! One terminal is watched: a newer sign-in replaces the one before it, and each sign-in is told the number of its own
//! terminal so that it asks about that one. `None` means unknown (nothing opened, or the shell has not written its pid
//! yet), which the caller treats as open.

use parking_lot::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};

enum Watch {
    #[cfg(unix)]
    PidFile(std::path::PathBuf),
    #[cfg(windows)]
    Console(std::process::Child),
}

/// The watched terminal, the number its sign-in was told, and whether it was seen closing.
struct Current {
    id: u64,
    watch: Watch,
    closed: bool,
}

static CURRENT: Mutex<Option<Current>> = Mutex::new(None);
static NEXT_ID: AtomicU64 = AtomicU64::new(1);

/// Makes `watch` the watched terminal and returns its number, which `open_login_terminal` hands to the sign-in that
/// opened it. Whatever was watched before is dropped, and its pid file removed.
fn install(watch: Watch) -> u64 {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let old = CURRENT.lock().replace(Current { id, watch, closed: false });
    #[cfg(unix)]
    if let Some(Current { watch: Watch::PidFile(old), .. }) = old {
        let _ = std::fs::remove_file(old);
    }
    #[cfg(not(unix))]
    drop(old);
    id
}

/// Starts watching a console on Windows, whose `start /wait` process is `child`.
#[cfg(windows)]
pub(crate) fn watch_console(child: std::process::Child) -> u64 {
    install(Watch::Console(child))
}

/// The shell text that starts a watch, and the watch's number: the shell records its own pid in the watch's file.
#[cfg(unix)]
pub(crate) fn watch_prelude() -> (String, u64) {
    let path = std::env::temp_dir().join(format!("agentmux-login-{}-{}.pid", std::process::id(), uuid::Uuid::new_v4()));
    let prelude = pid_prelude(&path);
    (prelude, install(Watch::PidFile(path)))
}

#[cfg(unix)]
fn pid_prelude(path: &std::path::Path) -> String {
    format!("echo $$ > {}; ", agentmux_common::shell_quote::posix_single_quote(&path.to_string_lossy()))
}

#[cfg(unix)]
fn pid_alive(pid: u32) -> bool {
    // Signal 0 only checks: it fails with ESRCH when the process is gone and with EPERM when it is someone else's.
    unsafe { libc::kill(pid as libc::pid_t, 0) == 0 || std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM) }
}

/// The pid the shell wrote to its file, or `None` before it has written one.
#[cfg(unix)]
fn pid_in(path: &std::path::Path) -> Option<u32> {
    std::fs::read_to_string(path).ok()?.trim().parse::<u32>().ok()
}

/// One look at a pid file: whether the shell that wrote it is still there, or `None` before it has written its pid.
#[cfg(unix)]
fn look(path: &std::path::Path) -> Option<bool> {
    Some(pid_alive(pid_in(path)?))
}

/// One look at the terminal being watched.
fn look_at(watch: &mut Watch) -> Option<bool> {
    match watch {
        #[cfg(unix)]
        Watch::PidFile(path) => look(path),
        #[cfg(windows)]
        Watch::Console(child) => match child.try_wait() {
            Ok(None) => Some(true),
            Ok(Some(_)) => Some(false),
            Err(_) => None,
        },
    }
}

/// Whether the terminal that sign-in `id` opened is still open; `None` when that cannot be told. `None` for `id` asks
/// about whichever terminal is watched.
pub(crate) fn terminal_open(id: Option<u64>) -> Option<bool> {
    ask(CURRENT.lock().as_mut()?, id)
}

/// Closes the watched terminal: the person cancelled the sign-in that ran in it, and its window must not stay open (a shell that
/// waits for Enter after the CLI, a wizard waiting for an answer). Best effort: a terminal already closed, or one whose shell has
/// not written its pid yet, is left alone.
pub(crate) fn close_current() {
    if let Some(current) = CURRENT.lock().as_mut() {
        close(current);
    }
}

fn close(current: &mut Current) {
    if current.closed || look_at(&mut current.watch) != Some(true) {
        return;
    }
    // The shell of the window (unix) or the `start /wait` that holds the console (Windows): taking it takes the window.
    let pid = match &current.watch {
        #[cfg(unix)]
        Watch::PidFile(path) => pid_in(path),
        #[cfg(windows)]
        Watch::Console(child) => Some(child.id()),
    };
    if let Some(pid) = pid {
        if let Err(e) = agentmux_common::process::kill_pid(pid) {
            tracing::warn!(pid, error = %e, "close_current: could not close the sign-in terminal");
        }
    }
}

/// A terminal seen closed stays closed until a newer sign-in replaces it, and a question about an older sign-in's
/// terminal is unknown: the newer one is not its terminal.
fn ask(current: &mut Current, id: Option<u64>) -> Option<bool> {
    if id.is_some_and(|id| id != current.id) {
        return None;
    }
    if current.closed {
        return Some(false);
    }
    let open = look_at(&mut current.watch);
    if open == Some(false) {
        current.closed = true;
        #[cfg(unix)]
        if let Watch::PidFile(path) = &current.watch {
            let _ = std::fs::remove_file(path);
        }
    }
    open
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn pid_file(body: &str) -> (tempfile::TempDir, std::path::PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("t.pid");
        std::fs::write(&path, body).unwrap();
        (dir, path)
    }

    #[test]
    fn a_shell_that_has_not_written_its_pid_is_unknown() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(look(&dir.path().join("none.pid")), None);
    }

    #[test]
    fn a_live_pid_is_open() {
        let (_dir, path) = pid_file(&format!("{}\n", std::process::id()));
        assert_eq!(look(&path), Some(true));
    }

    #[test]
    fn a_pid_that_is_gone_is_closed() {
        // The largest pid there can be: no process has it (kill answers ESRCH).
        let (_dir, path) = pid_file(&i32::MAX.to_string());
        assert_eq!(look(&path), Some(false));
    }

    #[test]
    fn text_that_is_not_a_pid_is_unknown() {
        let (_dir, path) = pid_file("not a pid");
        assert_eq!(look(&path), None);
    }

    #[test]
    fn the_prelude_quotes_the_path_and_writes_the_shells_pid() {
        let prelude = pid_prelude(std::path::Path::new("/tmp/it's here.pid"));
        assert!(prelude.starts_with("echo $$ > '") && prelude.ends_with("; "), "{prelude}");
        assert!(!prelude.contains("it's here"), "the quote in the path is escaped: {prelude}");
    }

    fn watching(id: u64, pid: &str) -> (tempfile::TempDir, Current) {
        let (dir, path) = pid_file(pid);
        (dir, Current { id, watch: Watch::PidFile(path), closed: false })
    }

    #[test]
    fn a_closed_terminal_stays_closed_on_every_later_look() {
        let (_dir, mut current) = watching(1, &i32::MAX.to_string());
        assert_eq!(ask(&mut current, Some(1)), Some(false));
        // The pid file is gone after the first look; the verdict is kept.
        assert_eq!(ask(&mut current, Some(1)), Some(false));
        assert_eq!(ask(&mut current, None), Some(false));
    }

    #[test]
    fn an_open_terminal_is_open() {
        let (_dir, mut current) = watching(1, &std::process::id().to_string());
        assert_eq!(ask(&mut current, Some(1)), Some(true));
    }

    #[test]
    fn closing_takes_the_shell_of_an_open_terminal_and_leaves_a_closed_one_alone() {
        let mut shell = std::process::Command::new("sleep").arg("30").spawn().unwrap();
        let (_dir, mut current) = watching(1, &shell.id().to_string());
        close(&mut current);
        // The shell got the signal: it ends at once, where `sleep 30` alone would run for half a minute.
        let status = shell.wait().unwrap();
        assert!(!status.success());
        // One that is already gone: nothing is signalled (the pid is nobody's), and nothing fails.
        let (_dir2, mut gone) = watching(2, &i32::MAX.to_string());
        close(&mut gone);
    }

    #[test]
    fn a_question_about_another_sign_ins_terminal_is_unknown() {
        let (_dir, mut current) = watching(2, &i32::MAX.to_string());
        assert_eq!(ask(&mut current, Some(1)), None);
        assert!(!current.closed, "the older sign-in's question must not end the newer one's terminal");
    }
}
