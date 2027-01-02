// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::path::PathBuf;

use super::*;

struct Fixture {
    fs: FileStore,
    store: Store,
    config: tempfile::TempDir,
    _guard: std::sync::MutexGuard<'static, ()>,
}

const UID: &str = "agent-rec";
const CWD: &str = "/work/rec";

fn fixture() -> Fixture {
    let guard = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let store = Store::open_in_memory().unwrap();
    let mut def = crate::backend::storage::agents::test_agent_def(UID, UID, "claude", "agent", 1, "");
    def.working_directory = CWD.to_string();
    store.agent_def_insert(&mut def).unwrap();
    Fixture { fs: FileStore::open_in_memory().unwrap(), store, config: tempfile::tempdir().unwrap(), _guard: guard }
}

impl Fixture {
    fn cfg(&self) -> String {
        self.config.path().display().to_string()
    }
    fn dir_for(cfg: &str) -> PathBuf {
        crate::backend::memory::native_files::memory_dir_for_cwd(cfg, CWD)
    }
    fn dir(&self) -> PathBuf {
        Self::dir_for(&self.cfg())
    }
    fn run_in(&self, cfg: &str) -> Report {
        self.run_at(cfg, CWD)
    }
    fn run_at(&self, cfg: &str, cwd: &str) -> Report {
        reconcile_before_spawn(
            &self.fs,
            &self.store,
            &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(cfg), cwd, overridden: false, history_stores: Some(&[]) },
            Duration::from_secs(10),
        )
    }
    fn run(&self) -> Report {
        self.run_in(&self.cfg())
    }
    fn run_files(&self, files: usize) -> Report {
        let cfg = self.cfg();
        run(
            &self.fs,
            &self.store,
            &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) },
            Budget { deadline: Instant::now() + Duration::from_secs(10), files_left: Some(files), pass: Pass::Start },
        )
    }
    fn put(&self, name: &str, body: &str) {
        put_in(&self.dir(), name, body);
    }
    fn get(&self, name: &str) -> Option<String> {
        std::fs::read_to_string(self.dir().join(name)).ok()
    }
    fn head_body(&self, name: &str) -> Option<String> {
        let h = record::heads(&self.fs, UID).unwrap();
        let sha = h.files.get(name)?.sha256.clone()?;
        Some(String::from_utf8(record::body(&self.fs, UID, &sha).unwrap().unwrap()).unwrap())
    }
    /// A change to the record from elsewhere (another machine, account...).
    fn change_elsewhere(&self, name: &str, body: Option<&str>) {
        let head = record::heads(&self.fs, UID).unwrap().files.get(name).map(|h| h.version.clone());
        let out = record::append_version(
            &self.fs,
            UID,
            NewVersion {
                file: name,
                body: body.map(str::as_bytes),
                expected_parent: head.as_deref(),
                merged_parent: None,
                conflicts_with: None,
                source: "sync",
                source_detail: "",
                project_to: None,
            },
        )
        .unwrap();
        assert!(matches!(out, AppendOutcome::Appended(_)), "{out:?}");
    }
    fn conflict_files(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(dir)
            .unwrap()
            .flatten()
            .map(|e| e.file_name().to_string_lossy().into_owned())
            .filter(|n| n.contains(CONFLICT_MARK))
            .collect();
        v.sort();
        v
    }
}

fn put_in(dir: &Path, name: &str, body: &str) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(name), body).unwrap();
}

#[test]
fn first_sighting_adopts_the_folder_and_a_second_pass_is_quiet() {
    let f = fixture();
    f.put("MEMORY.md", "- [t](topic.md)\n");
    f.put("topic.md", "fact");
    assert_eq!(f.run().adopted, 2);
    assert_eq!(record::heads(&f.fs, UID).unwrap().files.len(), 2);
    assert_eq!(f.run(), Report::default(), "nothing changed: nothing to do");
}

#[test]
fn a_new_account_folder_is_filled_from_the_record() {
    let f = fixture();
    f.put("MEMORY.md", "index");
    f.run();
    let new_config = tempfile::tempdir().unwrap();
    let cfg = new_config.path().display().to_string();
    assert_eq!(f.run_in(&cfg).written, 1);
    assert_eq!(std::fs::read_to_string(Fixture::dir_for(&cfg).join("MEMORY.md")).unwrap(), "index");
}

#[test]
fn a_provider_write_is_captured_and_a_record_change_is_written() {
    let f = fixture();
    f.put("MEMORY.md", "v1");
    f.run();
    f.put("MEMORY.md", "v2 by claude");
    assert_eq!(f.run().captured, 1);
    assert_eq!(f.head_body("MEMORY.md").as_deref(), Some("v2 by claude"));
    f.change_elsewhere("MEMORY.md", Some("v3 elsewhere"));
    assert_eq!(f.run().written, 1);
    assert_eq!(f.get("MEMORY.md").as_deref(), Some("v3 elsewhere"));
}

#[test]
fn both_changed_keeps_disk_writes_the_other_beside_it_and_indexes_it_once() {
    let f = fixture();
    f.put("MEMORY.md", "- [n](notes.md)\n");
    f.put("notes.md", "base");
    f.run();
    f.change_elsewhere("notes.md", Some("theirs"));
    f.put("notes.md", "mine");

    assert_eq!(f.run().conflicts, 1);
    assert_eq!(f.get("notes.md").as_deref(), Some("mine"), "disk keeps its file");
    let conflicts = Fixture::conflict_files(&f.dir());
    assert_eq!(conflicts.len(), 1);
    assert_eq!(f.get(&conflicts[0]).as_deref(), Some("theirs"));
    assert!(f.get("MEMORY.md").unwrap().contains(&conflicts[0]), "indexed, so Claude sees it");
    assert_eq!(f.head_body("MEMORY.md"), f.get("MEMORY.md"), "the index line is recorded");
    let again = f.run();
    assert_eq!((again.conflicts, again.captured, again.written), (0, 0, 0), "converged");
}

/// Review R2 / M1: a new account folder already holding different files.
/// The agent's own index must survive — never replaced by the foreign one —
/// and both copies must be kept.
#[test]
fn a_new_folder_with_different_files_never_loses_the_agents_own_index() {
    let f = fixture();
    f.put("MEMORY.md", "own-index");
    f.put("API.md", "own-api");
    f.run();
    let new_config = tempfile::tempdir().unwrap();
    let cfg = new_config.path().display().to_string();
    let new_dir = Fixture::dir_for(&cfg);
    put_in(&new_dir, "MEMORY.md", "foreign-index");
    put_in(&new_dir, "API.md", "foreign-api");

    let r = f.run_in(&cfg);
    assert_eq!(r.conflicts, 2, "{r:?}");
    let copies = Fixture::conflict_files(&new_dir);
    let bodies: Vec<String> = copies.iter().map(|c| std::fs::read_to_string(new_dir.join(c)).unwrap()).collect();
    assert!(bodies.contains(&"own-index".to_string()), "{bodies:?}");
    assert!(bodies.contains(&"own-api".to_string()), "{bodies:?}");

    // Back in the original folder, both conflict copies follow it, and the
    // original files are never overwritten by the foreign ones silently.
    let back = f.run();
    assert_eq!(back.conflicts, 0);
    let orig_copies = Fixture::conflict_files(&f.dir());
    assert_eq!(orig_copies.len(), 2, "the conflict copies follow the agent: {orig_copies:?}");
}

/// Review R1 (same folder, MEMORY.md changed elsewhere, a topic conflicts):
/// MEMORY.md is reconciled first and never rebased onto a stale disk copy.
#[test]
fn the_index_is_reconciled_first_and_never_silently_replaced() {
    let f = fixture();
    f.put("MEMORY.md", "idx-v1");
    f.put("API.md", "api-v1");
    f.run();
    f.change_elsewhere("MEMORY.md", Some("idx-remote"));
    f.change_elsewhere("API.md", Some("api-remote"));
    f.put("API.md", "api-local");

    let r = f.run();
    assert_eq!(r.written, 1, "the remote index is written: {r:?}");
    assert_eq!(r.conflicts, 1);
    let idx = f.get("MEMORY.md").unwrap();
    assert!(idx.starts_with("idx-remote"), "{idx}");
    assert!(idx.contains(&Fixture::conflict_files(&f.dir())[0]), "and indexes the conflict copy");
    assert_eq!(f.head_body("MEMORY.md").as_deref(), Some(idx.as_str()));
}

/// Review R3/R4: an unreadable or oversized file is left alone — never
/// captured as deleted, never overwritten.
#[test]
fn an_unreadable_file_is_neither_deleted_nor_overwritten() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("big.md", "small at first");
    f.run();
    f.change_elsewhere("big.md", Some("remote"));
    let huge = "x".repeat(record::MAX_BODY_BYTES + 1);
    f.put("big.md", &huge);

    let r = f.run();
    assert_eq!(r.unreadable, 1);
    assert_eq!(std::fs::metadata(f.dir().join("big.md")).unwrap().len() as usize, huge.len(), "not overwritten");
    assert_eq!(f.head_body("big.md").as_deref(), Some("remote"), "not tombstoned");
}

/// Review R5: a folder removed wholesale is refilled, never tombstoned.
#[test]
fn a_missing_folder_is_refilled_not_deleted_everywhere() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("topic.md", "t");
    f.run();
    std::fs::remove_dir_all(f.dir()).unwrap();

    let r = f.run();
    assert_eq!(r.written, 2, "{r:?}");
    assert_eq!(record::heads(&f.fs, UID).unwrap().live().count(), 2, "nothing tombstoned");
    assert_eq!(f.get("topic.md").as_deref(), Some("t"));
}

/// A deletion from elsewhere removes the file only if it still holds what
/// was projected; a locally modified file survives (review M4).
#[test]
fn a_tombstone_never_deletes_a_locally_modified_file() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("gone.md", "x");
    f.run();
    f.change_elsewhere("gone.md", None);
    f.put("gone.md", "edited here");
    f.run();
    assert_eq!(f.get("gone.md").as_deref(), Some("edited here"));
    assert_eq!(f.head_body("gone.md").as_deref(), Some("edited here"), "it comes back to life");
}

