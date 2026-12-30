// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::Path;

use agentmux_common::ipc::Event;
use rusqlite::params;
use serde_json::{json, Value};

use super::error::StoreError;
use super::private_meta::{saved, SAVED_KEYS};
use super::store::Store;
use super::user_workspaces::UserWorkspaceRow;
use crate::backend::obj::{Block, Client, MetaMapType};

const JAR: &str = "incognito:0f0e2d1c-aaaa-bbbb-cccc-0123456789ab";

fn meta(value: Value) -> MetaMapType {
    serde_json::from_value(value).unwrap()
}

fn pane(oid: &str, identity: Option<&str>, host: &str) -> Block {
    let mut m = meta(json!({
        "view": "browser",
        "url": format!("https://{host}/page"),
        "frame:title": format!("{host} account"),
        "browser:sleep": { "url": format!("https://{host}/page"), "title": host },
        "browser:allowed_origins": [format!("https://{host}")],
        "browser:opened_origins": [format!("https://{host}")],
        "browser:popup_from": format!("https://{host}"),
    }));
    if let Some(identity) = identity {
        m.insert("browser:identity".to_string(), json!(identity));
    }
    Block { oid: oid.to_string(), meta: m, ..Default::default() }
}

/// Whether any file under `dir` holds `word`: the database, its write-ahead log and any log beside it.
pub(super) fn on_disk(dir: &Path, word: &str) -> bool {
    std::fs::read_dir(dir).unwrap().any(|f| {
        let bytes = std::fs::read(f.unwrap().path()).unwrap();
        bytes.windows(word.len()).any(|w| w == word.as_bytes())
    })
}

#[test]
fn an_incognito_pane_reads_whole_and_is_written_without_where_it_has_been() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("objects.db")).unwrap();
    store.insert(&mut pane("private", Some(JAR), "hidden-site.example")).unwrap();
    store.insert(&mut pane("plain", None, "plain-site.example")).unwrap();

    let whole = |b: &Block| b.meta["url"] == json!("https://hidden-site.example/page") && b.meta.contains_key("browser:sleep");
    assert!(whole(&store.must_get::<Block>("private").unwrap()));
    assert!(whole(store.get_all::<Block>().unwrap().iter().find(|b| b.oid == "private").unwrap()));
    assert_eq!(store.get_raw("block", "private").unwrap().unwrap()["meta"]["url"], json!("https://hidden-site.example/page"));
    assert!(store.with_tx(|tx| Ok(whole(&tx.must_get::<Block>("private")?))).unwrap());

    // Each way a pane is written again.
    let mut block = store.must_get::<Block>("private").unwrap();
    block.meta.insert("url".into(), json!("https://hidden-site.example/next"));
    store.update(&mut block).unwrap();
    let raw = store.get_raw("block", "private").unwrap().unwrap();
    store.update_raw("block", "private", &raw).unwrap();
    store
        .with_tx(|tx| {
            let mut block = tx.must_get::<Block>("private")?;
            block.meta.remove("frame:title");
            tx.update(&mut block)?;
            Ok(())
        })
        .unwrap();
    let block = store.must_get::<Block>("private").unwrap();
    assert_eq!(block.meta["url"], json!("https://hidden-site.example/next"));
    assert!(!block.meta.contains_key("frame:title"), "a key taken away stays away");

    store.checkpoint().unwrap();
    assert!(on_disk(dir.path(), "plain-site.example"), "the search finds what is saved");
    assert!(!on_disk(dir.path(), "hidden-site"));
}

#[test]
fn a_key_nobody_listed_is_held_back() {
    let private = meta(json!({ "view": "browser", "browser:identity": JAR, "browser:owner_agent": "naki", "something:new": "hidden-site" }));
    let kept = saved(&private);
    assert!(!kept.contains_key("something:new"));
    // No agent comes back after a restart driving a tab whose limit to sites was not kept.
    assert!(!kept.contains_key("browser:owner_agent"));
    assert_eq!(kept["view"], json!("browser"));
    assert_eq!(kept["browser:identity"], json!(JAR));
    assert!(kept.keys().all(|k| SAVED_KEYS.contains(&k.as_str())));
    let personal = meta(json!({ "view": "browser", "url": "https://plain-site.example/" }));
    assert_eq!(saved(&personal), personal);
}

