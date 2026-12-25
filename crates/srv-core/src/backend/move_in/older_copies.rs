// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An update copies Move in's plans to the new version, with the values Move in found and holds for the person's Vault
//! form (`move-in/<plan>/secrets.json`). Once a version's data is its own and a value is settled there (filled, dismissed
//! or undone), the value is taken out of every older version's folder, and out of the copies set aside beside any of
//! them, and a request still open there for it is settled the same way. Until then they keep it: an update that fails or
//! is undone loses nothing, and a value still waiting can be filled after going back.
//!
//! What is settled after going back is read the other way round: a version, when it starts, settles here whatever another
//! version of the install has settled for the same plan.

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use crate::migrations::carry_forward::{copy_is_confirmed, set_aside_copies, version_core};

use super::plan::PLAN_ROOT;
use super::vault_store::{self, VaultRequestRecord, DISMISSED, FILLED, UNDONE};

/// Takes the values settled in `data_dir`'s version out of the older versions' folders. Does nothing while the update that
/// made this version's data can still be undone. Best-effort: what cannot be changed now is tried again after the next
/// start.
pub(crate) fn forget_settled(data_dir: &Path) {
    if !copy_is_confirmed(data_dir) {
        return;
    }
    let settled = settled_in(data_dir);
    if settled.is_empty() {
        return;
    }
    for older in version_data_folders(data_dir, |version, current| version < current) {
        forget_in(&older, &settled);
        set_aside_copies(&older).iter().for_each(|copy| forget_in(copy, &settled));
    }
    set_aside_copies(data_dir).iter().for_each(|copy| forget_in(copy, &settled));
}

/// The plan folders under the data folder `data_dir`.
fn plan_folders(data_dir: &Path) -> Vec<String> {
    let entries = match std::fs::read_dir(data_dir.join(PLAN_ROOT)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
        Err(e) => {
            tracing::warn!(error = %e, "move-in: couldn't look for found values under {}", data_dir.display());
            return Vec::new();
        }
    };
    entries
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect()
}

/// Settles in `data_dir`'s plans what another version of the install has settled for the same plan, and takes those
/// values out of them: a request answered after going back is not offered again on updating. Only a version whose data is
/// its own is listened to. A later plan asks about the same value afresh. Takes no lock: the caller holds the request lock.
pub(super) fn take_settled(data_dir: &Path) {
    let mut others = version_data_folders(data_dir, |version, current| version != current);
    others.retain(|other| copy_is_confirmed(other));
    for plan in plan_folders(data_dir) {
        let settled: HashMap<_, _> = others.iter().flat_map(|other| settled_in_plan(other, &plan)).collect();
        if !settled.is_empty() {
            settle_plan(data_dir, &plan, &settled);
        }
    }
}

/// The values that are settled in one plan of `data_dir`: each one's secret id, with a request that says how.
fn settled_in_plan(data_dir: &Path, plan: &str) -> Vec<(String, VaultRequestRecord)> {
    vault_store::read_requests(data_dir, plan)
        .map(|file| file.requests)
        .unwrap_or_default()
        .into_iter()
        .filter(|r| matches!(r.status.as_str(), FILLED | DISMISSED | UNDONE))
        .map(|r| (r.secret_id.clone(), r))
        .collect()
}

/// The values that are settled in any plan of `data_dir`.
fn settled_in(data_dir: &Path) -> HashMap<String, VaultRequestRecord> {
    plan_folders(data_dir).iter().flat_map(|plan| settled_in_plan(data_dir, plan)).collect()
}

fn forget_in(data_dir: &Path, settled: &HashMap<String, VaultRequestRecord>) {
    for plan in plan_folders(data_dir) {
        settle_plan(data_dir, &plan, settled);
    }
}

fn settle_plan(data_dir: &Path, plan: &str, settled: &HashMap<String, VaultRequestRecord>) {
    let marked = vault_store::settle_requests(data_dir, plan, settled);
    let removed = vault_store::remove_stored_secrets(data_dir, plan, |id| settled.contains_key(id));
    if let Err(e) = marked.and(removed) {
        tracing::warn!(error = %e, "move-in: couldn't settle a value under {}", data_dir.display());
    }
}

