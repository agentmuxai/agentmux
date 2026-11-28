// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use serde_json::json;

use super::*;
use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::provider_end::FsZone;

const SID: &str = "11111111-aaaa-bbbb-cccc-222222222222";
const OTHER: &str = "33333333-dddd-eeee-ffff-444444444444";
const PROJECT: &str = "-workspace";
const ZONE: &str = "agent:def-cont:current";

fn stored(text: &str) -> String {
    json!({ "type": "user", "session_id": SID, "message": { "role": "user", "content": text } }).to_string()
}

fn provider(text: &str, uuid: &str) -> String {
    json!({ "parentUuid": null, "sessionId": SID, "type": "user", "uuid": uuid, "message": { "role": "user", "content": text } }).to_string()
}

/// A container's volume as a folder: `projects/<project>/...`.
struct DirHome {
    volume: tempfile::TempDir,
    removed: RefCell<Vec<String>>,
    /// Run after the first copy out: a file written to the container while the session was being proved.
    after_first_copy: RefCell<Option<Box<dyn Fn(&Path)>>>,
    copies: Cell<u32>,
    staged: RefCell<Vec<PathBuf>>,
}

impl DirHome {
    fn new() -> Self {
        Self { volume: tempfile::tempdir().unwrap(), removed: RefCell::new(Vec::new()), after_first_copy: RefCell::new(None), copies: Cell::new(0), staged: RefCell::new(Vec::new()) }
    }

    fn project(&self) -> PathBuf {
        self.volume.path().join("projects").join(PROJECT)
    }

    fn put(&self, rel: &str, content: &str) {
        let p = self.project().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, content).unwrap();
    }

    fn has(&self, rel: &str) -> bool {
        self.project().join(rel).exists()
    }
}

fn copy_tree(from: &Path, to: &Path) {
    if from.is_dir() {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            copy_tree(&e.path(), &to.join(e.file_name()));
        }
    } else {
        std::fs::copy(from, to).unwrap();
    }
}

impl ContainerHome for DirHome {
    fn stage_out(&self, project: &str, sid: &str, dest: &Path) -> Result<(), String> {
        assert_eq!(project, PROJECT);
        self.staged.borrow_mut().push(dest.to_path_buf());
        for name in [format!("{sid}.jsonl"), sid.to_string()] {
            let from = self.project().join(&name);
            if from.exists() {
                copy_tree(&from, &dest.join(&name));
            }
        }
        self.copies.set(self.copies.get() + 1);
        if self.copies.get() == 1 {
            if let Some(f) = self.after_first_copy.borrow().as_ref() {
                f(&self.project());
            }
        }
        Ok(())
    }

    fn remove(&self, _project: &str, sid: &str) -> Result<(), String> {
        self.removed.borrow_mut().push(sid.to_string());
        let _ = std::fs::remove_file(self.project().join(format!("{sid}.jsonl")));
        let _ = std::fs::remove_dir_all(self.project().join(sid));
        Ok(())
    }
}

fn store_with(lines: &[String]) -> FileStore {
    let fs = FileStore::open_in_memory().unwrap();
    let zone = FsZone { fs: &fs, zone: ZONE };
    let data: String = lines.iter().map(|l| format!("{l}\n")).collect();
    zone.append("output", data.as_bytes()).unwrap();
    fs
}

fn go() -> Result<Box<dyn Hold>, String> {
    Ok(Box::new(()))
}

fn run(home: &DirHome, fs: &FileStore, admit: &mut dyn FnMut() -> Result<Box<dyn Hold>, String>) -> Result<Outcome, String> {
    let zone = FsZone { fs, zone: ZONE };
    let write = FsZone { fs, zone: "agent-uid:uid-cont:provider" };
    end_container_session(home, PROJECT, SID, &[&zone], &write, admit)
}

#[test]
fn a_proved_session_is_removed_from_the_container_by_its_id_and_no_other() {
    let home = DirHome::new();
    home.put(&format!("{SID}.jsonl"), &format!("{}\n", provider("hello", "u1")));
    home.put(&format!("{SID}/tool-results/a.txt"), "spill");
    home.put(&format!("{OTHER}.jsonl"), "another session\n");
    let fs = store_with(&[stored("hello")]);
    // The spill file is not a record: it is imported whole before it goes.
    let out = run(&home, &fs, &mut go).unwrap();
    assert_eq!(out.removed_files, 2, "{out:?}");
    assert_eq!(home.removed.borrow().as_slice(), [SID.to_string()]);
    assert!(!home.has(&format!("{SID}.jsonl")) && !home.has(SID));
    assert!(home.has(&format!("{OTHER}.jsonl")), "another session is not touched");
}

