// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The start-up scrub on a made-up database of real size, written as an earlier build wrote one: whole rows, written over
//! and removed. Run by hand with `--ignored`; `SCRUB_BASE`, when set, names a database to copy and fill. It is not a
//! benchmark: the time it prints is a note.

use std::path::Path;
use std::time::{Duration, Instant};

use agentmux_common::win32::NoWindow;
use rusqlite::params;
use rusqlite::types::Value as Cell;
use serde_json::{json, Value};

use super::private_meta::SAVED_KEYS;
use super::private_meta_tests::{old_row, on_disk};
use super::store::Store;
use super::user_workspaces::UserWorkspaceRow;
use crate::backend::obj::{Block, Client};

/// Every text an Incognito pane holds here has this in it, and nothing else does.
const MARKED: &str = "zzmark";
/// One pane in nine is Incognito: 50 of them.
const PANES: usize = 450;

/// Lets a test end the process with the scrub half done: at the row `SCRUB_STOP_AT` names it makes the file
/// `SCRUB_STOPPED` names and waits to be ended. Does nothing unless both are set.
pub(super) fn stop_here(rewritten: usize) {
    let (Ok(at), Ok(flag)) = (std::env::var("SCRUB_STOP_AT"), std::env::var("SCRUB_STOPPED")) else { return };
    if at.parse::<usize>().ok() != Some(rewritten) {
        return;
    }
    std::fs::write(flag, b"").unwrap();
    std::thread::sleep(Duration::from_secs(120));
    panic!("nothing ended the process");
}

fn long(word: &str, n: usize, length: usize) -> String {
    let line = format!("{word} {n}. ");
    line.repeat(length / line.len() + 1)
}

fn is_incognito_pane(n: usize) -> bool {
    n % 9 == 4
}

fn incognito(n: usize, visit: usize) -> Value {
    let url = format!("https://{MARKED}-{n}-{visit}.example/account");
    let title = format!("{MARKED}-title-{n}-{visit}");
    json!({
        "view": "browser",
        "browser:identity": format!("incognito:trial-{n}"),
        "browser:show_controls": true,
        "url": url,
        "frame:title": title,
        "browser:sleep": { "url": url, "title": title },
        "browser:allowed_origins": [url],
        "browser:opened_origins": [url],
        "term:notes": long(&title, n, 30_000 + (visit % 3) * 4_000),
    })
}

fn ordinary(n: usize, visit: usize) -> Value {
    let url = format!("https://ordinary-{n}.example/page/{visit}");
    json!({
        "view": "browser",
        "url": url,
        "frame:title": format!("ordinary pane {n}"),
        "browser:sleep": { "url": url },
        "term:notes": long("an ordinary line of pane", n, 30_000),
    })
}

fn meta_of(n: usize, visit: usize) -> Value {
    if is_incognito_pane(n) {
        incognito(n, visit)
    } else {
        ordinary(n, visit)
    }
}

fn block(n: usize, meta: Value) -> Value {
    let block = Block { oid: format!("trial-{n}"), meta: serde_json::from_value(meta).unwrap(), ..Default::default() };
    serde_json::to_value(&block).unwrap()
}

/// A record of `panes`, as a session, a closed window or a saved workspace holds one.
fn record(panes: std::ops::Range<usize>, visit: usize) -> Value {
    let blocks: Vec<Value> = panes.map(|n| json!({ "meta": meta_of(n % PANES, visit) })).collect();
    json!({ "tabs": [{ "blocks": blocks }] })
}

fn client(visit: usize) -> Value {
    let closed: Vec<Value> = (0..10).map(|w| record(100 + w * 20..120 + w * 20, visit)).collect();
    let meta = json!({ "session:last_topology": record(visit * 7..visit * 7 + 100, visit), "workspace:closed_windows": closed });
    let client = Client { oid: "trial-client".into(), meta: serde_json::from_value(meta).unwrap(), ..Default::default() };
    serde_json::to_value(&client).unwrap()
}

