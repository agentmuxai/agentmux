// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Accounts: the row and the key it points at, copied; a provider's own sign-in only on an explicit choice.

use std::path::{Path, PathBuf};

use rusqlite::types::Value;

use super::rows::{atomically, insert, missing_rows, record_import, Row};
use super::secrets::Secrets;
use super::vault::{self, Keys};
use super::{Options, Plan, Report};
use crate::backend::storage::identities::SecretRef;

/// Whether a provider's account is a sign-in the provider's own program refreshes in files (an OAuth login). Such a copy can
/// sign the original out, so it is never made unless asked for. Every provider the resolver classifies as OAuth is on this
/// list by construction: a new one is covered without a change here.
pub(super) fn is_own_sign_in(provider: &str) -> bool {
    matches!(
        crate::identity::resolver::provider::provider_class(provider),
        Some(crate::identity::resolver::provider::ProviderClass::OAuth { .. })
    )
}

/// The account id inside a keychain pointer (`acct:<id>`).
fn id_in_pointer(account: &str) -> Option<&str> {
    account.strip_prefix("acct:").filter(|id| !id.is_empty())
}

pub(super) fn copy(plan: &Plan, secrets: &dyn Secrets, keys: &mut Keys, opts: &Options, report: &mut Report) {
    let mut seen = std::collections::HashSet::new();
    for (src, dst) in [(plan.src.store, plan.dst.store), (plan.src.identity, plan.dst.identity)] {
        let (Some(src), Some(dst)) = (src, dst) else { continue };
        let (rows, present) = missing_rows(src, dst, "db_accounts", &["id"], "1 = 1");
        report.connections_present += present;
        for row in rows {
            if !seen.insert(row.text("id")) {
                continue;
            }
            copy_one(plan, secrets, keys, opts, dst, row, report);
        }
    }
}

fn copy_one(plan: &Plan, secrets: &dyn Secrets, keys: &mut Keys, opts: &Options, dst: &rusqlite::Connection, mut row: Row, report: &mut Report) {
    let (id, name, provider) = (row.text("id"), row.text("name"), row.text("provider"));
    let label = format!("{provider}: {name}");
    let Ok(secret_ref) = serde_json::from_str::<SecretRef>(&row.text("secret_ref")) else {
        report.connections_unreadable.push(format!("{label} (its key's place is not readable)"));
        return;
    };
    if matches!(secret_ref, SecretRef::OAuthConfigDir { .. }) && !opts.copy_oauth {
        report.connections_sign_in_again.push(label);
        return;
    }
    let mut made_folder: Option<PathBuf> = None;
    let mut key_to_keep: Option<(&str, zeroize::Zeroizing<String>)> = None;
    let mut key_written = false;
    let copied = atomically(dst, || {
        match &secret_ref {
            SecretRef::OAuthConfigDir { dir } => {
                let Some(root) = plan.dst_identities_dir.as_deref() else {
                    return Err("no folder to keep its sign-in in".to_string());
                };
                let (target, made) = copy_sign_in_files(Path::new(dir), root, &id, opts.dry_run)?;
                made_folder = made.then(|| target.clone());
                let moved = SecretRef::OAuthConfigDir { dir: target.to_string_lossy().into_owned() };
                row.set("secret_ref", Value::Text(serde_json::to_string(&moved).map_err(|e| e.to_string())?));
            }
            SecretRef::Keychain { account, .. } => {
                let key_id = id_in_pointer(account).ok_or("its key's place is not one this import knows")?;
                if !opts.dry_run {
                    let secret = secrets.source_secret(key_id)?.ok_or("its key is not in the source channel's secret store")?;
                    key_to_keep = Some((key_id, secret));
                }
            }
            SecretRef::Vault { entry, .. } => {
                vault::copy_by_id(plan, keys, entry, opts.dry_run)?;
            }
            // These point at something outside the channel (an environment variable, a cloud secret path) or hold the value
            // in the row itself, so the row is the whole copy.
            SecretRef::Env { .. } | SecretRef::SecretsManager { .. } | SecretRef::PlaintextDev { .. } => {}
        }
        if !opts.dry_run {
            insert(dst, "db_accounts", &row).map_err(|e| e.to_string())?;
            record_import(dst, "account", &id, plan.from, plan.now_ms)?;
            // Last, so a failure above leaves no key in the destination's secret store that no row points at.
            if let Some((key_id, secret)) = &key_to_keep {
                key_written = secrets.dest_put(key_id, secret)?;
            }
        }
        Ok(())
    });
    match copied {
        Ok(()) => report.connections_copied.push(label),
        Err(e) => {
            // The row did not go in: the sign-in files this call made would be left with nothing pointing at them.
            if let Some(folder) = made_folder {
                let _ = std::fs::remove_dir_all(folder);
            }
            let cleanup = cleanup_written_key(secrets, key_to_keep, key_written);
            let message = match cleanup {
                Some(cleanup) => format!("{e}; removing its copied key also failed: {cleanup}"),
                None => e,
            };
            report.connections_unreadable.push(format!("{label} ({message})"));
        }
    }
}

pub(super) fn cleanup_written_key(
    secrets: &dyn Secrets,
    key_to_keep: Option<(&str, zeroize::Zeroizing<String>)>,
    key_written: bool,
) -> Option<String> {
    if key_written {
        key_to_keep.and_then(|(key_id, _)| secrets.dest_delete(key_id).err())
    } else {
        None
    }
}

/// Copy a sign-in's files into `<root>/<account id>/<last folder name>` and return that folder. Links are not followed.
/// The second value is whether this call made the folder (it did not exist before).
fn copy_sign_in_files(from: &Path, root: &Path, account_id: &str, dry_run: bool) -> Result<(PathBuf, bool), String> {
    let leaf = from.file_name().ok_or("its sign-in folder has no name")?;
    let safe = |s: &str| !s.is_empty() && s != "." && s != ".." && !s.contains(['/', '\\']);
    if !safe(account_id) {
        return Err("its id is not one safe folder name".to_string());
    }
    let target = root.join(account_id).join(leaf);
    let made = !target.exists();
    if !dry_run {
        if let Err(e) = copy_tree(from, &target) {
            if made {
                let _ = std::fs::remove_dir_all(&target);
            }
            return Err(format!("copying its sign-in files failed: {e}"));
        }
    }
    Ok((target, made && !dry_run))
}

fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let kind = entry.file_type()?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}
