// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The probe's search runs in the connection's own login shell (#49310, `§3.1`): a directory only
//! a login profile adds is still searched, and a login shell that cannot run the script falls back
//! to `sh`.
//!
//! Each test runs the exact launch the probe runs ([`Transport::shell`]) with `SHELL` set for that
//! child alone. A real tmux server started while this process's own `SHELL` named a stand-in takes
//! the stand-in as its shell, and then every session on it dies, so the process environment here
//! is never touched.

use std::path::{Path, PathBuf};
use std::process::Output;

use super::probe::FIND_SCRIPT;
use super::transport::Transport;

/// A directory removed when the test ends.
struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> TempDir {
        let dir =
            std::env::temp_dir().join(format!("amx-tmux-login-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("bin")).expect("create the test directory");
        TempDir(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file a shell can run, its text `body` under `#!/bin/sh`.
fn executable(path: &Path, body: &str) {
    use std::os::unix::fs::PermissionsExt;
    std::fs::write(path, format!("#!/bin/sh\n{body}\n")).expect("write the test program");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
        .expect("make the test program executable");
}

/// A fake tmux that only says what version it is, which is all the probe reads.
fn fake_tmux(path: &Path) {
    executable(path, "printf 'tmux 3.4\\n'");
}

/// The probe's search, run as the probe runs it, with `shell` for this child's `SHELL` only.
fn search(shell: &Path, script: &str) -> Output {
    let launch = Transport::Local.shell(script).expect("the local launch");
    std::process::Command::new(&launch.program)
        .args(&launch.args)
        .env("SHELL", shell)
        .output()
        .expect("run the search")
}

/// The bug of #49310: tmux sits in a directory only the login profile adds (bash's
/// `~/.bash_profile`), so `sh` misses it and the connection's own login shell finds it.
#[test]
fn a_tmux_found_only_by_the_login_shell_is_found() {
    let dir = TempDir::new("finds");
    let tmux = dir.path().join("bin").join("tmux");
    fake_tmux(&tmux);
    // Stands in for bash: the login profile adds the directory, then the script runs. The wrapper
    // runs it as `<shell> -lc <script>`, so `$1` is `-lc` and `$2` the search.
    let shell = dir.path().join("bash");
    executable(
        &shell,
        &format!(
            "PATH=\"{}:$PATH\"; export PATH; exec /bin/sh -c \"$2\"",
            dir.path().join("bin").display()
        ),
    );

    let output = search(&shell, FIND_SCRIPT);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        tmux.to_str().expect("a UTF-8 path"),
        "{output:?}"
    );
}

/// A login shell that is not POSIX sh (fish, csh) cannot run the search, so the wrapper runs the
/// script in `sh` instead of reporting tmux missing.
#[test]
fn a_login_shell_that_cannot_run_the_script_falls_back_to_sh() {
    let dir = TempDir::new("falls-back");
    let shell = dir.path().join("fish");
    executable(&shell, "printf 'fish: unknown command\\n' >&2; exit 1");

    let output = search(&shell, "printf 'fallback-ran\\n'");
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        "fallback-ran",
        "{output:?}"
    );
}
/// A login shell that ran the search and found no tmux (exit 90) is the answer: the wrapper must
/// not load a second login profile (`sh -lc`) only to ask the same question, inside the probe's
/// one timeout.
#[test]
fn a_search_that_already_ran_is_not_run_again() {
    let dir = TempDir::new("once");
    let shell = dir.path().join("bash");
    executable(&shell, "exit 90");

    let output = search(&shell, "printf 'fallback-ran\\n'");
    assert_eq!(output.status.code(), Some(90), "{output:?}");
    assert!(
        output.stdout.is_empty(),
        "no second run through sh: {output:?}"
    );
}

/// `command -v` answers an alias with its definition (`alias tmux='tmux -u'`), and a function with
/// its name; neither is a program. The search asks `PATH` for the executable instead, so a tmux
/// the person aliased is still found rather than read as a path and failing to run.
#[test]
fn a_tmux_alias_is_not_taken_for_the_program() {
    if which::which("bash").is_err() {
        eprintln!("skipped: no bash to expand aliases");
        return;
    }
    let dir = TempDir::new("alias");
    let tmux = dir.path().join("bin").join("tmux");
    fake_tmux(&tmux);
    let script = format!(
        "shopt -s expand_aliases; alias tmux='tmux -u'; PATH='{}:/usr/bin:/bin'; export PATH; {}",
        dir.path().join("bin").display(),
        FIND_SCRIPT
    );
    let output = std::process::Command::new("bash")
        .args(["-c", &script])
        .output()
        .expect("run the search under bash");
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        tmux.to_str().expect("a UTF-8 path"),
        "{output:?}"
    );
}
