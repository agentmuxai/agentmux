// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A zone of the shared transcript store that SQLite reports as corrupt
//! (`SQLITE_CORRUPT`, "database disk image is malformed").
//!
//! Until now that was a WARN line per failed append: on one machine a single
//! agent's zone logged 218,133 of them over thirteen days while nothing told the
//! user and every line kept being sent to the damaged pages
//! (RCA_UPGRADE_0_59_30_TO_0_59_34_ISSUES_2026_10_19 §6). Now
//! the first corrupt error on a zone, from an append, a tail read or an index
//! rebuild:
//!
//! - marks the zone damaged for the rest of the process: appends to it skip the
//!   shared store (the block's own copy keeps being written) and readers use the
//!   block's own copy instead;
//! - records one incident for the user and tells the agent once.
//!
//! The regular check of the whole store ([`note_check`]) reports what it finds the same way. It belongs to no zone, so it
//! stops no writes.
//!
//! Only the shared store's zones are marked: a block's own store is a
//! per-channel file and is not touched by this.

use std::path::Path;
use std::sync::Mutex;

use crate::backend::storage::error::StoreError;

/// The broker event that shows a recorded incident in every open window now; the window shows
/// what is in `incidents.jsonl` again when it starts.
pub const EVENT_INCIDENT_RECORDED: &str = "incident:recorded";

static BROKER: std::sync::OnceLock<std::sync::Arc<crate::backend::mps::Broker>> = std::sync::OnceLock::new();

/// Attach the broker (bootstrap), so an incident reaches the open windows when it is recorded.
pub fn install_broker(broker: std::sync::Arc<crate::backend::mps::Broker>) {
    let _ = BROKER.set(broker);
}

/// The `kind` of the incident (`agentmux_common::incidents::Incident::kind`).
pub const INCIDENT_KIND: &str = "transcript_damaged";

/// Whether `e` is SQLite saying the database file is corrupt.
pub fn is_corrupt(e: &StoreError) -> bool {
    matches!(e, StoreError::Sqlite(rusqlite::Error::SqliteFailure(f, _)) if f.code == rusqlite::ErrorCode::DatabaseCorrupt)
}

/// The zones found damaged, in the order they were found.
pub struct Damaged {
    zones: Mutex<Vec<String>>,
}

impl Damaged {
    pub const fn new() -> Self {
        Damaged { zones: Mutex::new(Vec::new()) }
    }

    /// Marks `zone`; true the first time, false when it was already marked.
    pub fn mark(&self, zone: &str) -> bool {
        let mut zones = self.zones.lock().unwrap_or_else(|e| e.into_inner());
        if zones.iter().any(|z| z == zone) {
            return false;
        }
        zones.push(zone.to_string());
        true
    }

    pub fn contains(&self, zone: &str) -> bool {
        self.zones.lock().unwrap_or_else(|e| e.into_inner()).iter().any(|z| z == zone)
    }

    /// How many zones are marked: a reader compares it before and after a read to
    /// see that the read found one.
    pub fn count(&self) -> usize {
        self.zones.lock().unwrap_or_else(|e| e.into_inner()).len()
    }
}

static DAMAGED: Damaged = Damaged::new();

/// Whether `zone` of the shared store was found corrupt in this process.
pub fn is_damaged(zone: &str) -> bool {
    DAMAGED.contains(zone)
}

/// How many zones have been found damaged in this process.
pub fn damaged_count() -> usize {
    DAMAGED.count()
}

/// If `e` is a corrupt-database error from `op` on `zone` of the shared store,
/// marks the zone damaged and, the first time, records the incident and tells
/// the agent. Returns whether `e` was one, so a caller can fall back to the
/// block's own copy instead of treating it as a transient failure.
pub fn note_corrupt(zone: &str, op: &str, e: &StoreError) -> bool {
    if !is_corrupt(e) {
        return false;
    }
    if DAMAGED.mark(zone) {
        tracing::error!(
            zone = %zone,
            op = %op,
            error = %e,
            "shared transcript store: SQLITE_CORRUPT; no more writes to this zone and its readers use the block's own copy for the rest of this process"
        );
        announce(zone, op);
    }
    true
}

/// [`note_corrupt`] for a reader that has already turned the error into text
/// (the segment log, the archive and snapshot code return `String` errors): SQLite's
/// own wording for a corrupt file is what is looked for.
pub fn note_corrupt_text(zone: &str, op: &str, text: &str) -> bool {
    if !(text.contains("database disk image is malformed") || text.contains("malformed database schema")) {
        return false;
    }
    if DAMAGED.mark(zone) {
        tracing::error!(
            zone = %zone,
            op = %op,
            error = %text,
            "shared transcript store: SQLITE_CORRUPT; no more writes to this zone and its readers use the block's own copy for the rest of this process"
        );
        announce(zone, op);
    }
    true
}

