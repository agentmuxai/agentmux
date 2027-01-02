// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the agent left in the folders it used before, recorded before the folder it starts in is filled: a start under
//! another account or working directory would otherwise miss a note, or write a deleted one back.
//!
//! Two kinds of folder:
//! - One a pass has reconciled ([`record::mark_met`]). What it holds that the record doesn't is what the agent wrote there.
//! - One no pass has met. A build before `mark_met` left no trace of a start in an empty folder, so a new agent's first
//!   notes stayed behind at its first switch. The agent's log of starts names such a folder; it is taken in once, as at a
//!   first sighting.
//!
//! Only a folder that is still the agent's alone ([`Used::is_own`]), and nothing is written to any of them (a shared
//! folder is never recorded; [`bring_shared_folder`] only copies it forward). A note of a name the record already has
//! never replaces that one: its text is kept beside it, as a conflict copy. A folder that can't be listed is passed over:
//! it must not keep the agent's memory from the folder it starts in.

use std::collections::HashSet;

use super::*;

/// Record what the agent's other folders hold that the record doesn't, and what it deleted there. Out of time, the pass
/// leaves the rest to the next one. Returns how many versions were recorded.
pub(super) fn record_earlier_folders(
    fs: &FileStore,
    mstore: &Store,
    uid: &str,
    dir_id: &str,
    deadline: Instant,
    report: &mut Report,
) -> Result<usize, StoreError> {
    let recorded = |r: &Report| r.adopted + r.captured + r.conflicts;
    let before = recorded(report);
    let used = used_folders(fs, uid, deadline);
    record_changes_elsewhere(fs, mstore, uid, dir_id, &used, deadline, report)?;
    adopt_unmet(fs, mstore, uid, dir_id, &used, deadline, report)?;
    Ok(recorded(report) - before)
}

/// Copy in, at a first start in a shared folder, the notes of the folder the agent used before for that directory: under a
/// new account the CLI finds it empty. With `alone` ([`shares_working_directory`]) only a folder that was not its alone.
/// The budget does not stop it: a start is logged next. A copy cut off is taken up again. Returns how many were copied.
pub(super) fn bring_shared_folder(fs: &FileStore, mstore: &Store, uid: &str, dir: &Path, cwd: &str, alone: bool) -> Result<usize, StoreError> {
    if let Some(ready) = beside_folders(dir, READY, uid).first() {
        let brought = hand_over(fs, uid, dir, ready, alone)?;
        discard_unfinished(uid, dir);
        return Ok(brought);
    }
    let unfinished = !beside_folders(dir, INCOMING, uid).is_empty();
    let notes_here = read_disk(dir)?.unwrap_or_default();
    let deadline = Instant::now() + CATCH_UP_BUDGET;
    let used = used_folders(fs, uid, deadline);
    let id = claims::dir_id(dir);
    // Started here before, with nothing still to do: what is not here was removed, and stays so.
    if !unfinished && used.iter().any(|u| u.id == id) {
        return Ok(0);
    }
    let mut before = None;
    for folder in sources(&used, &id, cwd) {
        if alone && folder.is_own(fs, mstore, uid, deadline)? {
            break;
        }
        // An older folder is not taken in place of one that can't be read: what it holds is older.
        let files = notes_to_copy(&folder.dir)?;
        if !files.is_empty() {
            before = Some((folder, files));
            break;
        }
    }
    let Some((before, files)) = before else {
        discard_unfinished(uid, dir);
        return Ok(0);
    };
    // Notes are here though no pass of this agent's was due to bring any: another agent of the folder was here first and
    // wrote, or the folder had notes of its own. It is left as it is.
    if !unfinished && !notes_here.is_empty() {
        let differs = |(name, old): (&String, &OnDisk)| match (old, notes_here.get(name)) {
            (_, None) => true,
            (OnDisk::Body(old), Some(OnDisk::Body(new))) => old != new,
            _ => false,
        };
        let left: Vec<&String> = files.iter().filter(|f| differs(*f)).map(|(name, _)| name).collect();
        if !left.is_empty() {
            let named = &left[..left.len().min(10)];
            tracing::warn!(uid, from = %before.id, to = %id, count = left.len(), ?named, "memory reconcile: the folder already holds notes, so none were copied; these are missing or differ and stay in the folder used before");
        }
        return Ok(0);
    }
    let ready = fill(uid, dir, &files)
        .map_err(|e| StoreError::Other(format!("memory reconcile: copy from {} to {id}: {e}", before.id)))?;
    let brought = hand_over(fs, uid, dir, &ready, alone)?;
    discard_unfinished(uid, dir);
    tracing::info!(uid, from = %before.id, brought, "memory reconcile: copied a shared folder's notes to the new one");
    Ok(brought)
}

