// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Jobs pane became the Drone pane's Jobs section. Moves, once, for this channel:
//! - blocks (`db_block`) saved as `view: "warden"` (with or without `warden:section: "jobs"`) to
//!   `view: "drone"` on `drone:section: "jobs"`, dropping `warden:section`;
//! - the same for every block in the client's session-restore snapshot (`session:last_topology`);
//! - settings.json: `warden` or `jobs` in `widget:pinned` is replaced, in place, by `drone` (which
//!   stays once if it was pinned too, at the place of whichever came first).
//!
//! A Drone pane that already exists is not touched, and a Warden pane keeps its other keys
//! (`term:zoom`, `frame:color`, ...). `widgets.json` needs nothing: an entry that still names the
//! Warden view is resolved when the file is loaded (`WidgetConfigType::resolve_section`, and the
//! Drone manifest's `warden` alias). Layout files live outside AgentMux and are translated on
//! import (`layout_file.rs`).
//!
//! Idempotent: a second run finds no Warden pane. The block and snapshot rewrite fails the
//! migration (retried on the next boot) when the store cannot be read.
//!
//! The helpers below follow `m0053_history_into_audit.rs` (same store and settings reads), kept
//! here so this migration produces the same rows whatever an earlier migration later becomes.

use std::path::Path;
use std::sync::Arc;

use serde_json::{Map, Value};

#[cfg(not(any(test, feature = "test-support")))]
use crate::backend::config_watcher_fs::resolve_settings_dir;
use crate::backend::storage::store::Store;
use crate::backend::wconfig;

use super::{Migration, MigrationContext, MigrationError, MigrationScope, VerifyOutcome};

pub struct M0055WardenIntoDrone;

impl Migration for M0055WardenIntoDrone {
    fn id(&self) -> &'static str {
        "0055_warden_into_drone"
    }
    fn scope(&self) -> MigrationScope {
        MigrationScope::Channel
    }
    fn description(&self) -> &'static str {
        "Move saved Warden panes to the Drone pane's Jobs section"
    }

    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError> {
        if ctx.channel_store_path.exists() {
            let store = Arc::new(
                Store::open(&ctx.channel_store_path)
                    .map_err(|e| MigrationError(format!("warden_into_drone: open store: {e}")))?,
            );
            let blocks = migrate_blocks(&store).map_err(MigrationError)?;
            let snapshots = migrate_client_snapshots(&store).map_err(MigrationError)?;
            if blocks + snapshots > 0 {
                tracing::info!(
                    blocks,
                    snapshots,
                    "warden_into_drone: moved saved Warden panes to the Drone pane's Jobs section"
                );
            }
        }
        if let Some(settings_dir) = settings_dir() {
            migrate_settings_file(&settings_dir.join(wconfig::SETTINGS_FILE));
        }
        Ok(())
    }

    fn verify(&self, ctx: &MigrationContext) -> VerifyOutcome {
        if !ctx.channel_store_path.exists() {
            return VerifyOutcome::Ok("no channel store".into());
        }
        let store = match Store::open(&ctx.channel_store_path) {
            Ok(s) => s,
            Err(e) => return VerifyOutcome::Error(format!("open store: {e}")),
        };
        match leftover_block_count(&store) {
            Ok(0) => VerifyOutcome::Ok("no block saved as a Warden pane".into()),
            Ok(n) => VerifyOutcome::Mismatch(format!("{n} block(s) still saved as a Warden pane")),
            Err(e) => VerifyOutcome::Error(e),
        }
    }
}

/// Where settings.json lives. Not under test: the runner tests apply every migration, and the
/// real resolver would point them at the developer's own settings.
#[cfg(not(any(test, feature = "test-support")))]
fn settings_dir() -> Option<std::path::PathBuf> {
    Some(resolve_settings_dir())
}
#[cfg(any(test, feature = "test-support"))]
fn settings_dir() -> Option<std::path::PathBuf> {
    None
}

