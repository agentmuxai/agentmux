// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Every place a Windows-reachable crate starts a child process, pinned, so that a new
//! spawn without a console-window decision fails here instead of flashing a console over
//! the splash on a user's desktop.
//!
//! # Why this exists
//!
//! `agentmux-srv` is a console-subsystem program, and the launcher and cef host are GUI
//! programs. A console-program child started from a console-less parent without
//! `CREATE_NO_WINDOW` makes Windows allocate a console window. Nothing checked that:
//! #2171, #2173 and #3788 (`schtasks /Query` at every startup) all shipped it and were found by
//! a person watching the splash. The `--crash-monitor` self-spawn had the same gap since #246.
//!
//! # Shape
//!
//! `spawn_sites.json`, beside this file, is the one list of the places that start a program. This test and
//! `spawn_site_coverage` in `crates/srv-core/src/backend/pane_env.rs` (the *environment* sanitiser) both read it, one row
//! per `(file, program)`: `[file, program, count, window classification, environment classification]`. The last is for
//! the server's two crates and is `null` elsewhere. `scripts/check-spawn-inventory.mjs` holds the source to the same list
//! in CI's quick checks, so a missing row is found before the Rust suites run.
//!
//! The table is exact. A per-file check ("does this file call
//! `no_window()` somewhere?") is too weak, because a new unflagged spawn next to an old
//! flagged one passes it. An exact count changes when a spawn is added or removed, so someone
//! has to read the diff and classify it.
//!
//! Adding a spawn is a one-row diff: give it `.no_window()` (`agentmux_common::win32::NoWindow`)
//! or `creation_flags`, and say so in `spawn_sites.json`.
//!
//! # Classifications
//!
//! - `no-window:` the file calls `no_window()` or `creation_flags(`; checked against the file.
//! - `mixed:` as above, and the count also includes test fixtures in the same file. Not for `git`, `sh`
//!   or `bash`: a test that starts those opens a console on the machine it runs on too, so its helper
//!   hides it like any other spawn.
//! - `gui-program:` the child is a GUI-subsystem program, so no console can appear.
//! - `pty:` a `portable-pty` `CommandBuilder`, which runs on a ConPTY pseudoconsole.
//! - `not-windows:` the spawn is in a macOS/Linux/unix-only code path.
//! - `test:` test code only; not for `git`, `sh` or `bash` (see `mixed:`).
//!
//! What this does not prove: that the flag is on *that* spawn rather than a neighbour. It
//! proves a human classified every spawn, and that the file calls the helper at least once.

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// Crates whose spawns this covers. `agentmux-srv`'s environment inventory is separate.
const CRATES: &[&str] = &["bashwrap", "cef", "common", "launcher", "srv", "srv-core", "tray"];

const SPAWN_MARKERS: &[&str] = &["CommandBuilder::new", "process::Command::new", "Command::new("];

const CLASSES: &[&str] = &["no-window:", "mixed:", "gui-program:", "pty:", "not-windows:", "test:"];

/// Defines the spawn markers as strings and does not itself spawn.
const SKIP_FILES: &[&str] = &["crates/srv-core/src/backend/pane_env.rs"];

/// `(file, program, count, window classification, environment classification)`. `program` is the literal text between
/// `new(` and the first `,` or `)`, which is stable across edits in a way line numbers are not.
type Row = (String, String, usize, String, Option<String>);

/// The crates whose rows also carry an environment classification (`spawn_site_coverage` checks those).
const SERVER_CRATES: &[&str] = &["crates/srv/", "crates/srv-core/"];

fn rows() -> Vec<Row> {
    serde_json::from_str(include_str!("spawn_sites.json")).expect("crates/common/tests/spawn_sites.json is a list of rows")
}

fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rs_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// `Command::new(` must not match `AgentCommand::new(`: a hit preceded by an identifier character
/// is a different type. Comment lines are not spawns.
fn line_spawns(line: &str) -> bool {
    if line.trim_start().starts_with("//") {
        return false;
    }
    for marker in SPAWN_MARKERS {
        let mut from = 0;
        while let Some(idx) = line[from..].find(marker) {
            let at = from + idx;
            let prev_is_ident =
                at > 0 && line[..at].chars().next_back().is_some_and(|c| c.is_alphanumeric() || c == '_');
            if !prev_is_ident {
                return true;
            }
            from = at + marker.len();
        }
    }
    false
}

