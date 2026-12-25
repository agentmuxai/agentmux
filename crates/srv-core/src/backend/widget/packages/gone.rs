// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An approval whose package is gone from the widgets folder (deleted by hand, not uninstalled). It stays, so a folder that is
//! only missing for a while loses nothing; an install that puts a package at its id asks here whose it is. Data a removed
//! pack left for its maker is noted apart, and judged when something at that id is approved.

use std::collections::BTreeMap;
use std::path::PathBuf;

use super::{package_hash, read_package, sig, WidgetPackages};
use crate::backend::pack::store::{Kept, KeptData, KEPT_FILE, REMOVAL};

impl WidgetPackages {
    fn kept_path(&self) -> PathBuf {
        self.approvals_path.with_file_name(KEPT_FILE)
    }

    /// What a removed pack left saved under `id`, if it did.
    pub fn kept_data(&self, id: &str) -> Option<KeptData> {
        let mut kept: BTreeMap<String, Kept> = crate::backend::json_keep::read_entries(&self.kept_path());
        kept.remove(id).filter(|_| id != REMOVAL).map(|k| KeptData { maker: k.signer, delete: k.delete })
    }

    /// Nothing is kept for `id` any more.
    pub fn forget_kept(&self, id: &str) -> Result<(), String> {
        let path = self.kept_path();
        if !crate::backend::json_keep::has_record(&path, id) {
            return Ok(());
        }
        let mut kept: BTreeMap<String, Kept> = crate::backend::json_keep::read_entries(&path);
        kept.remove(id);
        crate::backend::json_keep::write_entries_removing(&path, &kept, &[id])
    }

    /// The approved ids with no folder in the widgets folder and no `widgets.json` entry standing for one. Read before an
    /// install, so the install can tell an arrival at such an id from an update.
    pub fn gone(&self) -> Vec<String> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let gone = |id: &&String| !self.widgets_dir.join(id.as_str()).exists() && !inner.found.iter().any(|f| f.implied && f.id == **id);
        inner.approvals.keys().filter(gone).cloned().collect()
    }

    /// Whether the package now in `id`'s folder is signed by the key that signed what `id`'s approval names: the same
    /// publisher's, so the approval and the stored data are its own.
    pub fn same_signer(&self, id: &str) -> bool {
        let earlier = self.inner.lock().unwrap_or_else(|p| p.into_inner()).approvals.get(id).and_then(|a| a.signer.clone());
        let Some(earlier) = earlier else { return false };
        let Some(found) = read_package(self.widgets_dir.join(id), id.to_string()) else { return false };
        let (Ok(m), Ok(files)) = (&found.manifest, &found.files) else { return false };
        sig::check(&sig::WIDGET, &found.dir, &m.id, &m.version, &package_hash(files)) == Some(Ok(earlier))
    }
}