/// A pane meta saved as Warden, rewritten as the Drone pane on Jobs. Returns whether it changed.
/// Every other key (`term:zoom`, `frame:color`, ...) is kept.
fn migrate_meta(meta: &mut Map<String, Value>) -> bool {
    if meta.get("view").and_then(Value::as_str) != Some("warden") {
        return false;
    }
    meta.insert("view".into(), "drone".into());
    meta.insert("drone:section".into(), "jobs".into());
    meta.remove("warden:section");
    true
}

/// Every object in `value` saved as a Warden pane, rewritten. Returns how many changed.
fn migrate_tree(value: &mut Value) -> usize {
    match value {
        Value::Object(map) => {
            let mut n = usize::from(migrate_meta(map));
            for child in map.values_mut() {
                n += migrate_tree(child);
            }
            n
        }
        Value::Array(items) => items.iter_mut().map(migrate_tree).sum(),
        _ => 0,
    }
}

/// `widget:pinned` with `warden` and `jobs` replaced by `drone`: Drone once, at the place of
/// whichever of the three came first. None when it pins neither Warden nor Jobs (so a list with
/// Drone only, or neither, is untouched, and a second run changes nothing).
fn migrate_pinned(value: &Value) -> Option<Value> {
    let items = value.as_array()?;
    if !items
        .iter()
        .any(|v| matches!(v.as_str(), Some("warden" | "jobs")))
    {
        return None;
    }
    let mut out: Vec<Value> = Vec::new();
    let mut placed = false;
    for item in items {
        if matches!(item.as_str(), Some("warden" | "jobs" | "drone")) {
            if !placed {
                out.push(Value::String("drone".into()));
                placed = true;
            }
        } else {
            out.push(item.clone());
        }
    }
    Some(Value::Array(out))
}

pub(super) fn migrate_settings_file(path: &Path) {
    if !path.exists() {
        return;
    }
    // A file with a mistake in it is left as it is; the migration finds it again once it parses.
    let settings = match agentmux_common::settings_file::read(path) {
        Ok(Some(loaded)) => loaded.values,
        Ok(None) => return,
        Err(e) => {
            tracing::warn!(error = %e, "warden_into_drone: settings.json can't be read; the Warden pin left");
            return;
        }
    };
    let Some(pinned) = settings.get("widget:pinned").and_then(migrate_pinned) else {
        return;
    };
    match agentmux_common::settings_file::update(path, wconfig::SETTINGS_TEMPLATE, |settings| {
        settings.insert("widget:pinned".into(), pinned.clone());
    }) {
        Ok(()) => {
            tracing::info!("warden_into_drone: settings.json pin moved from Warden/Jobs to Drone")
        }
        Err(e) => {
            tracing::warn!(error = %e, "warden_into_drone: couldn't write settings.json; the Warden pin left")
        }
    }
}

fn read_rows(store: &Store, table: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let conn = store.conn().lock().unwrap();
    let mut stmt = conn
        .prepare(&format!("SELECT oid, data FROM {table}"))
        .map_err(|e| format!("warden_into_drone: read {table}: {e}"))?;
    let rows = stmt
        .query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?))
        })
        .map_err(|e| format!("warden_into_drone: read {table}: {e}"))?
        .filter_map(Result::ok)
        .collect();
    Ok(rows)
}

fn migrate_blocks(store: &Store) -> Result<usize, String> {
    let mut changed = 0;
    for (oid, data) in read_rows(store, "db_block")? {
        let Ok(mut block) = serde_json::from_slice::<Value>(&data) else {
            continue;
        };
        let moved = match block.get_mut("meta") {
            Some(Value::Object(meta)) => migrate_meta(meta),
            _ => false,
        };
        if moved {
            store
                .update_raw("block", &oid, &block)
                .map_err(|e| format!("warden_into_drone: update block {oid}: {e}"))?;
            changed += 1;
        }
    }
    Ok(changed)
}

const SNAPSHOT_META_KEY: &str = "session:last_topology";