/// The folders a copy for the folder `id` can come from, the last one used first.
fn sources<'u>(used: &'u [Used], id: &'u str, cwd: &str) -> impl Iterator<Item = &'u Used> {
    let here = project_root(cwd);
    used.iter().filter(move |u| u.id != id && project_root(&u.cwd) == here)
}

/// The names [`bring_shared_folder`] has still to bring to `dir` for an agent alone in it. `None` when that can't be
/// told.
pub(super) fn names_to_come(fs: &FileStore, mstore: &Store, uid: &str, dir: &Path, cwd: &str) -> Option<HashSet<String>> {
    if let Some(ready) = beside_folders(dir, READY, uid).first() {
        return note_names(ready).ok();
    }
    let deadline = Instant::now() + RECONCILE_BUDGET;
    let used = used_folders(fs, uid, deadline);
    let id = claims::dir_id(dir);
    let mut names = HashSet::new();
    for folder in sources(&used, &id, cwd) {
        if folder.is_own(fs, mstore, uid, deadline).ok()? {
            break;
        }
        names = note_names(&folder.dir).ok()?;
        if !names.is_empty() {
            break;
        }
    }
    // Out of time, a folder may have been passed over.
    (Instant::now() <= deadline).then_some(names)
}

/// The names of the notes in `dir`, none when it is gone. No note is read: this is asked at every start.
fn note_names(dir: &Path) -> std::io::Result<HashSet<String>> {
    let entries = match std::fs::read_dir(dir) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(HashSet::new()),
        entries => entries?,
    };
    let mut names = HashSet::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let note = crate::backend::memory::native_files::validate_filename(&name).is_ok();
        if note && !std::fs::metadata(entry.path()).is_ok_and(|m| !m.is_file()) {
            names.insert(name);
        }
    }
    Ok(names)
}

/// Leave the mark of a copy still to be made, so that a later pass makes it though a start is logged here by then. Only
/// at a first start in a folder with no notes. Whether a copy is due.
pub(super) fn mark_unfinished(fs: &FileStore, uid: &str, dir: &Path) -> bool {
    if !beside_folders(dir, INCOMING, uid).is_empty() || !beside_folders(dir, READY, uid).is_empty() {
        return true;
    }
    let id = claims::dir_id(dir);
    // A folder that can't be listed is marked too: nothing is ever copied over a file.
    let holds_notes = note_names(dir).is_ok_and(|names| !names.is_empty());
    if holds_notes || used_folders(fs, uid, Instant::now() + RECONCILE_BUDGET).iter().any(|u| u.id == id) {
        return false;
    }
    let marked = std::fs::create_dir_all(beside(dir, INCOMING, uid));
    if let Err(e) = &marked {
        tracing::warn!(uid, to = %id, error = %e, "memory reconcile: could not note that the folder is still to be filled");
    }
    marked.is_ok()
}