fn write_over(store: &Store, table: &str, oid: &str, data: &Value) {
    let conn = store.conn.lock().unwrap();
    let sql = format!("UPDATE {table} SET version = version + 1, data = ?1 WHERE oid = ?2");
    conn.execute(&sql, params![serde_json::to_vec(data).unwrap(), oid]).unwrap();
}

/// Writes the database as an earlier build would have left it, and gives back the store.
fn fill(path: &Path) -> Store {
    if let Ok(base) = std::env::var("SCRUB_BASE") {
        std::fs::copy(base, path).unwrap();
    }
    let store = Store::open(path).unwrap();
    for n in 0..PANES {
        old_row(&store, "db_block", &format!("trial-{n}"), &block(n, meta_of(n, 0)));
    }
    // Pages navigate, so rows are written over, with more and with less than before.
    for visit in 1..4 {
        for n in (0..PANES).filter(|n| is_incognito_pane(*n) || n % 5 == 0) {
            write_over(&store, "db_block", &format!("trial-{n}"), &block(n, meta_of(n, visit)));
        }
    }
    // Panes since closed: their text is in the file and no row holds it.
    for n in 1000..1020 {
        let oid = format!("trial-{n}");
        old_row(&store, "db_block", &oid, &block(n, incognito(n, 0)));
        store.conn.lock().unwrap().execute("DELETE FROM db_block WHERE oid = ?1", params![oid]).unwrap();
    }
    old_row(&store, "db_client", "trial-client", &client(0));
    for visit in 1..3 {
        write_over(&store, "db_client", "trial-client", &client(visit));
    }
    for w in 0..20 {
        let of = |k: usize| record(w * 23 + k * 10..w * 23 + k * 10 + 10, k).to_string();
        let id = format!("trial-{w}");
        let row = UserWorkspaceRow { id: id.clone(), name: id.clone(), record: Some(of(0)), previous: Some(of(1)), ..Default::default() };
        store.user_workspace_insert(&row).unwrap();
        store.conn.lock().unwrap().execute("UPDATE db_workspaces SET pre_upgrade = ?1 WHERE id = ?2", params![of(2), id]).unwrap();
    }
    store.checkpoint().unwrap();
    let size = std::fs::metadata(path).unwrap().len();
    println!("made-up database: {size} bytes");
    assert!(size > 38_000_000, "about 40 MB");
    assert!(on_disk(path.parent().unwrap(), MARKED));
    store
}

/// Every row of every table but the scrub's own, each cell as it is stored.
fn dump(store: &Store) -> Vec<(String, Vec<Cell>)> {
    let conn = store.conn.lock().unwrap();
    let tables: Vec<String> = conn
        .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name <> 'db_incognito_scrub' ORDER BY name")
        .unwrap()
        .query_map([], |row| row.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    let mut out = Vec::new();
    for table in tables {
        let columns = conn.prepare(&format!("SELECT * FROM \"{table}\"")).unwrap().column_count();
        let order: Vec<String> = (1..=columns).map(|c| c.to_string()).collect();
        let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\" ORDER BY {}", order.join(", "))).unwrap();
        let rows = stmt.query_map([], |row| (0..columns).map(|c| row.get::<_, Cell>(c)).collect::<Result<Vec<_>, _>>()).unwrap();
        out.extend(rows.map(|cells| (table.clone(), cells.unwrap())));
    }
    out
}

/// What a value should read as after the scrub, worked out here rather than by the code under test.
fn cut(value: &mut Value) {
    match value {
        Value::Object(map) if map.get("browser:identity").and_then(Value::as_str).is_some_and(|i| i.starts_with("incognito:")) => {
            map.retain(|key, _| SAVED_KEYS.contains(&key.as_str()));
        }
        Value::Object(map) => map.values_mut().for_each(cut),
        Value::Array(list) => list.iter_mut().for_each(cut),
        _ => {}
    }
}

