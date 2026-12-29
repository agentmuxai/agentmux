// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an approval records, approving the widgets of one pack in one write of the approvals file, and what a pack's
//! widget may not do by itself.

use super::{package_hash, read_package, sig, write_approvals, write_approvals_removing, Approval, Inner, WidgetKind, WidgetPackages};
use crate::backend::pack::store::{owners, root_beside};
use crate::backend::widget::signature::Pins;

/// A widget that came with a pack changes with its pack, never by itself.
pub(super) fn not_a_packs(widgets_dir: &std::path::Path, id: String) -> Result<String, String> {
    match owners(&root_beside(widgets_dir)).get(&id) {
        Some(owner) => Err(format!("{id} came with the pack {}; change the pack instead", owner.pack)),
        None => Ok(id),
    }
}

/// Everything an approval changes, short of writing it down: the publisher is pinned to the first key approved for it,
/// and the record replaces the one before. True when a pin was added, so the caller writes the pins too.
pub(super) fn record_approval(inner: &mut Inner, id: &str, approval: Approval) -> bool {
    let publisher = sig::publisher_of(id).to_string();
    let pin = approval.signer.clone().filter(|_| !sig::is_reserved(&publisher) && !inner.pins.contains_key(&publisher));
    let added = pin.is_some();
    if let Some(key) = pin {
        inner.pins.insert(publisher, key);
    }
    inner.approvals.insert(id.to_string(), approval);
    added
}

impl WidgetPackages {
    /// Before approving `id`: for a widget that came with a pack, nothing waiting takes its place and only the files the
    /// pack put there are approved. Returns the fingerprint the list shows for one only the pack signs.
    pub(super) fn held_by_pack(&self, id: &str, hash: &str) -> Result<Option<String>, String> {
        let owned = owners(&root_beside(&self.widgets_dir));
        let Some(owner) = owned.get(id) else { return Ok(None) };
        self.drop_waiting(id);
        if !owner.holds(hash) {
            return Err(format!("{id} came with the pack {}; change the pack instead", owner.pack));
        }
        Ok(owner.shown_fingerprint(&self.pins()))
    }

    /// The approval this instance holds for `id`.
    pub fn approval(&self, id: &str) -> Option<Approval> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).approvals.get(id).cloned()
    }

    /// The publishers this instance has pinned, by key.
    pub fn pins(&self) -> Pins {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).pins.clone()
    }

    /// Where this instance's approvals are written.
    pub fn approvals_path(&self) -> &std::path::Path {
        &self.approvals_path
    }

    /// Approves the packages now in the widgets folder under `ids`, stamped `stamp`, in one write: all of them or
    /// none. `publisher_key` pins `publisher` when nothing has yet (a pack whose widgets aren't signed themselves).
    /// A widget the person turned off stays off.
    pub fn approve_together(&self, ids: &[String], stamp: i64, publisher_key: Option<(&str, &str)>) -> Result<(), String> {
        let mut records = Vec::new();
        for id in ids {
            let found = read_package(self.widgets_dir.join(id), id.clone()).ok_or_else(|| format!("{id} isn't there"))?;
            let m = found.manifest.as_ref().map_err(|e| format!("{id}: {e}"))?;
            let files = found.files.as_ref().map_err(|e| format!("{id}: {e}"))?;
            let hash = package_hash(files);
            let signer = match sig::check(&sig::WIDGET, &found.dir, &m.id, &m.version, &hash) {
                None => None,
                Some(Ok(key)) => Some(key),
                Some(Err(e)) => return Err(format!("{id}: {e}")),
            };
            let permissions = if m.kind() == WidgetKind::Trusted { vec![] } else { m.permissions.clone() };
            let approval = Approval { hash, kind: m.kind(), permissions, files: files.clone(), approved_at: stamp, enabled: true, signer };
            records.push((id.clone(), approval, found));
        }
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let (approvals, pins) = (inner.approvals.clone(), inner.pins.clone());
        let mut pinned = false;
        for (id, mut approval, found) in records {
            approval.enabled = inner.approvals.get(&id).is_none_or(|a| a.enabled);
            pinned |= record_approval(&mut inner, &id, approval);
            match inner.found.iter_mut().find(|f| f.id == id) {
                Some(old) => *old = found,
                None => inner.found.push(found),
            }
        }
        if let Some((publisher, key)) = publisher_key {
            if !sig::is_reserved(publisher) && !inner.pins.contains_key(publisher) {
                inner.pins.insert(publisher.to_string(), key.to_string());
                pinned = true;
            }
        }
        let written = if pinned { sig::write_pins(&self.pins_path, &inner.pins) } else { Ok(()) };
        // The approvals last: what was put in place counts as installed only once this file says so.
        if let Err(e) = written.and_then(|()| write_approvals(&self.approvals_path, &inner.approvals)) {
            (inner.approvals, inner.pins) = (approvals, pins);
            return Err(e);
        }
        Ok(())
    }

    /// Forgets the approvals of `ids`, and any version of them waiting.
    pub fn forget_together(&self, ids: &[String]) -> Result<(), String> {
        for id in ids {
            self.drop_waiting(id);
        }
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        for id in ids {
            inner.approvals.remove(id);
            write_approvals_removing(&self.approvals_path, &inner.approvals, id)?;
        }
        Ok(())
    }
}