/// Whether another agent has the agent's working directory. Their memory folder is one under each account they are both
/// on, but the agent is alone in it under an account the others haven't moved to, and its record never had what the
/// folder they shared holds.
pub(super) fn shares_working_directory(mstore: &Store, uid: &str, cwd: &str) -> Result<bool, StoreError> {
    let here = project_root(cwd);
    let agents = mstore.agent_def_list()?;
    Ok(agents.iter().any(|a| a.id != uid && !a.working_directory.trim().is_empty() && project_root(&a.working_directory) == here))
}

/// The directory whose memory folder an agent started in `cwd` uses.
fn project_root(cwd: &str) -> std::path::PathBuf {
    crate::backend::claude_layout::memory_project_root(&crate::backend::base::expand_home_dir_safe(cwd))
}

/// Remove what the agent left beside `dir`: it has nothing left to copy. Copies only, of notes that are still where they
/// came from.
pub(super) fn discard_unfinished(uid: &str, dir: &Path) {
    for folder in beside_folders(dir, INCOMING, uid).iter().chain(&beside_folders(dir, READY, uid)) {
        let _ = std::fs::remove_dir_all(folder);
    }
}

/// The notes of `dir` to copy, none when it is gone. An error when the folder, or a note within the size cap, can't be
/// read now: that is not the same as not having it.
fn notes_to_copy(dir: &Path) -> Result<BTreeMap<String, OnDisk>, StoreError> {
    let files = read_disk(dir)?.unwrap_or_default();
    let due = |name: &str| match std::fs::metadata(dir.join(name)) {
        Ok(meta) => meta.len() as usize <= record::MAX_BODY_BYTES,
        // A link to nothing is not a note.
        Err(e) => e.kind() != std::io::ErrorKind::NotFound,
    };
    if let Some((name, _)) = files.iter().find(|(name, on_disk)| matches!(on_disk, OnDisk::Unreadable) && due(name)) {
        return Err(StoreError::Other(format!("memory reconcile: copy: can't read {name} in {}", dir.display())));
    }
    Ok(files)
}

/// At the first start in `dir`, say what the folder used before holds that does not come along: only the notes at its top
/// do, not other files or folders.
pub(super) fn log_left_behind(fs: &FileStore, uid: &str, dir: &Path, deadline: Instant) {
    let id = claims::dir_id(dir);
    let used = used_folders(fs, uid, deadline);
    if used.iter().any(|u| u.id == id) {
        return;
    }
    let Some(before) = used.first() else { return };
    let Ok(entries) = std::fs::read_dir(&before.dir) else { return };
    let left: Vec<String> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let note = e.file_type().is_ok_and(|t| !t.is_dir()) && crate::backend::memory::native_files::validate_filename(&name).is_ok();
            (!note).then_some(name)
        })
        .collect();
    if !left.is_empty() {
        let named = &left[..left.len().min(10)];
        tracing::warn!(uid, from = %before.id, to = %id, count = left.len(), ?named, "memory reconcile: only notes come along; these stay in the folder used before");
    }
}

/// What marks a folder beside the one a copy is for: being filled (or only marked as due).
const INCOMING: &str = ".agentmux-incoming-";
/// What marks one that was filled whole and holds what has not been handed over yet.
const READY: &str = ".agentmux-ready-";

/// Whose a folder beside another is, as its name says it: agents of a shared folder can have come from different ones,
/// so none takes or removes another's copy.
pub(super) fn owner_tag(uid: &str) -> String {
    record::sha256_hex(uid.as_bytes())[..8].to_string()
}

/// A new folder's path beside `dir`, the agent's.
fn beside(dir: &Path, mark: &str, uid: &str) -> std::path::PathBuf {
    let mut name = dir.file_name().unwrap_or_default().to_os_string();
    name.push(format!("{mark}{}-{}", owner_tag(uid), uuid::Uuid::new_v4().simple()));
    dir.with_file_name(name)
}