#[test]
fn a_tombstone_deletes_an_unchanged_file_after_a_complete_pass() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("gone.md", "x");
    f.run();
    f.change_elsewhere("gone.md", None);
    assert_eq!(f.run().deleted, 1);
    assert!(f.get("gone.md").is_none());
}

/// Review M3: a pass that runs out of budget AFTER queuing a deletion must
/// not apply it.
#[test]
fn a_partial_pass_never_deletes_even_with_a_deletion_queued() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("a-gone.md", "x");
    f.put("z-last.md", "z");
    f.run();
    f.change_elsewhere("a-gone.md", None);
    // MEMORY.md, then a-gone.md (queued), then out of budget before z-last.md.
    let r = f.run_files(2);
    assert!(r.deferred, "{r:?}");
    assert!(f.get("a-gone.md").is_some(), "a partial pass writes no deletions");
}

/// Review R6: an index kept alive this pass is never removed by a deletion
/// queued before it.
#[test]
fn a_deletion_rechecks_the_record_before_removing() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "base");
    f.run();
    f.change_elsewhere("MEMORY.md", None);
    f.change_elsewhere("notes.md", Some("theirs"));
    f.put("notes.md", "mine");
    f.run();
    let idx = f.get("MEMORY.md");
    let head = f.head_body("MEMORY.md");
    assert_eq!(idx, head, "disk and record agree on the index: {idx:?} vs {head:?}");
}

#[test]
fn a_shared_directory_is_left_exactly_as_it_is() {
    let f = fixture();
    let mut other = crate::backend::storage::agents::test_agent_def("agent-other", "agent-other", "claude", "agent", 1, "");
    other.working_directory = CWD.to_string();
    f.store.agent_def_insert(&mut other).unwrap();
    for id in ["agent-other", UID] {
        f.store
            .agent_content_set(&crate::backend::storage::AgentContent {
                agent_id: id.into(),
                content_type: "env".into(),
                content: format!("CLAUDE_CONFIG_DIR={}\n", f.cfg()),
                updated_at: 0,
            })
            .unwrap();
    }
    f.put("MEMORY.md", "someone's");
    assert_eq!(f.run().skipped, Some("shared directory"));
    assert!(record::heads(&f.fs, UID).unwrap().files.is_empty(), "nothing captured");
}

#[test]
fn conflict_names_stay_valid_for_long_stems() {
    let long = format!("{}.md", "a".repeat(200));
    let name = conflict_file_name(&long, "v_0123456789abcdef");
    assert!(crate::backend::memory::native_files::validate_filename(&name).is_ok(), "{name}");
    assert!(name.contains("__conflict_01234567"));
}

#[test]
fn non_utf8_bytes_are_recorded_exactly() {
    let f = fixture();
    std::fs::create_dir_all(f.dir()).unwrap();
    std::fs::write(f.dir().join("bin.md"), [0xffu8, 0xfe, b'x']).unwrap();
    f.run();
    let h = record::heads(&f.fs, UID).unwrap();
    let sha = h.files["bin.md"].sha256.clone().unwrap();
    assert_eq!(record::body(&f.fs, UID, &sha).unwrap().unwrap(), vec![0xffu8, 0xfe, b'x']);
}

/// The re-check itself: a file that changed after its deletion was queued
/// (e.g. the provider wrote it mid-pass) is not removed.
#[test]
fn a_queued_deletion_skips_a_file_changed_since() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("gone.md", "x");
    f.run();
    let projected = record::heads(&f.fs, UID).unwrap().projected[&crate::backend::memory::dir_claims::dir_id(&f.dir())]["gone.md"].clone();
    f.change_elsewhere("gone.md", None);
    let tombstone = record::heads(&f.fs, UID).unwrap().files["gone.md"].version.clone();
    f.put("gone.md", "written after the deletion was queued");
    let d = Deletion {
        name: "gone.md".into(),
        tombstone,
        projected: Some(projected),
        expected_sha: record::sha256_hex(b"x"),
    };
    let mut report = Report::default();
    delete_if_unchanged(&f.fs, UID, &f.dir(), &crate::backend::memory::dir_claims::dir_id(&f.dir()), &d, &mut report).unwrap();
    assert_eq!(report.deleted, 0);
    assert!(f.get("gone.md").is_some());
}

/// A file the process can't read (permissions) is left alone.
#[cfg(unix)]
#[test]
fn a_file_without_read_permission_is_not_taken_for_deleted() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("locked.md", "secret");
    f.run();
    let path = f.dir().join("locked.md");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
    if std::fs::read(&path).is_ok() {
        // Running as root: permissions don't stop reads; nothing to test.
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        return;
    }
    let r = f.run();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert_eq!(r.unreadable, 1);
    assert_eq!(f.head_body("locked.md").as_deref(), Some("secret"), "not tombstoned");
}

/// Second review P1: a refill of a missing folder cut short must not turn
/// the files it didn't reach into deletions — here or anywhere else.
#[test]
fn a_refill_cut_short_never_deletes_the_rest() {
    let f = fixture();
    for n in ["MEMORY.md", "a.md", "b.md", "c.md"] {
        f.put(n, n);
    }
    f.run();
    // A second folder (another account) holding the same files.
    let other = tempfile::tempdir().unwrap();
    let other_cfg = other.path().display().to_string();
    f.run_in(&other_cfg);
    std::fs::remove_dir_all(f.dir()).unwrap();

    let partial = f.run_files(2);
    assert!(partial.deferred, "{partial:?}");
    let next = f.run();
    assert_eq!(next.captured, 0, "nothing captured as deleted: {next:?}");
    assert_eq!(record::heads(&f.fs, UID).unwrap().live().count(), 4);
    for n in ["a.md", "b.md", "c.md"] {
        assert_eq!(f.get(n).as_deref(), Some(n));
    }
    assert_eq!(f.run_in(&other_cfg).deleted, 0, "the other folder keeps everything");
}

/// Second review P2: an emptied folder is refilled, not a wholesale deletion.
#[test]
fn an_emptied_folder_is_refilled_not_deleted_everywhere() {
    let f = fixture();
    for n in ["MEMORY.md", "a.md"] {
        f.put(n, n);
    }
    f.run();
    let other = tempfile::tempdir().unwrap();
    let other_cfg = other.path().display().to_string();
    f.run_in(&other_cfg);
    for n in ["MEMORY.md", "a.md"] {
        std::fs::remove_file(f.dir().join(n)).unwrap();
    }
    let r = f.run();
    assert_eq!((r.captured, r.written), (0, 2), "{r:?}");
    assert_eq!(f.run_in(&other_cfg).deleted, 0);
}

/// Second review P2: if the other side of a conflict can't be written, the
/// winner isn't recorded either, so the conflict is raised again next pass.
#[cfg(unix)]
#[test]
fn a_conflict_whose_copy_fails_is_raised_again_not_lost() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "base");
    f.run();
    f.change_elsewhere("notes.md", Some("theirs"));
    f.put("notes.md", "mine");
    std::fs::set_permissions(f.dir(), std::fs::Permissions::from_mode(0o555)).unwrap();
    if std::fs::write(f.dir().join(".probe"), b"").is_ok() {
        std::fs::set_permissions(f.dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
        return; // running as root
    }
    let failed = f.run();
    std::fs::set_permissions(f.dir(), std::fs::Permissions::from_mode(0o755)).unwrap();
    assert_eq!(failed.skipped, Some("error"));
    assert_eq!(f.head_body("notes.md").as_deref(), Some("theirs"), "the winner wasn't recorded");

    let again = f.run();
    assert_eq!(again.conflicts, 1, "{again:?}");
    let copies = Fixture::conflict_files(&f.dir());
    assert_eq!(f.get(&copies[0]).as_deref(), Some("theirs"));
}

/// Second review P2 (latent): a head whose name the disk scan doesn't
/// recognise is neither written nor tombstoned.
#[test]
fn a_head_the_disk_scan_skips_is_left_out() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.run();
    f.change_elsewhere("notes.v2.md", Some("x"));
    f.run();
    assert!(f.get("notes.v2.md").is_none());
    f.run();
    assert_eq!(f.head_body("notes.v2.md").as_deref(), Some("x"), "not tombstoned");
}

/// Data-loss review 3, P1: the CLI keys memory by the repository's main
/// checkout, so an agent at a repository root and one in a linked worktree
/// of it (outside it) share one folder. Neither is exclusive: nothing is
/// captured from, written into or deleted from it.
#[test]
fn a_repository_root_and_its_worktree_leave_their_shared_folder_alone() {
    let f = fixture();
    let base = tempfile::tempdir().unwrap();
    let (repo, wt) = crate::backend::claude_layout::tests::repo_with_worktree(base.path());
    let (repo_s, wt_s, cfg) = (repo.to_string_lossy().into_owned(), wt.to_string_lossy().into_owned(), f.cfg());
    let shared = crate::backend::memory::native_files::memory_dir_for_cwd(&cfg, &repo_s);
    assert_eq!(crate::backend::memory::native_files::memory_dir_for_cwd(&cfg, &wt_s), shared, "the CLI's folder for both");
    put_in(&shared, "MEMORY.md", "root idx");
    put_in(&shared, "wt-notes.md", "the worktree agent's fact");
    for cwd in [repo_s.as_str(), wt_s.as_str(), &format!("{repo_s}/sub")] {
        let r = reconcile_before_spawn(
            &f.fs,
            &f.store,
            &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd, overridden: false, history_stores: Some(&[]) },
            Duration::from_secs(10),
        );
        assert_eq!(r.skipped, Some("shared directory"), "{cwd}");
    }
    assert!(record::heads(&f.fs, UID).unwrap().files.is_empty(), "nothing captured");
    assert_eq!(std::fs::read_to_string(shared.join("wt-notes.md")).unwrap(), "the worktree agent's fact");
}

/// A subdirectory of a repository without worktrees is keyed by the root
/// too: another agent at the root vetoes it, and it vetoes the root.
#[test]
fn a_subdirectory_agent_shares_the_repository_roots_folder() {
    let f = fixture();
    let base = tempfile::tempdir().unwrap();
    let repo = crate::backend::claude_layout::real_path(base.path()).join("solo");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let cfg = f.cfg();
    let (root_s, sub_s) = (repo.to_string_lossy().into_owned(), repo.join("sub").to_string_lossy().into_owned());
    assert_eq!(
        crate::backend::memory::native_files::memory_dir_for_cwd(&cfg, &sub_s),
        crate::backend::memory::native_files::memory_dir_for_cwd(&cfg, &root_s)
    );
    let run = |cwd: &str| {
        reconcile_before_spawn(
            &f.fs,
            &f.store,
            &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd, overridden: false, history_stores: Some(&[]) },
            Duration::from_secs(10),
        )
    };
    assert_eq!(run(&sub_s).skipped, Some("shared directory"));
}

