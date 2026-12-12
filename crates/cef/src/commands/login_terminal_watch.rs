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
//! One terminal is watched: a newer sign-in replaces the one before it. `None` means unknown (nothing opened, or the
//! shell has not written its pid yet), which the caller treats as open.

use parking_lot::Mutex;

enum Watch {
    #[cfg(unix)]
    PidFile(std::path::PathBuf),
    #[cfg(windows)]
    Console(std::process::Child),
}

static CURRENT: Mutex<Option<Watch>> = Mutex::new(None);

/// Starts watching a console on Windows, whose `start /wait` process is `child`.
#[cfg(windows)]
pub(crate) fn watch_console(child: std::process::Child) {
    *CURRENT.lock() = Some(Watch::Console(child));
}

/// Starts watching a terminal that writes its shell's pid to the returned file.
#[cfg(unix)]
fn watch_pid_file() -> std::path::PathBuf {
    let path = std::env::temp_dir().join(format!("agentmux-login-{}-{}.pid", std::process::id(), uuid::Uuid::new_v4()));
    if let Some(Watch::PidFile(old)) = CURRENT.lock().replace(Watch::PidFile(path.clone())) {
        let _ = std::fs::remove_file(old);
    }
    path
}

/// The shell text that starts a watch: it records the shell's own pid in the file of a new [`watch_pid_file`].
#[cfg(unix)]
pub(crate) fn watch_prelude() -> String {
    pid_prelude(&watch_pid_file())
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

/// One look at a pid file: whether the shell that wrote it is still there, or `None` before it has written its pid.
#[cfg(unix)]
fn look(path: &std::path::Path) -> Option<bool> {
    let pid = std::fs::read_to_string(path).ok()?.trim().parse::<u32>().ok()?;
    Some(pid_alive(pid))
}

/// Whether the watched terminal is still open; `None` when that cannot be told.
pub(crate) fn terminal_open() -> Option<bool> {
    let mut current = CURRENT.lock();
    match current.as_mut()? {
        #[cfg(unix)]
        Watch::PidFile(path) => {
            let open = look(path);
            if open == Some(false) {
                let _ = std::fs::remove_file(&*path);
            }
            open
        }
        #[cfg(windows)]
        Watch::Console(child) => match child.try_wait() {
            Ok(None) => Some(true),
            Ok(Some(_)) => Some(false),
            Err(_) => None,
        },
    }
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
        let mut child = std::process::Command::new("sh").args(["-c", "exit 0"]).spawn().unwrap();
        let pid = child.id();
        child.wait().unwrap();
        let (_dir, path) = pid_file(&pid.to_string());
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
}