/// The agent's folders beside `dir` with `mark`.
fn beside_folders(dir: &Path, mark: &str, uid: &str) -> Vec<std::path::PathBuf> {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else { return Vec::new() };
    let prefix = format!("{}{mark}{}-", name.to_string_lossy(), owner_tag(uid));
    let Ok(entries) = std::fs::read_dir(parent) else { return Vec::new() };
    entries.flatten().filter(|e| e.file_name().to_string_lossy().starts_with(&prefix)).map(|e| e.path()).collect()
}

/// Copy the notes into a folder beside `dir`, and name it ready once all are there.
fn fill(uid: &str, dir: &Path, files: &BTreeMap<String, OnDisk>) -> std::io::Result<std::path::PathBuf> {
    let staging = beside(dir, INCOMING, uid);
    std::fs::create_dir_all(&staging)?;
    for (name, on_disk) in files {
        let OnDisk::Body(body) = on_disk else { continue };
        std::fs::write(staging.join(name), body)?;
    }
    let ready = beside(dir, READY, uid);
    rename_patiently(&staging, &ready)?;
    Ok(ready)
}

/// [`move_in`], for a filled copy. What an agent alone in its folder is brought is marked in its record first: those
/// notes are its own though another's record has them, also after a pass cut off here.
fn hand_over(fs: &FileStore, uid: &str, dir: &Path, ready: &Path, alone: bool) -> Result<usize, StoreError> {
    let failed = |e: std::io::Error| StoreError::Other(format!("memory reconcile: copy: {e}"));
    if alone {
        for note in std::fs::read_dir(ready).map_err(failed)? {
            let path = note.map_err(failed)?.path();
            record::mark_brought(fs, uid, &std::fs::read(path).map_err(failed)?)?;
        }
    }
    move_in(dir, ready).map_err(failed)
}

/// Hand a filled copy over to `dir`. Into an empty or missing folder it is one rename, so another agent of the folder
/// finds all of the notes or none. Into one that holds something, note by note, never over a file that is there. What is
/// handed over leaves the copy, so a note the agent removes afterwards is not brought again.
fn move_in(dir: &Path, ready: &Path) -> std::io::Result<usize> {
    let notes: Vec<std::ffi::OsString> = std::fs::read_dir(ready)?.flatten().map(|e| e.file_name()).collect();
    if !has_notes(dir) {
        // Only an empty folder makes way.
        let _ = std::fs::remove_dir(dir);
        if !dir.exists() && rename_patiently(ready, dir).is_ok() {
            return Ok(notes.len());
        }
    }
    std::fs::create_dir_all(dir)?;
    let mut brought = 0;
    for name in notes {
        let (from, to) = (ready.join(&name), dir.join(&name));
        if publish(&from, &to)? {
            brought += 1;
        } else {
            // A note there with another text stays, and this one is kept beside it.
            let text = std::fs::read(&from)?;
            if std::fs::read(&to)? != text {
                let beside_it = conflict_file_name(&name.to_string_lossy(), &record::sha256_hex(&text));
                publish(&from, &dir.join(beside_it))?;
            }
        }
        match std::fs::remove_file(&from) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
    }
    std::fs::remove_dir(ready)?;
    Ok(brought)
}

/// Put the note `from` at `to`, whole and never over a file there. Whether it did; `from` may be gone afterwards.
fn publish(from: &Path, to: &Path) -> std::io::Result<bool> {
    match std::fs::hard_link(from, to) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Ok(false),
        // A file system without hard links: renamed into place. A rename replaces, hence the look first.
        Err(_) if !to.try_exists()? => rename_patiently(from, to).map(|()| true),
        Err(_) => Ok(false),
    }
}

/// Windows refuses a rename while a scanner still holds a file just written.
fn rename_patiently(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied && tries < 10 => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            done => return done,
        }
    }
}

/// Whether `dir` holds notes. A folder that can't be listed counts as holding some.
fn has_notes(dir: &Path) -> bool {
    note_names(dir).map_or(true, |names| !names.is_empty())
}

