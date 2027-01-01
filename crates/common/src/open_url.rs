// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Open a link in the person's own browser on Linux, and say why when it does not open.
//!
//! One path for every place AgentMux opens a link (the app's IPC `open_external`, a popup that leaves the app, the MuxBus and
//! connector sign-ins, `agentmux open`). Before it each place ran its own bare `xdg-open`: some with AgentMux's AppImage
//! environment still set (so a browser that had to start fresh loaded AgentMux's `libcef.so` through `LD_LIBRARY_PATH`), none
//! with a second launcher to fall back on, and none that looked at how the launcher ended.
//!
//! * **Launcher order.** `omarchy-launch-browser` (Omarchy's own, which opens the browser the person chose in its settings
//!   through its session manager), then `xdg-open`, then `gio open`: the first that is installed is tried; one that fails is
//!   followed by the next.
//! * **Clean environment.** AgentMux's own launch settings are taken out of the child's environment
//!   ([`crate::external_env`]); a caller that already has a stricter cleaner (srv's `sanitize_external_std_command`) passes it
//!   as `prepare`.
//! * **Detached.** The launcher runs in a process group of its own, so closing AgentMux's terminal or stopping its process
//!   group does not take the person's browser down with it.
//! * **Checked.** A launcher that ends within `wait` with a failure is reported with the last of what it printed; one still
//!   running at `wait` is a browser starting in the foreground and counts as opened.
//!
//! The pure parts (the order, the lookup on `PATH`) are tested everywhere; starting a program is tested with `sh -c` stand-ins.

use std::io::Read;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// How long a launcher is given to fail before it counts as having opened the link. A launcher that hands the link to a running
/// browser ends in well under a second; a browser that starts fresh keeps running, and that is success.
pub const DEFAULT_WAIT: Duration = Duration::from_secs(3);

/// How much of a launcher's error output is kept for the message.
const TAIL_BYTES: usize = 600;

/// Takes AgentMux's own settings out of the environment of a program about to be started.
pub type Prepare = fn(&mut Command);

/// A program that opens a link, and the arguments that go before the link.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Launcher {
    pub program: String,
    pub args: Vec<String>,
}

impl Launcher {
    fn new(program: &str, args: &[&str]) -> Self {
        Self { program: program.to_string(), args: args.iter().map(|a| a.to_string()).collect() }
    }
}

/// Every launcher, in the order they are tried.
fn known_launchers() -> Vec<Launcher> {
    vec![Launcher::new("omarchy-launch-browser", &[]), Launcher::new("xdg-open", &[]), Launcher::new("gio", &["open"])]
}

/// The known launchers that `on_path` says are installed, in order.
pub fn launchers_in_order(on_path: &dyn Fn(&str) -> bool) -> Vec<Launcher> {
    known_launchers().into_iter().filter(|l| on_path(&l.program)).collect()
}

/// Whether `name` is an executable file in one of the folders of `path` (a `PATH` string).
pub fn is_on_path(name: &str, path: &str) -> bool {
    std::env::split_paths(path).any(|dir| is_executable(&dir.join(name)))
}

fn is_executable(file: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(file) else { return false };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

/// The `PATH` to look launchers up on: the one a read of the login shell found after start (a tool installed since), else this
/// process's own.
fn search_path() -> String {
    crate::refreshed_path().unwrap_or_else(|| std::env::var("PATH").unwrap_or_default())
}

/// The default [`Prepare`]: AgentMux's launch settings out ([`crate::external_env::launch_env_edits`]), and every `AGENTMUX*`
/// variable (a pane's identity and the local server's address have no use in a browser, and a browser keeps its environment
/// readable to the person's other processes for as long as it lives).
pub fn default_prepare(cmd: &mut Command) {
    for (key, _) in std::env::vars_os() {
        if key.to_str().is_some_and(|k| k.starts_with("AGENTMUX")) {
            cmd.env_remove(key);
        }
    }
    for (key, value) in crate::external_env::launch_env_edits() {
        match value {
            Some(v) => cmd.env(key, v),
            None => cmd.env_remove(key),
        };
    }
}

/// Why a link did not open: each launcher tried and how it ended, or that none is installed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFailure {
    pub attempts: Vec<(String, String)>,
}

impl std::fmt::Display for OpenFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.attempts.is_empty() {
            let names: Vec<String> = known_launchers().into_iter().map(|l| l.program).collect();
            return write!(f, "no program to open a link was found (looked for {})", names.join(", "));
        }
        let parts: Vec<String> = self.attempts.iter().map(|(program, how)| format!("{program}: {how}")).collect();
        write!(f, "{}", parts.join("; "))
    }
}