#[test]
fn an_overridden_memory_folder_is_left_alone() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    let cfg = f.cfg();
    let r = reconcile_before_spawn(
        &f.fs,
        &f.store,
        &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: true, history_stores: Some(&[]) },
        Duration::from_secs(10),
    );
    assert_eq!(r.skipped, Some("memory folder overridden"));

    std::fs::write(f.config.path().join("settings.json"), r#"{"autoMemoryDirectory":"~/elsewhere"}"#).unwrap();
    assert_eq!(f.run().skipped, Some("memory folder overridden"));
    assert!(record::heads(&f.fs, UID).unwrap().files.is_empty(), "nothing captured");

    let env = std::collections::HashMap::from([("CLAUDE_COWORK_MEMORY_PATH_OVERRIDE".to_string(), "/x".to_string())]);
    assert!(spawn_overrides_memory_dir(&env, &[]));
    assert!(spawn_overrides_memory_dir(&Default::default(), &["--settings".into(), "s.json".into()]));
    assert!(!spawn_overrides_memory_dir(&Default::default(), &["--model".into(), "opus".into()]));
    // A settings file that is read and does not move the folder is not an override (AgentMux's own, for an agent in a user's project).
    let plain = f.config.path().join("plain-settings.json");
    std::fs::write(&plain, r#"{"hooks":{}}"#).unwrap();
    let plain = plain.to_string_lossy().into_owned();
    assert!(!spawn_overrides_memory_dir(&Default::default(), &["--settings".into(), plain.clone()]));
    assert!(!spawn_overrides_memory_dir(&Default::default(), &[format!("--settings={plain}")]));
    assert!(!spawn_overrides_memory_dir(&Default::default(), &["--settings".into(), r#"{"hooks":{}}"#.into()]));
    let moves = f.config.path().join("moves-settings.json");
    std::fs::write(&moves, r#"{"autoMemoryDirectory":"~/elsewhere"}"#).unwrap();
    assert!(spawn_overrides_memory_dir(&Default::default(), &["--settings".into(), moves.to_string_lossy().into_owned()]));
    assert!(spawn_overrides_memory_dir(&Default::default(), &["--settings".into(), r#"{"autoMemoryDirectory":"x"}"#.into()]));
    let env = std::collections::HashMap::from([("CLAUDE_CODE_PROJECT_DIR_NAME".to_string(), "fixed".to_string())]);
    assert!(spawn_overrides_memory_dir(&env, &[]));
}

/// Data-loss review 3, P2: indexing a conflict keeps an index that isn't
/// UTF-8 byte for byte.
#[test]
fn a_non_utf8_index_keeps_its_bytes_when_a_conflict_is_indexed() {
    let f = fixture();
    std::fs::create_dir_all(f.dir()).unwrap();
    let idx: Vec<u8> = b"- caf\xe9 notes (latin-1)\n".to_vec();
    std::fs::write(f.dir().join("MEMORY.md"), &idx).unwrap();
    f.put("notes.md", "base");
    f.run();
    f.change_elsewhere("notes.md", Some("theirs"));
    f.put("notes.md", "mine");
    assert_eq!(f.run().conflicts, 1);
    let now = std::fs::read(f.dir().join("MEMORY.md")).unwrap();
    assert!(now.starts_with(&idx), "{now:?}");
    assert!(now.len() > idx.len(), "the conflict line was added");
}

/// Data-loss review 3, P2: a file is decided against the disk as it is
/// when its turn comes, not a listing from the start of the pass — so a
/// file another pass wrote since is not taken for deleted.
#[test]
fn a_file_written_after_the_listing_is_not_taken_for_deleted() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.run();
    let other = tempfile::tempdir().unwrap();
    let other_cfg = other.path().display().to_string();
    f.run_in(&other_cfg);
    put_in(&Fixture::dir_for(&other_cfg), "new.md", "made in the other folder");
    assert_eq!(f.run_in(&other_cfg).captured, 1);
    let dir = f.dir();
    let dir_id = crate::backend::memory::dir_claims::dir_id(&dir);
    assert_eq!(f.run().written, 1, "pass P writes new.md here");
    // Pass Q, which listed the folder before P wrote it, reaches new.md.
    let (mut rep, mut dels) = (Report::default(), Vec::new());
    reconcile_file(&f.fs, UID, &dir, &dir_id, "new.md", &mut rep, &mut dels, &mut ShaCache::default(), true).unwrap();
    assert!(dels.is_empty());
    assert_eq!(f.head_body("new.md").as_deref(), Some("made in the other folder"), "no deletion recorded");
    assert_eq!(f.get("new.md").as_deref(), Some("made in the other folder"));
}

/// Two passes for one agent at once skip rather than race; the lease frees
/// when the pass ends, and a crashed pass's lease expires.
#[test]
fn a_second_pass_while_one_runs_skips() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    let lease = take_pass_lease(&f.fs, UID, Instant::now() + Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(f.run().skipped, Some("another pass running"));
    release_pass_lease(&f.fs, UID, &lease);
    assert_eq!(f.run().skipped, None);
    assert_eq!(f.run().skipped, None, "a finished pass releases its lease");
    // A lease that has run out is taken over.
    let zone = pass_zone(UID);
    f.fs.zone_txn(&zone, |z| {
        z.put(PASS_LEASE_FILE, &serde_json::to_vec(&PassLease { owner: "crashed".into(), until_ms: 1 }).unwrap())
    })
    .unwrap();
    assert_eq!(f.run().skipped, None);
}

/// Data-loss review 4, P1: channels share `projects/` folders, and an agent
/// in another channel is visible only through its claim — so a spawn that
/// finds its folder shared still claims it. Here B (channel 2, a
/// subdirectory) spawns first; A (channel 1, the repository root, same
/// folder) must then leave B's memory alone.
#[test]
fn an_agent_in_another_channel_sharing_the_folder_keeps_it_shared() {
    let f = fixture();
    let base = tempfile::tempdir().unwrap();
    let repo = crate::backend::claude_layout::real_path(base.path()).join("solo");
    std::fs::create_dir_all(repo.join("sub")).unwrap();
    std::fs::create_dir_all(repo.join(".git")).unwrap();
    let (root_s, sub_s, cfg) = (repo.to_string_lossy().into_owned(), repo.join("sub").to_string_lossy().into_owned(), f.cfg());
    let channel2 = Store::open_in_memory().unwrap();
    let mut b = crate::backend::storage::agents::test_agent_def("agent-b", "agent-b", "claude", "agent", 1, "");
    b.working_directory = sub_s.clone();
    channel2.agent_def_insert(&mut b).unwrap();
    let spawn = |store: &Store, uid: &str, cwd: &str| {
        reconcile_before_spawn(
            &f.fs,
            store,
            &SpawnMemory { uid, provider: "claude", config_dir: Some(&cfg), cwd, overridden: false, history_stores: Some(&[]) },
            Duration::from_secs(10),
        )
    };
    assert_eq!(spawn(&channel2, "agent-b", &sub_s).skipped, Some("shared directory"));
    let dir = crate::backend::memory::native_files::memory_dir_for_cwd(&cfg, &root_s);
    put_in(&dir, "MEMORY.md", "b's index");
    put_in(&dir, "b_private.md", "B's own memory");
    assert_eq!(spawn(&f.store, UID, &root_s).skipped, Some("shared directory"));
    assert!(record::heads(&f.fs, UID).unwrap().files.is_empty(), "nothing of B's captured into A's record");
    assert_eq!(std::fs::read_to_string(dir.join("b_private.md")).unwrap(), "B's own memory");
}

/// Data-loss review 4, P2: a conflict in a folder with no MEMORY.md gets an
/// index written, not just recorded — so the next pass doesn't take the
/// index for deleted, and Claude sees the other copy.
#[test]
fn a_conflict_in_a_folder_without_an_index_gets_one() {
    let f = fixture();
    f.put("topic.md", "v1");
    f.run();
    f.change_elsewhere("topic.md", Some("record v2"));
    f.put("topic.md", "disk v2");
    assert_eq!(f.run().conflicts, 1);
    let index = f.get("MEMORY.md").expect("the index is written");
    assert!(index.contains("topic__conflict_"), "{index}");
    let r = f.run();
    assert_eq!((r.captured, r.conflicts, r.deleted), (0, 0, 0), "{r:?}");
    assert!(f.head_body("MEMORY.md").is_some(), "the index is not tombstoned");
}

/// A lease left by a pass that crashed while the clock was far ahead
/// doesn't block every pass until the clock catches up.
#[test]
fn a_lease_from_a_clock_far_ahead_is_taken_over() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    let far = agentmux_common::time::now_ms() + 3_600_000;
    f.fs.zone_txn(&pass_zone(UID), |z| {
        z.put(PASS_LEASE_FILE, &serde_json::to_vec(&PassLease { owner: "crashed".into(), until_ms: far }).unwrap())
    })
    .unwrap();
    assert_eq!(f.run().skipped, None);
}

/// The first pass imports the agent's per-channel history — as history
/// only: a file it once had and has since deleted is not written back.
#[test]
fn the_first_pass_imports_history_without_bringing_back_deleted_files() {
    let f = fixture();
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("channel.db");
    let store = Store::open(&path).unwrap();
    store.agent_native_memory_version_insert(UID, "gone.md", "deleted long ago", "agent", "", "").unwrap();
    store.agent_native_memory_version_insert(UID, "MEMORY.md", "old index", "agent", "", "").unwrap();
    f.put("MEMORY.md", "current index");
    let cfg = f.cfg();
    let stores = [path];
    let run = || {
        reconcile_before_spawn(
            &f.fs,
            &f.store,
            &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&stores) },
            Duration::from_secs(10),
        )
    };
    let r = run();
    assert_eq!((r.imported, r.adopted), (2, 1), "{r:?}");
    assert!(f.get("gone.md").is_none(), "history never becomes a head");
    assert_eq!(f.head_body("MEMORY.md").as_deref(), Some("current index"));
    assert_eq!(record::history(&f.fs, UID, "MEMORY.md").unwrap().len(), 2, "the old index is in its history");
    let again = run();
    assert_eq!((again.imported, again.written, again.captured), (0, 0, 0), "{again:?}");
    assert!(f.get("gone.md").is_none());
}

// ── Capture while the agent runs (the drift detector's hook) ───────────

#[test]
fn a_provider_write_while_running_is_recorded_without_touching_the_folder() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "v1");
    f.run();
    f.put("notes.md", "v2");
    f.put("new.md", "a new memory");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 2);
    assert_eq!(f.head_body("notes.md").as_deref(), Some("v2"));
    assert_eq!(f.head_body("new.md").as_deref(), Some("a new memory"));
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0, "already recorded");
    // Projected here, so the next spawn is quiet.
    let r = f.run();
    assert_eq!((r.captured, r.written, r.conflicts), (0, 0, 0), "{r:?}");
}