/// A memory folder the agent's log of starts names, and the working directory it was started in: what says whose the folder is.
struct Used {
    id: String,
    dir: std::path::PathBuf,
    cwd: String,
}

impl Used {
    /// Whether the folder is `uid`'s alone by the rules a start's own folder is held to, as things stand now: a folder it had
    /// to itself may since belong to a repository's worktrees or to another agent. Nothing is claimed.
    fn is_own(&self, fs: &FileStore, mstore: &Store, uid: &str, deadline: Instant) -> Result<bool, StoreError> {
        let root = crate::backend::claude_layout::memory_project_root(&crate::backend::base::expand_home_dir_safe(&self.cwd));
        let account = self.dir.parent().and_then(Path::parent).and_then(Path::parent).unwrap_or(&self.dir);
        Ok(!settings_override_memory_dir(account, &root) && claims::still_exclusive(fs, mstore, uid, &self.dir, &self.cwd, deadline)?)
    }
}

/// The folders the agent was started with, the last one first, each once. Cut short at `deadline`.
fn used_folders(fs: &FileStore, uid: &str, deadline: Instant) -> Vec<Used> {
    let mut asked: HashSet<(String, String)> = HashSet::new();
    let mut found: Vec<Used> = Vec::new();
    for segment in crate::backend::continuity_segments::segments(fs, uid).into_iter().rev() {
        let start = segment.start;
        let config_dir = start.config_dir.unwrap_or_default();
        if start.provider != "claude" || start.cwd.trim().is_empty() || !asked.insert((config_dir.clone(), start.cwd.clone())) {
            continue;
        }
        if Instant::now() > deadline {
            break;
        }
        let dir = crate::backend::memory::native_files::memory_dir_for_cwd(&config_dir, &start.cwd);
        let id = claims::dir_id(&dir);
        if !found.iter().any(|u| u.id == id) {
            found.push(Used { id, dir, cwd: start.cwd });
        }
    }
    found
}

/// Record what the agent wrote and deleted in its other folders since those were last in step with the record.
///
/// The folder rule for a deletion (SPEC_MEMORY_FOLLOWS_THE_AGENT_2026_09_24.md §2.1.3) holds for each: the record still
/// has the version written there, and the agent holds the folder alone. One that is gone, or holds none of its files,
/// says nothing about deletions.
///
/// What the agent wrote there comes first: a note renamed, or merged into another file, is one deletion and one write, and
/// what the note said must not end up in neither.
///
/// A folder the log of starts doesn't name can't be held to all the rules ([`Used::is_own`]): it is read only when something
/// was deleted there, on the agent's claim alone.
fn record_changes_elsewhere(
    fs: &FileStore,
    mstore: &Store,
    uid: &str,
    dir_id: &str,
    used: &[Used],
    deadline: Instant,
    report: &mut Report,
) -> Result<(), StoreError> {
    let heads = record::heads(fs, uid)?;
    let mut known = None;
    for (other_id, projected) in heads.projected.iter().filter(|(id, _)| id.as_str() != dir_id) {
        if Instant::now() > deadline {
            return Ok(());
        }
        let own = || match used.iter().find(|u| u.id == *other_id) {
            Some(u) => u.is_own(fs, mstore, uid, deadline).map(Some),
            None => Ok(None),
        };
        if let Err(e) = record_changes_in(fs, uid, &heads, other_id, projected, &own, &mut known, report) {
            tracing::warn!(uid, dir = %other_id, error = %e, "memory reconcile: a folder the agent used before was passed over");
        }
    }
    Ok(())
}