/// Open `url` with the installed launchers, in order, giving each `wait` to fail. Returns the program that opened it.
/// Blocks for at most `wait` per launcher that fails slowly; run it off a UI thread.
pub fn open_url(url: &str, wait: Duration, prepare: Prepare) -> Result<String, OpenFailure> {
    let path = search_path();
    open_with(&launchers_in_order(&|name| is_on_path(name, &path)), url, wait, prepare)
}

/// [`open_url`] with the launchers given.
pub fn open_with(launchers: &[Launcher], url: &str, wait: Duration, prepare: Prepare) -> Result<String, OpenFailure> {
    let mut attempts = Vec::new();
    for launcher in launchers {
        match run_one(launcher, url, wait, prepare) {
            Ok(()) => return Ok(launcher.program.clone()),
            Err(how) => attempts.push((launcher.program.clone(), how)),
        }
    }
    Err(OpenFailure { attempts })
}

/// [`open_url`] on a thread of its own, for a caller that must not wait (the UI thread's popup routing). Only the log says how
/// it ended; a caller that can show the person the reason uses [`open_url`] from a blocking task instead.
pub fn open_url_in_background(url: &str, prepare: Prepare) {
    open_url_in_background_as(url, link_for_log(url), prepare);
}

/// [`open_url_in_background`] for a caller that says what the log may hold of the link.
pub fn open_url_in_background_as(url: &str, shown: String, prepare: Prepare) {
    let url = url.to_string();
    let started = std::thread::Builder::new().name("open-url".to_string()).spawn(move || match open_url(&url, DEFAULT_WAIT, prepare) {
        Ok(program) => tracing::info!(link = %shown, %program, "open link: opened"),
        // A launcher can print the link it was given.
        Err(failure) => tracing::warn!(link = %shown, error = %failure.to_string().replace(&url, &shown), "open link: could not open the link"),
    });
    if let Err(e) = started {
        tracing::warn!(error = %e, "open link: could not start a thread to open the link");
    }
}

/// A link for the log: scheme, host and port ([`crate::log_address`]).
pub fn link_for_log(url: &str) -> String {
    crate::log_address::log_address(url, false)
}

/// Start one launcher and say how it ended within `wait`.
fn run_one(launcher: &Launcher, url: &str, wait: Duration, prepare: Prepare) -> Result<(), String> {
    let mut cmd = Command::new(&launcher.program);
    cmd.args(&launcher.args).arg(url).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped());
    prepare(&mut cmd);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    let mut child = cmd.spawn().map_err(|e| format!("could not start ({e})"))?;
    let tail = child.stderr.take().map(read_tail).unwrap_or_default();
    let deadline = Instant::now() + wait;
    loop {
        match child.try_wait() {
            Ok(Some(status)) if status.success() => return Ok(()),
            Ok(Some(status)) => {
                // The reader runs on its own thread; give it a moment to take what the launcher printed last.
                std::thread::sleep(Duration::from_millis(50));
                let said = tail_text(&tail);
                return Err(if said.is_empty() { format!("exited with {status}") } else { format!("exited with {status}: {said}") });
            }
            Ok(None) if Instant::now() >= deadline => {
                // Still running: a browser starting in the foreground. Reap it when it ends.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return Ok(());
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(25)),
            Err(e) => return Err(format!("could not be waited for ({e})")),
        }
    }
}

/// Keep the last [`TAIL_BYTES`] of what `stream` produces, for as long as it lives (a browser that holds the pipe open must not
/// block on a full one, and must not get a broken one).
fn read_tail(mut stream: impl Read + Send + 'static) -> Arc<Mutex<Vec<u8>>> {
    let kept = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&kept);
    std::thread::spawn(move || {
        let mut buf = [0u8; 1024];
        while let Ok(n) = stream.read(&mut buf) {
            if n == 0 {
                break;
            }
            let mut kept = sink.lock().unwrap_or_else(|e| e.into_inner());
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > TAIL_BYTES {
                let cut = kept.len() - TAIL_BYTES;
                kept.drain(..cut);
            }
        }
    });
    kept
}

