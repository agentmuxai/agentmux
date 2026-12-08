// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One test per refusal of the serving core, plus the reads that must work. Platform tricks live in
//! `people_editor_win_tests.rs` (Windows) and `people_editor_unix_tests.rs` (links, pipes).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use super::*;
use crate::backend::storage::people::PersonRow;
use crate::server::people_editor_path::grant_ref;

pub(super) const SAM: &str = "acct:4f2a9c";
/// Never added to the people.
pub(super) const STRANGER: &str = "loc:77aa10";
const REFUSED: Result<SharedRead, SharedReadError> = Err(SharedReadError::Refused);

#[derive(Default)]
pub(super) struct Sink(Mutex<Vec<PersonAccess>>);

impl PersonAccessSink for Sink {
    fn record(&self, access: &PersonAccess) {
        self.0.lock().unwrap().push(access.clone());
    }
}

/// A folder tree on disk, a store with one person (Sam), and a sink for the Audit rows.
///
/// ```text
/// docs/a.md  docs/sub/b.md  docs/bin.dat  docs-private/s.md  other.md  (comment-hygiene: allow)
/// ```
pub(super) struct Fx {
    pub(super) _dir: tempfile::TempDir,
    /// The real path of the tree's root, in the spelling a grant uses (no trailing `/`).
    pub(super) root: String,
    pub(super) store: Arc<Store>,
    pub(super) sink: Sink,
}

pub(super) fn fx() -> Fx {
    let dir = tempfile::tempdir().unwrap();
    let root = spelled(&std::fs::canonicalize(dir.path()).unwrap()).unwrap();
    let store = Arc::new(Store::open(Path::new(":memory:")).unwrap());
    store.apply_identity_schema_for_tests().unwrap();
    store
        .people_person_upsert(
            &PersonRow {
                person_id: SAM.into(),
                name: "Sam".into(),
                sources: vec!["lan".into()],
                ..Default::default()
            },
            100,
        )
        .unwrap();
    let fx = Fx {
        _dir: dir,
        root,
        store,
        sink: Sink::default(),
    };
    fx.write("docs/a.md", b"hello");
    fx.write("docs/sub/b.md", b"bee");
    fx.write("docs/bin.dat", &[1, 2, 0, 3]);
    fx.write("docs-private/s.md", b"secret");
    fx.write("other.md", b"other");
    fx
}

impl Fx {
    pub(super) fn at(&self, rel: &str) -> String {
        format!("{}/{rel}", self.root)
    }

    pub(super) fn os(&self, rel: &str) -> PathBuf {
        Path::new(&self.root).join(rel)
    }

    pub(super) fn write(&self, rel: &str, bytes: &[u8]) {
        let p = self.os(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, bytes).unwrap();
    }

    /// Share `rel` (a file, or a folder given with a trailing `/`) with Sam, the way the window's grant does.
    pub(super) fn share(&self, rel: &str) -> String {
        let r = grant_ref(&self.at(rel)).unwrap();
        self.store
            .people_grant(SAM, "editor_path", &r, "read", "operator", "", 1_000)
            .unwrap();
        r
    }

    pub(super) fn read_as(&self, person: &str, path: &str) -> Result<SharedRead, SharedReadError> {
        read_shared(&self.store, &self.sink, person, path, 5_000)
    }

    pub(super) fn read(&self, path: &str) -> Result<SharedRead, SharedReadError> {
        self.read_as(SAM, path)
    }

    pub(super) fn rows(&self) -> Vec<PersonAccess> {
        self.sink.0.lock().unwrap().clone()
    }
}

fn file_text(r: Result<SharedRead, SharedReadError>) -> String {
    match r {
        Ok(SharedRead::File(f)) => f.text,
        other => panic!("expected a file, got {other:?}"),
    }
}

fn names(r: Result<SharedRead, SharedReadError>) -> Vec<String> {
    match r {
        Ok(SharedRead::Folder(f)) => f.entries.into_iter().map(|e| e.name).collect(),
        other => panic!("expected a folder, got {other:?}"),
    }
}