/// The regular check of the shared store (`PRAGMA quick_check`) found `problem`: a repair is asked for and the person is told.
/// After a repair that failed none is asked for until a week later ([`request_repair`]), so each check that finds the damage
/// asks again, and the person is told again once one is. The check logs every time.
pub fn note_check(problem: &str) {
    DAMAGED.mark(CHECK_ZONE);
    let news = check_news(&mut CHECK_ASKED.lock().unwrap_or_else(|e| e.into_inner()), || request_repair(CHECK_ZONE, "quick_check"));
    if let Some(asked) = news {
        tracing::error!(problem = %problem, repair = ?asked, "shared transcript store: its check found damage");
        tell_person(CHECK_ZONE, "quick_check", asked);
    }
}

/// Whether a repair is asked for, or why not.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Yes,
    /// The last repair failed and was given up lately.
    GivenUp,
    /// The request couldn't be saved: the next find of the damage asks again.
    Unsaved,
}

/// What the regular check's last asking for a repair came to in this process; none before it found damage.
static CHECK_ASKED: Mutex<Option<Asked>> = Mutex::new(None);

/// What `ask` said, when that is news to `last`. Once a repair is asked for, nothing is asked again.
fn check_news(last: &mut Option<Asked>, ask: impl FnOnce() -> Asked) -> Option<Asked> {
    if *last == Some(Asked::Yes) {
        return None;
    }
    let asked = ask();
    (last.replace(asked) != Some(asked)).then_some(asked)
}

/// The shared transcript store, unless `zone` of it was found corrupt in this process: a
/// reader with a copy of its own to fall back to asks this instead of
/// `agent_session::global_transcript_store()`.
pub fn global_for(zone: &str) -> Option<std::sync::Arc<crate::backend::storage::filestore::FileStore>> {
    if is_damaged(zone) {
        return None;
    }
    #[cfg(any(test, feature = "test-support"))]
    {
        if let Some(fs) = test_support::global_override() {
            return Some(fs);
        }
    }
    crate::backend::agent_session::global_transcript_store().cloned()
}

/// The key under which an agent's memory record in the shared store is marked. The record spans several
/// zones (its files, its bundle, its claims), none with a copy of its own to fall back to, so it is marked as a whole.
pub fn memory_zone(uid: &str) -> String {
    format!("agent-uid:{uid}:memory")
}

/// The key under which Global Memory's record in the shared store is marked.
pub const GLOBAL_MEMORY_ZONE: &str = "global-memory";

/// The key under which damage to the frame table is marked. It is found by a sum over the whole
/// table (`history.usage`), not by a read of one zone, so it belongs to no agent: a zone's own
/// read finds it only when that zone's frames are on the damaged pages.
pub const FRAMES_ZONE: &str = "store:frames";

/// The key under which a problem found by the regular check of the whole store is marked.
pub const CHECK_ZONE: &str = "store:check";

/// What a marked zone is, which decides what the user and the agent are told.
enum Kind<'a> {
    /// The compressed-frame table as a whole ([`FRAMES_ZONE`]).
    Frames,
    /// The store as a whole, by its regular check ([`CHECK_ZONE`]).
    Check,
    /// A transcript, its summary, archive or segment log: the agent's saved history.
    History(&'a str),
    /// An agent's memory record.
    Memory(&'a str),
    GlobalMemory,
    Other,
}

fn kind_of(zone: &str) -> Kind<'_> {
    if zone == GLOBAL_MEMORY_ZONE {
        return Kind::GlobalMemory;
    }
    if zone == FRAMES_ZONE {
        return Kind::Frames;
    }
    if zone == CHECK_ZONE {
        return Kind::Check;
    }
    if let Some(id) = zone.strip_prefix("agent-uid:").and_then(|z| z.strip_suffix(":memory")) {
        return Kind::Memory(id);
    }
    agent_of(zone).map_or(Kind::Other, Kind::History)
}

/// [`note_corrupt`] when `fs` is the shared store itself, which a reader of
/// either store (the index code takes a store and a zone) cannot tell otherwise;
/// false, and nothing marked, for any other store.
pub fn note_if_shared(fs: &crate::backend::storage::filestore::FileStore, zone: &str, op: &str, e: &StoreError) -> bool {
    is_shared(fs) && note_corrupt(zone, op, e)
}

fn is_shared(fs: &crate::backend::storage::filestore::FileStore) -> bool {
    #[cfg(any(test, feature = "test-support"))]
    {
        if test_support::registered(fs) {
            return true;
        }
    }
    crate::backend::agent_session::global_transcript_store().is_some_and(|g| std::ptr::eq(g.as_ref(), fs))
}

/// The agent's id in an `agent:<id>:current` (or `:archive:`) zone.
///
/// A transcript zone is keyed by the agent's id (`agentId` in the block's meta, the
/// agent's own `definition_id`) and a segment log by its `AGENTMUX_AGENT_UID`
/// (`db_agents.id`, see `Controller::stable_agent_uid`). The code names both as the
/// agent's own id; if they ever differ for an agent, it gets a notice for each.
fn agent_of(zone: &str) -> Option<&str> {
    zone.strip_prefix("agent:")
        .or_else(|| zone.strip_prefix("agent-uid:"))?
        .split(':')
        .next()
        .filter(|id| !id.is_empty())
}

