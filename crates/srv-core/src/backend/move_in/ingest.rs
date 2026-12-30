// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Ingest: a dry run's sessions into the history store (§7.1, §7.2).
//!
//! Each tool's imported sessions live in their own zone, `move-in:<tool>`, which is not an `agent:*` zone: no
//! agent sweep, hibernation or "the agent's own past turn" lists it, and the store's framer already treats an
//! `import/*` name as a final record. Inside a zone a session is `import/<session-id>/<hash8>/transcript.jsonl`,
//! the store's own record shape ([`super::canonical`]), with a `source` stamp on every line.
//!
//! Idempotency, in the order it is checked: the checkpoint says this exact version is done; the file is already
//! there and reads back byte-for-byte; the previous version's stored copy is a prefix of the new one, so only
//! the tail is appended (a session that grew while it was open). A file is written to `<name>.part`, read back
//! and compared, then renamed over its real name in one store transaction, so a crash leaves a `.part` the next
//! run deletes rather than a half a session that reads as one.
//!
//! The store is shared by every installed version of AgentMux and a checkpoint is one version's own. So a
//! recorded copy that is gone from the store was removed elsewhere and stays removed, and before a second copy
//! of a session is written, one that this checkpoint doesn't know is looked for and extended.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::backend::storage::filestore::FileStore;
use crate::backend::transcript::provider_end::{FsZone, Zone};

use super::canonical;
use super::inventory::{Inventory, RowState, SessionRow};
use super::parsers;
use super::plan;
use super::secrets::{self, FoundSecret};
use super::session::Session;
use super::stores::Tool;
use super::vault_store;

/// The most written in one append: the store's own provider-end chunk, so a large import never holds a big
/// transaction and a running agent's capture is not stalled behind it.
pub const CHUNK_BYTES: usize = 4 * 1024 * 1024;

/// The zone prefix Move in writes under. Not `agent:`: these sessions are not an agent's own turns.
pub const ZONE_PREFIX: &str = "move-in:";

/// The file in a plan's folder that records what was imported.
pub const CHECKPOINT: &str = "ingest.json";

/// The room left on the volume beyond the import itself.
const FREE_MARGIN_BYTES: u64 = 64 * 1024 * 1024;

#[cfg(test)]
thread_local! {
    /// How many sources this test thread parsed; lets the parse-once test count reads.
    pub(crate) static PARSED_SOURCES: std::cell::Cell<usize> = std::cell::Cell::new(0);
}

/// The zone a tool's imported sessions are kept in.
pub fn zone_of(tool: &str) -> String {
    format!("{ZONE_PREFIX}{tool}")
}

/// What an ingest run did, for the panel and the plan.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub plan_id: String,
    /// Sessions written for the first time.
    pub imported: usize,
    /// Sessions whose stored copy was already exactly what this run would write.
    pub skipped: usize,
    /// Sessions that grew, whose new tail was appended to their existing copy.
    pub appended: usize,
    pub failed: Vec<Failed>,
    /// Every place a secret-shaped value was withheld, never the value itself.
    pub withheld: Vec<Withheld>,
    pub bytes: u64,
}

/// A session that could not be imported, with the reason the person sees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Failed {
    pub tool: String,
    pub session_id: String,
    pub path: String,
    pub reason: String,
}

/// Where a secret was withheld: the session and the line, never the value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Withheld {
    pub tool: String,
    pub session_id: String,
    pub path: String,
    /// The line in the session's canonical file, 1-based.
    pub line: usize,
}

/// One imported version, as the checkpoint keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub tool: String,
    /// The safe session id used in the stored path (`import/<sid>/…`).
    pub session_id: String,
    pub content_hash: String,
    pub zone: String,
    pub name: String,
    pub bytes: u64,
    /// The session id the source tool wrote, which a domain's session reference names. Empty in checkpoints
    /// written before this field existed.
    #[serde(default)]
    pub source_session_id: String,
    /// The hash a scan gives the session as the source holds it, which ongoing mode compares; `content_hash`
    /// is of the stored lines. Empty in checkpoints written before this field existed.
    #[serde(default)]
    pub source_hash: String,
}

/// A plan's import record: what is already in the store, so a re-run does not read the sources again for
/// nothing and a resumed run continues rather than starting over.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckpointBook {
    pub version: u32,
    pub plan_id: String,
    pub entries: Vec<Entry>,
    /// Earlier copies of sessions that changed in place. They stay in the store, since a tool can shorten its
    /// own history, and undo takes them back with the current ones.
    #[serde(default)]
    pub replaced: Vec<Entry>,
}

impl Default for CheckpointBook {
    fn default() -> Self {
        CheckpointBook { version: 1, plan_id: String::new(), entries: Vec::new(), replaced: Vec::new() }
    }
}

impl CheckpointBook {
    /// Whether this exact version is already stored.
    fn has(&self, tool: &str, session_id: &str, hash: &str) -> bool {
        self.entries
            .iter()
            .any(|e| e.tool == tool && e.session_id == session_id && e.content_hash == hash)
    }

    /// The newest version stored for a session, if any: a grown session's tail is appended to it.
    fn previous(&self, tool: &str, session_id: &str) -> Option<&Entry> {
        self.entries.iter().rev().find(|e| e.tool == tool && e.session_id == session_id)
    }

