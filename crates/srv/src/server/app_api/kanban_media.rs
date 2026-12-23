// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Where the files a task carries are stored, for the pane.

use super::*;

/// Where a task's pictures are stored, for the card's thumbnails and the Editor.
pub(super) fn fill_media_paths(t: &mut BoardTask) {
    let Some(root) = crate::backend::task_media::default_root() else { return };
    for p in &mut t.card.media.first {
        if let Some(path) = crate::backend::task_media::blob_path(&root, &p.sha256, &p.mime) {
            p.path = path.to_string_lossy().into_owned();
        }
        if let Some(thumb) = crate::backend::task_media::thumb_path(&root, &p.sha256).filter(|t| t.exists()) {
            p.thumb = thumb.to_string_lossy().into_owned();
        }
    }
}

/// Every file a task carries, with where each is stored (a removed one has no path).
pub(super) fn media_json(id: &str, store: &crate::backend::storage::store::Store) -> Value {
    let root = crate::backend::task_media::default_root();
    let rows = store.work_media_list(id).unwrap_or_default();
    Value::Array(
        rows.into_iter()
            .map(|mut m| {
                let mut thumb = String::new();
                if let (Some(root), None) = (&root, m.removed_at) {
                    m.path = crate::backend::task_media::blob_path(root, &m.sha256, &m.mime).map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
                    if let Some(t) = crate::backend::task_media::thumb_path(root, &m.sha256).filter(|t| t.exists()) {
                        thumb = t.to_string_lossy().into_owned();
                    }
                }
                let mut v = serde_json::to_value(&m).unwrap_or_default();
                v["thumb"] = json!(thumb);
                v
            })
            .collect(),
    )
}