/// Whose data `zone` holds, for a sentence.
pub(super) fn owner_of(zone: &str) -> String {
    match kind_of(zone) {
        // Only the id of the agent's bundle. (`:provider` does hold conversation, imported from the provider's own files.)
        Kind::History(_) if zone.ends_with(":bundle") => "other saved data".to_string(),
        Kind::History(id) => format!("the saved history of agent {}", short(id)),
        Kind::Memory(id) => format!("the memory record of agent {}", short(id)),
        _ if zone.starts_with("global-memory") => "the saved history of Global Memory".to_string(),
        _ => "other saved data".to_string(),
    }
}

fn short(id: &str) -> &str {
    id.char_indices().nth(8).map_or(id, |(i, _)| &id[..i])
}

/// What the person can do, and what AgentMux does then.
const REPAIR: &str = "AgentMux rebuilds the shared database from the pages it can still read the next time it starts with no other AgentMux running, so quit every AgentMux window and start it again. If anything can't be read, the damaged file is kept beside the new one (filestore.db.damaged-…). Do not delete or move anything in shared/agents/transcripts.";

/// The incident for a damaged zone, as the user is told about it.
pub fn incident_for(zone: &str, op: &str) -> agentmux_common::incidents::Incident {
    let (what, did, lost): (String, Vec<String>, Vec<String>) = match kind_of(zone) {
        Kind::History(id) => (
            format!("Saved history for agent {} is damaged", short(id)),
            vec![
                "AgentMux stopped writing this history to the shared database. New messages are kept in this version's own folder, so nothing new is lost.".to_string(),
                "Until the repair, its history may show only the messages since then.".to_string(),
                REPAIR.to_string(),
            ],
            vec!["Earlier messages on the damaged pages. AgentMux keeps a conversation once, so what can't be read there can't be restored, except from an old copy an older version may have left.".to_string()],
        ),
        Kind::Memory(id) => (
            format!("The saved memory record for agent {} is damaged", short(id)),
            vec![
                "AgentMux stopped using the shared memory record for this agent for now. Its memory files in its own folder are not changed and are used as they are.".to_string(),
                REPAIR.to_string(),
            ],
            vec!["Changes to its memory files since the damage began are not in the shared record, and what was on its damaged pages.".to_string()],
        ),
        Kind::GlobalMemory => (
            "The saved history of Global Memory is damaged".to_string(),
            vec![
                "AgentMux stopped using the shared Global Memory record for now. Global Memory itself, in this version's own store, is not changed.".to_string(),
                REPAIR.to_string(),
            ],
            vec!["Changes to Global Memory since the damage began are not in the shared record, and what was on its damaged pages.".to_string()],
        ),
        Kind::Frames => (
            "The shared history database has damaged pages".to_string(),
            vec![
                "AgentMux has not changed the database: every agent whose history is not on the damaged pages carries on as before.".to_string(),
                "The Storage numbers in History cannot be summed until it is repaired.".to_string(),
                REPAIR.to_string(),
            ],
            vec!["The history on the damaged pages (compressed parts of some agents' earlier conversation). AgentMux keeps a conversation once, so what can't be read there can't be restored, except from an old copy an older version may have left.".to_string()],
        ),
        Kind::Check => (
            "The shared history database is damaged".to_string(),
            vec![
                "AgentMux checks this database when it starts and every 30 minutes, and the check found a problem. Agents carry on, and their new messages are kept.".to_string(),
                REPAIR.to_string(),
            ],
            vec!["Perhaps nothing. The repair finds out: what can't be read on the damaged pages can't be restored, except from an old copy an older version may have left.".to_string()],
        ),
        Kind::Other => (
            format!("Saved data in the shared database ({zone}) is damaged"),
            vec!["AgentMux stopped using that part of the shared database for now.".to_string(), REPAIR.to_string()],
            vec!["What was on its damaged pages.".to_string()],
        ),
    };
    let mut i = agentmux_common::incidents::Incident::new(INCIDENT_KIND, what, "srv");
    i.cause = Some(format!("The shared transcript database reported corruption ({op})."));
    i.did = did;
    i.lost = lost;
    // The full agent id, which `what` shortens: a restart finds the same damage by it.
    i.evidence = i.evidence.map(|e| format!("{e}, {}", zone_tag(zone)));
    i
}

/// What a restart finds the same damage by: the agent, as one notice covers all of its zones
/// (its transcript, segment log and archives), else the zone.
fn zone_tag(zone: &str) -> String {
    match kind_of(zone) {
        Kind::History(id) => format!("agent {id}"),
        Kind::Memory(id) => format!("memory {id}"),
        Kind::GlobalMemory => "global memory".to_string(),
        Kind::Frames => "frame table".to_string(),
        Kind::Check => "whole database".to_string(),
        Kind::Other => format!("zone {zone}"),
    }
}

static TOLD: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// True the first time `tag` is asked: the agent is told once for all of its zones.
fn first_to_tell(tag: &str) -> bool {
    let mut told = TOLD.lock().unwrap_or_else(|e| e.into_inner());
    if told.iter().any(|t| t == tag) {
        return false;
    }
    told.push(tag.to_string());
    true
}