/// The record moved on elsewhere since this folder was synced: left for
/// the next spawn's reconcile, which keeps both — never recorded over it.
#[test]
fn a_file_the_record_changed_elsewhere_is_left_for_the_next_spawn() {
    let f = fixture();
    f.put("notes.md", "v1");
    f.run();
    f.change_elsewhere("notes.md", Some("from another account"));
    f.put("notes.md", "written here meanwhile");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0);
    assert_eq!(f.head_body("notes.md").as_deref(), Some("from another account"));
    assert_eq!(f.get("notes.md").as_deref(), Some("written here meanwhile"), "the folder is untouched");
    assert_eq!(f.run().conflicts, 1, "the spawn keeps both");
}

#[test]
fn nothing_is_captured_from_a_folder_no_spawn_has_synced() {
    let f = fixture();
    f.put("notes.md", "v1");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0);
    assert!(record::heads(&f.fs, UID).unwrap().files.is_empty());
}

/// Re-checked before every capture: another agent claiming the folder
/// since the spawn stops it.
#[test]
fn nothing_is_captured_once_another_agent_claims_the_folder() {
    let f = fixture();
    f.put("notes.md", "v1");
    f.run();
    crate::backend::memory::dir_claims::check_and_claim(
        &f.fs,
        &f.store,
        "agent-other",
        &f.dir(),
        "/work/other",
        Instant::now() + Duration::from_secs(10),
    )
    .unwrap();
    f.put("notes.md", "v2");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0);
    assert_eq!(f.head_body("notes.md").as_deref(), Some("v1"));
}

#[test]
fn nothing_is_captured_while_a_spawn_reconciles() {
    let f = fixture();
    f.put("notes.md", "v1");
    f.run();
    f.put("notes.md", "v2");
    let lease = take_pass_lease(&f.fs, UID, Instant::now() + Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0);
    release_pass_lease(&f.fs, UID, &lease);
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 1);
}

/// Deletions wait for the spawn's reconcile and its missing-folder guards.
#[test]
fn a_deletion_while_running_is_not_recorded() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "v1");
    f.run();
    std::fs::remove_file(f.dir().join("notes.md")).unwrap();
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0);
    assert_eq!(f.head_body("notes.md").as_deref(), Some("v1"));
}

// ── A deletion made in the folder the agent used before ────────────────

/// Another account's folder for the same agent, as a switch or a failover gives it.
fn other_account() -> (tempfile::TempDir, String, PathBuf) {
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let dir = Fixture::dir_for(&cfg);
    (config, cfg, dir)
}

#[test]
fn a_note_deleted_during_a_run_does_not_come_back_in_the_next_accounts_folder() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "v1");
    f.run();
    std::fs::remove_file(f.dir().join("notes.md")).unwrap();
    f.put("MEMORY.md", "idx without notes");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 1, "only the index");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!(std::fs::read_to_string(dir.join("MEMORY.md")).ok().as_deref(), Some("idx without notes"));
    assert!(!dir.join("notes.md").exists(), "a deleted note is not written into the new folder");
    assert_eq!(f.head_body("notes.md"), None, "the record holds the deletion");
    assert_eq!(f.run().written, 0, "nor back into the folder it was deleted from");
    assert!(f.get("notes.md").is_none());
}

/// A rename, or a merge into another note, just before the switch: nothing captured the new text yet.
#[test]
fn a_note_renamed_or_merged_before_the_switch_takes_its_text_along() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("old.md", "the text");
    f.put("other.md", "v1");
    f.run();
    std::fs::remove_file(f.dir().join("old.md")).unwrap();
    f.put("new.md", "the text");
    f.put("other.md", "v1 and the text");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    let there = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    assert_eq!(there("new.md").as_deref(), Some("the text"));
    assert_eq!(there("other.md").as_deref(), Some("v1 and the text"));
    assert_eq!((there("old.md"), f.head_body("old.md")), (None, None), "and the old name is gone");
}

/// A file changed in the old folder and elsewhere is kept beside the other version, and holds no deletion back.
#[test]
fn a_file_changed_on_both_sides_is_kept_as_a_copy_and_the_deletion_still_runs() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("old.md", "the text");
    f.put("other.md", "v1");
    f.put("still.md", "s1");
    f.run();
    for (name, body) in [("MEMORY.md", "idx elsewhere"), ("other.md", "v2"), ("still.md", "s2")] {
        f.change_elsewhere(name, Some(body));
    }
    std::fs::remove_file(f.dir().join("old.md")).unwrap();
    f.put("other.md", "v1 and the text");
    f.put("MEMORY.md", "idx changed here");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    let bodies = |dir: &Path| -> BTreeMap<String, String> {
        std::fs::read_dir(dir).unwrap().map(|e| e.unwrap()).map(|e| (e.file_name().to_string_lossy().into_owned(), std::fs::read_to_string(e.path()).unwrap())).collect()
    };
    let there = bodies(&dir);
    assert_eq!((there.get("old.md"), f.head_body("old.md")), (None, None), "deleted: {there:?}");
    assert_eq!((there["other.md"].as_str(), there["still.md"].as_str()), ("v2", "s2"));
    let mut copies: Vec<&str> = there.iter().filter(|(n, _)| n.contains(CONFLICT_MARK)).map(|(_, b)| b.as_str()).collect();
    copies.sort();
    assert_eq!(copies, ["idx changed here", "v1 and the text"], "each text changed here, and only those");
    assert!(there["MEMORY.md"].starts_with("idx elsewhere") && there["MEMORY.md"].matches(CONFLICT_MARK).count() == 2, "{there:?}");
    f.run_in(&cfg);
    assert_eq!(bodies(&dir), there, "the next start changes nothing");
}

/// A note renamed onto one that changed elsewhere: its text is in the record already, under a name that goes, or one that has another text now.
#[test]
fn a_note_renamed_onto_one_changed_elsewhere_keeps_its_text_as_a_copy() {
    for old_name_changed_too in [false, true] {
        let f = fixture();
        f.put("MEMORY.md", "idx");
        f.put("old.md", "the text");
        f.put("other.md", "v1");
        f.put("still.md", "s1");
        f.run();
        log_start(&f, &f.cfg(), CWD);
        f.change_elsewhere("other.md", Some("v2"));
        f.change_elsewhere("still.md", Some("s2"));
        if old_name_changed_too {
            f.change_elsewhere("old.md", Some("newer"));
        }
        std::fs::rename(f.dir().join("old.md"), f.dir().join("other.md")).unwrap();
        let (_config, cfg, dir) = other_account();
        f.run_in(&cfg);
        let there = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
        assert_eq!(there("other.md").as_deref(), Some("v2"));
        assert_eq!(there("old.md").as_deref(), old_name_changed_too.then_some("newer"));
        let copies = Fixture::conflict_files(&dir);
        assert_eq!(copies.len(), 1, "one copy, and none of the note that only changed elsewhere: {copies:?}, {old_name_changed_too}");
        assert_eq!(there(&copies[0]).as_deref(), Some("the text"));

        // Merged and deleted by the agent, it is not raised again by the folder that still holds the text.
        std::fs::remove_file(dir.join(&copies[0])).unwrap();
        for _ in 0..2 {
            f.run_in(&cfg);
        }
        assert_eq!(Fixture::conflict_files(&dir), Vec::<String>::new());
    }
}

/// The record takes no file over the cap from any folder: it is left where it is, and holds no deletion back.
#[test]
fn a_file_over_the_size_cap_in_the_old_folder_holds_no_deletion_back() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("old.md", "the text");
    f.run();
    std::fs::remove_file(f.dir().join("old.md")).unwrap();
    let big = f.dir().join("big.md");
    std::fs::File::create(&big).unwrap().set_len(record::MAX_BODY_BYTES as u64 + 1).unwrap();
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert!(!dir.join("old.md").exists() && f.head_body("old.md").is_none());
    assert!(big.exists() && !dir.join("big.md").exists());
    let shas = record::version_shas(&f.fs, UID).unwrap();
    assert!(shas.values().flatten().any(|s| *s == record::sha256_hex(b"the text")), "its text stays in the history");
}

#[test]
fn a_note_deleted_during_a_run_goes_from_a_folder_that_already_held_it() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "v1");
    f.put("mine.md", "v1");
    f.run();
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    put_in(&dir, "mine.md", "changed in the other folder");
    for name in ["notes.md", "mine.md"] {
        std::fs::remove_file(f.dir().join(name)).unwrap();
    }
    f.run_in(&cfg);
    assert!(!dir.join("notes.md").exists());
    let kept = std::fs::read_to_string(dir.join("mine.md")).ok();
    assert_eq!(kept.as_deref(), Some("changed in the other folder"), "a file changed since is never removed");
}

#[test]
fn a_folder_that_was_emptied_or_removed_deletes_nothing_in_the_next_one() {
    for remove_the_folder in [false, true] {
        let f = fixture();
        f.put("MEMORY.md", "idx");
        f.put("notes.md", "v1");
        f.run();
        std::fs::remove_dir_all(f.dir()).unwrap();
        if !remove_the_folder {
            f.put("unrelated.md", "not one of the files written there");
        }
        let (_config, cfg, dir) = other_account();
        f.run_in(&cfg);
        assert_eq!(std::fs::read_to_string(dir.join("notes.md")).ok().as_deref(), Some("v1"));
        assert_eq!(f.head_body("notes.md").as_deref(), Some("v1"));
    }
}

