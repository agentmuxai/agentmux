// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A closed stdout pipe ends `agentmux` quietly: `agentmux status | head -1`
//! must not answer with a Rust panic once the reader has gone.

agentmux_common::checkout_guard!();

#[cfg(unix)]
mod closed_pipe {
    use std::os::fd::FromRawFd;
    use std::os::unix::process::ExitStatusExt;
    use std::process::{Command, Stdio};

    /// Run the CLI with stdout already a pipe whose reader is gone, so the
    /// first line it prints meets a closed pipe. Returns stderr and status.
    fn run_with_closed_stdout(home: &std::path::Path, args: &[&str]) -> (String, std::process::ExitStatus) {
        let mut fds = [0; 2];
        assert_eq!(unsafe { libc::pipe(fds.as_mut_ptr()) }, 0);
        unsafe { libc::close(fds[0]) };
        let stdout = unsafe { Stdio::from_raw_fd(fds[1]) };
        let out = Command::new(env!("CARGO_BIN_EXE_agentmux"))
            .arg("--home")
            .arg(home)
            .args(args)
            .stdout(stdout)
            .stderr(Stdio::piped())
            .output()
            .expect("run agentmux");
        (String::from_utf8_lossy(&out.stderr).into_owned(), out.status)
    }

    fn fresh_home(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("agentmux-closed-pipe-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create home");
        dir
    }

    #[test]
    fn a_closed_pipe_ends_the_command_without_a_panic() {
        let home = fresh_home("closed");
        let (stderr, status) = run_with_closed_stdout(&home, &["doctor"]);
        assert!(!stderr.contains("panicked"), "closed pipe panicked: {stderr}");
        assert!(!stderr.contains("Broken pipe"), "closed pipe panicked: {stderr}");
        assert_ne!(status.code(), Some(101), "closed pipe exited as a panic: {status}");
        // Quietly means by the pipe signal on Unix, never a panic exit.
        assert_eq!(status.signal(), Some(libc::SIGPIPE));
    }

    #[test]
    fn an_open_pipe_still_gets_the_usual_output() {
        let home = fresh_home("open");
        let out = Command::new(env!("CARGO_BIN_EXE_agentmux"))
            .arg("--home")
            .arg(&home)
            .arg("status")
            .output()
            .expect("run agentmux");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(stdout.contains("is not running"), "unexpected status output: {stdout}");
        assert_eq!(out.status.code(), Some(1));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
}