    fn record(&mut self, entry: Entry) {
        let (old, kept): (Vec<Entry>, Vec<Entry>) = std::mem::take(&mut self.entries)
            .into_iter()
            .partition(|e| e.tool == entry.tool && e.session_id == entry.session_id);
        self.entries = kept;
        self.replaced.extend(old);
        // A session that went back to an earlier version is that copy again, not a replaced one.
        self.replaced.retain(|e| !(e.zone == entry.zone && e.name == entry.name));
        self.entries.push(entry);
    }

    /// Every copy this plan wrote: each session's current one and the ones it replaced.
    pub fn stored(&self) -> impl Iterator<Item = &Entry> {
        self.entries.iter().chain(&self.replaced)
    }

    fn current(&mut self, tool: &str, session_id: &str) -> Option<&mut Entry> {
        self.entries.iter_mut().rev().find(|e| e.tool == tool && e.session_id == session_id)
    }

    fn grew(&mut self, tool: &str, session_id: &str, hash: &str, bytes: u64) {
        if let Some(entry) = self.current(tool, session_id) {
            entry.content_hash = hash.to_string();
            entry.bytes = bytes;
        }
    }

    /// Note what the source held when its stored copy was last found to be up to date.
    fn read_as(&mut self, tool: &str, session_id: &str, source_hash: &str) {
        if let Some(entry) = self.current(tool, session_id) {
            entry.source_hash = source_hash.to_string();
        }
    }
}

/// What happened to one session.
enum Outcome {
    Imported(u64),
    Appended(u64),
    Skipped,
}

/// Import every parsed session of `inventory` into the store, writing the plan's checkpoint under
/// `data_dir`. `Err` only for a run that cannot start at all (no room, an unreadable checkpoint); a session
/// that fails is in the report, and the rest carry on.
pub fn run(fs: &FileStore, inventory: &Inventory, data_dir: &Path) -> Result<Report, String> {
    let dir = plan::plan_dir(data_dir, &inventory.plan_id);
    let mut checkpoint = load(&dir)?;
    checkpoint.plan_id = inventory.plan_id.clone();
    let mut report = Report { plan_id: inventory.plan_id.clone(), ..Default::default() };
    let parsed: Vec<&SessionRow> = inventory.sessions.iter().filter(|r| r.state == RowState::Parsed).collect();
    let needed = needed_bytes(&parsed);
    if let Some((free, _)) = agentmux_common::disk_space::volume_free_total_bytes(data_dir) {
        if free < needed.saturating_add(FREE_MARGIN_BYTES) {
            return Err(format!(
                "not enough free disk space: {free} bytes free, about {needed} to import plus a {} MiB margin",
                FREE_MARGIN_BYTES / (1024 * 1024)
            ));
        }
    }
    let mut withheld = std::mem::take(&mut report.withheld);
    let plan_id = inventory.plan_id.clone();
    let mut since_save = 0usize;
    for (tool_id, path) in source_order(&parsed) {
        let rows: Vec<&SessionRow> = parsed
            .iter()
            .copied()
            .filter(|row| row.tool == tool_id && row.path == path)
            .collect();
        let Some(tool) = Tool::of_id(tool_id) else {
            for row in rows {
                report.failed.push(Failed {
                    tool: row.tool.clone(),
                    session_id: row.session_id.clone(),
                    path: row.path.clone(),
                    reason: format!("unknown tool {}", row.tool),
                });
            }
            continue;
        };
        // One source is read once: a database or an export holds many sessions, and reading it per row would
        // read the whole file once for each session in it.
        let mut wanted: std::collections::HashMap<String, &SessionRow> =
            rows.iter().map(|row| (row.session_id.clone(), *row)).collect();
        let mut outcomes: Vec<(&SessionRow, Result<Outcome, String>)> = Vec::new();
        let mut parse_error = None;
        {
            let mut sink = |session: Session| {
                if let Some(row) = wanted.remove(&session.session_id) {
                    outcomes.push((row, ingest_session(fs, row, session, &mut checkpoint, &mut withheld, data_dir, &plan_id)));
                }
            };
            #[cfg(test)]
            PARSED_SOURCES.with(|count| count.set(count.get() + 1));
            if let Err(reason) = parsers::parse_into(tool, Path::new(path), &mut sink) {
                parse_error = Some(reason);
            }
        }
        let mut missing: Vec<(&SessionRow, String)> = wanted
            .into_values()
            .map(|row| {
                let reason =
                    parse_error.clone().unwrap_or_else(|| format!("the source no longer holds session {}", row.session_id));
                (row, reason)
            })
            .collect();
        missing.sort_by(|a, b| a.0.session_id.cmp(&b.0.session_id));
        outcomes.extend(missing.into_iter().map(|(row, reason)| (row, Err(reason))));
        for (row, outcome) in outcomes {
            match outcome {
                Ok(Outcome::Imported(bytes)) => {
                    report.imported += 1;
                    report.bytes += bytes;
                }
                Ok(Outcome::Appended(bytes)) => {
                    report.appended += 1;
                    report.bytes += bytes;
                }
                Ok(Outcome::Skipped) => report.skipped += 1,
                Err(reason) => report.failed.push(Failed {
                    tool: row.tool.clone(),
                    session_id: row.session_id.clone(),
                    path: row.path.clone(),
                    reason,
                }),
            }
            // A crash resumes from the last save, not from the plan's start; saving every session would
            // rewrite the whole book thousands of times.
            since_save += 1;
            if since_save >= 25 {
                save(&dir, &checkpoint)?;
                since_save = 0;
            }
        }
    }
    save(&dir, &checkpoint)?;
    report.withheld = withheld;
    Ok(report)
}

