// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The history store is the only copy of a conversation, so only the person it belongs to may open it
//! (SPEC_HISTORY_COMPACT_FORM_ONLY §7, requirement 1). This module makes the folder that holds the store, and everything
//! in it (the database, its log and shared-memory files, what a repair or a space reclaim leaves beside it), readable and
//! writable by the owning user alone: mode 0700 and 0600 on Linux and macOS, an access list of the user and the system
//! with nothing inherited on Windows.
//!
//! It runs at every start, before and after the store is opened, so a file made loosely by an earlier version, a copy a
//! person made, or the log the database creates on its first write is brought into line too. A link is never followed
//! (what it points to is not ours to change), and nothing here is fatal: a file that cannot be changed is reported and the
//! start goes on.

use std::path::{Path, PathBuf};

/// How deep under the folder it looks: the store keeps files beside it, not a tree.
const MAX_DEPTH: usize = 6;

/// What one pass found.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Report {
    /// Files and folders looked at, links excepted.
    pub checked: usize,
    /// Of those, how many let someone else in and were changed.
    pub fixed: usize,
    /// What could not be read or changed, and why.
    pub failed: Vec<(PathBuf, String)>,
}

/// Make `root` and everything under it owner-only. A folder that does not exist is nothing to do.
pub fn secure_tree(root: &Path) -> Report {
    let mut report = Report::default();
    let mut pending: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((path, depth)) = pending.pop() {
        let meta = match std::fs::symlink_metadata(&path) {
            Ok(meta) => meta,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Err(e) => {
                report.failed.push((path, e.to_string()));
                continue;
            }
        };
        if is_link(&meta) {
            continue;
        }
        let is_dir = meta.is_dir();
        if !is_dir && !meta.is_file() {
            continue;
        }
        report.checked += 1;
        match is_owner_only(&path, is_dir) {
            Ok(true) => {}
            Ok(false) => match make_owner_only(&path, is_dir) {
                Ok(()) => report.fixed += 1,
                Err(e) => report.failed.push((path.clone(), e)),
            },
            Err(e) => report.failed.push((path.clone(), e)),
        }
        if is_dir && depth < MAX_DEPTH {
            match std::fs::read_dir(&path) {
                Ok(entries) => pending.extend(entries.flatten().map(|e| (e.path(), depth + 1))),
                Err(e) => report.failed.push((path, e.to_string())),
            }
        }
    }
    report
}

/// [`secure_tree`], and a line in the log for what it changed or could not.
pub fn secure_at_start(root: &Path) -> Report {
    let report = secure_tree(root);
    if report.fixed > 0 {
        tracing::info!(dir = %root.display(), fixed = report.fixed, "history store: files that others could open are now owner-only");
    }
    for (path, why) in &report.failed {
        tracing::warn!(path = %path.display(), error = %why, "history store: could not make this owner-only");
    }
    report
}

#[cfg(unix)]
fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.file_type().is_symlink()
}

/// A symbolic link, or a junction or another reparse point: all of them lead somewhere else.
#[cfg(windows)]
fn is_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    meta.file_type().is_symlink() || meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

#[cfg(unix)]
fn wanted_mode(is_dir: bool) -> u32 {
    if is_dir { 0o700 } else { 0o600 }
}

#[cfg(unix)]
fn is_owner_only(path: &Path, is_dir: bool) -> Result<bool, String> {
    use std::os::unix::fs::PermissionsExt;
    let meta = std::fs::symlink_metadata(path).map_err(|e| e.to_string())?;
    Ok(meta.permissions().mode() & 0o7777 == wanted_mode(is_dir))
}

#[cfg(unix)]
fn make_owner_only(path: &Path, is_dir: bool) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(wanted_mode(is_dir))).map_err(|e| e.to_string())
}

#[cfg(windows)]
fn is_owner_only(path: &Path, _is_dir: bool) -> Result<bool, String> {
    let user = agentmux_common::owner_only::user_sid().ok_or_else(|| "cannot find the Windows account this runs as".to_string())?;
    Ok(sddl_is_owner_only(&agentmux_common::owner_only::sddl_of(path)?, &user))
}

