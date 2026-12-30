// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault became a section of Warden (operator decision 2026-10-21,
//! `SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md` §5.6 amendment). Moves, once, for
//! this channel:
//! - blocks (`db_block`) saved as `view: "vault"` to `view: "warden"` on its `vault` section,
//!   keeping the Vault's own section (`vault:section`) and an open request (`vault:request`);
//! - the same for every block in the client's session-restore snapshot (`session:last_topology`).
//!
//! 0044 moves both on to the Vault pane, which is a pane of its own again. It does not touch
//! widgets.json, so this leaves an entry that opens the Vault as it is.
//!
//! `widget:pinned` needs nothing: the widget-bar entry keeps its key, `defwidget@vault`. Layout
//! files and `.abf` bundles live outside AgentMux and are translated on import
//! (`layout_file.rs`), and the frontend still opens a block saved as `vault` in Warden's Vault
//! section (Warden's `vault` alias).
//!
//! Idempotent: a second run finds no `vault` view. The block and snapshot rewrite fails the
//! migration (retried on the next boot) when the store can't be read.

use std::sync::Arc;

use serde_json::{Map, Value};

use crate::backend::storage::store::Store;

use super::{Migration, MigrationContext, MigrationError, MigrationScope, VerifyOutcome};

pub struct M0039VaultIntoWarden;

impl Migration for M0039VaultIntoWarden {
    fn id(&self) -> &'static str { "0039_vault_into_warden" }
    fn scope(&self) -> MigrationScope { MigrationScope::Channel }
    fn description(&self) -> &'static str { "Move saved Vault panes to Warden's Vault section" }

    fn up(&self, ctx: &MigrationContext) -> Result<(), MigrationError> {
        if ctx.channel_store_path.exists() {
            let store = Arc::new(
                Store::open(&ctx.channel_store_path)
                    .map_err(|e| MigrationError(format!("vault_into_warden: open store: {e}")))?,
            );
            let blocks = migrate_blocks(&store).map_err(MigrationError)?;
            let snapshots = migrate_client_snapshots(&store).map_err(MigrationError)?;
            if blocks + snapshots > 0 {
                tracing::info!(blocks, snapshots, "vault_into_warden: moved saved Vault panes to Warden");
            }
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
        match vault_block_count(&store) {
            Ok(0) => VerifyOutcome::Ok("no block saved as a Vault pane".into()),
            Ok(n) => VerifyOutcome::Mismatch(format!("{n} block(s) still saved as a Vault pane")),
            Err(e) => VerifyOutcome::Error(e),
        }
    }
}

/// A pane meta saved as the Vault, moved to Warden's Vault section. Returns whether it changed.
fn migrate_meta(meta: &mut Map<String, Value>) -> bool {
    if meta.get("view").and_then(Value::as_str) != Some("vault") {
        return false;
    }
    meta.insert("view".into(), "warden".into());
    meta.insert("warden:section".into(), "vault".into());
    true
}

/// Every object in `value` saved as the Vault, moved. Returns how many changed.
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

fn read_rows(store: &Store, table: &str) -> Result<Vec<(String, Vec<u8>)>, String> {
    let conn = store.conn().lock().unwrap();
    let mut stmt = conn
        .prepare(&format!("SELECT oid, data FROM {table}"))
        .map_err(|e| format!("vault_into_warden: read {table}: {e}"))?;
    let rows = stmt
        .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, Vec<u8>>(1)?)))
        .map_err(|e| format!("vault_into_warden: read {table}: {e}"))?
        .filter_map(Result::ok)
        .collect();
    Ok(rows)
}

fn migrate_blocks(store: &Store) -> Result<usize, String> {
    let mut changed = 0;
    for (oid, data) in read_rows(store, "db_block")? {
        let Ok(mut block) = serde_json::from_slice::<Value>(&data) else { continue };
        let moved = match block.get_mut("meta") {
            Some(Value::Object(meta)) => migrate_meta(meta),
            _ => false,
        };
        if moved {
            store
                .update_raw("block", &oid, &block)
                .map_err(|e| format!("vault_into_warden: update block {oid}: {e}"))?;
            changed += 1;
        }
    }
    Ok(changed)
}

const SNAPSHOT_META_KEY: &str = "session:last_topology";

fn migrate_client_snapshots(store: &Store) -> Result<usize, String> {
    let mut changed = 0;
    for (oid, data) in read_rows(store, "db_client")? {
        let Ok(mut client) = serde_json::from_slice::<Value>(&data) else { continue };
        let moved = client
            .get_mut("meta")
            .and_then(|m| m.get_mut(SNAPSHOT_META_KEY))
            .map(migrate_tree)
            .unwrap_or(0);
        if moved > 0 {
            store
                .update_raw("client", &oid, &client)
                .map_err(|e| format!("vault_into_warden: update client {oid}: {e}"))?;
            changed += moved;
        }
    }
    Ok(changed)
}

fn vault_block_count(store: &Store) -> Result<usize, String> {
    Ok(read_rows(store, "db_block")?
        .into_iter()
        .filter(|(_, data)| {
            serde_json::from_slice::<Value>(data)
                .ok()
                .and_then(|b| b.get("meta")?.get("view")?.as_str().map(|v| v == "vault"))
                .unwrap_or(false)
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
    fn a_vault_pane_moves_to_wardens_vault_section_keeping_its_own_section() {
        let mut m = meta(json!({ "view": "vault", "vault:section": "cards", "vault:request": "r1", "term:zoom": 1.1 }));
        assert!(migrate_meta(&mut m));
        assert_eq!(
            Value::Object(m.clone()),
            json!({ "view": "warden", "warden:section": "vault", "vault:section": "cards", "vault:request": "r1", "term:zoom": 1.1 })
        );
        // Idempotent, and other panes are left alone.
        assert!(!migrate_meta(&mut m));
        assert!(!migrate_meta(&mut meta(json!({ "view": "warden", "warden:section": "host" }))));
        assert!(!migrate_meta(&mut meta(json!({ "view": "browser", "url": "https://vault.example" }))));
    }

    #[test]
    fn the_session_snapshot_moves_too() {
        let mut snapshot = json!({ "tabs": [{ "blocks": [{ "view": "vault" }, { "view": "term" }] }] });
        assert_eq!(migrate_tree(&mut snapshot), 1);
        assert_eq!(snapshot["tabs"][0]["blocks"][0], json!({ "view": "warden", "warden:section": "vault" }));
        assert_eq!(migrate_tree(&mut snapshot), 0);
    }
}
