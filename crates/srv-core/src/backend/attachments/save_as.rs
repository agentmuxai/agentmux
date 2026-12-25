// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Save file": a stored original written where the person chose.

use std::path::Path;

use super::Store;

/// Write the original of `id` to `dest`, replacing what is there (the save dialog asked). The whole file lands or
/// nothing does. The error is in words for the person.
pub fn save_as(store: &Store, id: &str, dest: &str) -> Result<(), String> {
    let dest = Path::new(dest);
    let (dir, name) = match (dest.parent(), dest.file_name()) {
        (Some(dir), Some(name)) if dest.is_absolute() => (dir, name.to_string_lossy()),
        _ => return Err("Not a full path to a file.".to_string()),
    };
    let (blob, _) = store.original(id).ok_or("The file is no longer stored.")?;
    let part = dir.join(format!(".{name}.{}.part", std::process::id()));
    let written = std::fs::copy(&blob, &part).and_then(|_| std::fs::rename(&part, dest));
    written.map_err(|e| {
        let _ = std::fs::remove_file(&part);
        e.to_string()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_stored_or_a_relative_path_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::new(dir.path().join("attachments"));
        let dest = dir.path().join("out.txt");
        assert!(save_as(&store, &"0".repeat(64), dest.to_str().unwrap()).is_err());
        assert!(save_as(&store, &"0".repeat(64), "out.txt").is_err());
        assert!(!dest.exists());
    }
}