/// What the agent is told, once. A repair that is not asked for is not promised to it.
fn agent_note(asked: Asked) -> String {
    let user = match asked {
        Asked::Yes => "AgentMux rebuilds the shared database the next time it starts with no other AgentMux running: if the user asks, tell them to quit every AgentMux window and start it again, and not to delete the shared transcripts folder.",
        Asked::GivenUp | Asked::Unsaved => "If the user asks, tell them not to delete the shared transcripts folder.",
    };
    format!(
        "[AgentMux] The saved copy of your conversation history in the shared transcript database is damaged (the database reported corruption). \
         AgentMux has stopped writing it there and keeps new messages in its own copy, so nothing new is lost; your own session context is not affected. \
         Until it is repaired, reading your history back may give only the messages since then, and some earlier ones may not come back. \
         You need not do anything. {user}"
    )
}

/// What the person is told in place of the coming repair, when the last one failed.
fn no_repair_soon(incident: &mut agentmux_common::incidents::Incident) {
    incident.did.retain(|line| line != REPAIR);
    incident.did.push("The last repair of this database failed, so AgentMux doesn't try again at every start: it does a week after that one, or as soon as an agent's own history turns out to be damaged. Do not delete or move anything in shared/agents/transcripts.".to_string());
}

/// The unacknowledged incidents in `dir` for the same agent (or store) as `zone`.
fn open_incidents(dir: &Path, zone: &str) -> Vec<agentmux_common::incidents::Incident> {
    let mut all = agentmux_common::incidents::read(&dir.join(agentmux_common::incidents::FILE_NAME), 200);
    all.retain(|i| i.kind == INCIDENT_KIND && i.acknowledged_at_ms.is_none() && i.evidence.as_deref().is_some_and(|e| e.ends_with(&zone_tag(zone))));
    all
}

/// Whether the incident tells the person to start AgentMux again for the repair.
fn asks_for_a_restart(incident: &agentmux_common::incidents::Incident) -> bool {
    incident.did.iter().any(|line| line.contains("quit every AgentMux window"))
}

/// Writes the incident to `incidents.jsonl` in `dir` unless an unacknowledged one for the same agent is already there that says
/// the same of the repair (a restart finds the same damage again). One that says otherwise is closed: the person would follow
/// what no longer holds.
pub fn write_incident(dir: &Path, zone: &str, incident: agentmux_common::incidents::Incident) -> Option<agentmux_common::incidents::Incident> {
    let path = dir.join(agentmux_common::incidents::FILE_NAME);
    let open = open_incidents(dir, zone);
    if open.iter().any(|i| asks_for_a_restart(i) == asks_for_a_restart(&incident)) {
        return None;
    }
    // The new one first: if it can't be written, the old one stays.
    if let Err(e) = agentmux_common::incidents::append(&path, &incident) {
        tracing::warn!(error = %e, zone = %zone, "shared transcript store: couldn't record the damage as an incident");
        return None;
    }
    for old in &open {
        if let Err(e) = agentmux_common::incidents::append_ack(&path, &old.id, incident.at_ms) {
            tracing::warn!(error = %e, id = %old.id, "shared transcript store: couldn't close the earlier notice of the damage");
        }
    }
    Some(incident)
}

/// Shows `incident` in every open window now, or takes it away there when it is acknowledged. One not published here (already open from an
/// earlier start, or no window yet) is shown from the file when a window starts.
fn publish(incident: &agentmux_common::incidents::Incident) {
    if let Some(broker) = BROKER.get() {
        publish_to(broker, incident);
    }
}

fn publish_to(broker: &crate::backend::mps::Broker, incident: &agentmux_common::incidents::Incident) {
    broker.publish_event::<crate::backend::mps_events::IncidentRecorded>(&incident.into(), vec![], 0);
}

/// Ask for the shared store to be rebuilt at the next start that finds no other srv running
/// (`filestore::repair`). Not from a unit test: it would write beside the real store.
fn request_repair(zone: &str, op: &str) -> Asked {
    #[cfg(not(any(test, feature = "test-support")))]
    if let Some(dir) = crate::registry::resolve_shared_transcripts_dir() {
        return ask_in(&dir, zone, op, agentmux_common::time::now_ms_u64());
    }
    #[cfg(any(test, feature = "test-support"))]
    let _ = (zone, op);
    Asked::Yes
}

/// [`request_repair`] of the store in `dir`.
#[cfg_attr(all(feature = "test-support", not(test)), allow(dead_code))]
fn ask_in(dir: &Path, zone: &str, op: &str, now_ms: u64) -> Asked {
    use crate::backend::storage::filestore::repair;
    let db = dir.join("filestore.db");
    let asked = match zone {
        CHECK_ZONE => repair::request_by_check(&db, now_ms),
        FRAMES_ZONE => repair::request(&db, op, None, now_ms).map(|()| true),
        _ => repair::request(&db, op, Some(zone), now_ms).map(|()| true),
    };
    match asked {
        Ok(true) => Asked::Yes,
        Ok(false) => {
            tracing::warn!("shared transcript store: the last repair failed; the regular check asks for another a week after it");
            Asked::GivenUp
        }
        Err(e) => {
            tracing::warn!(error = %e, "shared transcript store: couldn't ask for a repair");
            Asked::Unsaved
        }
    }
}

