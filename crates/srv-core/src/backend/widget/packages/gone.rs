// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An approval whose package is gone from the widgets folder (deleted by hand, not uninstalled). It stays, so a folder that is
//! only missing for a while loses nothing; an install that puts a package at its id asks here whose it is. So does data
//! kept when a pack was removed, which has no approval.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{package_hash, read_package, sig, WidgetPackages};
use crate::backend::pack::store::{Kept, KEPT_FILE, REMOVAL};

impl WidgetPackages {
    fn kept_path(&self) -> PathBuf {
        self.approvals_path.with_file_name(KEPT_FILE)
    }

    /// Ids whose data was kept from a removed pack, with the key that pack was signed with.
    fn kept(&self) -> BTreeMap<String, Kept> {
        let mut kept: BTreeMap<String, Kept> = crate::backend::json_keep::read_entries(&self.kept_path());
        kept.remove(REMOVAL);
        kept
    }

    /// Nothing is kept for `id` any more.
    pub(super) fn forget_kept(&self, id: &str) -> Result<(), String> {
        let path = self.kept_path();
        if !crate::backend::json_keep::has_record(&path, id) {
            return Ok(());
        }
        let mut kept: BTreeMap<String, Kept> = crate::backend::json_keep::read_entries(&path);
        kept.remove(id);
        crate::backend::json_keep::write_entries_removing(&path, &kept, &[id])
    }

    /// The approved or kept ids with no folder in the widgets folder and no `widgets.json` entry standing for one. Read before an
    /// install, so the install can tell an arrival at such an id from an update.
    pub fn gone(&self) -> Vec<String> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let gone = |id: &&String| !self.widgets_dir.join(id.as_str()).exists() && !inner.found.iter().any(|f| f.implied && f.id == **id);
        let kept = self.kept();
        let ids: std::collections::BTreeSet<&String> = inner.approvals.keys().chain(kept.keys()).filter(gone).collect();
        ids.into_iter().cloned().collect()
    }

    /// Whether the package now in `id`'s folder is signed by the key that signed what `id`'s approval names: the same
    /// publisher's, so the approval and the stored data are its own.
    /// Data kept from a removed pack is its own when the pack's key signed this package.
    pub fn same_signer(&self, id: &str) -> bool {
        let approved = self.inner.lock().unwrap_or_else(|p| p.into_inner()).approvals.get(id).and_then(|a| a.signer.clone());
        let earlier = approved.or_else(|| self.kept().remove(id).and_then(|k| k.signer));
        let Some(earlier) = earlier else { return false };
        let Some(found) = read_package(self.widgets_dir.join(id), id.to_string()) else { return false };
        let (Ok(m), Ok(files)) = (&found.manifest, &found.files) else { return false };
        sig::check(&sig::WIDGET, &found.dir, &m.id, &m.version, &package_hash(files)) == Some(Ok(earlier))
    }
}
