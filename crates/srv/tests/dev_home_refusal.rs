// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A srv built from source and started by hand leaves the person's own AgentMux home as it is, for the server and for
//! `migrate`. This drives the real binary, from a `target/debug` folder the test makes itself (the build folder can have any
//! name), on a throwaway home that looks like a real one.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

/// The built srv in `folder` under a throwaway root on the same disk, removed with the returned guard. A hard link where it
/// can be one: running a copy that was just written can fail on Linux while another test starts a process.
fn srv_in(folder: &str) -> (tempfile::TempDir, PathBuf) {
    let built = Path::new(env!("CARGO_BIN_EXE_agentmux-srv"));
    // Cargo's folder for tests, which no build writes to; absent where a prebuilt test runs on another machine.
    let on_same_disk = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let root = if on_same_disk.is_dir() { tempfile::tempdir_in(on_same_disk) } else { tempfile::tempdir() }.expect("temp root");
    let dir = root.path().join(folder);
    std::fs::create_dir_all(&dir).expect("folder");
    let exe = dir.join(built.file_name().expect("srv's name"));
    if std::fs::hard_link(built, &exe).is_err() {
        std::fs::copy(built, &exe).expect("copy srv");
    }
    (root, exe)
}

/// A home with an older AgentMux's stores and settings in it.
fn lived_in_home() -> tempfile::TempDir {
    let home = tempfile::tempdir().expect("temp home");
    let root = home.path().join(".agentmux");
    std::fs::create_dir_all(root.join("shared")).unwrap();
    std::fs::create_dir_all(root.join("channels")).unwrap();
    let conn = rusqlite::Connection::open(root.join("shared").join("store.db")).unwrap();
    conn.execute_batch("CREATE TABLE db_migrations (id TEXT PRIMARY KEY, scope TEXT, applied_at INTEGER, duration_ms INTEGER); PRAGMA user_version = 1;")
        .unwrap();
    drop(conn);
    std::fs::write(root.join("channels").join("settings.json"), r#"{ "widget:pinned": ["armory"] }"#).unwrap();
    home
}

/// Every file and folder under `dir`, with what the files hold.
fn contents(dir: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut found = BTreeMap::new();
    let mut open = vec![dir.to_path_buf()];
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path.clone());
                found.insert(path, None);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                found.insert(path, Some(bytes));
            }
        }
    }
    found
}

/// `exe` with nothing of the surrounding AgentMux in its environment. Every folder srv could be told about points into `home`,
/// so a srv that wrongly went ahead would write there: on Windows the system answers for the home folder, not `HOME`. The rule
/// counts none of them.
fn by_hand(exe: &Path, home: &Path) -> Command {
    let mut cmd = Command::new(exe);
    for (name, _) in std::env::vars_os().filter(|(n, _)| n.to_string_lossy().starts_with("AGENTMUX_")) {
        cmd.env_remove(name);
    }
    let root = home.join(".agentmux");
    cmd.env("HOME", home)
        .env("USERPROFILE", home)
        .env("AGENTMUX_AUTH_KEY", "dev-home-refusal-test-key")
        .env("AGENTMUX_DATA_HOME", &root)
        .env("AGENTMUX_SHARED_DIR", root.join("shared"))
        .env("AGENTMUX_CONFIG_HOME", root.join("config"))
        .env("AGENTMUX_LOG_DIR", root.join("logs"))
        .env("AGENTMUX_CRASH_DIR", root.join("crash"))
        .env("AGENTMUX_DISABLE_CLOUD_SUBSCRIBER", "1");
    cmd
}

/// Runs `cmd` to its end; one that keeps running (a server that was not refused) is stopped and fails the test.
fn run(cmd: &mut Command) -> Output {
    let mut child = cmd.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn().expect("start srv");
    let mut stderr = child.stderr.take().unwrap();
    let reader = std::thread::spawn(move || {
        let mut text = Vec::new();
        let _ = std::io::Read::read_to_end(&mut stderr, &mut text);
        text
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    let status = loop {
        if let Some(status) = child.try_wait().expect("try_wait") {
            break status;
        }
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("srv kept running: {}", String::from_utf8_lossy(&reader.join().unwrap()));
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    Output { status, stdout: Vec::new(), stderr: reader.join().unwrap() }
}

#[test]
fn a_dev_srv_started_by_hand_changes_nothing_in_the_real_home() {
    let (_folder, srv) = srv_in("target/debug");
    for args in [&["migrate", "--prepare"][..], &["migrate"], &["migrate", "--list"], &["--headless"], &[]] {
        let home = lived_in_home();
        let before = contents(home.path());
        let out = run(by_hand(&srv, home.path()).args(args));
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(2), "{args:?}: {stderr}");
        assert_eq!(stderr.trim().lines().count(), 1, "{args:?}: one plain line: {stderr}");
        assert!(stderr.contains("AGENTMUX_HOME_OVERRIDE") && stderr.contains("AGENTMUX_DEV_USE_REAL_HOME"), "{args:?}: {stderr}");
        // Windows asks the system for the home folder, so the line names the real one there.
        #[cfg(not(windows))]
        assert!(stderr.contains(&home.path().join(".agentmux").display().to_string()), "{args:?}: names the folder: {stderr}");
        assert!(contents(home.path()) == before, "{args:?}: the home changed");
    }
}

#[test]
fn an_empty_folder_given_for_the_home_is_used_and_the_real_one_is_left_alone() {
    let (_folder, srv) = srv_in("target/debug");
    let (home, other) = (lived_in_home(), tempfile::tempdir().unwrap());
    let real = home.path().join(".agentmux");
    let before = contents(&real);
    let out = run(by_hand(&srv, home.path())
        .args(["migrate", "--prepare"])
        .env("AGENTMUX_HOME_OVERRIDE", other.path())
        .env("AGENTMUX_CONFIG_HOME", other.path().join("config"))
        .env("AGENTMUX_LOG_DIR", other.path().join("logs"))
        .env("AGENTMUX_CRASH_DIR", other.path().join("crash"))
        .env_remove("AGENTMUX_DATA_HOME")
        .env_remove("AGENTMUX_SHARED_DIR"));
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(other.path().join("shared").join("store.db").exists(), "it prepared the folder it was given");
    assert!(contents(&real) == before, "the home changed");
}

/// The same program outside a build folder, as in an installed AgentMux, asks nothing. Not on Windows, where only the system
/// says which home is the person's.
#[cfg(not(windows))]
#[test]
fn an_installed_srv_is_not_asked() {
    let (_folder, srv) = srv_in("agentmux/bin");
    let home = tempfile::tempdir().unwrap();
    let out = run(by_hand(&srv, home.path()).args(["migrate", "--dry-run"]));
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(home.path().join(".agentmux").join("shared").join("store.db").exists(), "it opened the home's stores as before");
}