/// The text between `new(` and the first `,` or `)`.
fn program_of(line: &str) -> String {
    let Some(at) = line.find("new(") else { return "?".to_string() };
    let rest = &line[at + 4..];
    let end = rest.find([',', ')']).unwrap_or(rest.len());
    rest[..end].trim().to_string()
}

fn workspace_root() -> PathBuf {
    // CARGO_MANIFEST_DIR is <root>/crates/common.
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("workspace root")
        .to_path_buf()
}

fn actual_inventory() -> BTreeMap<(String, String), usize> {
    let root = workspace_root();
    let mut map: BTreeMap<(String, String), usize> = BTreeMap::new();
    let mut walked = 0;
    for krate in CRATES {
        let mut files = Vec::new();
        rs_files(&root.join("crates").join(krate).join("src"), &mut files);
        walked += files.len();
        for file in files {
            let rel = file.strip_prefix(&root).unwrap_or(&file).to_string_lossy().replace('\\', "/");
            if SKIP_FILES.contains(&rel.as_str()) {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(&file) else { continue };
            for line in src.lines() {
                if line_spawns(line) {
                    *map.entry((rel.clone(), program_of(line))).or_default() += 1;
                }
            }
        }
    }
    assert!(walked > 100, "source walk found only {walked} files; the walk is broken");
    map
}

#[test]
fn the_spawn_surface_matches_the_inventory_exactly() {
    let rows = rows();
    let expected: BTreeMap<(String, String), usize> =
        rows.iter().map(|(f, p, c, _, _)| ((f.clone(), p.clone()), *c)).collect();
    assert_eq!(expected.len(), rows.len(), "duplicate (file, program) row in spawn_sites.json");
    let actual = actual_inventory();

    let mut problems = Vec::new();
    for (key, count) in &actual {
        match expected.get(key) {
            None => problems.push(format!("NEW spawn site: {} -> Command::new({}) x{count}", key.0, key.1)),
            Some(exp) if exp != count => problems.push(format!(
                "COUNT changed: {} -> Command::new({}): inventory says {exp}, source has {count}",
                key.0, key.1
            )),
            Some(_) => {}
        }
    }
    for key in expected.keys() {
        if !actual.contains_key(key) {
            problems.push(format!(
                "GONE: {} -> Command::new({}) is in the inventory but not in the source",
                key.0, key.1
            ));
        }
    }
    assert!(
        problems.is_empty(),
        "The set of process spawns changed. For a new one, call `.no_window()` \
         (agentmux_common::win32::NoWindow) on it and add it to spawn_sites.json with a classification; \
         if you removed one, drop its row.\n{}",
        problems.join("\n")
    );
}

#[test]
fn every_row_is_classified_and_the_no_window_ones_hold_up() {
    let root = workspace_root();
    for (file, program, _, reason, environment) in &rows() {
        assert_eq!(
            environment.is_some(),
            SERVER_CRATES.iter().any(|c| file.starts_with(c)),
            "{file} -> {program}: the environment classification is for the server's crates, and each of their rows has one"
        );
        assert!(
            CLASSES.iter().any(|c| reason.starts_with(c)),
            "{file} -> {program}: reason must start with one of {CLASSES:?}, got {reason:?}"
        );
        // A console program started by a test on a person's machine opens a window there too:
        // Windows Terminal is the default console, and one that exits with an error stays open.
        // So `git`, `sh` and `bash` get no `test:` or `mixed:` exemption; hide them or say they never run
        // on Windows.
        if matches!(program.trim_matches('"'), "git" | "sh" | "bash" | "&bash") {
            assert!(
                !reason.starts_with("test:") && !reason.starts_with("mixed:"),
                "{file} -> {program}: a git, sh or bash spawn is `no-window:` (a test helper hides it too) or                  `not-windows:`, never `test:` or `mixed:`; got {reason:?}"
            );
        }
        if reason.starts_with("no-window:") || reason.starts_with("mixed:") {
            let src = std::fs::read_to_string(root.join(file)).unwrap_or_default();
            assert!(
                src.contains(".no_window()") || src.contains("creation_flags("),
                "{file} -> {program} is classified `no-window:` but the file never calls `no_window()` or \
                 `creation_flags(`; a console window will flash on Windows"
            );
        }
    }
}