/// The bytes this run would write, counting each source once: a multi-session row carries the size of the
/// whole source file, not the size of its session.
fn needed_bytes(rows: &[&SessionRow]) -> u64 {
    let mut seen = std::collections::HashSet::new();
    rows.iter().filter(|row| seen.insert(row.path.as_str())).map(|row| row.bytes).sum()
}

/// The distinct sources of these rows as `(tool, path)`, in the order the inventory lists them.
fn source_order<'a>(rows: &[&'a SessionRow]) -> Vec<(&'a str, &'a str)> {
    let mut seen = std::collections::HashSet::new();
    let mut out = Vec::new();
    for row in rows {
        let source = (row.tool.as_str(), row.path.as_str());
        if seen.insert(source) {
            out.push(source);
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn ingest_session(
    fs: &FileStore,
    row: &SessionRow,
    session: Session,
    checkpoint: &mut CheckpointBook,
    withheld: &mut Vec<Withheld>,
    data_dir: &Path,
    plan_id: &str,
) -> Result<Outcome, String> {
    let (bytes, scanned) = canonical_bytes(&session);
    for line in &scanned.lines {
        withheld.push(Withheld {
            tool: row.tool.clone(),
            session_id: row.session_id.clone(),
            path: row.path.clone(),
            line: *line,
        });
    }
    if let Err(e) = record_secrets(data_dir, plan_id, row, &session, &scanned) {
        tracing::warn!(tool = %row.tool, session = %row.session_id, error = %e, "move-in: the withheld value could not be added to the Vault list");
    }
    let hash = hex(&bytes);
    let source_hash = session.content_hash();
    let sid = safe_sid(&session.session_id, &hash);
    let zone = zone_of(&row.tool);
    if checkpoint.has(&row.tool, &sid, &hash) {
        checkpoint.read_as(&row.tool, &sid, &source_hash);
        return Ok(Outcome::Skipped);
    }
    let store = FsZone { fs, zone: zone.as_str() };
    // A session that grew while it was open: the stored copy is a prefix of what is here now.
    if let Some(previous) = checkpoint.previous(&row.tool, &sid) {
        // Recorded and gone from the store: an Undo in another installed version took it. It stays gone.
        if fs.stat(&zone, &previous.name).map_err(|e| format!("the stored copy could not be read: {e}"))?.is_none() {
            checkpoint.read_as(&row.tool, &sid, &source_hash);
            return Ok(Outcome::Skipped);
        }
        let have = store.read_all(&previous.name).map_err(|e| format!("the stored copy could not be read: {e}"))?;
        if have.len() <= bytes.len() && bytes.starts_with(&have) {
            let added = append_tail(&store, &previous.name, have.len(), &bytes)?;
            checkpoint.grew(&row.tool, &sid, &hash, bytes.len() as u64);
            checkpoint.read_as(&row.tool, &sid, &source_hash);
            return Ok(Outcome::Appended(added));
        }
    }
    let name = format!("import/{sid}/{}/transcript.jsonl", &hash[..8]);
    // The file may be there from a run whose checkpoint was lost: compare, and take it as done when equal.
    let existing = store.read_all(&name).unwrap_or_default();
    if existing == bytes {
        checkpoint.record(Entry {
            tool: row.tool.clone(),
            session_id: sid,
            content_hash: hash,
            zone,
            name,
            bytes: bytes.len() as u64,
            source_session_id: session.session_id.clone(),
            source_hash,
        });
        return Ok(Outcome::Skipped);
    }
    let earlier = earlier_copy(fs, &zone, &sid, &bytes)?;
    let entry = Entry {
        tool: row.tool.clone(),
        session_id: sid,
        content_hash: hash,
        name: earlier.as_ref().map_or(name, |(name, _)| name.clone()),
        bytes: bytes.len() as u64,
        source_session_id: session.session_id.clone(),
        source_hash,
        zone: zone.clone(),
    };
    // Noted before it is written: the checkpoint is saved only every few sessions.
    note_writing(&plan::plan_dir(data_dir, plan_id), &entry)?;
    let outcome = match earlier {
        Some((_, have)) => Outcome::Appended(append_tail(&store, &entry.name, have, &bytes)?),
        None => {
            put(fs, &entry.zone, &entry.name, &bytes)?;
            Outcome::Imported(bytes.len() as u64)
        }
    };
    checkpoint.record(entry);
    Ok(outcome)
}

/// Append what `bytes` holds past the first `have` to the stored copy, and check it reads back as `bytes`.
fn append_tail(store: &FsZone<'_>, name: &str, have: usize, bytes: &[u8]) -> Result<u64, String> {
    let tail = &bytes[have..];
    for chunk in tail.chunks(CHUNK_BYTES) {
        store.append(name, chunk)?;
    }
    if store.read_all(name)? != bytes {
        return Err("the appended copy did not read back the same".to_string());
    }
    Ok(tail.len() as u64)
}

/// The longest stored copy of session `sid` that `bytes` starts with, and its length: one written by a run
/// whose checkpoint this one doesn't have. A copy that can't be read is passed over.
fn earlier_copy(fs: &FileStore, zone: &str, sid: &str, bytes: &[u8]) -> Result<Option<(String, usize)>, String> {
    let names = fs
        .names_with_prefix(zone, &format!("import/{sid}/"))
        .map_err(|e| format!("the store could not be searched: {e}"))?;
    let store = FsZone { fs, zone };
    let mut best: Option<(String, usize)> = None;
    for name in names.into_iter().filter(|name| name.ends_with("/transcript.jsonl")) {
        let Ok(have) = store.read_all(&name) else { continue };
        if !have.is_empty() && bytes.starts_with(&have) && best.as_ref().is_none_or(|(_, len)| have.len() > *len) {
            best = Some((name, have.len()));
        }
    }
    Ok(best)
}

/// What the pre-ingest scan found in one session: the line numbers something was withheld from, and the
/// found values per message line (for the plan's Vault list).
struct Scanned {
    lines: Vec<usize>,
    found: Vec<(usize, Vec<FoundSecret>)>,
}

/// The session's canonical bytes with every secret-shaped value withheld, and the scan's findings.
fn canonical_bytes(session: &Session) -> (Vec<u8>, Scanned) {
    let (clean, scanned) = scrub_session(session);
    let mut body = String::new();
    for line in canonical::lines(&clean) {
        body.push_str(&line);
        body.push('\n');
    }
    (body.into_bytes(), scanned)
}

/// Record the found values as Vault requests beside the plan. A failure here never fails the import: the
/// stored session still has the value withheld, and the withheld location is in the report.
fn record_secrets(data_dir: &Path, plan_id: &str, row: &SessionRow, session: &Session, scanned: &Scanned) -> Result<(), String> {
    let now = agentmux_common::time::now_ms();
    for (line, secrets) in &scanned.found {
        for secret in secrets {
            vault_store::record_found(data_dir, plan_id, &row.tool, &session.session_id, &row.path, *line, secret, now)?;
        }
    }
    Ok(())
}

/// A copy of the session whose message text and tool names hold no secret-shaped value, the lines
/// something was withheld from and the values found. The scrub runs on the text, not on a serialized
/// record: a `key: value` match can run into the record's own quotes, and a line that no longer parses is
/// not a message the store can read.
fn scrub_session(session: &Session) -> (Session, Scanned) {
    let mut clean = session.clone();
    let mut scanned = Scanned { lines: Vec::new(), found: Vec::new() };
    for (index, message) in clean.messages.iter_mut().enumerate() {
        let mut values = secrets::scan(&message.text);
        let (text, text_found) = secrets::scrub(&message.text);
        message.text = text;
        let mut was = text_found;
        if let Some(tool) = message.tool.take() {
            values.extend(secrets::scan(&tool));
            let (tool, tool_found) = secrets::scrub(&tool);
            message.tool = Some(tool);
            was |= tool_found;
        }
        if was {
            scanned.lines.push(index + 1);
        }
        if !values.is_empty() {
            scanned.found.push((index + 1, values));
        }
    }
    (clean, scanned)
}

/// Write `bytes` as `name` in `zone`: stage them in `<name>.part` in chunks, read the staging copy back and
/// compare it, then rename it over its real name in one store transaction. A reader sees the old file or the
/// complete new one, never a partial transcript; a crash leaves only `.part`, which the next run clears.
fn put(fs: &FileStore, zone: &str, name: &str, bytes: &[u8]) -> Result<(), String> {
    let store = FsZone { fs, zone };
    let part = format!("{name}.part");
    let _ = store.delete(&part);
    if bytes.is_empty() {
        fs.make_file(zone, &part, Default::default(), Default::default())
            .map_err(|e| e.to_string())?;
    } else {
        for chunk in bytes.chunks(CHUNK_BYTES) {
            store.append(&part, chunk)?;
        }
    }
    let back = store.read_all(&part)?;
    if back != bytes {
        let _ = store.delete(&part);
        return Err("the written copy did not read back the same".to_string());
    }
    fs.rename_file(zone, &part, name).map_err(|e| e.to_string())?;
    Ok(())
}

/// A session id safe as a path part: letters, digits, `-`, `_`; a name that holds none is named by its hash.
/// Two sessions that clean to the same name still get different paths: the hash segment is in the path.
fn safe_sid(session_id: &str, hash: &str) -> String {
    let clean: String = session_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(80)
        .collect();
    if clean.is_empty() {
        hash.chars().take(16).collect()
    } else {
        clean
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

/// The checkpoint a plan's import wrote, or an empty book when this plan has not imported yet.
pub fn read_checkpoint(data_dir: &Path, plan_id: &str) -> Result<CheckpointBook, String> {
    let dir = plan::plan_dir(data_dir, plan_id);
    let mut book = load(&dir)?;
    if book.plan_id.is_empty() {
        book.plan_id = plan_id.to_string();
    }
    Ok(book)
}

/// Write a plan's checkpoint (used by undo to drop the sessions it removed). The notes of files begun go with
/// them: undo's manifest holds every name by then.
pub fn write_checkpoint(data_dir: &Path, book: &CheckpointBook) -> Result<(), String> {
    let dir = plan::plan_dir(data_dir, &book.plan_id);
    save(&dir, book)?;
    match std::fs::remove_file(dir.join(WRITING)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("the import's notes could not be removed: {e}")),
        _ => Ok(()),
    }
}

/// The files a plan's imports began, one entry a line: what the checkpoint may not have been saved with when a
/// run ended early.
const WRITING: &str = "writing.jsonl";

fn note_writing(dir: &Path, entry: &Entry) -> Result<(), String> {
    use std::io::Write;
    let line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir)
        .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(dir.join(WRITING)))
        .and_then(|mut file| writeln!(file, "{line}"))
        .map_err(|e| format!("the import could not be noted: {e}"))
}

/// Every file a plan's imports wrote or began: the checkpoint's (the replaced copies among them), and those noted
/// before a write that no saved checkpoint has. A line cut short by a crash is passed over: its file was not begun.
pub fn written(data_dir: &Path, plan_id: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = read_checkpoint(data_dir, plan_id).unwrap_or_default().stored().cloned().collect();
    let mut names: std::collections::HashSet<(String, String)> =
        entries.iter().map(|e| (e.zone.clone(), e.name.clone())).collect();
    let notes = std::fs::read_to_string(plan::plan_dir(data_dir, plan_id).join(WRITING)).unwrap_or_default();
    for entry in notes.lines().filter_map(|line| serde_json::from_str::<Entry>(line).ok()) {
        if names.insert((entry.zone.clone(), entry.name.clone())) {
            entries.push(entry);
        }
    }
    entries
}

/// The plan's checkpoint, or an empty book when this is its first run.
fn load(dir: &Path) -> Result<CheckpointBook, String> {
    match std::fs::read(dir.join(CHECKPOINT)) {
        Ok(raw) => serde_json::from_slice(&raw).map_err(|e| format!("the import checkpoint could not be read: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(CheckpointBook::default()),
        Err(e) => Err(format!("the import checkpoint could not be read: {e}")),
    }
}

/// Write the checkpoint through a temporary file and a rename, so a crash cannot leave it half written.
fn save(dir: &Path, book: &CheckpointBook) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("the plan folder could not be made: {e}"))?;
    let path = dir.join(CHECKPOINT);
    let part: PathBuf = dir.join(format!("{CHECKPOINT}.part"));
    let raw = serde_json::to_vec_pretty(book).map_err(|e| format!("the checkpoint could not be written: {e}"))?;
    std::fs::write(&part, raw).map_err(|e| format!("the checkpoint could not be written: {e}"))?;
    std::fs::rename(&part, &path).map_err(|e| format!("the checkpoint could not be saved: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::move_in::inventory;
    use crate::backend::move_in::plan::Consent;
    use crate::backend::move_in::stores::{Home, Os};
    use std::path::PathBuf;

    /// A home with one Claude session, and the inventory of a dry run over it.
    fn scanned(dir: &Path) -> Inventory {
        let projects = dir.join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(projects.join("s1.jsonl"), CLAUDE).unwrap();
        inventory::scan(&inventory::Request {
            home: Home::for_os(Os::Linux, dir),
            extra_folders: Vec::new(),
            exclusions: Vec::new(),
            tools: vec![Tool::ClaudeCode],
            consent: Consent::default(),
            now_ms: 1_700_000_000_000,
        })
    }

    const CLAUDE: &str = concat!(
        r#"{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"why is it slow?"}}"#,
        "\n",
        r#"{"type":"assistant","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:01.000Z","message":{"role":"assistant","content":[{"type":"text","text":"an index"}]}}"#,
        "\n"
    );

    /// The name the checkpoint recorded, and the file's bytes.
    fn stored(fs: &FileStore, dir: &Path) -> (String, Vec<u8>) {
        let book: CheckpointBook = serde_json::from_slice(&std::fs::read(dir.join(CHECKPOINT)).unwrap()).unwrap();
        let entry = book.entries.last().unwrap().clone();
        let zone = entry.zone.clone();
        let store = FsZone { fs, zone: zone.as_str() };
        (entry.name.clone(), store.read_all(&entry.name).unwrap())
    }

    fn data_dir(dir: &Path) -> PathBuf {
        dir.join("data")
    }

    #[test]
    fn undo_knows_the_files_of_a_run_that_ended_before_the_checkpoint_was_saved() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        run(&fs, &inv, &data).unwrap();
        // As a crash leaves it: the file is in the store and no checkpoint was saved.
        std::fs::remove_file(plan::plan_dir(&data, &inv.plan_id).join(CHECKPOINT)).unwrap();

        let manifest = super::super::manifest::build(&data, &inv.plan_id, 1);
        assert_eq!(manifest.imported.len(), 1, "{:?}", manifest.imported);

        let empty = CheckpointBook { plan_id: inv.plan_id.clone(), ..Default::default() };
        write_checkpoint(&data, &empty).unwrap();
        assert!(written(&data, &inv.plan_id).is_empty(), "undone: nothing left to name");
    }

    #[test]
    fn a_session_is_written_into_its_tools_zone_and_reads_back() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        let report = run(&fs, &inv, &data).unwrap();
        assert_eq!((report.imported, report.skipped, report.appended, report.failed.len()), (1, 0, 0, 0));
        let (name, bytes) = stored(&fs, &plan::plan_dir(&data, &inv.plan_id));
        assert_eq!(name, format!("import/s1/{}/transcript.jsonl", &hex(&bytes)[..8]));
        let text = String::from_utf8(bytes.clone()).unwrap();
        let lines: Vec<serde_json::Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines[0]["type"], "user");
        assert_eq!(lines[0]["message"]["content"], "why is it slow?");
        assert_eq!(lines[1]["type"], "assistant");
        // The zone is not an agent's.
        assert!(report.withheld.is_empty());
    }

    #[test]
    fn a_second_run_writes_nothing() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        run(&fs, &inv, &data).unwrap();
        let (_, first) = stored(&fs, &plan::plan_dir(&data, &inv.plan_id));
        let again = run(&fs, &inv, &data).unwrap();
        assert_eq!((again.imported, again.skipped, again.appended), (0, 1, 0));
        let (_, second) = stored(&fs, &plan::plan_dir(&data, &inv.plan_id));
        assert_eq!(first, second, "the stored file is unchanged");
    }

    #[test]
    fn a_session_that_changed_in_place_keeps_both_copies_on_record_for_undo() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        run(&fs, &inv, &data).unwrap();
        let (first, _) = stored(&fs, &plan::plan_dir(&data, &inv.plan_id));
        let source = home.path().join(".claude").join("projects").join("-work-site").join("s1.jsonl");
        std::fs::write(&source, CLAUDE.replace("why is it slow?", "why is it so slow?")).unwrap();
        run(&fs, &inv, &data).unwrap();

        let manifest = super::super::manifest::build(&data, &inv.plan_id, 1);
        let names: Vec<&str> = manifest.imported.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&first.as_str()), "undo names the older copy too: {names:?}");

        // Back to what it was: the older copy is the current one again, and is named once.
        std::fs::write(&source, CLAUDE).unwrap();
        run(&fs, &inv, &data).unwrap();
        let book = read_checkpoint(&data, &inv.plan_id).unwrap();
        assert_eq!(book.entries.len(), 1);
        assert_eq!(book.entries[0].name, first);
        assert_eq!(book.stored().count(), 2);
    }

    #[test]
    fn a_secret_is_withheld_before_the_line_is_stored() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        std::fs::write(
            projects.join("s2.jsonl"),
            concat!(
                r#"{"type":"user","sessionId":"s2","cwd":"/w","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"my key is sk-abcdefghijklmnopqrstuvwxyz012345"}}"#,
                "\n"
            ),
        )
        .unwrap();
        let inv = inventory::scan(&inventory::Request {
            home: Home::for_os(Os::Linux, home.path()),
            extra_folders: Vec::new(),
            exclusions: Vec::new(),
            tools: vec![Tool::ClaudeCode],
            consent: Consent::default(),
            now_ms: 1_700_000_000_000,
        });
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        let report = run(&fs, &inv, &data).unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(report.withheld.len(), 1);
        assert_eq!(report.withheld[0].line, 1);
        let (_, bytes) = stored(&fs, &plan::plan_dir(&data, &inv.plan_id));
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("sk-abcdefghijklmnopqrstuvwxyz012345"), "{text}");
        let requests = vault_store::read_requests(&data, &inv.plan_id).unwrap();
        assert_eq!(requests.requests.len(), 1, "the withheld value is offered as a Vault request");
        assert_eq!(requests.requests[0].status, vault_store::PENDING);
        assert_eq!(requests.requests[0].line, 1);
        let report_text = std::fs::read_to_string(plan::plan_dir(&data, &inv.plan_id).join(plan::INGEST_REPORT)).unwrap_or_default();
        assert!(!report_text.contains("sk-abcdefghijklmnopqrstuvwxyz012345"), "the report never holds the value");
    }

    #[test]
    fn a_key_value_in_a_message_is_withheld_and_the_line_stays_json() {
        let home = tempfile::tempdir().unwrap();
        let projects = home.path().join(".claude").join("projects").join("-work-site");
        std::fs::create_dir_all(&projects).unwrap();
        // "tokens" holds "token": the unquoted key/value pass rewrites the value, and the record must still
        // parse, which it would not if the pass ran on the serialized line.
        std::fs::write(
            projects.join("s3.jsonl"),
            concat!(
                r#"{"type":"user","sessionId":"s3","cwd":"/w","timestamp":"2026-12-01T10:00:00.000Z","message":{"role":"user","content":"used 5 tokens: 100"}}"#,
                "\n"
            ),
        )
        .unwrap();
        let inv = inventory::scan(&inventory::Request {
            home: Home::for_os(Os::Linux, home.path()),
            extra_folders: Vec::new(),
            exclusions: Vec::new(),
            tools: vec![Tool::ClaudeCode],
            consent: Consent::default(),
            now_ms: 1_700_000_000_000,
        });
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        let report = run(&fs, &inv, &data).unwrap();
        assert_eq!(report.imported, 1);
        assert_eq!(report.withheld.len(), 1, "the key: value text is withheld");
        let (_, bytes) = stored(&fs, &plan::plan_dir(&data, &inv.plan_id));
        let text = String::from_utf8(bytes).unwrap();
        for line in text.lines() {
            let parsed: serde_json::Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("{e}: {line}"));
            assert!(parsed.get("message").is_some(), "{line}");
        }
        assert!(text.contains("[redacted]"), "{text}");
    }

    #[test]
    fn a_plain_chat_stored_before_the_form_changed_is_written_again_and_its_person_lines_are_trusted() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        let dir = plan::plan_dir(&data, &inv.plan_id);
        // What an earlier build stored for this chat: the same lines, stamped version 1.
        let source = home.path().join(".claude").join("projects").join("-work-site").join("s1.jsonl");
        let current = canonical_bytes(&parsers::parse_session(Tool::ClaudeCode, &source, "s1").unwrap()).0;
        let old = String::from_utf8(current.clone()).unwrap().replace("\"version\":2", "\"version\":1").into_bytes();
        assert_ne!(old, current, "the stamp is what differs");
        let zone = zone_of("claude_code");
        let old_name = format!("import/s1/{}/transcript.jsonl", &hex(&old)[..8]);
        put(&fs, &zone, &old_name, &old).unwrap();
        let mut book = load(&dir).unwrap();
        book.plan_id = inv.plan_id.clone();
        book.record(Entry {
            tool: "claude_code".to_string(),
            session_id: "s1".to_string(),
            content_hash: hex(&old),
            zone: zone.clone(),
            name: old_name.clone(),
            bytes: old.len() as u64,
            source_session_id: "s1".to_string(),
            source_hash: String::new(),
        });
        std::fs::create_dir_all(&dir).unwrap();
        save(&dir, &book).unwrap();
        let report = run(&fs, &inv, &data).unwrap();
        assert_eq!((report.imported, report.skipped, report.failed.len()), (1, 0, 0), "{:?}", report.failed);
        let (name, bytes) = stored(&fs, &dir);
        assert_ne!(name, old_name);
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("\"version\":2"), "{text}");
        let texts = |text: &str| super::super::dream::trusted_lines("s1", text).into_iter().map(|l| l.text).collect::<Vec<_>>();
        assert_eq!(texts(&text), vec!["why is it slow?".to_string(), "an index".to_string()]);
        assert_eq!(texts(&String::from_utf8(old).unwrap()), vec!["an index".to_string()], "the old copy's person lines are left out");
    }

    #[test]
    fn a_grown_session_appends_only_its_tail() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        run(&fs, &inv, &data).unwrap();
        let name_before = stored(&fs, &plan::plan_dir(&data, &inv.plan_id)).0;
        // The tool appended a turn while the session was open.
        let projects = home.path().join(".claude").join("projects").join("-work-site");
        let mut grown = std::fs::read_to_string(projects.join("s1.jsonl")).unwrap();
        grown.push_str(concat!(
            r#"{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:05.000Z","message":{"role":"user","content":"and the fix?"}}"#,
            "\n"
        ));
        std::fs::write(projects.join("s1.jsonl"), grown).unwrap();
        let again = run(&fs, &inv, &data).unwrap();
        assert!(again.failed.is_empty(), "{:?}", again.failed);
        assert_eq!((again.appended, again.imported), (1, 0));
        let (name, bytes) = stored(&fs, &plan::plan_dir(&data, &inv.plan_id));
        assert_eq!(name, name_before, "the same version's file");
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("and the fix?"), "{text}");
    }

    /// The tool appends a turn to `scanned`'s session.
    fn grow(dir: &Path) {
        let source = dir.join(".claude").join("projects").join("-work-site").join("s1.jsonl");
        let mut grown = std::fs::read_to_string(&source).unwrap();
        grown.push_str(concat!(
            r#"{"type":"user","sessionId":"s1","cwd":"/work/site","timestamp":"2026-12-01T10:00:05.000Z","message":{"role":"user","content":"and the fix?"}}"#,
            "\n"
        ));
        std::fs::write(&source, grown).unwrap();
    }

    // Another installed version of AgentMux has its own checkpoint and the same store.
    #[test]
    fn a_session_another_version_imported_is_extended_not_stored_twice() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let (one, other) = (data_dir(home.path()), home.path().join("other-version"));
        run(&fs, &inv, &one).unwrap();
        let name = stored(&fs, &plan::plan_dir(&one, &inv.plan_id)).0;
        grow(home.path());

        let report = run(&fs, &inv, &other).unwrap();
        assert_eq!((report.appended, report.imported, report.failed.len()), (1, 0, 0), "{:?}", report.failed);
        let (same, bytes) = stored(&fs, &plan::plan_dir(&other, &inv.plan_id));
        assert_eq!(same, name);
        assert!(String::from_utf8(bytes).unwrap().contains("and the fix?"));
        assert_eq!(fs.names_with_prefix(&zone_of("claude_code"), "import/s1/").unwrap(), vec![name]);
        assert_eq!(written(&other, &inv.plan_id).len(), 1, "its undo takes the copy too");
    }

    #[test]
    fn a_copy_removed_by_another_versions_undo_is_not_written_again() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        run(&fs, &inv, &data).unwrap();
        let zone = zone_of("claude_code");
        let name = stored(&fs, &plan::plan_dir(&data, &inv.plan_id)).0;
        FsZone { fs: &fs, zone: zone.as_str() }.delete(&name).unwrap();
        grow(home.path());

        for _ in 0..2 {
            let report = run(&fs, &inv, &data).unwrap();
            assert_eq!((report.skipped, report.appended, report.imported), (1, 0, 0), "{:?}", report.failed);
        }
        assert!(fs.names_with_prefix(&zone, "import/s1/").unwrap().is_empty());
    }

    #[test]
    fn a_stale_part_file_is_cleared_and_does_not_double_a_line() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        // Pretend a crash left a part file where the transcript goes.
        let dir = plan::plan_dir(&data, &inv.plan_id);
        std::fs::create_dir_all(&dir).unwrap();
        let source = home.path().join(".claude").join("projects").join("-work-site").join("s1.jsonl");
        let first = canonical_bytes(&parsers::parse_session(Tool::ClaudeCode, &source, "s1").unwrap()).0;
        let name = format!("import/s1/{}/transcript.jsonl", &hex(&first)[..8]);
        let zone = zone_of("claude_code");
        let store = FsZone { fs: &fs, zone: zone.as_str() };
        store.append(&format!("{name}.part"), b"half a session").unwrap();
        let report = run(&fs, &inv, &data).unwrap();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(store.size(&format!("{name}.part")).unwrap(), 0, "the part file is gone");
        assert_eq!(store.read_all(&name).unwrap(), first);
    }

    #[test]
    fn an_id_that_is_not_a_path_part_is_made_safe() {
        assert_eq!(safe_sid("session/one:two", "abcdef0123456789"), "sessiononetwo");
        assert_eq!(safe_sid("///", "abcdef0123456789"), "abcdef0123456789");
        assert_eq!(safe_sid("", "abcdef0123456789"), "abcdef0123456789");
    }

    #[test]
    fn the_free_space_check_counts_one_source_once() {
        let row = |id: &str, path: &str, bytes: u64| SessionRow {
            tool: "cursor".to_string(),
            session_id: id.to_string(),
            path: path.to_string(),
            cwd: None,
            started_ms: None,
            ended_ms: None,
            messages: 1,
            bytes,
            state: RowState::Parsed,
            content_hash: None,
            reason: None,
        };
        let first = row("s1", "state.vscdb", 1000);
        let second = row("s2", "state.vscdb", 1000);
        let other = row("s3", "other.jsonl", 50);
        let rows: Vec<&SessionRow> = vec![&first, &second, &other];
        assert_eq!(needed_bytes(&rows), 1050, "one source's bytes are counted once");
    }

    #[test]
    fn a_multi_session_source_is_parsed_once() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("exports");
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("conversations.json");
        std::fs::write(
            &file,
            r#"[{"uuid":"e1","chat_messages":[{"sender":"human","text":"one"}]},{"uuid":"e2","chat_messages":[{"sender":"human","text":"two"}]}]"#,
        )
        .unwrap();
        let inv = inventory::scan(&inventory::Request {
            home: Home::for_os(Os::Linux, home.path()),
            extra_folders: vec![file],
            exclusions: Vec::new(),
            tools: vec![Tool::Exports],
            consent: Consent::default(),
            now_ms: 1_700_000_000_001,
        });
        assert_eq!(inv.sessions.len(), 2, "the export holds two sessions");
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        PARSED_SOURCES.with(|count| count.set(0));
        let report = run(&fs, &inv, &data).unwrap();
        assert!(report.failed.is_empty(), "{:?}", report.failed);
        assert_eq!(report.imported, 2);
        assert_eq!(PARSED_SOURCES.with(|count| count.get()), 1, "the shared source is parsed once");
    }

    #[test]
    fn a_failure_mid_publish_leaves_no_partial_transcript_and_the_next_run_repairs_it() {
        let home = tempfile::tempdir().unwrap();
        let inv = scanned(home.path());
        let fs = FileStore::open_in_memory().unwrap();
        let data = data_dir(home.path());
        let source = home.path().join(".claude").join("projects").join("-work-site").join("s1.jsonl");
        let first = canonical_bytes(&parsers::parse_session(Tool::ClaudeCode, &source, "s1").unwrap()).0;
        let name = format!("import/s1/{}/transcript.jsonl", &hex(&first)[..8]);
        let zone = zone_of("claude_code");
        let store = FsZone { fs: &fs, zone: zone.as_str() };
        // Fail the rename that would publish the staged copy over its final name.
        fs.conn()
            .lock()
            .unwrap()
            .execute_batch(
                "CREATE TRIGGER inject_publish_failure BEFORE UPDATE OF name ON db_wave_file
                 WHEN OLD.name LIKE '%.part'
                 BEGIN SELECT RAISE(ABORT, 'injected publish failure'); END;",
            )
            .unwrap();
        let report = run(&fs, &inv, &data).unwrap();
        assert_eq!((report.imported, report.failed.len()), (0, 1), "{:?}", report.failed);
        assert!(fs.stat(&zone, &name).unwrap().is_none(), "no partial final transcript is visible");
        assert_eq!(store.size(&name).unwrap(), 0);
        assert_eq!(store.size(&format!("{name}.part")).unwrap(), first.len() as u64, "only the staged copy remains");
        // Once the failure clears, the next run removes the stale part and publishes the transcript.
        fs.conn().lock().unwrap().execute_batch("DROP TRIGGER inject_publish_failure;").unwrap();
        let again = run(&fs, &inv, &data).unwrap();
        assert!(again.failed.is_empty(), "{:?}", again.failed);
        assert_eq!(again.imported, 1);
        assert_eq!(store.read_all(&name).unwrap(), first);
        assert_eq!(store.size(&format!("{name}.part")).unwrap(), 0, "the staged copy is gone");
    }
}