#[test]
fn a_shared_file_is_read_and_the_read_is_recorded_without_its_content() {
    let fx = fx();
    let granted = fx.share("docs/a.md");
    assert_eq!(file_text(fx.read(&fx.at("docs/a.md"))), "hello");
    assert_eq!(
        fx.rows(),
        vec![PersonAccess {
            person_id: SAM.into(),
            kind: "editor_path",
            target: granted,
            mode: "read",
            at_ms: 5_000
        }]
    );
    let row = serde_json::to_string(&fx.rows()[0]).unwrap();
    assert!(!row.contains("hello"), "an audit row never holds content");
}

#[test]
fn a_shared_folder_is_listed_and_what_is_in_it_is_read() {
    let fx = fx();
    fx.share("docs/");
    assert_eq!(
        names(fx.read(&fx.at("docs"))),
        ["sub", "a.md", "bin.dat"],
        "folders first, then by name"
    );
    assert_eq!(
        names(fx.read(&fx.at("docs/"))),
        ["sub", "a.md", "bin.dat"],
        "a trailing slash is the same folder"
    );
    assert_eq!(
        names(fx.read(&fx.at("docs/sub"))),
        ["b.md"],
        "a folder inside is shared too"
    );
    assert_eq!(file_text(fx.read(&fx.at("docs/sub/b.md"))), "bee");
    assert_eq!(fx.rows().len(), 4);
}

#[test]
fn nothing_is_shared_by_default() {
    let fx = fx();
    assert_eq!(fx.read(&fx.at("docs/a.md")), REFUSED);
    assert_eq!(fx.read(&fx.at("docs")), REFUSED);
    assert!(fx.rows().is_empty());
}

#[test]
fn a_read_after_a_revoke_is_refused_on_the_next_call() {
    let fx = fx();
    let granted = fx.share("docs/");
    assert!(fx.read(&fx.at("docs/a.md")).is_ok());
    assert!(fx
        .store
        .people_revoke(SAM, "editor_path", &granted, 9_000)
        .unwrap());
    assert_eq!(fx.read(&fx.at("docs/a.md")), REFUSED);
    assert_eq!(fx.read(&fx.at("docs")), REFUSED);
    assert_eq!(fx.rows().len(), 1, "the refused reads leave no row");
}

#[test]
fn a_person_who_is_not_one_of_your_people_gets_nothing() {
    let fx = fx();
    fx.share("docs/");
    assert_eq!(fx.read_as(STRANGER, &fx.at("docs/a.md")), REFUSED);
    assert_eq!(fx.read_as("not a person id", &fx.at("docs/a.md")), REFUSED);
    assert_eq!(fx.read_as("", &fx.at("docs/a.md")), REFUSED);
    fx.store.people_remove(SAM).unwrap();
    assert_eq!(
        fx.read(&fx.at("docs/a.md")),
        REFUSED,
        "a removed person loses every grant"
    );
}

#[test]
fn a_dot_dot_never_gets_out_of_a_shared_folder() {
    let fx = fx();
    fx.share("docs/");
    for rel in [
        "docs/../other.md",
        "docs/sub/../../other.md",
        "docs/../docs-private/s.md",
        "docs/sub/../a.md",
        "docs/./a.md",
    ] {
        assert_eq!(fx.read(&fx.at(rel)), REFUSED, "{rel}");
    }
    assert!(fx.rows().is_empty());
}

#[test]
fn a_sibling_and_a_parent_of_a_shared_folder_are_refused() {
    let fx = fx();
    fx.share("docs/");
    assert_eq!(
        fx.read(&fx.at("docs-private/s.md")),
        REFUSED,
        "a sibling with the same prefix"
    );
    assert_eq!(fx.read(&fx.at("docs-private")), REFUSED);
    assert_eq!(fx.read(&fx.at("other.md")), REFUSED, "a sibling file");
    assert_eq!(fx.read(&fx.root), REFUSED, "the parent");
    assert_eq!(fx.read(&format!("{}/", fx.root)), REFUSED);
}

#[test]
fn a_file_grant_is_exact() {
    let fx = fx();
    fx.share("docs/a.md");
    assert_eq!(
        fx.read(&fx.at("docs/sub/b.md")),
        REFUSED,
        "another file in the folder"
    );
    assert_eq!(fx.read(&fx.at("docs")), REFUSED, "the folder around it");
    assert_eq!(
        fx.read(&fx.at("docs/a.md/x")),
        REFUSED,
        "a path below a file"
    );
}