/// Writes a row as an earlier build did, whole.
pub(super) fn old_row(store: &Store, table: &str, oid: &str, data: &Value) {
    let conn = store.conn.lock().unwrap();
    conn.execute(&format!("INSERT INTO {table} (oid, version, data) VALUES (?1, 1, ?2)"), params![oid, serde_json::to_vec(data).unwrap()]).unwrap();
}

#[test]
fn the_start_up_scrub_takes_out_only_incognito_values_removes_no_row_and_can_run_twice() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("objects.db")).unwrap();
    let private = serde_json::to_value(pane("private", Some(JAR), "hidden-site.example")).unwrap();
    let plain = serde_json::to_value(pane("plain", None, "plain-site.example")).unwrap();
    old_row(&store, "db_block", "private", &private);
    old_row(&store, "db_block", "plain", &plain);
    let record = json!({ "tabs": [{ "blocks": [{ "meta": private["meta"] }, { "meta": plain["meta"] }] }] });
    let client = Client { oid: "client".into(), meta: meta(json!({ "session:last_topology": record, "workspace:closed_windows": [record] })), ..Default::default() };
    old_row(&store, "db_client", "client", &serde_json::to_value(&client).unwrap());
    store.user_workspace_insert(&UserWorkspaceRow { id: "w".into(), name: "w".into(), record: Some(record.to_string()), previous: Some(record.to_string()), ..Default::default() }).unwrap();

    assert_eq!(store.scrub_incognito_saves(|| {}).unwrap(), 4, "the pane, the client row and the workspace's two records");
    assert_eq!(store.scrub_incognito_saves(|| {}).unwrap(), 0);
    assert!(!on_disk(dir.path(), "hidden-site"));
    assert!(on_disk(dir.path(), "plain-site.example"));

    assert_eq!(store.get_all::<Block>().unwrap().len(), 2);
    assert_eq!(store.must_get::<Block>("plain").unwrap().meta, pane("plain", None, "plain-site.example").meta);
    let private = store.must_get::<Block>("private").unwrap();
    assert_eq!(private.meta["browser:identity"], json!(JAR));
    assert!(!private.meta.contains_key("url"));
    assert!(!private.meta.contains_key("browser:popup_from"), "the site a popup was opened from, as an earlier build saved it");
    let kept = store.user_workspace_get("w").unwrap().unwrap().record.unwrap();
    assert!(kept.contains("plain-site.example") && kept.contains(JAR), "{kept}");
}

#[test]
fn what_an_earlier_build_removed_does_not_stay_in_the_file() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("objects.db")).unwrap();
    let private = serde_json::to_value(pane("closed", Some(JAR), "hidden-site.example")).unwrap();
    // A pane an earlier build saved whole and then removed: no row is left to rewrite.
    old_row(&store, "db_block", "closed", &private);
    store.conn.lock().unwrap().execute("DELETE FROM db_block WHERE oid = 'closed'", []).unwrap();
    store.checkpoint().unwrap();
    assert!(on_disk(dir.path(), "hidden-site"), "the row is gone and its text is still in the file");

    assert_eq!(store.scrub_incognito_saves(|| {}).unwrap(), 0);
    assert!(!on_disk(dir.path(), "hidden-site"));
}

#[test]
fn the_caller_hears_of_slow_work_only_when_there_is_some() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(&dir.path().join("objects.db")).unwrap();
    let told = std::cell::Cell::new(0);
    let scrub = || store.scrub_incognito_saves(|| told.set(told.get() + 1)).unwrap();
    assert_eq!((scrub(), told.get()), (0, 1), "the file has not been rewritten yet");
    assert_eq!((scrub(), told.get()), (0, 1));
    let private = serde_json::to_value(pane("private", Some(JAR), "hidden-site.example")).unwrap();
    old_row(&store, "db_block", "private", &private);
    assert_eq!((scrub(), told.get()), (1, 2), "a row to rewrite");
    assert_eq!((scrub(), told.get()), (0, 2));
}