/// The folder missed a change made elsewhere: what it deleted is not what the record holds now.
#[test]
fn a_note_changed_elsewhere_since_survives_its_deletion_in_the_old_folder() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "v1");
    f.run();
    f.change_elsewhere("notes.md", Some("v2"));
    std::fs::remove_file(f.dir().join("notes.md")).unwrap();
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!(std::fs::read_to_string(dir.join("notes.md")).ok().as_deref(), Some("v2"));
}

#[test]
fn a_folder_another_agent_claims_too_has_no_say_in_deletions() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "v1");
    f.run();
    let mut other = crate::backend::storage::agents::test_agent_def("other", "other", "claude", "agent", 1, "");
    other.working_directory = "/work/other".to_string();
    f.store.agent_def_insert(&mut other).unwrap();
    let deadline = Instant::now() + Duration::from_secs(10);
    crate::backend::memory::dir_claims::check_and_claim(&f.fs, &f.store, "other", &f.dir(), "/work/other", deadline).unwrap();
    std::fs::remove_file(f.dir().join("notes.md")).unwrap();
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!(std::fs::read_to_string(dir.join("notes.md")).ok().as_deref(), Some("v1"));
}

/// Claimed, but no spawn has reconciled it (the pass was skipped): its
/// files are not the record's yet, so nothing is captured from it.
#[test]
fn a_claimed_folder_no_spawn_has_synced_is_not_captured_from() {
    let f = fixture();
    f.put("notes.md", "v1");
    crate::backend::memory::dir_claims::check_and_claim(&f.fs, &f.store, UID, &f.dir(), CWD, Instant::now() + Duration::from_secs(10))
        .unwrap();
    assert!(crate::backend::memory::dir_claims::held_exclusively(&f.fs, UID, &f.dir()).unwrap());
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0);
    assert!(record::heads(&f.fs, UID).unwrap().files.is_empty());
}

/// A file still being written isn't captured: a torn body would become the
/// head and be projected into the agent's other folders.
#[test]
fn a_file_written_moments_ago_waits_until_it_settles() {
    let f = fixture();
    f.put("notes.md", "v1");
    f.run();
    f.put("notes.md", "half-writ");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::from_secs(60)).unwrap(), 0);
    assert_eq!(f.head_body("notes.md").as_deref(), Some("v1"));
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 1);
}

// ── Notes the record has not met yet, in the folder the agent used before ──

fn read(dir: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(dir.join(name)).ok()
}

/// A start of the agent as srv logs it: where the folders it used before are known from.
fn log_start(f: &Fixture, cfg: &str, cwd: &str) {
    let start = serde_json::from_value(serde_json::json!({
        "segment_id": "", "agent_uid": UID, "definition_id": null, "provider": "claude", "config_dir": cfg,
        "provider_session_id": null, "cwd": cwd, "channel": "test", "agentmux_version": "0", "block_id": "b",
        "zone": null, "byte_start": null, "started_at_ms": 1, "continuity_rung": "fresh", "predecessor_segment_id": null,
    }))
    .unwrap();
    crate::backend::continuity_segments::record_start(&f.fs, start).unwrap();
}

/// The folder as a build before this one left it: the agent started there while it was empty, and nothing says so but its
/// claim and its log of starts.
fn started_before_this_build(f: &Fixture, cfg: &str) {
    let deadline = Instant::now() + Duration::from_secs(10);
    crate::backend::memory::dir_claims::check_and_claim(&f.fs, &f.store, UID, &Fixture::dir_for(cfg), CWD, deadline).unwrap();
    log_start(f, cfg, CWD);
}

/// A new agent's first start finds no folder. What it then writes is recorded while it runs, as any later note is.
#[test]
fn a_new_agents_first_notes_are_recorded_while_it_runs() {
    let f = fixture();
    f.run();
    f.put("MEMORY.md", "- [a](a.md)\n");
    f.put("a.md", "the first fact");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 2);
    assert_eq!(f.head_body("a.md").as_deref(), Some("the first fact"));
}

/// The automatic move restarts the agent at once: nothing captured the notes yet.
#[test]
fn a_new_agents_first_notes_follow_a_switch_made_before_anything_recorded_them() {
    let f = fixture();
    f.run();
    log_start(&f, &f.cfg(), CWD);
    f.put("MEMORY.md", "- [a](a.md)\n");
    f.put("a.md", "the first fact");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!(read(&dir, "MEMORY.md").as_deref(), Some("- [a](a.md)\n"));
    assert_eq!(read(&dir, "a.md").as_deref(), Some("the first fact"));
    let again = f.run_in(&cfg);
    assert_eq!((again.captured, again.written, again.conflicts), (0, 0, 0), "{again:?}");
}

/// A note changed or added just before the switch, with nothing deleted there.
#[test]
fn a_change_made_just_before_the_switch_follows_with_no_deletion_beside_it() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.put("notes.md", "v1");
    f.run();
    log_start(&f, &f.cfg(), CWD);
    f.put("notes.md", "v2");
    f.put("new.md", "added");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!((read(&dir, "notes.md").as_deref(), read(&dir, "new.md").as_deref()), (Some("v2"), Some("added")));
    assert!(Fixture::conflict_files(&dir).is_empty());
}

#[test]
fn notes_left_in_an_old_accounts_folder_come_back_at_the_next_start() {
    let f = fixture();
    started_before_this_build(&f, &f.cfg());
    f.put("MEMORY.md", "- [a](a.md)\n");
    f.put("a.md", "the first fact");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!(read(&dir, "a.md").as_deref(), Some("the first fact"));
    assert_eq!(read(&dir, "MEMORY.md").as_deref(), Some("- [a](a.md)\n"));
}

/// The agent wrote notes under the new account since: those stay as they are, and the older text is kept beside them, once.
#[test]
fn notes_left_behind_never_replace_a_newer_note_of_the_same_name() {
    let f = fixture();
    started_before_this_build(&f, &f.cfg());
    f.put("MEMORY.md", "old index");
    f.put("a.md", "old a");
    f.put("only-there.md", "only there");
    let (_config, cfg, dir) = other_account();
    put_in(&dir, "MEMORY.md", "new index\n");
    put_in(&dir, "a.md", "new a");
    f.run_in(&cfg);
    f.run_in(&cfg);
    assert_eq!(read(&dir, "a.md").as_deref(), Some("new a"));
    assert_eq!(read(&dir, "only-there.md").as_deref(), Some("only there"));
    let index = read(&dir, "MEMORY.md").unwrap();
    assert!(index.starts_with("new index\n") && index.matches(CONFLICT_MARK).count() == 2, "{index}");
    let copies = Fixture::conflict_files(&dir);
    let mut texts: Vec<String> = copies.iter().filter_map(|c| read(&dir, c)).collect();
    texts.sort();
    assert_eq!(texts, ["old a", "old index"]);
    // Merged and removed by the agent: not brought back.
    for c in &copies {
        std::fs::remove_file(dir.join(c)).unwrap();
    }
    f.run_in(&cfg);
    f.run_in(&cfg);
    assert!(Fixture::conflict_files(&dir).is_empty());
    assert_eq!((f.get("a.md").as_deref(), f.get("MEMORY.md").as_deref()), (Some("old a"), Some("old index")), "the old folder is left as it is");
}

/// A note the agent deletes after it came back stays deleted, though the old folder still holds it.
#[test]
fn a_note_that_came_back_and_was_deleted_since_stays_deleted() {
    let f = fixture();
    started_before_this_build(&f, &f.cfg());
    f.put("MEMORY.md", "idx");
    f.put("a.md", "old a");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    std::fs::remove_file(dir.join("a.md")).unwrap();
    f.run_in(&cfg);
    f.run_in(&cfg);
    assert_eq!((read(&dir, "a.md"), f.head_body("a.md")), (None, None));
}

/// A folder that isn't the agent's alone gives nothing: one another agent uses, one keyed by a whole repository, or one it
/// never claimed.
#[test]
fn a_folder_that_is_not_the_agents_own_gives_no_notes() {
    // Another agent uses it too.
    let f = fixture();
    started_before_this_build(&f, &f.cfg());
    f.put("a.md", "whose is it");
    let deadline = Instant::now() + Duration::from_secs(10);
    crate::backend::memory::dir_claims::check_and_claim(&f.fs, &f.store, "other", &f.dir(), "/work/other", deadline).unwrap();
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!((read(&dir, "a.md"), f.head_body("a.md")), (None, None));
    drop(f);

    // Never claimed by this agent.
    let f = fixture();
    log_start(&f, &f.cfg(), CWD);
    f.put("a.md", "whose is it");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!((read(&dir, "a.md"), f.head_body("a.md")), (None, None));
    drop(f);

    // A person's home folder: whatever ran there without AgentMux wrote to it too.
    let f = fixture();
    let home = agentmux_common::home::dir().unwrap().to_string_lossy().into_owned();
    let of_home = crate::backend::memory::native_files::memory_dir_for_cwd(&f.cfg(), &home);
    crate::backend::memory::dir_claims::check_and_claim(&f.fs, &f.store, UID, &of_home, &home, deadline).unwrap();
    log_start(&f, &f.cfg(), &home);
    put_in(&of_home, "a.md", "the person's own");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    assert_eq!((read(&dir, "a.md"), f.head_body("a.md")), (None, None));
}

/// An old folder that can't be listed doesn't keep the agent's memory from the folder it starts in.
#[cfg(unix)]
#[test]
fn an_old_folder_that_cannot_be_listed_is_passed_over() {
    use std::os::unix::fs::PermissionsExt;
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.run();
    let set = |mode| std::fs::set_permissions(f.dir(), std::fs::Permissions::from_mode(mode)).unwrap();
    set(0o000);
    // Root reads it anyway.
    let unlisted = std::fs::read_dir(f.dir()).is_err();
    let (_config, cfg, dir) = other_account();
    let r = f.run_in(&cfg);
    set(0o755);
    if unlisted {
        assert_eq!((r.skipped, read(&dir, "MEMORY.md").as_deref()), (None, Some("idx")));
    }
}

