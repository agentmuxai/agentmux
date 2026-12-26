// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A dev launcher started by hand, with no isolated data home, refuses with one line and creates
//! nothing (task #2553). The launcher is run from a `target/debug` folder the test makes itself, so
//! that it counts as a dev build however the build folder is laid out: a launcher that did not would
//! start as an installed AgentMux, on the person's own home.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The built launcher in a dev output folder of its own, removed with the returned guard.
fn dev_launcher() -> (tempfile::TempDir, PathBuf) {
    let built = Path::new(env!("CARGO_BIN_EXE_agentmux-launcher"));
    // Beside the built binary, so it can be a hard link: running a copy that was just written
    // can fail on Linux while another test is starting a process.
    let root =
        tempfile::tempdir_in(built.parent().expect("build folder")).expect("temp dev folder");
    let dir = root.path().join("target").join("debug");
    std::fs::create_dir_all(&dir).expect("dev folder");
    let exe = dir.join(built.file_name().expect("launcher name"));
    if std::fs::hard_link(built, &exe).is_err() {
        std::fs::copy(built, &exe).expect("copy the launcher");
    }
    assert!(
        agentmux_common::is_dev_build_exe(&dir),
        "{dir:?} is not taken for a dev build, so the launcher is not started"
    );
    (root, exe)
}

fn hand_start(home: &Path) -> std::process::Output {
    let (_folder, launcher) = dev_launcher();
    Command::new(launcher)
        .env("HOME", home)
        .env("USERPROFILE", home)
        .env_remove("AGENTMUX_DEV_HOME_MODE")
        .env_remove("AGENTMUX_HOME_OVERRIDE")
        .env_remove("AGENTMUX_DEV_USE_REAL_HOME")
        // Where the OS answers for the home folder (Windows) the two above change nothing. The
        // guard does not count this one, so it still refuses, and a launcher that failed to
        // would use the temp folder, not the real home.
        .env("AGENTMUX_DATA_HOME", home.join(".agentmux"))
        .stdin(Stdio::null())
        .output()
        .expect("run agentmux-launcher")
}

#[test]
fn a_hand_started_dev_launcher_refuses_and_creates_no_folder() {
    let home = tempfile::tempdir().expect("temp home");
    let out = hand_start(home.path());
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(out.status.code(), Some(2), "{stderr}");
    assert_eq!(stderr.trim().lines().count(), 1, "one plain line: {stderr}");
    assert!(
        stderr.contains("task dev") && stderr.contains("AGENTMUX_DEV_USE_REAL_HOME"),
        "{stderr}"
    );
    let left: Vec<_> = std::fs::read_dir(home.path()).unwrap().collect();
    assert!(
        left.is_empty(),
        "the refused start left {left:?} under the home"
    );
}

/// Where the OS answers for the home folder (Windows) `HOME` can't stand in for it; there the
/// unit tests in `agentmux_common::dev_home_guard` cover this case.
#[cfg(not(windows))]
#[test]
fn naming_the_real_home_without_the_switch_is_refused_too() {
    let home = tempfile::tempdir().expect("temp home");
    let real = home.path().join(".agentmux");
    let (_folder, launcher) = dev_launcher();
    let out = Command::new(launcher)
        .env("HOME", home.path())
        .env("AGENTMUX_HOME_OVERRIDE", &real)
        .env_remove("AGENTMUX_DEV_HOME_MODE")
        .env_remove("AGENTMUX_DEV_USE_REAL_HOME")
        .env_remove("AGENTMUX_DATA_HOME")
        .stdin(Stdio::null())
        .output()
        .expect("run agentmux-launcher");
    assert_eq!(
        out.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(!real.exists(), "nothing created under the named home");
}
