// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Vault entries: opened with the source channel's key and sealed again with the destination's.

use rusqlite::types::Value;

use super::rows::{atomically, insert, missing_rows, record_import, Row};
use super::secrets::Secrets;
use super::{Options, Plan, Report, VaultFilter};
use crate::backend::vault::seal::{self, Key};

/// The two Vault keys, read when first needed (reading one may ask the person's keychain) and kept for the run.
pub(super) struct Keys<'a> {
    secrets: &'a dyn Secrets,
    dry_run: bool,
    pair: Option<Result<(Key, Key), String>>,
}

impl<'a> Keys<'a> {
    pub(super) fn new(secrets: &'a dyn Secrets, dry_run: bool) -> Self {
        Self { secrets, dry_run, pair: None }
    }

    fn get(&mut self) -> Result<&(Key, Key), String> {
        if self.pair.is_none() {
            let read = self.secrets.source_vault_key().and_then(|s| self.secrets.dest_vault_key().map(|d| (s, d)));
            self.pair = Some(read);
        }
        match self.pair.as_ref() {
            Some(Ok(p)) => Ok(p),
            Some(Err(e)) => Err(e.clone()),
            None => Err("the Vault keys were not read".to_string()),
        }
    }
}

fn has_tag(tags_json: &str, tag: &str) -> bool {
    serde_json::from_str::<Vec<String>>(tags_json).is_ok_and(|t| t.iter().any(|x| x == tag))
}

fn matches(row: &Row, filter: &VaultFilter) -> bool {
    match filter {
        VaultFilter::All => true,
        VaultFilter::Tag(t) => has_tag(&row.text("tags"), t),
        VaultFilter::Kind(k) => row.text("kind") == *k,
        VaultFilter::Id(i) => row.text("id") == *i,
    }
}

/// Re-seal one entry row for the destination.
fn reseal(row: &mut Row, keys: &(Key, Key)) -> Result<(), String> {
    let id = row.text("id");
    let parts = seal::open(&keys.0, &id, &row.blob("sealed"))?;
    let sealed = seal::seal(&keys.1, &id, &parts)?;
    row.set("sealed", Value::Blob(sealed));
    Ok(())
}

/// Copy the Vault entries `filter` names that the destination does not have.
pub(super) fn copy(plan: &Plan, keys: &mut Keys, filter: &VaultFilter, opts: &Options, report: &mut Report) {
    let (Some(src), Some(dst)) = (plan.src.identity, plan.dst.identity) else {
        report.notes.push("the Vault: one side has no identity store to read or write".to_string());
        return;
    };
    let (rows, present) = missing_rows(src, dst, "db_vault_entries", &["id"], "1 = 1");
    report.vault_present += present;
    for row in rows.into_iter().filter(|r| matches(r, filter)) {
        let label = row.text("label");
        match copy_row(plan, keys, row, opts.dry_run) {
            Ok(()) => report.vault_copied.push(label),
            Err(e) => report.vault_unreadable.push(format!("{label}: {e}")),
        }
    }
}

/// Copy one entry by id, whatever its Vault's filter (an account's key is such an entry). `Ok(false)` when the destination
/// already has it, and an error when neither channel has it.
pub(super) fn copy_by_id(plan: &Plan, keys: &mut Keys, id: &str, dry_run: bool) -> Result<bool, String> {
    let (Some(src), Some(dst)) = (plan.src.identity, plan.dst.identity) else {
        return Err("no identity store to read or write the Vault entry in".to_string());
    };
    let (rows, _) = missing_rows(src, dst, "db_vault_entries", &["id"], "1 = 1");
    match rows.into_iter().find(|r| r.text("id") == id) {
        Some(row) => copy_row(plan, keys, row, dry_run).map(|()| true),
        None => {
            let held: i64 = dst.query_row("SELECT COUNT(*) FROM db_vault_entries WHERE id = ?1", [id], |r| r.get(0)).map_err(|e| e.to_string())?;
            if held > 0 { Ok(false) } else { Err("its Vault entry is not in the source channel's Vault".to_string()) }
        }
    }
}

fn copy_row(plan: &Plan, keys: &mut Keys, mut row: Row, dry_run: bool) -> Result<(), String> {
    if dry_run || keys.dry_run {
        return Ok(());
    }
    let pair = keys.get()?;
    reseal(&mut row, pair)?;
    let (Some(src), Some(dst)) = (plan.src.identity, plan.dst.identity) else { return Err("no identity store".to_string()) };
    let vault_id = row.text("vault_id");
    atomically(dst, || {
        // The Vault the entry sits in, if the destination has not got one of that id.
        let (vaults, _) = missing_rows(src, dst, "db_vaults", &["id"], &format!("id = '{}'", vault_id.replace('\'', "''")));
        for v in &vaults {
            insert(dst, "db_vaults", v).map_err(|e| e.to_string())?;
        }
        insert(dst, "db_vault_entries", &row).map_err(|e| e.to_string())?;
        record_import(dst, "vault-entry", &row.text("id"), plan.from, plan.now_ms)
    })
}
