// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Every Bash command of every agent adds lines to `~/.agentmux/logs/bashwrap-debug.log`, and the clean-up of the logs takes only
//! names with `.log.` in them (`log_retention::cleanup_old_logs`), so the program itself moves a large one aside.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

mod own_files;

const LIMIT: u64 = 5 * 1024 * 1024;

#[cfg(unix)]
#[test]
fn a_log_past_5_mb_is_moved_aside_once_and_no_command_notices() {
    let vars = own_files::vars();
    let log = &vars[0].1;
    let moved = log.with_file_name("bashwrap-debug.log.1");
    let size = |path: &std::path::Path| std::fs::metadata(path).unwrap().len();
    let start = |script: &str| {
        let mut command = std::process::Command::new(env!("CARGO_BIN_EXE_agentmux-bashwrap"));
        command.arg(script).envs(vars.clone()).stdout(std::process::Stdio::piped()).stderr(std::process::Stdio::piped());
        command.spawn().unwrap()
    };
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&moved, "the one before").unwrap();
    // A file with a hole: it takes no room on the disk.
    std::fs::File::create(log).unwrap().set_len(LIMIT).unwrap();

    assert!(start("true").wait_with_output().unwrap().status.success());
    own_files::assert_used();
    assert!(size(log) > LIMIT, "up to the limit it stays");

    // Several at once: each has its own output and exit code, and only the large log was moved.
    let commands: Vec<_> = (0..12).map(|n| (n, start(&format!("echo command {n}; exit {n}")))).collect();
    for (n, command) in commands {
        let ran = command.wait_with_output().unwrap();
        assert_eq!(ran.status.code(), Some(n));
        assert_eq!(String::from_utf8_lossy(&ran.stdout).trim(), format!("command {n}"));
        assert_eq!(String::from_utf8_lossy(&ran.stderr), "");
    }
    assert!(size(&moved) > LIMIT, "{} bytes: the large log is the one kept", size(&moved));
    assert!((1..LIMIT).contains(&size(log)), "{} bytes", size(log));

    // A log that can't be moved (a folder has the name) stops nothing.
    std::fs::remove_file(&moved).unwrap();
    std::fs::create_dir_all(moved.join("in the way")).unwrap();
    std::fs::File::options().write(true).open(log).unwrap().set_len(LIMIT + 1).unwrap();
    assert!(start("true").wait_with_output().unwrap().status.success());
    assert!(size(log) > LIMIT);
}
