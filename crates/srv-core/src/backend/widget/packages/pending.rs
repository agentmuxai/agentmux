// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A new version of an installed widget that an agent or a bundle brought. It waits beside the installed one, in
//! `.pending/<id>` of the widgets folder, and takes its place only when the person approves it.

use std::path::{Path, PathBuf};

use super::{describe, hash_files, read_package, sig, valid_id, Found, WidgetPackageInfo, WidgetPackages, WidgetState};
use crate::backend::widget::requests::{requests, WidgetAskSource, WidgetInstallRequest};

/// Holds no `widget.json` of its own, so a scan of the widgets folder passes it by.
const PENDING_DIR: &str = ".pending";

fn held(widgets_dir: &Path, id: &str) -> PathBuf {
    widgets_dir.join(PENDING_DIR).join(id)
}

fn waiting_found(widgets_dir: &Path, id: &str) -> Option<Found> {
    if !valid_id(id) {
        return None;
    }
    read_package(held(widgets_dir, id), id.to_string())
}

/// The same files and the same signature.
fn same_package(a: &Path, b: &Path) -> bool {
    let signature = |dir: &Path| std::fs::read(dir.join(sig::SIG_FILE)).ok();
    matches!((hash_files(a), hash_files(b)), (Ok(x), Ok(y)) if x == y) && signature(a) == signature(b)
}

/// Copies a package in with `copy` (given the folder to install into) without touching an installed one: a new widget
/// goes where `install` puts it, a different version of an installed one waits. Refused without `replace` when the
/// widget is installed. Returns its id.
pub fn offer(widgets_dir: &Path, replace: bool, copy: impl FnOnce(&Path) -> Result<String, String>) -> Result<String, String> {
    std::fs::create_dir_all(widgets_dir).map_err(|e| e.to_string())?;
    let id = copy(&widgets_dir.join(PENDING_DIR))?;
    let (new, installed) = (held(widgets_dir, &id), widgets_dir.join(&id));
    if !installed.exists() {
        std::fs::rename(&new, &installed).map_err(|e| format!("can't put {id} in place: {e}"))?;
    } else if !replace {
        let _ = std::fs::remove_dir_all(&new);
        return Err(format!("{id} is already installed"));
    } else if same_package(&installed, &new) {
        let _ = std::fs::remove_dir_all(&new);
    }
    Ok(id)
}

/// Puts the waiting version of `id` where the installed one is; the installed one comes back if that fails.
fn swap_in(widgets_dir: &Path, id: &str) -> Result<(), String> {
    let (new, installed) = (held(widgets_dir, id), widgets_dir.join(id));
    let aside = tempfile::tempdir_in(widgets_dir).map_err(|e| format!("can't make a folder to swap in: {e}"))?;
    let old = aside.path().join("old");
    let had = installed.exists();
    if had {
        std::fs::rename(&installed, &old).map_err(|e| format!("can't replace the installed version: {e}"))?;
    }
    if let Err(e) = std::fs::rename(&new, &installed) {
        if had {
            let _ = std::fs::rename(&old, &installed);
        }
        return Err(format!("can't put the new version in place: {e}"));
    }
    Ok(())
}

impl WidgetPackages {
    /// The version of `id` waiting for the person, if one is.
    pub fn waiting(&self, id: &str) -> Option<WidgetPackageInfo> {
        let found = waiting_found(&self.widgets_dir, id)?;
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        Some(describe(&found, &inner.approvals, &inner.pins, &self.secret, None))
    }

    /// The version of `id` installed and approved, if one is: a version waiting beside it is an update of it.
    pub fn approved_version(&self, id: &str) -> Option<String> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.packages.iter().find(|p| p.id == id && p.state == WidgetState::Approved).map(|p| p.version.clone())
    }

    /// Asks the person again about each update still waiting. The request is kept in memory only, and the list shows
    /// just the installed version, so after a restart nothing else says one is there.
    pub fn ask_again_for_waiting(&self) {
        let Ok(entries) = std::fs::read_dir(self.widgets_dir.join(PENDING_DIR)) else { return };
        for id in entries.flatten().filter_map(|e| e.file_name().into_string().ok()) {
            if self.turned_off(&id) || !self.widgets_dir.join(&id).exists() {
                continue;
            }
            let waiting = self.waiting(&id).filter(|w| !matches!(w.state, WidgetState::Approved | WidgetState::Invalid));
            if let Some(pkg) = waiting {
                // Nobody waits on the answer: the prompt is the person's.
                let ask = WidgetInstallRequest::from_source(&pkg, WidgetAskSource::Waiting);
                drop(requests().ask(ask.updating(self.approved_version(&id))));
            }
        }
    }

    /// Whether the person turned `id` off.
    pub fn turned_off(&self, id: &str) -> bool {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).approvals.get(id).is_some_and(|a| !a.enabled)
    }

    /// Removes the waiting version of `id`, whatever it is.
    pub fn drop_waiting(&self, id: &str) {
        if valid_id(id) {
            let _ = std::fs::remove_dir_all(held(&self.widgets_dir, id));
        }
    }

    /// A version put straight where the installed one is supersedes one still waiting: the waiting copy goes, and the
    /// question about it, so the older files are never offered over the newer ones. Returns whether a question was closed.
    pub fn supersede_waiting(&self, id: &str) -> bool {
        if !valid_id(id) || !held(&self.widgets_dir, id).exists() {
            return false;
        }
        // The very files now installed: the question still fits them.
        let same = same_package(&self.widgets_dir.join(id), &held(&self.widgets_dir, id));
        self.drop_waiting(id);
        !same && requests().decline_all(id)
    }

    /// The person said no to `hash`: a waiting version with those files goes, and the installed one stays as it was.
    pub fn decline_waiting(&self, id: &str, hash: &str) {
        if self.waiting(id).is_some_and(|w| w.hash == hash) {
            self.drop_waiting(id);
        }
    }

    /// For `approve`: when what was approved (`hash`, under `shown_signer`) is the waiting version, it takes the
    /// installed one's place first. Anything else is left for `approve` to judge.
    pub(super) fn bring_in_waiting(&self, id: &str, hash: &str, shown_signer: &str) -> Result<(), String> {
        let shown = self.waiting(id).is_some_and(|w| {
            w.hash == hash && w.state != WidgetState::Invalid && w.signature.fingerprint.as_deref().unwrap_or_default() == shown_signer
        });
        if !shown {
            return Ok(());
        }
        swap_in(&self.widgets_dir, id)?;
        let now = read_package(self.widgets_dir.join(id), id.to_string()).ok_or("the new version can't be read")?;
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        match inner.found.iter_mut().find(|f| f.id == id) {
            Some(found) => *found = now,
            None => inner.found.push(now),
        }
        Ok(())
    }
}
