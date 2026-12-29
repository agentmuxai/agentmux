// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One srv per data folder, on every platform (task #49109). The Unix `flock` always refused a second
//! server; on Windows the lock only opened the file until this was fixed, so a second server could boot on
//! the same databases. This drives the real binary's headless start, which takes the lock before anything
//! else, and checks it refuses with the code the launcher reads.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

use std::process::{Command, Stdio};

#[test]
fn a_second_headless_srv_refuses_the_folder_another_server_holds() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path().join("home");
    let data_dir = dir.path().join("data");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&data_dir).unwrap();
    // This test process is "the first server": it holds the data folder's lock, exactly as a running srv
    // does. The child is a second srv on the same folder; `--wavedata` pins the folder it locks, and the
    // home override keeps its shared folders in the temp dir.
    agentmux_srv_core::backend::base::acquire_data_dir_lock(&data_dir).expect("the first holder takes the lock");

    let out = Command::new(env!("CARGO_BIN_EXE_agentmux-srv"))
        .arg("--headless")
        .arg("--wavedata")
        .arg(&data_dir)
        .env("AGENTMUX_AUTH_KEY", "data-dir-lock-test-key")
        .env("AGENTMUX_HOME_OVERRIDE", &home)
        .env("AGENTMUX_DATA_DIR", &data_dir)
        .env("AGENTMUX_SHARED_DIR", home.join("shared"))
        .env("AGENTMUX_LOG_DIR", home.join("logs"))
        .env("AGENTMUX_CRASH_DIR", home.join("crash"))
        .env("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER", "1")
        .env_remove("AGENTMUX_DATA_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .output()
        .expect("spawn agentmux-srv");

    let stderr = String::from_utf8_lossy(&out.stderr);
    assert_eq!(
        out.status.code(),
        Some(agentmux_common::srv_stderr::DATA_DIR_HELD_EXIT),
        "a second server must refuse the folder, not start: stderr: {stderr}"
    );
    assert!(stderr.contains("another agentmux-srv is already using"), "the refusal says why and which folder: {stderr}");
}