/// [`record_changes_elsewhere`], for one folder. `own`: whether it is the agent's, `None` when its starts don't say.
#[allow(clippy::too_many_arguments)]
fn record_changes_in(
    fs: &FileStore,
    uid: &str,
    heads: &Heads,
    other_id: &str,
    projected: &BTreeMap<String, String>,
    own: &dyn Fn() -> Result<Option<bool>, StoreError>,
    known: &mut Option<Texts>,
    report: &mut Report,
) -> Result<(), StoreError> {
    // A projection's key is the folder's own path ([`claims::dir_id`]).
    let other = Path::new(other_id);
    // A file that can't be looked at is neither there nor deleted.
    let there = |name: &str| other.join(name).try_exists().ok();
    let live_here = |name: &str, version: &str| heads.files.get(name).is_some_and(|h| h.sha256.is_some() && h.version == version);
    let deleted: Vec<(&String, &String)> = if projected.keys().any(|name| there(name) == Some(true)) {
        projected.iter().filter(|(name, version)| live_here(name, version) && there(name) == Some(false)).collect()
    } else {
        Vec::new()
    };
    if deleted.is_empty() && !holds_unrecorded(fs, uid, heads, other, other_id, known)? {
        return Ok(());
    }
    let may_read = match own()? {
        Some(own) => own,
        None => !deleted.is_empty() && claims::held_exclusively(fs, uid, other)?,
    };
    if !may_read {
        return Ok(());
    }
    report.captured += record_pending(fs, uid, other, other_id, Duration::ZERO, "in the folder used before")?;
    let going: Vec<&str> = deleted.iter().map(|(name, _)| name.as_str()).collect();
    if !keep_uncaptured(fs, uid, other, other_id, &going, report)? {
        return Ok(());
    }
    for (name, version) in deleted {
        let outcome = record::append_version(
            fs,
            uid,
            NewVersion {
                file: name,
                body: None,
                expected_parent: Some(version),
                merged_parent: None,
                conflicts_with: None,
                source: "provider",
                source_detail: "deleted in the folder used before",
                project_to: Some(other_id),
            },
        )?;
        if matches!(outcome, AppendOutcome::Appended(_)) {
            report.captured += 1;
        }
    }
    Ok(())
}

/// The texts each file ever had ([`record::texts_by_file`]).
type Texts = HashSet<(String, String)>;

/// Whether the agent has the text `sha` of the file `name` in an older folder without that folder: a note that stays (none of
/// `going`) has it now, `name` had it before, or a copy of it was made already, also one merged and deleted since. A text that only
/// another name had, before, is not kept: a note renamed onto one changed elsewhere would be lost.
fn is_kept(heads: &Heads, texts: &Texts, going: &[&str], name: &str, sha: &str) -> bool {
    heads.live().any(|(n, h)| h.sha256.as_deref() == Some(sha) && !going.contains(&n.as_str()))
        || texts.contains(&(name.to_string(), sha.to_string()))
        || heads.files.contains_key(&conflict_file_name(name, sha))
}