/// The data folders of the install's other versions that `wanted` picks, given each one's version and that of
/// `data_dir`, and the one from before data was kept per version.
fn version_data_folders(data_dir: &Path, wanted: fn((u64, u64, u64), (u64, u64, u64)) -> bool) -> Vec<PathBuf> {
    let Some(version_dir) = data_dir.parent() else { return Vec::new() };
    let Some(versions) = version_dir.parent().filter(|v| v.file_name().is_some_and(|n| n == "versions")) else {
        return Vec::new();
    };
    let version_of = |name: &std::ffi::OsStr| name.to_str().and_then(version_core);
    let Some(current) = version_dir.file_name().and_then(version_of) else { return Vec::new() };
    let mut folders: Vec<PathBuf> = versions.parent().map(|channel| channel.join("data")).into_iter().collect();
    match std::fs::read_dir(versions) {
        Ok(entries) => folders.extend(
            entries
                .flatten()
                .filter(|e| version_of(&e.file_name()).is_some_and(|v| wanted(v, current)))
                .map(|e| e.path().join("data")),
        ),
        Err(e) => tracing::warn!(error = %e, "move-in: couldn't list the other versions"),
    }
    folders
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::secrets::FoundSecret;

    const FIRST: &str = "first-made-up-value-0001";
    const SECOND: &str = "second-made-up-value-0002";

    fn data(root: &Path, v: &str) -> PathBuf {
        root.join("channels/stable/versions").join(v).join("data")
    }

    fn request(value: &str) -> String {
        vault_store::request_id("p1", &vault_store::secret_id_for(value))
    }

    /// A plan holding both values in `data_dir`.
    fn found_both(data_dir: &Path) {
        for value in [FIRST, SECOND] {
            let found = FoundSecret { value: value.into(), kind: "login".into(), hint: None, shape: "key-value".into() };
            vault_store::record_found(data_dir, "p1", "codex", "s1", "/h/s1.jsonl", 1, &found, 10).unwrap();
        }
    }

    fn values(data_dir: &Path) -> Vec<String> {
        vault_store::read_secrets(data_dir, "p1").unwrap().secrets.into_iter().map(|s| s.value).collect()
    }

    fn statuses(data_dir: &Path) -> Vec<String> {
        vault_store::read_requests(data_dir, "p1").unwrap().requests.into_iter().map(|r| r.status).collect()
    }

    /// A version that found two values, and the next one with a copy of its plan.
    fn two_versions(root: &Path) -> (PathBuf, PathBuf) {
        let (old, new) = (data(root, "0.59.26"), data(root, "0.59.27"));
        found_both(&old);
        found_both(&new);
        std::fs::create_dir_all(new.join("db")).unwrap();
        (old, new)
    }

    #[test]
    fn a_value_settled_here_leaves_the_older_versions_and_one_still_waiting_stays() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = two_versions(root.path());
        let newer = data(root.path(), "0.59.28");
        found_both(&newer);

        vault_store::mark_request(&new, &request(FIRST), FILLED, Some("entry-1"), 20).unwrap();

        assert_eq!(values(&new), [SECOND]);
        assert_eq!(values(&old), [SECOND]);
        assert_eq!(values(&newer), [FIRST, SECOND], "a newer version's folder is not changed");
    }

    #[test]
    fn a_value_settled_after_going_back_is_not_offered_on_updating_again() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = two_versions(root.path());

        // Gone back: the older version writes to nothing newer than itself.
        vault_store::mark_request(&old, &request(FIRST), FILLED, Some("entry-1"), 20).unwrap();
        assert_eq!(values(&new), [FIRST, SECOND]);

        // A later move-in found the same value: that one is its own question.
        let found = FoundSecret { value: FIRST.into(), kind: "login".into(), hint: None, shape: "key-value".into() };
        vault_store::record_found(&new, "p2", "codex", "s2", "/h/s2.jsonl", 1, &found, 30).unwrap();

        vault_store::take_settled_elsewhere(&new);

        assert_eq!(statuses(&new), [FILLED, vault_store::PENDING]);
        assert_eq!(values(&new), [SECOND]);
        assert_eq!(vault_store::read_requests(&new, "p2").unwrap().requests[0].status, vault_store::PENDING);
    }

    #[test]
    fn what_an_unconfirmed_version_settled_is_not_taken() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = two_versions(root.path());
        std::fs::write(new.join("db").join("carry-provisional"), b"").unwrap();
        vault_store::mark_request(&new, &request(FIRST), DISMISSED, None, 20).unwrap();

        vault_store::take_settled_elsewhere(&old);

        assert_eq!(values(&old), [FIRST, SECOND], "that update can still be undone");
    }

    #[test]
    fn a_value_settled_here_is_neither_offered_nor_stored_again_after_going_back() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = two_versions(root.path());

        vault_store::mark_request(&new, &request(FIRST), DISMISSED, None, 20).unwrap();

        assert_eq!(statuses(&old), [DISMISSED, vault_store::PENDING]);
        assert!(vault_store::secret_value(&old, &request(SECOND)).is_ok(), "the one still waiting can be filled");
        found_both(&old);
        assert_eq!(values(&old), [SECOND], "an import run there does not store the settled value again");
    }

    #[test]
    fn an_older_version_keeps_its_values_until_the_copy_is_confirmed() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = two_versions(root.path());
        std::fs::write(new.join("db").join("carry-provisional"), b"").unwrap();

        vault_store::mark_request(&new, &request(FIRST), DISMISSED, None, 20).unwrap();
        assert_eq!(values(&old), [FIRST, SECOND], "the update can still be undone");

        crate::migrations::carry_forward::confirm_copy(&new);
        assert_eq!(values(&old), [SECOND]);
    }

    #[test]
    fn an_undone_import_takes_its_values_out_of_older_folders_and_set_aside_copies() {
        let root = tempfile::tempdir().unwrap();
        let (old, new) = two_versions(root.path());
        let aside = [old.join("db.undone"), new.join("db.undone.2")];
        aside.iter().for_each(|copy| found_both(copy));

        vault_store::mark_all_undone(&new, "p1", 20).unwrap();

        for folder in [&old, &aside[0], &aside[1]] {
            assert!(values(folder).is_empty(), "{}", folder.display());
            assert_eq!(statuses(folder), [UNDONE, UNDONE], "{}", folder.display());
            assert!(!folder.join(PLAN_ROOT).join("p1").join(vault_store::SECRETS_JSON).exists());
        }
    }
}