fn json_of(cell: &Cell) -> Value {
    match cell {
        Cell::Text(text) => serde_json::from_str(text).unwrap(),
        Cell::Blob(data) => serde_json::from_slice(data).unwrap(),
        other => panic!("not a record: {other:?}"),
    }
}

/// A start of this build on what an earlier one left, then a second one, and what must hold after each.
fn next_start(path: &Path, before: &[(String, Vec<Cell>)]) {
    let dir = path.parent().unwrap();
    let store = Store::open(path).unwrap();
    let started = Instant::now();
    let rewritten = store.scrub_incognito_saves(|| {}).unwrap();
    println!("first start: rewrote {rewritten} in {:?} (debug build)", started.elapsed());

    let after = dump(&store);
    assert_eq!(after.len(), before.len(), "no row went or came");
    let mut changed = 0;
    for ((table, was), (now_table, is)) in before.iter().zip(&after) {
        assert_eq!(table, now_table);
        for (was, is) in was.iter().zip(is).filter(|(was, is)| was != is) {
            let old = json_of(was);
            let mut expected = old.clone();
            cut(&mut expected);
            assert!(expected != old, "{table}: what holds nothing of an Incognito pane is as it was, byte for byte");
            assert!(json_of(is) == expected, "{table}: nothing else is lost");
            changed += 1;
        }
    }
    assert_eq!(changed, rewritten);
    assert!(rewritten >= 111, "50 panes, the client row and 60 workspace records");
    let sound: String = store.conn.lock().unwrap().query_row("PRAGMA integrity_check", [], |row| row.get(0)).unwrap();
    assert_eq!(sound, "ok");
    assert!(!on_disk(dir, MARKED), "no marker in the database or its write-ahead log");
    drop(store);

    let store = Store::open(path).unwrap();
    let started = Instant::now();
    assert_eq!(store.scrub_incognito_saves(|| {}).unwrap(), 0);
    println!("second start: rewrote 0 in {:?}", started.elapsed());
    assert!(dump(&store) == after, "the second start changes nothing");
    assert!(!on_disk(dir, MARKED));
}

#[test]
#[ignore = "fills about 40 MB"]
fn scrub_trial_run() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("objects.db");
    let before = dump(&fill(&path));
    next_start(&path, &before);
}

#[test]
#[ignore = "fills about 40 MB"]
fn scrub_trial_run_ended_halfway() {
    let dir = tempfile::tempdir().unwrap();
    let flags = tempfile::tempdir().unwrap();
    let path = dir.path().join("objects.db");
    let before = dump(&fill(&path));
    let flag = flags.path().join("stopped");
    let mut child = std::process::Command::new(std::env::current_exe().unwrap())
        .no_window()
        .args(["scrub_trial_child", "--ignored", "--nocapture"])
        .env("SCRUB_TRIAL_DB", &path)
        .env("SCRUB_STOP_AT", "55")
        .env("SCRUB_STOPPED", &flag)
        .spawn()
        .unwrap();
    while !flag.exists() {
        assert!(child.try_wait().unwrap().is_none(), "the scrub ended before its 55th rewrite");
        std::thread::sleep(Duration::from_millis(20));
    }
    let log = std::fs::metadata(dir.path().join("objects.db-wal")).map_or(0, |m| m.len());
    child.kill().unwrap();
    child.wait().unwrap();
    println!("ended the process after 55 rewrites; write-ahead log {log} bytes");
    next_start(&path, &before);
}

/// The process [`scrub_trial_run_ended_halfway`] ends. Does nothing run on its own.
#[test]
#[ignore = "started by the trial that ends it"]
fn scrub_trial_child() {
    let Ok(path) = std::env::var("SCRUB_TRIAL_DB") else { return };
    Store::open(Path::new(&path)).unwrap().scrub_incognito_saves(|| {}).unwrap();
}