/// Whether `dir` holds a file the record has no head for, or a text that isn't kept ([`is_kept`]). `known` is the content of every
/// version, read from the log once, and only when a file differs from its head.
fn holds_unrecorded(
    fs: &FileStore,
    uid: &str,
    heads: &Heads,
    dir: &Path,
    dir_id: &str,
    known: &mut Option<Texts>,
) -> Result<bool, StoreError> {
    for (name, on_disk) in read_disk(dir)?.unwrap_or_default() {
        let OnDisk::Body(body) = on_disk else { continue };
        let sha = record::sha256_hex(&body);
        if held_here(heads, dir_id, &name) == Some(sha.as_str()) {
            continue;
        }
        let Some(head) = heads.files.get(&name) else { return Ok(true) };
        if head.sha256.as_deref() == Some(sha.as_str()) {
            continue;
        }
        // Back to an older text of its own is a change too, while the head is still what this folder was given.
        let at_head = projected_version(heads, dir_id, &name).as_deref() == Some(head.version.as_str());
        if at_head && head.sha256.is_some() {
            return Ok(true);
        }
        let known = match known {
            Some(k) => k,
            None => known.insert(record::texts_by_file(fs, uid)?),
        };
        if !is_kept(heads, known, &[], &name, &sha) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Take in, once, each folder the agent's log of starts names that no pass has met: every file the record has no head for
/// becomes one, and a text it has nowhere is kept beside the version it has. The folder last used comes first.
fn adopt_unmet(
    fs: &FileStore,
    mstore: &Store,
    uid: &str,
    dir_id: &str,
    used: &[Used],
    deadline: Instant,
    report: &mut Report,
) -> Result<(), StoreError> {
    let met = record::heads(fs, uid)?.projected;
    for folder in used.iter().filter(|u| u.id != dir_id && !met.contains_key(&u.id)) {
        if Instant::now() > deadline {
            return Ok(());
        }
        if !folder.dir.is_dir() {
            continue;
        }
        if let Err(e) = adopt_one(fs, mstore, uid, folder, deadline, report) {
            tracing::warn!(uid, dir = %folder.id, error = %e, "memory reconcile: a folder the agent used before was passed over");
        }
    }
    Ok(())
}

/// [`adopt_unmet`], for one folder. Cut short, the next start goes on with the rest: as here when nothing was taken yet, else
/// as a folder a pass has met ([`record_changes_elsewhere`]), by the same rules.
fn adopt_one(fs: &FileStore, mstore: &Store, uid: &str, folder: &Used, deadline: Instant, report: &mut Report) -> Result<(), StoreError> {
    if !folder.is_own(fs, mstore, uid, deadline)? {
        return Ok(());
    }
    let disk = read_disk(&folder.dir)?.unwrap_or_default();
    let mut all = Budget { deadline, files_left: None, pass: Pass::Start };
    adopt_baseline(fs, uid, &folder.id, &disk, "first sighting, in a folder used before", &mut all, report)?;
    if std::mem::take(&mut report.deferred) || !keep_uncaptured(fs, uid, &folder.dir, &folder.id, &[], report)? {
        return Ok(());
    }
    record::mark_met(fs, uid, &folder.id)?;
    tracing::info!(uid, dir = %folder.id, "memory reconcile: took in the notes of a folder the agent used before");
    Ok(())
}

/// Keep, as a conflict copy in the record, each file of `dir` whose text isn't kept ([`is_kept`]): one changed there and
/// elsewhere since. `going` are the notes whose deletion there is recorded next. It follows the agent and is indexed like any other conflict copy; nothing is written to `dir`. A file
/// that can't be read, or is over the size cap, follows the agent from no folder: it stays where it is. False when one
/// couldn't be recorded now.
fn keep_uncaptured(fs: &FileStore, uid: &str, dir: &Path, dir_id: &str, going: &[&str], report: &mut Report) -> Result<bool, StoreError> {
    let heads = record::heads(fs, uid)?;
    let texts = record::texts_by_file(fs, uid)?;
    let mut copied: HashSet<String> = HashSet::new();
    for (name, on_disk) in read_disk(dir)?.unwrap_or_default() {
        let OnDisk::Body(body) = on_disk else { continue };
        let sha = record::sha256_hex(&body);
        if copied.contains(&sha) || is_kept(&heads, &texts, going, &name, &sha) || held_here(&heads, dir_id, &name) == Some(sha.as_str()) {
            continue;
        }
        let outcome = record::append_version(
            fs,
            uid,
            NewVersion {
                file: &conflict_file_name(&name, &sha),
                body: Some(&body),
                expected_parent: None,
                merged_parent: None,
                conflicts_with: None,
                source: "agentmux",
                source_detail: "conflict copy",
                project_to: None,
            },
        )?;
        match outcome {
            AppendOutcome::Appended(_) => report.conflicts += 1,
            AppendOutcome::Unchanged(_) => {}
            _ => return Ok(false),
        }
        copied.insert(sha);
    }
    Ok(true)
}