#[test]
fn a_write_that_fails_or_is_rolled_back_leaves_what_is_held_as_it_was() {
    let store = Store::open_in_memory().unwrap();
    store.insert(&mut pane("private", Some(JAR), "hidden-site.example")).unwrap();
    let url = || store.must_get::<Block>("private").unwrap().meta["url"].clone();
    let was = json!("https://hidden-site.example/page");

    // The same id again: the row is refused.
    assert!(store.insert(&mut pane("private", Some(JAR), "other-site.example")).is_err());
    assert_eq!(url(), was, "after a refused insert");

    let mut next = store.must_get::<Block>("private").unwrap();
    next.meta.insert("url".into(), json!("https://other-site.example/"));
    let raw = serde_json::to_value(&next).unwrap();
    let refuse = "CREATE TEMP TRIGGER no_write BEFORE UPDATE ON db_block BEGIN SELECT RAISE(ABORT, 'refused'); END;";
    store.conn.lock().unwrap().execute_batch(refuse).unwrap();
    assert!(store.update(&mut next).is_err());
    assert_eq!(url(), was, "after a refused update");
    assert!(store.update_raw("block", "private", &raw).is_err());
    assert_eq!(url(), was, "after a refused raw update");
    // A refused write inside a transaction that goes on to commit.
    store
        .with_tx(|tx| {
            assert!(tx.update(&mut next).is_err());
            Ok(())
        })
        .unwrap();
    assert_eq!(url(), was, "after a refused write in a transaction");
    store.conn.lock().unwrap().execute_batch("DROP TRIGGER no_write").unwrap();

    let rolled_back: Result<(), StoreError> = store.with_tx(|tx| {
        tx.update(&mut next)?;
        Err(StoreError::NotFound)
    });
    assert!(rolled_back.is_err());
    assert_eq!(url(), was, "after an update that was rolled back");
    let rolled_back: Result<(), StoreError> = store.with_tx(|tx| {
        tx.delete::<Block>("private")?;
        Err(StoreError::NotFound)
    });
    assert!(rolled_back.is_err());
    assert_eq!(url(), was, "after a delete that was rolled back");

    // What does commit is held.
    store.with_tx(|tx| tx.update(&mut next)).unwrap();
    assert_eq!(url(), json!("https://other-site.example/"));
}

/// The start-up scrub on a copy of a real database: point `SCRUB_COPY_OF` at a COPY of an `objects.db` (it is changed) and
/// run with `--ignored`. It prints what was rewritten and how long it took, and checks that no row went.
#[test]
#[ignore = "needs a copy of a real database"]
fn scrub_a_copy_of_a_real_database() {
    let path = std::env::var("SCRUB_COPY_OF").expect("SCRUB_COPY_OF names the copy");
    let store = Store::open(Path::new(&path)).unwrap();
    let rows = |store: &Store| -> Vec<i64> {
        let conn = store.conn.lock().unwrap();
        ["db_block", "db_client", "db_workspaces"].iter().map(|t| conn.query_row(&format!("SELECT COUNT(*) FROM {t}"), [], |r| r.get(0)).unwrap()).collect()
    };
    let before = rows(&store);
    let started = std::time::Instant::now();
    let rewritten = store.scrub_incognito_saves(|| {}).unwrap();
    println!("rows (block, client, workspaces) {before:?}; rewritten {rewritten} in {:?}", started.elapsed());
    assert_eq!(rows(&store), before);
    assert_eq!(store.scrub_incognito_saves(|| {}).unwrap(), 0);
    assert_eq!(store.get_all::<Block>().unwrap().len() as i64, before[0], "every pane still reads");
}