#[test]
fn a_folder_grant_does_not_cover_a_file_with_that_name_as_prefix() {
    let fx = fx();
    fx.write("docs.md", b"x");
    fx.share("docs/");
    assert_eq!(fx.read(&fx.at("docs.md")), REFUSED);
}

#[test]
fn a_missing_path_and_a_path_that_is_not_shared_get_the_same_refusal() {
    let fx = fx();
    fx.share("docs/");
    let missing_in_share = fx.read(&fx.at("docs/nope.md"));
    let missing_outside = fx.read(&fx.at("nope/nope.md"));
    let exists_outside = fx.read(&fx.at("other.md"));
    assert_eq!(missing_in_share, REFUSED);
    assert_eq!(
        missing_outside, exists_outside,
        "no answer tells a path outside the share that exists from one that does not"
    );
    assert_eq!(exists_outside, REFUSED);
}

#[test]
fn bad_paths_are_refused_before_the_disk_is_asked() {
    let fx = fx();
    fx.share("docs/");
    let long = format!("{}/{}", fx.root, "a".repeat(5_000));
    for bad in [
        String::new(),
        "docs/a.md".to_string(),
        "a.md".to_string(),
        format!("{}/docs/a.md\0", fx.root),
        format!("{}/docs/a\0.md", fx.root),
        format!("{}/docs/a\n.md", fx.root),
        long,
    ] {
        assert_eq!(fx.read(&bad), REFUSED, "{bad:?}");
    }
}

#[test]
fn a_file_over_the_size_cap_is_refused_and_one_at_the_cap_is_served() {
    let fx = fx();
    fx.write("docs/at-cap.txt", &vec![b'a'; MAX_FILE_BYTES as usize]);
    fx.write(
        "docs/over-cap.txt",
        &vec![b'a'; MAX_FILE_BYTES as usize + 1],
    );
    fx.share("docs/");
    assert_eq!(
        fx.read(&fx.at("docs/over-cap.txt")),
        Err(SharedReadError::TooLarge)
    );
    assert_eq!(
        file_text(fx.read(&fx.at("docs/at-cap.txt"))).len() as u64,
        MAX_FILE_BYTES
    );
}

#[test]
fn a_binary_file_is_refused() {
    let fx = fx();
    fx.write("docs/bad-utf8.txt", &[b'o', b'k', 0xFF, 0xFE]);
    fx.share("docs/");
    assert_eq!(
        fx.read(&fx.at("docs/bin.dat")),
        Err(SharedReadError::Binary),
        "a NUL byte"
    );
    assert_eq!(
        fx.read(&fx.at("docs/bad-utf8.txt")),
        Err(SharedReadError::Binary),
        "not UTF-8"
    );
    assert_eq!(fx.rows().len(), 0, "nothing was served");
}

#[test]
fn only_the_covering_read_grant_counts_and_the_refusals_do_not_depend_on_the_kind_asked() {
    let fx = fx();
    // A grant of another kind, for the same text, is not a path grant.
    let r = grant_ref(&fx.at("docs/")).unwrap();
    fx.store
        .people_grant(SAM, "kanban_board", &r, "read", "operator", "", 1_000)
        .unwrap();
    assert_eq!(fx.read(&fx.at("docs/a.md")), REFUSED);
}

#[test]
fn the_ref_a_grant_stores_is_the_real_path_with_a_slash_on_a_folder() {
    let fx = fx();
    assert_eq!(grant_ref(&fx.at("docs")).unwrap(), fx.at("docs/"));
    assert_eq!(grant_ref(&fx.at("docs/")).unwrap(), fx.at("docs/"));
    assert_eq!(grant_ref(&fx.at("docs/a.md")).unwrap(), fx.at("docs/a.md"));
    for bad in [
        "docs/a.md",
        "",
        fx.at("docs/../other.md").as_str(),
        fx.at("nope").as_str(),
        "~/docs",
    ] {
        assert!(
            grant_ref(bad).unwrap_err().starts_with("INVALID_ARG"),
            "{bad}"
        );
    }
}

#[cfg(unix)]
#[path = "people_editor_unix_tests.rs"]
mod unix;
#[cfg(windows)]
#[path = "people_editor_win_tests.rs"]
mod win;