/// What the person is told in place of the coming repair, when it couldn't be asked for.
fn repair_unsaved(incident: &mut agentmux_common::incidents::Incident) {
    incident.did.retain(|line| line != REPAIR);
    incident.did.push("AgentMux couldn't save the request for a repair, so restarting doesn't repair it yet. It asks again when it next finds the damage. Do not delete or move anything in shared/agents/transcripts.".to_string());
}

/// `told` again, saying that no repair is coming soon, for one that asks for a restart.
pub(super) fn without_a_repair(told: &agentmux_common::incidents::Incident) -> Option<agentmux_common::incidents::Incident> {
    if !asks_for_a_restart(told) {
        return None;
    }
    let mut again = agentmux_common::incidents::Incident::new(INCIDENT_KIND, told.what.clone(), "srv");
    (again.cause, again.did, again.lost, again.evidence) = (told.cause.clone(), told.did.clone(), told.lost.clone(), told.evidence.clone());
    no_repair_soon(&mut again);
    Some(again)
}

/// The notice of damage to `zone`, saying what came of asking for a repair.
fn incident_when(zone: &str, op: &str, asked: Asked) -> agentmux_common::incidents::Incident {
    let mut incident = incident_for(zone, op);
    match asked {
        Asked::Yes => {}
        Asked::GivenUp => no_repair_soon(&mut incident),
        Asked::Unsaved => repair_unsaved(&mut incident),
    }
    incident
}

/// Tells the person of the damage; `asked` is what came of asking for a repair.
fn tell_person(zone: &str, op: &str, asked: Asked) {
    let incident = incident_when(zone, op, asked);
    let Some(dir) = std::env::var_os("AGENTMUX_DATA_DIR").filter(|d| !d.is_empty()) else {
        tracing::warn!(zone = %zone, "shared transcript store: no data folder to record the damage in");
        return;
    };
    let open = open_incidents(Path::new(&dir), zone);
    if let Some(incident) = write_incident(Path::new(&dir), zone, incident) {
        for mut old in open {
            old.acknowledged_at_ms = Some(incident.at_ms);
            publish(&old);
        }
        publish(&incident);
    }
}

