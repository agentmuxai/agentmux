// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An approval whose package is gone from the widgets folder (deleted by hand, not uninstalled). It stays, so a folder that is
//! only missing for a while loses nothing; an install that puts a package at its id asks here whose it is.

use super::{package_hash, read_package, sig, WidgetPackages};

impl WidgetPackages {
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
