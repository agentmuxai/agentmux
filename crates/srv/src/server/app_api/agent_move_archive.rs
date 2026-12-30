// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where the archive of a move is kept while the move runs or waits for a resume: AgentMux's own data folder, in a folder
//! only this user can open, never under an agent's working folder. The archive carries the agent's memory and conversation
//! as they are, so no other agent may be able to read it, and nothing but the move that wrote it keeps it.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

/// The folder's name under the data folder.
const FOLDER: &str = "move-archives";

/// The folder under `data` that holds the archives of moves.
pub(super) fn dir_in(data: &Path) -> PathBuf {
    data.join(FOLDER)
}

/// The folder under this AgentMux's data folder.
pub(super) fn dir() -> PathBuf {
    dir_in(&crate::backend::base::get_mux_data_dir())
}

/// The file a move writes for `slug` at `stamp`, in `dir`.
pub(super) fn file_in(dir: &Path, slug: &str, stamp: i64) -> PathBuf {
    dir.join(format!("{slug}-{stamp}.abf"))
}

/// Makes `dir` (and what is made inside it later) readable by this user alone. A folder that was there already is made
/// private too.
pub(super) fn make_dir_private(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("cannot make {}: {e}", dir.display()))?;
    restrict(dir, 0o700)
}

/// Makes a written archive readable by this user alone, as its folder already is.
pub(super) fn make_file_private(file: &Path) -> Result<(), String> {
    restrict(file, 0o600)
}

#[cfg(unix)]
fn restrict(path: &Path, mode: u32) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).map_err(|e| format!("cannot limit {} to this user: {e}", path.display()))
}

/// Windows has access lists, not modes: a folder is limited to the user and the system, and what is made in it inherits that.
#[cfg(windows)]
fn restrict(path: &Path, _mode: u32) -> Result<(), String> {
    if path.is_dir() {
        agentmux_common::owner_only::restrict_to_user(path)
    } else {
        Ok(())
    }
}

#[cfg(not(any(unix, windows)))]
fn restrict(_path: &Path, _mode: u32) -> Result<(), String> {
    Ok(())
}

/// The files in `dir` now.
pub(super) fn files_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else { return Vec::new() };
    entries.flatten().filter(|e| e.file_type().is_ok_and(|t| t.is_file())).map(|e| e.path()).collect()
}

/// Removes every file of `files` that is not in `keep`; returns how many.
pub(super) fn remove_unlisted(files: &[PathBuf], keep: &HashSet<PathBuf>) -> usize {
    files.iter().filter(|f| !keep.contains(*f) && std::fs::remove_file(f).is_ok()).count()
}

/// Where a journal's archive is now. A journal written by another version of AgentMux names a file in that version's data
/// folder; the archive was carried to this one's, so the file is looked for here. A file anywhere else (a move written before
/// archives had a folder of their own) is where it was.
pub(super) fn rebased(file: &Path, dir: &Path) -> PathBuf {
    match (file.parent().and_then(Path::file_name), file.file_name()) {
        (Some(folder), Some(name)) if folder == FOLDER => dir.join(name),
        _ => file.to_path_buf(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_archive_of_a_move_is_named_in_a_folder_of_the_data_folder() {
        let data = tempfile::tempdir().unwrap();
        let dir = dir_in(data.path());
        assert!(dir.starts_with(data.path()) && dir.ends_with("move-archives"), "{dir:?}");
        let file = file_in(&dir, "worker", 42);
        assert_eq!(file, dir.join("worker-42.abf"));
    }

    #[cfg(unix)]
    #[test]
    fn the_folder_and_the_file_are_for_this_user_alone_even_when_the_folder_was_open_before() {
        use std::os::unix::fs::PermissionsExt;
        let data = tempfile::tempdir().unwrap();
        let dir = dir_in(data.path());
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        make_dir_private(&dir).unwrap();
        assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
        let file = file_in(&dir, "worker", 1);
        std::fs::write(&file, b"x").unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();
        make_file_private(&file).unwrap();
        assert_eq!(std::fs::metadata(&file).unwrap().permissions().mode() & 0o777, 0o600);
    }

    #[test]
    fn what_no_move_keeps_is_removed_and_what_a_move_keeps_stays() {
        let data = tempfile::tempdir().unwrap();
        let dir = dir_in(data.path());
        make_dir_private(&dir).unwrap();
        let (kept, stray) = (file_in(&dir, "a", 1), file_in(&dir, "b", 2));
        std::fs::write(&kept, b"k").unwrap();
        std::fs::write(&stray, b"s").unwrap();
        std::fs::create_dir(dir.join("not-a-file")).unwrap();
        let listed = files_in(&dir);
        assert_eq!(listed.len(), 2, "a folder is not a file: {listed:?}");
        let keep: HashSet<PathBuf> = [kept.clone()].into_iter().collect();
        assert_eq!(remove_unlisted(&listed, &keep), 1);
        assert!(kept.is_file() && !stray.exists() && dir.join("not-a-file").is_dir());
        // A folder that is not there has nothing to clean.
        assert!(files_in(&data.path().join("missing")).is_empty());
    }

    #[test]
    fn an_archive_of_another_versions_folder_is_looked_for_in_this_ones() {
        let here = Path::new("/data/versions/0.60.92/data/move-archives");
        let old = Path::new("/data/versions/0.60.91/data/move-archives/worker-5.abf");
        assert_eq!(rebased(old, here), here.join("worker-5.abf"));
        // A file anywhere else is where it was.
        let exports = Path::new("/home/lead/work/exports/worker-5.abf");
        assert_eq!(rebased(exports, here), exports);
    }
}