/// A folder the agent had to itself, and that is no longer its alone since: what is written there now may be somebody else's.
/// The agent has moved to another working directory.
#[test]
fn a_folder_met_before_gives_nothing_once_it_is_no_longer_the_agents_alone() {
    let taken = |since: &dyn Fn(&Fixture)| {
        let f = fixture();
        f.put("MEMORY.md", "idx");
        f.put("gone.md", "v1");
        f.run();
        log_start(&f, &f.cfg(), CWD);
        since(&f);
        f.put("a.md", "whose is it");
        std::fs::remove_file(f.dir().join("gone.md")).unwrap();
        let (_config, cfg, _) = other_account();
        let r = f.run_at(&cfg, "/work/moved");
        assert_eq!(r.skipped, None);
        let dir = crate::backend::memory::native_files::memory_dir_for_cwd(&cfg, "/work/moved");
        (read(&dir, "MEMORY.md"), read(&dir, "a.md"), read(&dir, "gone.md"))
    };
    let own = Some("idx".to_string());
    assert_eq!(taken(&|_| {}), (own.clone(), Some("whose is it".into()), None), "while it is its alone");
    let nothing = (own, None, Some("v1".to_string()));
    // Another agent works inside that directory, and hasn't started yet, so it has no claim.
    let another = |f: &Fixture| {
        let mut other = crate::backend::storage::agents::test_agent_def("other", "other", "claude", "agent", 1, "");
        other.working_directory = format!("{CWD}/sub");
        f.store.agent_def_insert(&mut other).unwrap();
    };
    assert_eq!(taken(&another), nothing, "another agent's working directory");
    // A settings file moves the account's memory folder.
    let settings = |f: &Fixture| std::fs::write(f.config.path().join("settings.json"), r#"{"autoMemoryDirectory": "/elsewhere"}"#).unwrap();
    assert_eq!(taken(&settings), nothing, "the memory folder is set elsewhere");
}

/// The folder's repository has linked worktrees since: whoever works in one of them writes to the same folder.
#[test]
fn a_folder_met_before_gives_nothing_once_its_repository_has_worktrees() {
    let f = fixture();
    let repo = tempfile::tempdir().unwrap();
    let cwd = repo.path().canonicalize().unwrap().display().to_string();
    std::fs::create_dir_all(repo.path().join(".git")).unwrap();
    let of = |cfg: &str| crate::backend::memory::native_files::memory_dir_for_cwd(cfg, &cwd);
    put_in(&of(&f.cfg()), "MEMORY.md", "idx");
    assert_eq!(f.run_at(&f.cfg(), &cwd).adopted, 1);
    log_start(&f, &f.cfg(), &cwd);
    std::fs::create_dir_all(repo.path().join(".git/worktrees/side")).unwrap();
    assert!(crate::backend::claude_layout::has_linked_worktrees(repo.path()), "the repository has a linked worktree");
    put_in(&of(&f.cfg()), "a.md", "whose is it");
    f.run();
    assert_eq!((f.head_body("MEMORY.md").as_deref(), f.head_body("a.md")), (Some("idx"), None));
}

/// Another agent's record holds the text already: held for the adoption list, as at any first sighting.
#[test]
fn a_note_left_behind_that_another_agents_record_has_is_not_taken() {
    let f = fixture();
    put_in_other_record(&f, "another agent's fact");
    started_before_this_build(&f, &f.cfg());
    f.put("copied.md", "another agent's fact");
    f.put("mine.md", "mine");
    let (_config, cfg, dir) = other_account();
    f.run_in(&cfg);
    f.run_in(&cfg);
    assert_eq!((read(&dir, "copied.md"), read(&dir, "mine.md").as_deref()), (None, Some("mine")));
}

// ── First sighting: content another agent's record already holds ───────

fn put_in_other_record(f: &Fixture, body: &str) {
    put_in_record_of(f, "agent-other", "their.md", body);
}

fn put_in_record_of(f: &Fixture, uid: &str, file: &str, body: &str) {
    record::append_version(
        &f.fs,
        uid,
        NewVersion {
            file,
            body: Some(body.as_bytes()),
            expected_parent: None,
            merged_parent: None,
            conflicts_with: None,
            source: "agent",
            source_detail: "",
            project_to: None,
        },
    )
    .unwrap();
}

/// Spec §2.1.2: a file whose content another agent's record holds is not
/// adopted — held for the adoption list, and left alone by later passes and
/// by capture while running, until it changes.
#[test]
fn first_sighting_holds_content_another_agents_record_has() {
    let f = fixture();
    put_in_other_record(&f, "another agent's fact");
    f.put("MEMORY.md", "idx");
    f.put("copied.md", "another agent's fact");
    let r = f.run();
    assert_eq!((r.adopted, r.held), (1, 1), "{r:?}");
    assert!(f.head_body("copied.md").is_none());
    let again = f.run();
    assert_eq!((again.captured, again.adopted), (0, 0), "{again:?}");
    assert_eq!(capture_while_running(&f.fs, UID, &f.dir(), Duration::ZERO).unwrap(), 0);
    assert!(f.head_body("copied.md").is_none());
    assert_eq!(f.get("copied.md").as_deref(), Some("another agent's fact"), "left in place");
    // Once this agent changes it, it is its own.
    f.put("copied.md", "rewritten by this agent");
    assert_eq!(f.run().captured, 1);
    assert_eq!(f.head_body("copied.md").as_deref(), Some("rewritten by this agent"));
}

/// A baseline cut short by the budget: its rest is captured by the next
/// pass as new files, never the held one.
#[test]
fn a_baseline_cut_short_never_takes_the_held_file_later() {
    let f = fixture();
    put_in_other_record(&f, "another agent's fact");
    f.put("MEMORY.md", "idx");
    f.put("a.md", "mine");
    f.put("copied.md", "another agent's fact");
    let r = f.run_files(1);
    assert!(r.deferred, "{r:?}");
    f.run();
    assert!(f.head_body("a.md").is_some());
    assert!(f.head_body("copied.md").is_none());
}

#[test]
fn the_agents_own_record_is_not_another_agents() {
    let f = fixture();
    f.put("MEMORY.md", "idx");
    f.run();
    let sha = record::sha256_hex(b"idx");
    assert!(record::held_by_other_records(&f.fs, UID, &[sha]).unwrap().is_empty());
}

// ── AgentMux's own writes (MemoryWrite, Memory, revert, import) ─────────

/// Recorded with its source, so the next spawn doesn't take it for the
/// provider's; a new file too.
#[test]
fn an_agentmux_write_is_recorded_as_itself_and_the_next_spawn_is_quiet() {
    let f = fixture();
    f.put("notes.md", "v1");
    f.run();
    let dir = f.dir();
    assert!(record_agentmux_write_in(&f.fs, UID, &dir, "notes.md", b"v2 from Memory", "armory-ui", "").unwrap());
    f.put("notes.md", "v2 from Memory");
    assert!(record_agentmux_write_in(&f.fs, UID, &dir, "new.md", b"via MemoryWrite", "agent", "").unwrap());
    f.put("new.md", "via MemoryWrite");
    let h = record::history(&f.fs, UID, "notes.md").unwrap();
    assert_eq!(h.last().unwrap().source, "armory-ui");
    let r = f.run();
    assert_eq!((r.captured, r.written, r.conflicts), (0, 0, 0), "{r:?}");
}

/// The record changed the file elsewhere since this folder was given it:
/// the write isn't recorded over that; the next spawn keeps both.
#[test]
fn an_agentmux_write_over_a_change_from_elsewhere_is_left_to_reconcile() {
    let f = fixture();
    f.put("notes.md", "v1");
    f.run();
    f.change_elsewhere("notes.md", Some("from another account"));
    assert!(!record_agentmux_write_in(&f.fs, UID, &f.dir(), "notes.md", b"edited here", "armory-ui", "").unwrap());
    f.put("notes.md", "edited here");
    assert_eq!(f.head_body("notes.md").as_deref(), Some("from another account"));
    assert_eq!(f.run().conflicts, 1);
}

/// Only into the agent's own folder: not one it doesn't claim alone, and
/// not a file the record has but never gave this folder.
#[test]
fn an_agentmux_write_outside_the_agents_own_folder_is_not_recorded() {
    let f = fixture();
    let elsewhere = tempfile::tempdir().unwrap();
    assert!(!record_agentmux_write_in(&f.fs, UID, elsewhere.path(), "x.md", b"x", "agent", "").unwrap());
    f.put("MEMORY.md", "idx");
    f.run();
    f.change_elsewhere("only-elsewhere.md", Some("never projected here"));
    assert!(!record_agentmux_write_in(&f.fs, UID, &f.dir(), "only-elsewhere.md", b"y", "agent", "").unwrap());
}

/// A conflict file gets its index line once: a line someone removes, while
/// keeping the file, stays removed.
#[test]
fn a_removed_conflict_index_line_is_not_added_back() {
    let f = fixture();
    f.put("MEMORY.md", "# Memory\n");
    f.put("notes.md", "v1");
    f.run();
    f.change_elsewhere("notes.md", Some("theirs"));
    f.put("notes.md", "mine");
    assert_eq!(f.run().conflicts, 1);
    assert!(f.get("MEMORY.md").unwrap().contains("__conflict_"));
    f.put("MEMORY.md", "# Memory\n(the conflict line, removed on purpose)\n");
    f.run();
    f.run();
    let idx = f.get("MEMORY.md").unwrap();
    assert!(!idx.contains("__conflict_"), "{idx}");
    assert_eq!(f.head_body("MEMORY.md").as_deref(), Some("# Memory\n(the conflict line, removed on purpose)\n"));
}

#[test]
fn a_conflict_on_a_conflict_copy_is_named_after_the_original() {
    assert_eq!(conflict_file_name("notes__conflict_aaaaaaaa.md", "v_bbbbbbbbcccc"), "notes__conflict_bbbbbbbb.md");
    assert_eq!(conflict_file_name("notes.md", "v_bbbbbbbbcccc"), "notes__conflict_bbbbbbbb.md");
}

/// The pass reads the log once for version hashes, and still finds a
/// version appended after that (by an earlier file in the same pass).
#[test]
fn the_hash_cache_finds_versions_appended_during_the_pass() {
    let f = fixture();
    f.put("a.md", "one");
    f.run();
    let mut shas = ShaCache::default();
    let a = record::heads(&f.fs, UID).unwrap().files["a.md"].clone();
    assert_eq!(shas.sha_of(&f.fs, UID, &a.version).unwrap(), a.sha256);
    f.change_elsewhere("a.md", Some("two"));
    let b = record::heads(&f.fs, UID).unwrap().files["a.md"].clone();
    assert_eq!(shas.sha_of(&f.fs, UID, &b.version).unwrap().as_deref(), Some(record::sha256_hex(b"two").as_str()));
    assert_eq!(shas.sha_of(&f.fs, UID, "v_nonexistent").unwrap(), None);
}

/// Timing only (`--ignored`): a pass over a long-lived record — 20 files,
/// 3,000 log versions.
#[test]
#[ignore]
fn timing_a_pass_over_a_long_record() {
    let f = fixture();
    for i in 0..20 {
        f.put(&format!("f{i}.md"), "v0");
    }
    f.run();
    for n in 1..150 {
        for i in 0..20 {
            f.change_elsewhere(&format!("f{i}.md"), Some(&format!("v{n}")));
        }
    }
    for i in 0..20 {
        f.put(&format!("f{i}.md"), "local change");
    }
    let t = Instant::now();
    let r = f.run();
    eprintln!("TIMING pass over 3000 versions: {:?} ({r:?})", t.elapsed());
}

// ── A new account's folder is never left without the notes ─────────────

/// An agent with many notes started under a new account with none of them: the pass was out of time before it wrote one.
#[test]
fn a_new_account_folder_is_filled_though_the_budget_is_spent() {
    let f = fixture();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    f.run();
    let new_config = tempfile::tempdir().unwrap();
    let cfg = new_config.path().display().to_string();
    let r = reconcile_before_spawn(
        &f.fs,
        &f.store,
        &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) },
        Duration::ZERO,
    );
    assert!(!r.deferred, "{r:?}");
    assert_eq!(r.written, 2, "{r:?}");
    assert_eq!(std::fs::read_to_string(Fixture::dir_for(&cfg).join("topic.md")).unwrap(), "fact");
}