#[cfg(windows)]
fn make_owner_only(path: &Path, _is_dir: bool) -> Result<(), String> {
    agentmux_common::owner_only::restrict_to_user(path)
}

/// Does this access list (SDDL text) let in the user and the system, and nobody else, with nothing inherited from above?
/// Administrators are not let in: the guarantee is the owner's alone, and an administrator who needs the files takes
/// ownership first, which leaves a trace.
#[cfg_attr(not(windows), allow(dead_code))]
fn sddl_is_owner_only(sddl: &str, user_sid: &str) -> bool {
    let Some(at) = sddl.find("D:") else { return false };
    let dacl = sddl[at + 2..].split("S:").next().unwrap_or("");
    // Not protected: what the folder above allows flows in.
    let flags: String = dacl.chars().take_while(|c| *c != '(').collect();
    if !flags.contains('P') || dacl.contains("NO_ACCESS_CONTROL") {
        return false;
    }
    let mut user_seen = false;
    for entry in dacl.split('(').skip(1) {
        let fields: Vec<&str> = entry.split(')').next().unwrap_or("").split(';').collect();
        let (kind, rights, principal) = (fields.first().copied().unwrap_or(""), fields.get(2).copied().unwrap_or(""), fields.get(5).copied().unwrap_or(""));
        if !matches!(kind, "A" | "OA" | "XA" | "ZA") || rights.is_empty() {
            continue;
        }
        let is_user = principal.eq_ignore_ascii_case(user_sid) || (principal.eq_ignore_ascii_case("LA") && user_sid.ends_with("-500"));
        if is_user {
            user_seen = true;
        } else if !(principal.eq_ignore_ascii_case("SY") || principal.eq_ignore_ascii_case("S-1-5-18")) {
            return false;
        }
    }
    user_seen
}

#[cfg(test)]
mod tests {
    use super::*;

    const USER: &str = "S-1-5-21-1111-2222-3333-1001";

    #[test]
    fn a_list_of_the_user_and_the_system_alone_is_owner_only() {
        assert!(sddl_is_owner_only(&format!("D:P(A;;FA;;;{USER})(A;;FA;;;SY)"), USER));
        assert!(sddl_is_owner_only(&format!("D:PAI(A;OICI;FA;;;{})(A;OICI;FA;;;S-1-5-18)", USER.to_lowercase()), USER));
        assert!(sddl_is_owner_only("D:P(A;;FA;;;LA)(A;;FA;;;SY)", "S-1-5-21-1-2-3-500"));
    }

    #[test]
    fn anyone_else_in_the_list_or_a_list_that_inherits_is_not() {
        for (sddl, why) in [
            (format!("D:P(A;;FA;;;{USER})(A;;FA;;;SY)(A;;FR;;;WD)"), "Everyone"),
            (format!("D:P(A;;FA;;;{USER})(A;;FA;;;SY)(A;;FA;;;BA)"), "the administrators"),
            (format!("D:P(A;;FA;;;{USER})(A;;FR;;;S-1-5-21-1111-2222-3333-1002)"), "another account"),
            (format!("D:AI(A;ID;FA;;;{USER})(A;ID;FA;;;SY)"), "inherited from above"),
            (format!("D:(A;;FA;;;{USER})(A;;FA;;;SY)"), "not protected"),
            ("D:P(A;;FA;;;SY)".to_string(), "the user is not in it"),
            ("D:P".to_string(), "nobody is in it"),
            ("D:NO_ACCESS_CONTROL".to_string(), "no list at all"),
            (String::new(), "no text"),
        ] {
            assert!(!sddl_is_owner_only(&sddl, USER), "{why}: {sddl}");
        }
        // A denial is not an allowance.
        assert!(sddl_is_owner_only(&format!("D:P(D;;FA;;;WD)(A;;FA;;;{USER})(A;;FA;;;SY)"), USER));
    }

