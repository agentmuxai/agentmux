// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a start says when it has to wait, with the real binary.

// The home folder is given with HOME, which Windows does not follow: there a test could reach the person's own files.
#![cfg(unix)]

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long the launcher waits for srv to say that it is ready, or that it is slow on purpose, before it stops it
/// (`crates/launcher/src/srv_spawner.rs`).
const LAUNCHER_WAITS: Duration = Duration::from_secs(30);

/// A desktop's srv on a home of its own.
fn srv(home: &Path) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_agentmux-srv"));
    let data = home.join("data");
    std::fs::create_dir_all(&data).unwrap();
    let shared = home.join(".agentmux").join("shared");
    // Nothing of an AgentMux this may be run inside: its folders and channel would point srv at the person's own.
    for (name, _) in std::env::vars_os().filter(|(n, _)| n.to_string_lossy().starts_with("AGENTMUX_")) {
        cmd.env_remove(name);
    }
    cmd.env("AGENTMUX_AUTH_KEY", "start-test-key")
        .env("AGENTMUX_DATA_DIR", &data)
        .env("AGENTMUX_SHARED_DIR", &shared)
        .env("AGENTMUX_STATE_DIR", &shared)
        .env("AGENTMUX_LOG_DIR", home.join("logs"))
        .env("AGENTMUX_CRASH_DIR", home.join("crash"))
        .env("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER", "1")
        .env("HOME", home)
        // HOME is this test's own folder, so the "real home" is too.
        .env("AGENTMUX_DEV_USE_REAL_HOME", "1")
        .env("RUST_LOG", "info")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped());
    cmd
}

/// The first line of srv's that `wanted` takes, within `wait`; `None` when it ended or said nothing of the kind.
fn first_line(child: &mut Child, wait: Duration, wanted: fn(&str) -> bool) -> Option<String> {
    let stderr = child.stderr.take().expect("srv stderr");
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines().map_while(Result::ok) {
            if wanted(&line) {
                let _ = tx.send(line);
            }
        }
    });
    rx.recv_timeout(wait).ok()
}

fn stop(mut child: Child) {
    drop(child.stdin.take());
    let deadline = Instant::now() + Duration::from_secs(5);
    while child.try_wait().expect("try_wait").is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn ready(line: &str) -> bool {
    line.contains("AGENTMUXSRV-ESTART")
}

/// Every file called `name` under `dir`.
fn files(dir: &Path, name: &str) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files(&path, name));
        } else if entry.file_name() == name {
            found.push(path);
        }
    }
    found
}

/// A home whose databases an earlier start has made.
fn started_once() -> tempfile::TempDir {
    let home = tempfile::tempdir().unwrap();
    let mut first = srv(home.path()).spawn().unwrap();
    let up = first_line(&mut first, Duration::from_secs(120), ready);
    stop(first);
    assert!(up.is_some(), "the first start makes the databases");
    home
}

/// What a start on `home` says first: that it is ready, or that it waits. `None` when the launcher would stop it.
fn says_first(home: &Path) -> Option<String> {
    let mut child = srv(home).spawn().unwrap();
    let said = first_line(&mut child, LAUNCHER_WAITS, |l| ready(l) || l.starts_with("AGENTMUXSRV-MIGRATING"));
    let _ = child.kill();
    let _ = child.wait();
    said
}

/// Another AgentMux is giving back the history's disk space and holds the store's gate, which can take minutes. A start waits
/// for it (`filestore::reclaim::gate_shared`, up to 120 seconds). It must say so, as a migration does: otherwise the launcher
/// stops srv after 30 seconds and tells the person that the computer is slow, at every start until the other one is done.
#[test]
fn a_start_that_waits_for_the_history_says_so_before_the_launcher_gives_up() {
    let home = started_once();
    let gates = files(home.path(), "filestore.db.gate");
    let gate = std::fs::OpenOptions::new().read(true).write(true).open(gates.first().expect("the shared history's gate")).unwrap();
    gate.lock().unwrap();
    let said = says_first(home.path()).expect("the launcher stops this srv, which was waiting for another one and never said so");
    assert!(said.contains("waiting-for-the-history"), "{said}");
}

/// Another program writes to the accounts database: each try to open it waits five seconds, and there are three.
#[test]
fn a_start_that_waits_for_a_shared_database_says_so() {
    let home = started_once();
    let stores = files(home.path(), "identity-store.db");
    let holder = rusqlite::Connection::open(stores.first().expect("the accounts database")).unwrap();
    holder.execute_batch("BEGIN IMMEDIATE").unwrap();
    let said = says_first(home.path()).expect("it says that it waits");
    assert!(said.contains("waiting-for-a-shared-database"), "{said}");
}