fn announce(zone: &str, op: &str) {
    let asked = request_repair(zone, op);
    tell_person(zone, op, asked);
    // Only the agent's saved history is news to the agent; a memory record is not.
    let Kind::History(id) = kind_of(zone) else { return };
    let id = id.to_string();
    if !first_to_tell(&zone_tag(zone)) {
        return;
    }
    let text = agent_note(asked);
    let tell = move || {
        let handler = crate::backend::reactive::get_global_handler();
        // It asks nothing of the agent, so it waits for its next turn.
        if let Err(e) = handler.hold_system_note(&id, "transcript-damage", &text) {
            // Not running, or not registered yet: the incident has told the user.
            tracing::info!(agent = %id, error = %e, "shared transcript store: the agent wasn't told about the damage");
        }
    };
    // The caller may hold a lock of the transcript path: tell from a thread of its own.
    if let Err(e) = std::thread::Builder::new().name("transcript-damage-note".into()).spawn(tell) {
        tracing::warn!(error = %e, "shared transcript store: couldn't start the note to the agent");
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use crate::backend::storage::filestore::FileStore;
    use std::sync::Mutex;

    /// Makes every access to the store fail with SQLite's own `SQLITE_CORRUPT`, as
    /// in a process that starts on a damaged file: the schema's root pages are
    /// pointed past the end of the file, which is what a damaged page looks like
    /// to a query that walks it.
    pub fn corrupt(fs: &FileStore) {
        fs.drop_cache_for_test();
        break_tables(fs);
    }

    /// [`corrupt`] for a process that already holds the zone's file in its cache
    /// (`stat` answers from it): the damage shows on the first read of the database.
    pub fn corrupt_behind_the_cache(fs: &FileStore) {
        break_tables(fs);
    }

    fn break_tables(fs: &FileStore) {
        let conn = fs.conn().lock().unwrap();
        let version: i64 = conn.query_row("PRAGMA schema_version", [], |r| r.get(0)).unwrap();
        // A new schema version makes the connection read the schema again, with the
        // changed root pages; without it the parsed one stays in use.
        conn.execute_batch(&format!(
            "PRAGMA writable_schema=ON;
             UPDATE sqlite_master SET rootpage=99999 WHERE type='table' AND name IN ('db_wave_file','db_file_data');
             PRAGMA schema_version={};
             PRAGMA writable_schema=OFF;",
            version + 1
        ))
        .unwrap();
    }

    thread_local! {
        static GLOBAL: std::cell::RefCell<Option<std::sync::Arc<FileStore>>> = const { std::cell::RefCell::new(None) };
    }

    pub(crate) fn global_override() -> Option<std::sync::Arc<FileStore>> {
        GLOBAL.with(|g| g.borrow().clone())
    }

    /// Makes `fs` the shared store for [`super::global_for`] on this thread while the guard lives,
    /// and recognised as the shared one by [`super::note_if_shared`].
    pub(crate) struct UseGlobal(Shared);

    pub(crate) fn use_global(fs: &std::sync::Arc<FileStore>) -> UseGlobal {
        GLOBAL.with(|g| *g.borrow_mut() = Some(fs.clone()));
        UseGlobal(register(fs))
    }

    impl Drop for UseGlobal {
        fn drop(&mut self) {
            GLOBAL.with(|g| *g.borrow_mut() = None);
        }
    }

    /// SQLite's `SQLITE_CORRUPT`, as a store error.
    pub(crate) fn corrupt_error() -> crate::backend::storage::error::StoreError {
        crate::backend::storage::error::StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some("database disk image is malformed".into()),
        ))
    }

    static SHARED: Mutex<Vec<usize>> = Mutex::new(Vec::new());

    /// Stands in for the process-global shared store while it lives: stores the
    /// index code is given are recognised as the shared one by address.
    pub struct Shared(usize);

    pub fn register(fs: &FileStore) -> Shared {
        let addr = fs as *const FileStore as usize;
        SHARED.lock().unwrap().push(addr);
        Shared(addr)
    }

    pub(crate) fn registered(fs: &FileStore) -> bool {
        SHARED.lock().unwrap().contains(&(fs as *const FileStore as usize))
    }

    impl Drop for Shared {
        fn drop(&mut self) {
            SHARED.lock().unwrap().retain(|a| *a != self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::filestore::FileStore;

    fn corrupt_error() -> StoreError {
        StoreError::Sqlite(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some("database disk image is malformed".into()),
        ))
    }

    #[test]
    fn only_a_corrupt_database_is_corrupt() {
        assert!(is_corrupt(&corrupt_error()));
        assert!(!is_corrupt(&StoreError::NotFound));
        assert!(!is_corrupt(&StoreError::Other("database disk image is malformed".into())));
        let busy = StoreError::Sqlite(rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_BUSY), None));
        assert!(!is_corrupt(&busy));
    }

    #[test]
    fn a_zone_is_marked_once() {
        let d = Damaged::new();
        assert!(!d.contains("agent:a:current"));
        assert!(d.mark("agent:a:current"));
        assert!(!d.mark("agent:a:current"));
        assert!(d.contains("agent:a:current") && !d.contains("agent:b:current"));
        assert_eq!(d.count(), 1);
        assert!(d.mark("agent:b:current"));
        assert_eq!(d.count(), 2);
    }

    #[test]
    fn a_corrupt_error_marks_the_zone_and_other_errors_do_not() {
        let zone = "agent:note-corrupt-1:current";
        assert!(!note_corrupt(zone, "append", &StoreError::NotFound));
        assert!(!is_damaged(zone));
        assert!(note_corrupt(zone, "append", &corrupt_error()));
        assert!(is_damaged(zone));
        let n = damaged_count();
        assert!(note_corrupt(zone, "tail read", &corrupt_error()), "still reported as corrupt");
        assert_eq!(damaged_count(), n, "a zone already marked is not marked again");
    }

    #[test]
    fn the_incident_names_the_agent_and_what_was_done() {
        let i = incident_for("agent:4775c42b-aaaa-bbbb:current", "append");
        assert_eq!(i.kind, INCIDENT_KIND);
        assert_eq!(i.what, "Saved history for agent 4775c42b is damaged");
        assert!(i.cause.as_deref().unwrap().contains("append"));
        let did = i.did.join(" ");
        assert!(did.contains("stopped writing") && did.contains("New messages are kept") && did.contains("quit every AgentMux window"), "{did}");
        assert!(i.lost.join(" ").contains("can't be restored"), "a conversation is kept once: {:?}", i.lost);
    }

    #[test]
    fn what_the_regular_check_finds_is_its_own_incident_and_stops_no_agents_writes() {
        let dir = tempfile::tempdir().unwrap();
        let i = write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).expect("told");
        assert_eq!((i.kind.as_str(), i.what.as_str()), (INCIDENT_KIND, "The shared history database is damaged"));
        assert!(i.did.join(" ").contains("quit every AgentMux window"));
        assert!(write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).is_none(), "the next start's check finds the same");
        assert!(write_incident(dir.path(), "agent:check-incident-1:current", incident_for("agent:check-incident-1:current", "append")).is_some(), "an agent's own damage is still told");

        let mut later = incident_for(CHECK_ZONE, "quick_check");
        no_repair_soon(&mut later);
        let did = later.did.join(" ");
        assert!(did.contains("a week after") && !did.contains("quit every AgentMux window"), "no repair is promised: {did}");

        // Once no repair is coming, the open notice that asks for a restart gives way to one that doesn't, and back.
        let path = dir.path().join(agentmux_common::incidents::FILE_NAME);
        let open = || -> Vec<bool> { open_incidents(dir.path(), CHECK_ZONE).iter().map(asks_for_a_restart).collect() };
        assert_eq!(open(), [true]);
        assert!(write_incident(dir.path(), CHECK_ZONE, later.clone()).is_some());
        assert_eq!(open(), [false], "the earlier one is closed");
        assert!(write_incident(dir.path(), CHECK_ZONE, later).is_none(), "told once");
        assert!(write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).is_some());
        assert_eq!((open(), agentmux_common::incidents::read(&path, 50).len()), (vec![true], 4), "the agent's own notice is left alone");

        note_check("row 1 missing from index");
        note_check("row 1 missing from index");
        assert!(is_damaged(CHECK_ZONE) && !is_damaged("agent:check-incident-2:current"));
    }

    #[test]
    fn each_check_asks_again_for_a_repair_until_one_is_asked_for() {
        let (mut last, mut asks) = (None, 0);
        let mut check = |answer: Asked| {
            check_news(&mut last, || {
                asks += 1;
                answer
            })
        };
        assert_eq!(check(Asked::GivenUp), Some(Asked::GivenUp), "the first check that finds damage tells");
        assert_eq!(check(Asked::GivenUp), None, "asked again, and nothing new to say");
        assert_eq!(check(Asked::Yes), Some(Asked::Yes), "the week is over: told again");
        assert_eq!(check(Asked::Yes), None);
        assert_eq!(asks, 3, "a repair that is asked for is not asked for again");
    }

    #[test]
    fn a_repair_that_cannot_be_asked_for_is_not_promised_and_is_asked_for_again() {
        let dir = tempfile::tempdir().unwrap();
        let zone = "agent:unsaved-1:current";
        let asked = ask_in(&dir.path().join("no-such-folder"), zone, "append", 1);
        let mut last = None;
        assert_eq!(check_news(&mut last, || asked), Some(asked), "the person is still told of the damage");
        assert_eq!(check_news(&mut last, || ask_in(dir.path(), zone, "append", 2)), Some(Asked::Yes), "and it is asked for again");
        let did = incident_when(zone, "append", asked).did.join(" ");
        assert!(did.contains("couldn't save the request") && !did.contains("quit every AgentMux window"), "no repair is promised: {did}");
    }

    #[test]
    fn the_incident_is_written_once_until_it_is_acknowledged() {
        let dir = tempfile::tempdir().unwrap();
        let zone = "agent:incident-once-1:current";
        write_incident(dir.path(), zone, incident_for(zone, "append"));
        write_incident(dir.path(), zone, incident_for(zone, "tail read"));
        let path = dir.path().join(agentmux_common::incidents::FILE_NAME);
        let all = agentmux_common::incidents::read(&path, 50);
        assert_eq!(all.len(), 1, "a second start finds the same damage: no second notice");
        write_incident(dir.path(), "agent:incident-once-2:current", incident_for("agent:incident-once-2:current", "append"));
        assert_eq!(agentmux_common::incidents::read(&path, 50).len(), 2, "another agent's damage is its own incident");
        agentmux_common::incidents::append_ack(&path, &all[0].id, 1).unwrap();
        write_incident(dir.path(), zone, incident_for(zone, "append"));
        assert_eq!(agentmux_common::incidents::read(&path, 50).len(), 3, "after the user closed it, new damage is told again");
    }

    #[test]
    fn the_agent_note_is_a_system_note_that_says_what_to_do() {
        let t = agent_note(Asked::Yes);
        assert!(t.starts_with("[AgentMux] "));
        assert!(t.contains("own copy") && t.contains("quit every AgentMux window") && t.contains("not to delete"));
    }

    #[test]
    fn the_agent_is_not_promised_a_repair_that_is_not_asked_for() {
        for asked in [Asked::GivenUp, Asked::Unsaved] {
            let t = agent_note(asked);
            assert!(t.starts_with("[AgentMux] ") && t.contains("not to delete"), "{t}");
            assert!(!t.contains("rebuilds") && !t.contains("quit every AgentMux window"), "{asked:?}: {t}");
        }
    }

    #[test]
    fn sqlite_reports_the_injected_damage_as_corrupt() {
        // The helpers the path tests rely on: a real SQLITE_CORRUPT from a real query.
        let fs = FileStore::open_in_memory().unwrap();
        fs.make_file("z", "output", Default::default(), Default::default()).unwrap();
        fs.append_lines("z", "output", b"{\"a\":1}
").unwrap();
        test_support::corrupt_behind_the_cache(&fs);
        assert!(fs.stat("z", "output").unwrap().is_some(), "answered from the cache");
        let e = fs.read_bytes_db("z", "output", 0, 8).unwrap_err();
        assert!(is_corrupt(&e), "{e:?}");

        let fs = FileStore::open_in_memory().unwrap();
        fs.make_file("z", "output", Default::default(), Default::default()).unwrap();
        test_support::corrupt(&fs);
        let e = fs.stat("z", "output").unwrap_err();
        assert!(is_corrupt(&e), "{e:?}");
    }

    #[test]
    fn only_the_shared_store_marks_a_zone_from_a_reader_that_takes_any_store() {
        let own = FileStore::open_in_memory().unwrap();
        let shared = FileStore::open_in_memory().unwrap();
        let _guard = test_support::register(&shared);
        assert!(!note_if_shared(&own, "agent:shared-only-1:current", "index read", &corrupt_error()));
        assert!(!is_damaged("agent:shared-only-1:current"), "a block's own store is not the shared one");
        assert!(note_if_shared(&shared, "agent:shared-only-1:current", "index read", &corrupt_error()));
        assert!(is_damaged("agent:shared-only-1:current"));
    }

    #[test]
    fn an_index_rebuild_that_hits_a_corrupt_part_marks_the_zone() {
        use crate::backend::storage::filestore::{FileMeta, FileOpts};
        let zone = "agent:index-corrupt-1:current";
        let gfs = FileStore::open_in_memory().unwrap();
        gfs.make_file(zone, "output", FileMeta::default(), FileOpts::default()).unwrap();
        gfs.append_lines(zone, "output", b"{\"a\":1}
{\"b\":2}
").unwrap();
        let _guard = test_support::register(&gfs);
        test_support::corrupt(&gfs);
        assert_eq!(crate::backend::blockcontroller::shell::extend_output_idx(&gfs, zone), None);
        assert!(is_damaged(zone), "the rebuild's read error is the corruption");
    }

    #[test]
    fn a_rebuild_on_a_store_that_is_not_the_shared_one_marks_nothing() {
        use crate::backend::storage::filestore::{FileMeta, FileOpts};
        let zone = "agent:index-corrupt-own-1:current";
        let own = FileStore::open_in_memory().unwrap();
        own.make_file(zone, "output", FileMeta::default(), FileOpts::default()).unwrap();
        own.append_lines(zone, "output", b"{\"a\":1}
").unwrap();
        test_support::corrupt(&own);
        assert_eq!(crate::backend::blockcontroller::shell::extend_output_idx(&own, zone), None);
        assert!(!is_damaged(zone));
    }

    #[test]
    fn a_recorded_incident_goes_to_the_open_windows_as_a_typed_event() {
        use crate::backend::mps::{Broker, MuxEvent};
        let broker = Broker::new();
        let seen = std::sync::Arc::new(Mutex::new(Vec::<MuxEvent>::new()));
        let s2 = seen.clone();
        broker.add_observer(std::sync::Arc::new(move |e: &MuxEvent| s2.lock().unwrap().push(e.clone())));
        let incident = incident_for("agent:live-toast-1:current", "append");
        publish_to(&broker, &incident);
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].event, EVENT_INCIDENT_RECORDED);
        assert!(seen[0].scopes.is_empty(), "to every window, not one pane's");
        let data = seen[0].data.clone().unwrap();
        assert_eq!(data["id"], incident.id);
        assert_eq!(data["kind"], INCIDENT_KIND);
        assert_eq!(data["what"], incident.what);
        assert_eq!(data["did"].as_array().unwrap().len(), incident.did.len());
        assert!(data.get("acknowledged_at_ms").is_none(), "{data}");
    }

    #[test]
    fn a_memory_record_and_global_memory_are_told_in_their_own_words() {
        let h = incident_for("agent:kinds-1:current", "append");
        let m = incident_for(&memory_zone("kinds-1"), "bundle record");
        let g = incident_for(GLOBAL_MEMORY_ZONE, "global memory import");
        assert_eq!(h.what, "Saved history for agent kinds-1 is damaged");
        assert_eq!(m.what, "The saved memory record for agent kinds-1 is damaged");
        assert_eq!(g.what, "The saved history of Global Memory is damaged");
        for i in [&m, &g] {
            let did = i.did.join(" ");
            assert!(did.contains("stopped using") && did.contains("quit every AgentMux window"), "{did}");
            assert!(!did.contains("own copy"), "a memory record has no copy of its own to read: {did}");
        }
        // Three notices for one agent that is hurt three ways: none hides another.
        let tags = [zone_tag("agent:kinds-1:current"), zone_tag(&memory_zone("kinds-1")), zone_tag(GLOBAL_MEMORY_ZONE)];
        assert_eq!(tags.iter().collect::<std::collections::HashSet<_>>().len(), 3, "{tags:?}");
    }

    #[test]
    fn an_agent_is_told_once_for_all_of_its_zones() {
        assert!(first_to_tell(&zone_tag("agent:told-once-1:current")));
        assert!(!first_to_tell(&zone_tag("agent:told-once-1:archive:17")), "its archive zone: same agent");
        assert!(!first_to_tell(&zone_tag("agent-uid:told-once-1:segments")), "its segment log: same agent id");
        assert!(first_to_tell(&zone_tag("agent:told-once-2:current")), "another agent is told");
    }

    #[test]
    fn only_an_incident_that_was_written_is_published() {
        let dir = tempfile::tempdir().unwrap();
        let zone = "agent:live-toast-2:current";
        assert!(write_incident(dir.path(), zone, incident_for(zone, "append")).is_some());
        assert!(write_incident(dir.path(), zone, incident_for(zone, "tail read")).is_none(), "already open: shown from the file, not again");
    }
}