fn migrate_client_snapshots(store: &Store) -> Result<usize, String> {
    let mut changed = 0;
    for (oid, data) in read_rows(store, "db_client")? {
        let Ok(mut client) = serde_json::from_slice::<Value>(&data) else {
            continue;
        };
        let moved = client
            .get_mut("meta")
            .and_then(|m| m.get_mut(SNAPSHOT_META_KEY))
            .map(migrate_tree)
            .unwrap_or(0);
        if moved > 0 {
            store
                .update_raw("client", &oid, &client)
                .map_err(|e| format!("warden_into_drone: update client {oid}: {e}"))?;
            changed += moved;
        }
    }
    Ok(changed)
}

fn leftover_block_count(store: &Store) -> Result<usize, String> {
    Ok(read_rows(store, "db_block")?
        .into_iter()
        .filter(|(_, data)| {
            serde_json::from_slice::<Value>(data)
                .ok()
                .and_then(|b| b.get("meta")?.as_object().cloned())
                .is_some_and(|mut meta| migrate_meta(&mut meta))
        })
        .count())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn a_warden_pane_becomes_drone_on_jobs_keeping_its_other_keys() {
        let mut m = meta(json!({ "view": "warden", "term:zoom": 1.1, "frame:color": "violet" }));
        assert!(migrate_meta(&mut m));
        assert_eq!(
            Value::Object(m),
            json!({ "view": "drone", "drone:section": "jobs", "term:zoom": 1.1, "frame:color": "violet" })
        );
        let mut with_section = meta(json!({ "view": "warden", "warden:section": "jobs", "term:zoom": 1.2 }));
        assert!(migrate_meta(&mut with_section));
        assert_eq!(
            Value::Object(with_section),
            json!({ "view": "drone", "drone:section": "jobs", "term:zoom": 1.2 })
        );
    }

    #[test]
    fn a_drone_pane_and_other_panes_are_left_alone_and_a_second_run_changes_nothing() {
        for m in [
            json!({ "view": "drone" }),
            json!({ "view": "drone", "drone:section": "drones" }),
            json!({ "view": "audit", "audit:section": "storage" }),
            json!({ "view": "term" }),
        ] {
            assert!(!migrate_meta(&mut meta(m)));
        }
        let mut m = meta(json!({ "view": "warden", "warden:section": "jobs" }));
        assert!(migrate_meta(&mut m));
        assert!(!migrate_meta(&mut m));
    }

    #[test]
    fn the_session_snapshot_moves_too() {
        let mut snapshot = json!({ "tabs": [{ "blocks": [
            { "view": "warden" },
            { "view": "warden", "warden:section": "jobs", "term:zoom": 1.2 },
            { "view": "drone", "drone:section": "drones" },
            { "view": "term" }
        ] }] });
        assert_eq!(migrate_tree(&mut snapshot), 2);
        let blocks = &snapshot["tabs"][0]["blocks"];
        assert_eq!(blocks[0], json!({ "view": "drone", "drone:section": "jobs" }));
        assert_eq!(
            blocks[1],
            json!({ "view": "drone", "drone:section": "jobs", "term:zoom": 1.2 })
        );
        assert_eq!(blocks[2], json!({ "view": "drone", "drone:section": "drones" }));
        assert_eq!(migrate_tree(&mut snapshot), 0);
    }

    #[test]
    fn pinned_warden_or_jobs_becomes_drone_once_where_the_first_was() {
        // Warden only, Jobs only.
        assert_eq!(
            migrate_pinned(&json!(["agent", "warden", "term"])),
            Some(json!(["agent", "drone", "term"]))
        );
        assert_eq!(
            migrate_pinned(&json!(["agent", "jobs", "term"])),
            Some(json!(["agent", "drone", "term"]))
        );
        // Both, either order, and with Drone already pinned.
        assert_eq!(
            migrate_pinned(&json!(["warden", "term", "jobs"])),
            Some(json!(["drone", "term"]))
        );
        assert_eq!(
            migrate_pinned(&json!(["jobs", "term", "warden"])),
            Some(json!(["drone", "term"]))
        );
        assert_eq!(
            migrate_pinned(&json!(["term", "drone", "warden"])),
            Some(json!(["term", "drone"]))
        );
        // Warden twice.
        assert_eq!(
            migrate_pinned(&json!(["warden", "agent", "warden"])),
            Some(json!(["drone", "agent"]))
        );
        // Neither: untouched, and a second run changes nothing.
        assert_eq!(migrate_pinned(&json!(["agent", "drone"])), None);
        assert_eq!(migrate_pinned(&json!(["agent", "term"])), None);
        assert_eq!(migrate_pinned(&json!([])), None);
        assert_eq!(migrate_pinned(&json!("warden")), None);
    }

    #[test]
    fn blocks_in_the_store_are_moved_and_verify_finds_no_leftover() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("objects.db");
        let store = Store::open(&path).unwrap();
        let mut jobs = crate::backend::obj::Block {
            oid: "b1".into(),
            meta: meta(json!({ "view": "warden", "warden:section": "jobs", "term:zoom": 1.2 })).into_iter().collect(),
            ..Default::default()
        };
        store.insert(&mut jobs).unwrap();
        let mut bare = crate::backend::obj::Block {
            oid: "b2".into(),
            meta: meta(json!({ "view": "warden", "frame:color": "violet" })).into_iter().collect(),
            ..Default::default()
        };
        store.insert(&mut bare).unwrap();
        let mut drones = crate::backend::obj::Block {
            oid: "b3".into(),
            meta: meta(json!({ "view": "drone", "drone:section": "drones" })).into_iter().collect(),
            ..Default::default()
        };
        store.insert(&mut drones).unwrap();
        assert_eq!(leftover_block_count(&store).unwrap(), 2);
        assert_eq!(migrate_blocks(&store).unwrap(), 2);
        assert_eq!(migrate_blocks(&store).unwrap(), 0, "idempotent");
        assert_eq!(leftover_block_count(&store).unwrap(), 0);
        assert_eq!(
            store.get_raw("block", "b1").unwrap().unwrap()["meta"],
            json!({ "view": "drone", "drone:section": "jobs", "term:zoom": 1.2 })
        );
        assert_eq!(
            store.get_raw("block", "b2").unwrap().unwrap()["meta"],
            json!({ "view": "drone", "drone:section": "jobs", "frame:color": "violet" })
        );
        assert_eq!(
            store.get_raw("block", "b3").unwrap().unwrap()["meta"],
            json!({ "view": "drone", "drone:section": "drones" })
        );
        drop(store);
        let ctx = MigrationContext {
            home: dir.path().to_path_buf(),
            data_dir: dir.path().to_path_buf(),
            shared_store_path: dir.path().join("shared.db"),
            channel_store_path: path,
        };
        assert!(matches!(M0055WardenIntoDrone.verify(&ctx), VerifyOutcome::Ok(_)));
    }

    #[test]
    fn settings_are_rewritten_only_when_warden_or_jobs_was_pinned() {
        let dir = tempfile::tempdir().unwrap();
        let settings = dir.path().join("settings.json");
        std::fs::write(
            &settings,
            r#"{ "widget:pinned": ["agent", "warden", "jobs"], "term:fontsize": 14 }"#,
        )
        .unwrap();
        migrate_settings_file(&settings);
        let after = wconfig::read_settings_raw_jsonc(&settings);
        assert_eq!(after["widget:pinned"], json!(["agent", "drone"]));
        assert_eq!(after["term:fontsize"], json!(14));

        // No Warden or Jobs pin: the file is byte for byte as it was.
        let text = r#"{ "widget:pinned": ["agent", "drone"] }"#;
        std::fs::write(&settings, text).unwrap();
        migrate_settings_file(&settings);
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), text);

        // Unparseable: left alone. Missing: no file is created.
        std::fs::write(&settings, "{ not json").unwrap();
        migrate_settings_file(&settings);
        assert_eq!(std::fs::read_to_string(&settings).unwrap(), "{ not json");
        let missing = dir.path().join("missing.json");
        migrate_settings_file(&missing);
        assert!(!missing.exists());
    }
}