#[test]
fn the_event_log_gets_no_address_of_an_incognito_pane() {
    let store = Store::open_in_memory().unwrap();
    store.insert(&mut pane("private", Some(JAR), "hidden-site.example")).unwrap();
    store.insert(&mut pane("plain", None, "plain-site.example")).unwrap();
    let logged = |e: Event| serde_json::to_string(&store.without_private(e)).unwrap();

    let created = Event::BlockCreated {
        tab_id: "t".into(),
        block_id: "new".into(),
        meta: json!({ "view": "browser", "browser:identity": JAR, "url": "https://hidden-site.example/a" }),
        version: 1,
    };
    assert!(!logged(created).contains("hidden-site"));
    let patch = |id: &str, host: &str| Event::BlockMetaUpdated { block_id: id.into(), meta_patch: json!({ "url": format!("https://{host}/b") }), version: 2 };
    assert!(!logged(patch("private", "hidden-site.example")).contains("hidden-site"));
    assert!(!logged(patch("gone", "hidden-site.example")).contains("hidden-site"), "a pane that can't be found counts as Incognito");
    assert!(logged(patch("plain", "plain-site.example")).contains("plain-site.example"));

    // A pane that isn't Incognito keeps its address and path, and no user info, query or fragment.
    let whole = "https://someone:s3cret@plain-site.example/a?code=s3cret#s3cret";
    let lines = [
        logged(Event::BlockCreated {
            tab_id: "t".into(),
            block_id: "new".into(),
            meta: json!({ "view": "browser", "url": whole, "browser:popup_windows": [{ "url": whole }] }),
            version: 1,
        }),
        logged(Event::BlockMetaUpdated { block_id: "plain".into(), meta_patch: json!({ "url": whole }), version: 2 }),
    ];
    for line in lines {
        assert!(line.contains("https://plain-site.example/a") && !line.contains("s3cret"), "{line}");
    }

    // Under any other key too, however the address is written; what is no web address is left alone.
    let other = |text: &str| logged(Event::BlockMetaUpdated { block_id: "plain".into(), meta_patch: json!({ "note": text }), version: 3 });
    for text in ["https:/someone:s3cret@plain-site.example/a", "https:someone:s3cret@plain-site.example/a", "see someone:s3cret@plain-site.example/a"] {
        let line = other(text);
        assert!(line.contains("plain-site.example/a") && !line.contains("s3cret"), "{line}");
    }
    let icon = "data:image/png;base64,iVBORw0KGgo=";
    assert!(other(icon).contains(icon));
}

#[test]
fn old_event_log_files_are_scrubbed_line_by_line() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open_in_memory().unwrap();
    let current = dir.path().join("srv-events.log");
    let older = dir.path().join("srv-events.log.old");
    let created = json!({ "event": "block_created", "tab_id": "t", "block_id": "b1", "meta": { "view": "browser", "browser:identity": JAR, "url": "https://hidden-site.example/a" }, "version": 1 });
    let patched = json!({ "event": "block_meta_updated", "block_id": "b1", "meta_patch": { "url": "https://hidden-site.example/b" }, "version": 2 });
    let plain = json!({ "event": "block_meta_updated", "block_id": "b2", "meta_patch": { "url": "https://plain-site.example/" }, "version": 3 });
    std::fs::write(&older, format!("{created}\n")).unwrap();
    std::fs::write(&current, format!("{patched}\n{plain}\nnot json\n")).unwrap();

    store.scrub_event_log(&current).unwrap();
    store.scrub_event_log(&current).unwrap();

    assert!(!on_disk(dir.path(), "hidden-site"));
    let lines = std::fs::read_to_string(&current).unwrap();
    assert_eq!(lines.lines().count(), 3, "{lines}");
    assert!(lines.contains("plain-site.example") && lines.contains("not json"), "{lines}");
    assert_eq!(std::fs::read_to_string(&older).unwrap().lines().count(), 1);
}