/// A folder AgentMux leaves alone, because others work in it too, is brought to a new account's copy of it at the agent's
/// first start there. What the agent removes from that copy later stays removed.
#[test]
fn a_shared_folder_comes_along_to_a_new_account() {
    let f = fixture();
    let mut other = crate::backend::storage::agents::test_agent_def("other", "other", "claude", "agent", 1, "");
    other.working_directory = format!("{CWD}/sub");
    f.store.agent_def_insert(&mut other).unwrap();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    log_start(&f, &f.cfg(), CWD);

    let new_config = tempfile::tempdir().unwrap();
    let cfg = new_config.path().display().to_string();
    let r = f.run_in(&cfg);
    assert_eq!((r.skipped, r.written), (Some("shared directory"), 2), "{r:?}");
    let new = Fixture::dir_for(&cfg);
    assert_eq!(std::fs::read_to_string(new.join("MEMORY.md")).unwrap(), "index");
    assert_eq!(std::fs::read_to_string(new.join("topic.md")).unwrap(), "fact");

    log_start(&f, &cfg, CWD);
    std::fs::remove_file(new.join("MEMORY.md")).unwrap();
    std::fs::remove_file(new.join("topic.md")).unwrap();
    assert_eq!(f.run_in(&cfg).written, 0, "not brought a second time");
    assert!(!new.join("topic.md").exists());
}

/// A copy that stopped halfway (AgentMux stopped, a full disk) is finished at the next start, though a start is logged
/// there, and what was left of it is removed.
#[test]
fn a_copy_cut_off_halfway_is_finished_at_the_next_start() {
    let f = fixture();
    let mut other = crate::backend::storage::agents::test_agent_def("other", "other", "claude", "agent", 1, "");
    other.working_directory = format!("{CWD}/sub");
    f.store.agent_def_insert(&mut other).unwrap();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    log_start(&f, &f.cfg(), CWD);

    let new_config = tempfile::tempdir().unwrap();
    let cfg = new_config.path().display().to_string();
    let new = Fixture::dir_for(&cfg);
    let cut_off = beside_cut(&new, "incoming", UID);
    put_in(&cut_off, "MEMORY.md", "ind");
    log_start(&f, &cfg, CWD);

    let r = f.run_in(&cfg);
    assert_eq!(r.written, 2, "{r:?}");
    assert_eq!(std::fs::read_to_string(new.join("MEMORY.md")).unwrap(), "index");
    assert_eq!(std::fs::read_to_string(new.join("topic.md")).unwrap(), "fact");
    assert!(!cut_off.exists());
}

/// A start made under the reactive handler's lock keeps its budget, since a longer one holds up every delivery, and still
/// gets the index before the rest.
#[test]
fn a_start_that_may_not_wait_gets_the_index_and_no_longer_budget() {
    let f = fixture();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    f.run();
    let new_config = tempfile::tempdir().unwrap();
    let cfg = new_config.path().display().to_string();
    let r = run(
        &f.fs,
        &f.store,
        &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) },
        Budget { deadline: Instant::now(), files_left: None, pass: Pass::Locked },
    );
    assert!(r.deferred, "{r:?}");
    assert_eq!(std::fs::read_to_string(Fixture::dir_for(&cfg).join("MEMORY.md")).unwrap(), "index");
    assert!(!Fixture::dir_for(&cfg).join("topic.md").exists());
}

/// A pass that ran out of time before it knew the folder was shared leaves the copy to the next, though a start is
/// logged there by then.
#[test]
fn a_shared_folder_given_up_on_is_brought_by_the_next_pass() {
    let f = fixture();
    let mut other = crate::backend::storage::agents::test_agent_def("other", "other", "claude", "agent", 1, "");
    other.working_directory = format!("{CWD}/sub");
    f.store.agent_def_insert(&mut other).unwrap();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    log_start(&f, &f.cfg(), CWD);

    let new_config = tempfile::tempdir().unwrap();
    let cfg = new_config.path().display().to_string();
    let r = run(
        &f.fs,
        &f.store,
        &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) },
        Budget { deadline: Instant::now(), files_left: None, pass: Pass::Locked },
    );
    assert_eq!(r.written, 0, "{r:?}");
    log_start(&f, &cfg, CWD);

    assert_eq!(f.run_in(&cfg).written, 2);
    assert_eq!(std::fs::read_to_string(Fixture::dir_for(&cfg).join("topic.md")).unwrap(), "fact");
}

/// A folder another agent works in too, with two notes, and the agent's start in it logged.
fn shared_folder_used(f: &Fixture) {
    let mut other = crate::backend::storage::agents::test_agent_def("other", "other", "claude", "agent", 1, "");
    other.working_directory = format!("{CWD}/sub");
    f.store.agent_def_insert(&mut other).unwrap();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    log_start(f, &f.cfg(), CWD);
}

/// What `uid` left beside `dir` when it was cut off.
fn beside_cut(dir: &Path, stage: &str, uid: &str) -> PathBuf {
    dir.with_file_name(format!("memory.agentmux-{stage}-{}-cut", earlier::owner_tag(uid)))
}

/// A shared folder under a new account, where the start could not wait: the old folder holds two notes, and the locked
/// pass has only marked the new one. Returns the new account's config dir and its folder.
fn shared_folder_marked(f: &Fixture) -> (tempfile::TempDir, String, PathBuf) {
    shared_folder_used(f);

    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let r = run(
        &f.fs,
        &f.store,
        &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) },
        Budget { deadline: Instant::now() + Duration::from_secs(10), files_left: None, pass: Pass::Locked },
    );
    assert_eq!(r.written, 0, "nothing is copied under the lock: {r:?}");
    log_start(f, &cfg, CWD);
    let new = Fixture::dir_for(&cfg);
    (config, cfg, new)
}

/// The agent wrote before the copy was made: the rest still comes, and nothing it wrote is replaced.
#[test]
fn a_note_written_before_the_copy_does_not_stop_the_rest() {
    let f = fixture();
    let (_config, cfg, new) = shared_folder_marked(&f);
    put_in(&new, "topic.md", "written since");

    assert_eq!(f.run_in(&cfg).written, 1);
    assert_eq!(std::fs::read_to_string(new.join("MEMORY.md")).unwrap(), "index");
    assert_eq!(std::fs::read_to_string(new.join("topic.md")).unwrap(), "written since");
    let kept = Fixture::conflict_files(&new);
    assert_eq!(kept.iter().map(|n| read(&new, n)).collect::<Vec<_>>(), [Some("fact".to_string())], "{kept:?}");
    assert_eq!(f.run_in(&cfg).written, 0);
}

/// A copy cut off while it was handed over holds only what was not: a note handed over and removed stays removed.
#[test]
fn finishing_a_handover_does_not_bring_back_a_removed_note() {
    let f = fixture();
    let (_config, cfg, new) = shared_folder_marked(&f);
    put_in(&new, "MEMORY.md", "index");
    put_in(&beside_cut(&new, "ready", UID), "later.md", "not yet handed over");

    assert_eq!(f.run_in(&cfg).written, 1);
    assert_eq!(std::fs::read_to_string(new.join("later.md")).unwrap(), "not yet handed over");
    assert!(!new.join("topic.md").exists(), "handed over before, then removed");
}

/// An old folder that can't be read for a moment is not one without notes: the copy stays due.
#[test]
fn an_old_folder_that_cannot_be_read_keeps_the_copy_due() {
    let f = fixture();
    shared_folder_used(&f);
    let old = Fixture::dir_for(&f.cfg());
    let aside = old.with_file_name("aside");
    std::fs::rename(&old, &aside).unwrap();
    std::fs::write(&old, "not a folder").unwrap();

    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    assert_eq!(f.run_in(&cfg).written, 0);
    log_start(&f, &cfg, CWD);

    std::fs::remove_file(&old).unwrap();
    std::fs::rename(&aside, &old).unwrap();
    assert_eq!(f.run_in(&cfg).written, 2);
}