    #[test]
    fn a_folder_that_is_not_there_is_nothing_to_do() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(secure_tree(&dir.path().join("missing")), Report::default());
    }

    #[cfg(unix)]
    #[test]
    fn a_loose_folder_and_what_is_in_it_become_owner_only_and_a_second_pass_changes_nothing() {
        use std::os::unix::fs::PermissionsExt;
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("transcripts");
        std::fs::create_dir_all(root.join("repair")).unwrap();
        let files = [root.join("filestore.db"), root.join("filestore.db-wal"), root.join("filestore.db-shm"), root.join("repair/old.db")];
        for file in &files {
            std::fs::write(file, b"x").unwrap();
            std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o644)).unwrap();
        }
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(root.join("repair"), std::fs::Permissions::from_mode(0o777)).unwrap();

        let report = secure_tree(&root);
        assert_eq!((report.checked, report.fixed), (6, 6), "{report:?}");
        assert!(report.failed.is_empty());
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&root), 0o700);
        assert_eq!(mode(&root.join("repair")), 0o700);
        for file in &files {
            assert_eq!(mode(file), 0o600, "{}", file.display());
        }
        let again = secure_tree(&root);
        assert_eq!((again.checked, again.fixed), (6, 0), "{again:?}");
    }

    /// What a link points to is not changed, and the link is not followed into a folder outside.
    #[cfg(unix)]
    #[test]
    fn a_link_is_left_alone_and_not_followed() {
        use std::os::unix::fs::PermissionsExt;
        let outer = tempfile::tempdir().unwrap();
        let elsewhere = outer.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("keep"), b"x").unwrap();
        std::fs::set_permissions(&elsewhere, std::fs::Permissions::from_mode(0o755)).unwrap();
        std::fs::set_permissions(elsewhere.join("keep"), std::fs::Permissions::from_mode(0o644)).unwrap();
        let root = outer.path().join("transcripts");
        std::fs::create_dir(&root).unwrap();
        std::os::unix::fs::symlink(&elsewhere, root.join("link")).unwrap();
        std::os::unix::fs::symlink(elsewhere.join("keep"), root.join("filelink")).unwrap();

        let report = secure_tree(&root);
        assert!(report.failed.is_empty(), "{report:?}");
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o7777;
        assert_eq!(mode(&elsewhere), 0o755);
        assert_eq!(mode(&elsewhere.join("keep")), 0o644);
    }

    /// Windows: a folder given to Everyone, with a file inside that inherited it, is limited to the user and the system.
    #[cfg(windows)]
    #[test]
    fn a_folder_open_to_everyone_and_its_files_become_owner_only_and_a_second_pass_changes_nothing() {
        use agentmux_common::owner_only::{apply_sddl, others_who_can_open, sddl_of, user_sid};
        let outer = tempfile::tempdir().unwrap();
        let root = outer.path().join("transcripts");
        std::fs::create_dir(&root).unwrap();
        let user = user_sid().expect("a user");
        apply_sddl(&root, &format!("D:P(A;OICI;FA;;;{user})(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)(A;OICI;FR;;;WD)")).unwrap();
        let db = root.join("filestore.db");
        std::fs::write(&db, b"x").unwrap();
        std::fs::write(root.join("filestore.db-wal"), b"x").unwrap();
        assert!(!others_who_can_open(&db).unwrap().is_empty(), "the file inherited Everyone: {}", sddl_of(&db).unwrap());

        let report = secure_tree(&root);
        assert!(report.failed.is_empty(), "{report:?}");
        assert_eq!(report.checked, 3, "{report:?}");
        assert!(report.fixed >= 1, "{report:?}");
        for path in [root.clone(), db.clone(), root.join("filestore.db-wal")] {
            let sddl = sddl_of(&path).unwrap();
            assert!(others_who_can_open(&path).unwrap().is_empty(), "{sddl}");
            assert!(!sddl.contains("WD") && !sddl.contains("BA"), "{sddl}");
        }
        let again = secure_tree(&root);
        assert_eq!((again.checked, again.fixed), (3, 0), "{again:?} {}", sddl_of(&db).unwrap());
        // The user can still read and write it.
        std::fs::write(&db, b"y").unwrap();
        assert_eq!(std::fs::read(&db).unwrap(), b"y");
    }
}