#[test]
fn what_only_the_container_holds_is_imported_before_it_is_removed() {
    let home = DirHome::new();
    home.put(&format!("{SID}.jsonl"), &format!("{}\n{}\n", provider("hello", "u1"), provider("only in the provider file", "u2")));
    let fs = store_with(&[stored("hello")]);
    let out = run(&home, &fs, &mut go).unwrap();
    assert_eq!(out.imported_records, 1, "{out:?}");
    let imported = String::from_utf8(FsZone { fs: &fs, zone: "agent-uid:uid-cont:provider" }.read_all(&format!("import/{SID}/{SID}.jsonl")).unwrap()).unwrap();
    assert!(imported.contains("only in the provider file"), "{imported}");
    assert!(!home.has(&format!("{SID}.jsonl")));
}

#[test]
fn a_refused_admission_removes_nothing() {
    let home = DirHome::new();
    home.put(&format!("{SID}.jsonl"), &format!("{}\n", provider("hello", "u1")));
    let fs = store_with(&[stored("hello")]);
    let err = run(&home, &fs, &mut || Err("the agent is running or starting".to_string())).unwrap_err();
    assert!(err.contains("running"), "{err}");
    assert!(home.removed.borrow().is_empty());
    assert!(home.has(&format!("{SID}.jsonl")));
}

#[test]
fn a_file_that_changed_after_it_was_proved_stops_the_removal() {
    let home = DirHome::new();
    home.put(&format!("{SID}.jsonl"), &format!("{}\n", provider("hello", "u1")));
    *home.after_first_copy.borrow_mut() = Some(Box::new(|project| {
        let mut f = std::fs::OpenOptions::new().append(true).open(project.join(format!("{SID}.jsonl"))).unwrap();
        std::io::Write::write_all(&mut f, b"{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"written late\"}}\n").unwrap();
    }));
    let fs = store_with(&[stored("hello")]);
    let err = run(&home, &fs, &mut go).unwrap_err();
    assert!(err.contains("changed"), "{err}");
    assert!(home.removed.borrow().is_empty());
    assert!(String::from_utf8(std::fs::read(home.project().join(format!("{SID}.jsonl"))).unwrap()).unwrap().contains("written late"));
}

#[test]
fn a_session_the_container_does_not_hold_is_already_ended() {
    let home = DirHome::new();
    let fs = store_with(&[]);
    assert_eq!(run(&home, &fs, &mut go).unwrap(), Outcome::default());
    assert!(home.removed.borrow().is_empty());
}

#[test]
fn nothing_is_named_from_a_string_with_a_separator_in_it() {
    let home = DirHome::new();
    let fs = store_with(&[]);
    let zone = FsZone { fs: &fs, zone: ZONE };
    for (project, sid) in [("../x", SID), (PROJECT, "../../etc/passwd"), ("a/b", SID), (PROJECT, "short"), ("", SID)] {
        assert!(end_container_session(&home, project, sid, &[&zone], &zone, &mut go).is_err(), "{project} {sid}");
    }
    assert_eq!(home.copies.get(), 0, "the container was not asked for anything");
}

#[test]
fn the_staged_copy_is_gone_afterwards() {
    let home = DirHome::new();
    home.put(&format!("{SID}.jsonl"), &format!("{}\n", provider("hello", "u1")));
    let fs = store_with(&[stored("hello")]);
    run(&home, &fs, &mut go).unwrap();
    let refused = DirHome::new();
    refused.put(&format!("{SID}.jsonl"), &format!("{}\n", provider("hello", "u1")));
    run(&refused, &fs, &mut || Err("no".into())).unwrap_err();
    for h in [&home, &refused] {
        assert!(!h.staged.borrow().is_empty());
        for dest in h.staged.borrow().iter() {
            assert!(!dest.exists(), "{dest:?} is still there");
        }
    }
}