/// Another agent of the folder can have a copy of its own beside it, from another folder: it is neither taken nor removed.
#[test]
fn another_agents_copy_beside_the_folder_is_left_alone() {
    let f = fixture();
    let (_config, cfg, new) = shared_folder_marked(&f);
    let theirs = beside_cut(&new, "ready", "another-agent");
    put_in(&theirs, "theirs.md", "another agent's note");

    assert_eq!(f.run_in(&cfg).written, 2);
    assert!(theirs.join("theirs.md").exists());
    assert!(!new.join("theirs.md").exists());
}

/// Another agent with the same working directory, on the same account.
fn partner_joins(f: &Fixture) {
    partner_joins_on(f, &f.cfg());
}

/// Another agent with the same working directory, on the account of `cfg`.
fn partner_joins_on(f: &Fixture, cfg: &str) {
    let mut other = crate::backend::storage::agents::test_agent_def("other", "other", "claude", "agent", 1, "");
    other.working_directory = CWD.to_string();
    f.store.agent_def_insert(&mut other).unwrap();
    f.store
        .agent_content_set(&crate::backend::storage::AgentContent {
            agent_id: "other".into(),
            content_type: "env".into(),
            content: format!("CLAUDE_CONFIG_DIR={cfg}\n"),
            updated_at: 0,
        })
        .unwrap();
}

/// An agent with two notes in a folder it shares.
fn shares_with_one_that_stays(f: &Fixture) {
    partner_joins(f);
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    assert_eq!(f.run().skipped, Some("shared directory"));
    log_start(f, &f.cfg(), CWD);
}

/// Moved to another account while the other stays: the agent is alone in the new folder, and its record never had the
/// shared notes.
#[test]
fn an_agent_moved_alone_out_of_a_shared_folder_takes_its_notes_along() {
    let f = fixture();
    shares_with_one_that_stays(&f);
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let new = Fixture::dir_for(&cfg);

    let r = f.run_in(&cfg);
    assert_eq!((r.skipped, r.written), (None, 2), "{r:?}");
    assert_eq!(std::fs::read_to_string(new.join("topic.md")).unwrap(), "fact");
    assert_eq!(f.head_body("topic.md").as_deref(), Some("fact"), "the folder is its own now");
}

/// The same at a start that may not wait: the copy is left due, for the pass beside the start.
#[test]
fn an_agent_moved_alone_at_a_start_that_may_not_wait_is_left_a_copy_due() {
    let f = fixture();
    shares_with_one_that_stays(&f);
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let memory = SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) };

    let budget = Budget { deadline: Instant::now() + Duration::from_secs(10), files_left: None, pass: Pass::Locked };
    let r = run(&f.fs, &f.store, &memory, budget);
    assert_eq!((r.written, r.copy_due), (0, true), "{r:?}");
    log_start(&f, &cfg, CWD);

    assert_eq!(reconcile_beside_start(&f.fs, &f.store, &memory).written, 2);
    assert_eq!(std::fs::read_to_string(Fixture::dir_for(&cfg).join("topic.md")).unwrap(), "fact");
}

/// Whatever keeps the pass from copying, the copy stays due: here another pass of the agent's is running.
#[test]
fn a_copy_stays_due_when_the_pass_does_not_get_to_it() {
    let f = fixture();
    shares_with_one_that_stays(&f);
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let lease = take_pass_lease(&f.fs, UID, Instant::now() + Duration::from_secs(10)).unwrap().unwrap();
    assert_eq!(f.run_in(&cfg).skipped, Some("another pass running"));
    log_start(&f, &cfg, CWD);
    release_pass_lease(&f.fs, UID, &lease);

    assert_eq!(f.run_in(&cfg).written, 2);
}

/// Another agent has the working directory, but the folder the agent left was its own: nothing is to be copied, so a
/// start that may not wait fills the new folder from the record.
#[test]
fn a_locked_start_writes_the_record_when_the_folder_left_was_the_agents_own() {
    let f = fixture();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "fact");
    f.run();
    log_start(&f, &f.cfg(), CWD);
    let elsewhere = tempfile::tempdir().unwrap();
    partner_joins_on(&f, &elsewhere.path().display().to_string());
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let memory = SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) };

    let budget = Budget { deadline: Instant::now() + Duration::from_secs(10), files_left: None, pass: Pass::Locked };
    let r = run(&f.fs, &f.store, &memory, budget);
    assert_eq!(r.written, 2, "{r:?}");
    assert_eq!(read(&Fixture::dir_for(&cfg), "topic.md").as_deref(), Some("fact"));
}

/// A copy that fails keeps its names for itself; the record's other notes are written.
#[test]
fn a_failed_copy_leaves_its_names_unwritten_and_the_record_gives_the_rest() {
    let f = fixture();
    f.put("topic.md", "older");
    f.put("own.md", "recorded");
    f.run();
    partner_joins(&f);
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let new = Fixture::dir_for(&cfg);
    let ready = beside_cut(&new, "ready", UID);
    put_in(&ready, "topic.md", "newer");
    // The handover fails on a folder among the notes.
    std::fs::create_dir(ready.join("not-a-note")).unwrap();

    f.run_in(&cfg);
    assert_eq!(read(&new, "own.md").as_deref(), Some("recorded"));
    assert_eq!(read(&new, "topic.md"), None, "left to the copy");

    std::fs::remove_dir(ready.join("not-a-note")).unwrap();
    f.run_in(&cfg);
    assert_eq!(read(&new, "topic.md").as_deref(), Some("newer"));
}

/// The record can hold older texts of shared notes, from before the folder was shared. A start that may not wait writes
/// none of them where the newer ones are to go.
#[test]
fn older_texts_in_the_record_do_not_take_the_place_of_the_shared_ones() {
    let f = fixture();
    f.put("MEMORY.md", "index");
    f.put("topic.md", "older");
    f.run();
    log_start(&f, &f.cfg(), CWD);
    partner_joins(&f);
    f.put("topic.md", "newer");
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let memory = SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) };

    let budget = Budget { deadline: Instant::now() + Duration::from_secs(10), files_left: None, pass: Pass::Locked };
    run(&f.fs, &f.store, &memory, budget);
    log_start(&f, &cfg, CWD);
    reconcile_beside_start(&f.fs, &f.store, &memory);

    assert_eq!(read(&Fixture::dir_for(&cfg), "topic.md").as_deref(), Some("newer"));
}

/// Two agents of a folder move alone to two accounts. The second's copied notes are its own though the first has
/// recorded them, so they follow it at its next move.
#[test]
fn copied_shared_notes_follow_the_next_move_though_the_other_agent_has_recorded_them() {
    let f = fixture();
    shares_with_one_that_stays(&f);
    put_in_record_of(&f, "other", "MEMORY.md", "index");
    put_in_record_of(&f, "other", "topic.md", "fact");
    let first = tempfile::tempdir().unwrap();
    let cfg = first.path().display().to_string();
    assert_eq!(f.run_in(&cfg).held, 0);
    log_start(&f, &cfg, CWD);

    let second = tempfile::tempdir().unwrap();
    let next = second.path().display().to_string();
    f.run_in(&next);
    let dir = Fixture::dir_for(&next);
    assert_eq!((read(&dir, "MEMORY.md"), read(&dir, "topic.md")), (Some("index".into()), Some("fact".into())));
}

/// The same when the pass was cut off with the copy filled and nothing of it recorded yet.
#[test]
fn a_filled_copy_found_after_a_crash_is_the_agents_own() {
    let f = fixture();
    shares_with_one_that_stays(&f);
    put_in_record_of(&f, "other", "topic.md", "fact");
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    put_in(&beside_cut(&Fixture::dir_for(&cfg), "ready", UID), "topic.md", "fact");

    assert_eq!(f.run_in(&cfg).held, 0);
    assert_eq!(f.head_body("topic.md").as_deref(), Some("fact"));
}

/// A note that was in the new folder already was not copied: another agent's record has it, so it stays on hold, also
/// with an unproven row of this agent's history holding the same text.
#[test]
fn a_note_already_in_the_folder_stays_on_hold_beside_the_copied_ones() {
    let f = fixture();
    shares_with_one_that_stays(&f);
    put_in_record_of(&f, "other", "topic.md", "fact");
    put_in_record_of(&f, "other", "theirs.md", "another agent's fact");
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let history = config.path().join("channel.db");
    Store::open(&history)
        .unwrap()
        .agent_native_memory_version_insert(UID, "private.md", "another agent's fact", "agent_inferred", "", "")
        .unwrap();
    let stores = [history];
    let memory = SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&stores) };
    let budget = Budget { deadline: Instant::now() + Duration::from_secs(10), files_left: None, pass: Pass::Locked };
    run(&f.fs, &f.store, &memory, budget);
    put_in(&Fixture::dir_for(&cfg), "private.md", "another agent's fact");
    log_start(&f, &cfg, CWD);
    reconcile_beside_start(&f.fs, &f.store, &memory);

    assert_eq!(f.head_body("private.md"), None);
    assert_eq!(f.head_body("topic.md").as_deref(), Some("fact"));
}

/// The index written first can be older than the one in the folder used before. The agent's edit of it in between and
/// the newer text there are both kept.
#[test]
fn an_edit_of_the_index_written_first_loses_no_text() {
    let f = fixture();
    f.put("MEMORY.md", "- first\n");
    f.run();
    log_start(&f, &f.cfg(), CWD);
    f.put("MEMORY.md", "- first\n- from the old folder\n");
    let config = tempfile::tempdir().unwrap();
    let cfg = config.path().display().to_string();
    let new = Fixture::dir_for(&cfg);
    run(
        &f.fs,
        &f.store,
        &SpawnMemory { uid: UID, provider: "claude", config_dir: Some(&cfg), cwd: CWD, overridden: false, history_stores: Some(&[]) },
        Budget { deadline: Instant::now(), files_left: None, pass: Pass::Locked },
    );
    assert_eq!(std::fs::read_to_string(new.join("MEMORY.md")).unwrap(), "- first\n");
    put_in(&new, "MEMORY.md", "- first\n- from the new folder\n");

    f.run_in(&cfg);
    let all: String = std::fs::read_dir(&new).unwrap().flatten().map(|e| std::fs::read_to_string(e.path()).unwrap()).collect();
    assert!(all.contains("- from the old folder"), "{all}");
    assert!(all.contains("- from the new folder"), "{all}");
}