fn tail_text(tail: &Arc<Mutex<Vec<u8>>>) -> String {
    let kept = tail.lock().unwrap_or_else(|e| e.into_inner());
    String::from_utf8_lossy(&kept).split_whitespace().collect::<Vec<_>>().join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nothing(_: &mut Command) {}

    fn sh(script: &str) -> Launcher {
        // The link is `$1`; `sh` is `$0`.
        Launcher { program: "sh".to_string(), args: vec!["-c".to_string(), script.to_string(), "sh".to_string()] }
    }

    #[test]
    fn omarchys_launcher_comes_first_and_only_installed_ones_are_kept() {
        let all = launchers_in_order(&|_| true);
        let names: Vec<&str> = all.iter().map(|l| l.program.as_str()).collect();
        assert_eq!(names, ["omarchy-launch-browser", "xdg-open", "gio"]);
        assert_eq!(all[2].args, ["open"]);

        let some = launchers_in_order(&|n| n != "omarchy-launch-browser");
        let names: Vec<&str> = some.iter().map(|l| l.program.as_str()).collect();
        assert_eq!(names, ["xdg-open", "gio"]);

        assert!(launchers_in_order(&|_| false).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn a_program_is_found_only_when_it_is_an_executable_file_on_the_path() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let tool = dir.path().join("a-launcher");
        std::fs::write(&tool, "#!/bin/sh\n").unwrap();
        let path = dir.path().to_string_lossy().to_string();
        assert!(!is_on_path("a-launcher", &path), "a file without the execute bit is not a program");
        std::fs::set_permissions(&tool, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(is_on_path("a-launcher", &path));
        assert!(!is_on_path("another-launcher", &path));
        std::fs::create_dir(dir.path().join("a-folder")).unwrap();
        assert!(!is_on_path("a-folder", &path), "a folder is not a program");
    }

    #[test]
    fn nothing_installed_says_what_was_looked_for() {
        let failure = open_with(&[], "https://example.com/", DEFAULT_WAIT, nothing).unwrap_err();
        let text = failure.to_string();
        assert!(text.contains("omarchy-launch-browser") && text.contains("xdg-open") && text.contains("gio"), "{text}");
    }

    #[cfg(unix)]
    #[test]
    fn a_launcher_that_ends_cleanly_opened_the_link() {
        assert_eq!(open_with(&[sh("exit 0")], "https://example.com/", DEFAULT_WAIT, nothing).unwrap(), "sh");
    }

    #[cfg(unix)]
    #[test]
    fn a_failed_launcher_is_followed_by_the_next_and_the_reason_is_kept_when_all_fail() {
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("seen");
        let record = sh(&format!("printf %s \"$1\" > '{}'", seen.display()));
        let failing = sh("echo 'no display' >&2; exit 3");
        let url = "https://example.com/a?b=1&c=2";

        assert_eq!(open_with(&[failing.clone(), record], url, DEFAULT_WAIT, nothing).unwrap(), "sh");
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), url, "the whole link, query and all, reaches the launcher");

        let failure = open_with(&[failing.clone(), failing], url, DEFAULT_WAIT, nothing).unwrap_err();
        assert_eq!(failure.attempts.len(), 2);
        let text = failure.to_string();
        assert!(text.contains("exited with") && text.contains("no display"), "the exit and what it printed: {text}");
    }

    #[cfg(unix)]
    #[test]
    fn a_launcher_still_running_after_the_wait_is_a_browser_starting() {
        let started = Instant::now();
        let opened = open_with(&[sh("sleep 2")], "https://example.com/", Duration::from_millis(150), nothing);
        assert_eq!(opened.unwrap(), "sh");
        assert!(started.elapsed() < Duration::from_secs(1), "the caller is not held until the browser ends");
    }

    #[cfg(unix)]
    #[test]
    fn a_program_that_cannot_start_is_a_failure_and_the_next_one_is_tried() {
        let missing = Launcher { program: "/nonexistent/launcher".to_string(), args: vec![] };
        let opened = open_with(&[missing.clone(), sh("exit 0")], "https://example.com/", DEFAULT_WAIT, nothing);
        assert_eq!(opened.unwrap(), "sh");
        let failure = open_with(&[missing], "https://example.com/", DEFAULT_WAIT, nothing).unwrap_err();
        assert!(failure.to_string().contains("could not start"), "{failure}");
    }

    #[cfg(unix)]
    #[test]
    fn the_prepare_step_changes_what_the_launcher_inherits() {
        fn set_library_path(cmd: &mut Command) {
            cmd.env("LD_LIBRARY_PATH", "/agentmux/usr/bin").env_remove("APPIMAGE");
        }
        let dir = tempfile::tempdir().unwrap();
        let seen = dir.path().join("seen");
        let record = sh(&format!("printf '%s|%s' \"${{LD_LIBRARY_PATH-unset}}\" \"${{APPIMAGE-unset}}\" > '{}'", seen.display()));
        // A prepare that removes the variable is what the real one does for AgentMux's own entry.
        fn clean(cmd: &mut Command) {
            cmd.env_remove("LD_LIBRARY_PATH").env_remove("APPIMAGE");
        }
        open_with(&[record.clone()], "https://example.com/", DEFAULT_WAIT, set_library_path).unwrap();
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "/agentmux/usr/bin|unset");
        open_with(&[record], "https://example.com/", DEFAULT_WAIT, clean).unwrap();
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), "unset|unset");
    }

    #[test]
    fn the_log_keeps_a_link_without_its_query() {
        assert_eq!(link_for_log("https://auth.example.com/authorize?state=secret&x=1#frag"), "https://auth.example.com");
        assert_eq!(link_for_log("https://example.com/a/b"), "https://example.com");
    }
}
