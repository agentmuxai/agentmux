// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! People: the people you know and what you share with each of them
//! (docs/specs/SPEC_PEOPLE_2026_12_07.md §4.1).
//!
//! Two tables in the identity store (the one the Kanban lives in, so every channel on this computer sees the same
//! people), created on every open with no schema version bump:
//!
//! - `db_people_person`: who is one of your people, by **person id** (`acct:…` when they are signed in, `loc:…` when
//!   they are not; the LAN spec's ids). The display name is a claim of their machine, the nickname is yours alone.
//! - `db_people_share`: one row per thing shared with one person (`person_id`, `kind`, `ref`), with a mode.
//!
//! **One check reads the shares: [`Store::people_may`].** A route that serves another person asks it before every
//! response; nothing else reads `db_people_share` to decide anything. It answers false for anything it cannot show
//! is granted: no row, a revoked row, a person who is not one of your people, a kind or mode it does not know, an
//! unparseable id. Nothing is shared by default: pairing someone adds them to `db_people_person` and gives them
//! nothing.

use std::collections::HashMap;

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::store::Store;
use super::StoreError;

/// The tables, created on every open of the identity store, with no schema version bump (a new table needs no
/// ALTER, and a bump would make every older installed build refuse the shared store).
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_people_person (
        person_id TEXT PRIMARY KEY,
        name      TEXT NOT NULL DEFAULT '',
        nickname  TEXT NOT NULL DEFAULT '',
        sources   TEXT NOT NULL DEFAULT '',
        added_ms  INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE IF NOT EXISTS db_people_share (
        person_id        TEXT NOT NULL,
        kind             TEXT NOT NULL,
        ref              TEXT NOT NULL,
        mode             TEXT NOT NULL,
        granted_by       TEXT NOT NULL DEFAULT '',
        granted_ms       INTEGER NOT NULL DEFAULT 0,
        revoked_ms       INTEGER,
        note             TEXT NOT NULL DEFAULT '',
        origin_person_id TEXT NOT NULL DEFAULT '',
        PRIMARY KEY (person_id, kind, ref)
    );
    CREATE TABLE IF NOT EXISTS db_people_merged (
        into_id   TEXT NOT NULL,
        from_id   TEXT NOT NULL,
        name      TEXT NOT NULL DEFAULT '',
        nickname  TEXT NOT NULL DEFAULT '',
        sources   TEXT NOT NULL DEFAULT '',
        added_ms  INTEGER NOT NULL DEFAULT 0,
        merged_ms INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (into_id, from_id)
    );";

/// The kinds of thing that can be shared with a person.
pub const KINDS: [&str; 5] = ["kanban_board", "audit_agents", "editor_path", "atlas", "agent_message"];

/// Things that are never shareable, so a request to share one is refused by name rather than as an unknown kind
/// (spec guarantee 5): Vault entries (they have their own sharing), credentials and tokens, Terminal panes,
/// anything that runs a command or changes a setting, agent definitions and memory, the Browser's profile.
pub const NEVER_SHAREABLE: [&str; 9] =
    ["vault", "credential", "token", "terminal", "command", "setting", "agent_definition", "agent_memory", "browser"];

/// How long after a revoke a restore (the person page's Undo) is still accepted.
pub const RESTORE_WINDOW_MS: i64 = 60_000;

/// Longest person id or ref accepted.
const MAX_LEN: usize = 4096;

/// What a person may do with a shared thing. `read` is satisfied by a `write` or `co-edit` grant too (writing
/// implies reading); `message` is its own mode, for an agent they may message.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    Read,
    Write,
    CoEdit,
    Message,
}

impl Mode {
    pub fn parse(s: &str) -> Option<Mode> {
        match s {
            "read" => Some(Mode::Read),
            "write" => Some(Mode::Write),
            "co-edit" => Some(Mode::CoEdit),
            "message" => Some(Mode::Message),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Read => "read",
            Mode::Write => "write",
            Mode::CoEdit => "co-edit",
            Mode::Message => "message",
        }
    }

    /// Whether a grant of `self` covers a request for `wanted`.
    fn covers(self, wanted: Mode) -> bool {
        use Mode::*;
        match (self, wanted) {
            (Message, Message) => true,
            (Message, _) | (_, Message) => false,
            (CoEdit, _) => true,
            (Write, Read | Write) => true,
            (Read, Read) => true,
            _ => false,
        }
    }
}

/// The modes this build lets a kind be granted at. Writes by a person to a Kanban board are the spec's PR 7 and
/// co-editing is its own spec: neither is grantable until they exist, so no stored grant ever outruns the code.
fn grantable_modes(kind: &str) -> &'static [Mode] {
    match kind {
        "kanban_board" | "audit_agents" | "editor_path" | "atlas" => &[Mode::Read],
        "agent_message" => &[Mode::Message],
        _ => &[],
    }
}

/// One person you know.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PersonRow {
    pub person_id: String,
    /// The name their machine claims (not proof until you have paired it).
    pub name: String,
    /// Your own name for them; never sent to them.
    pub nickname: String,
    /// How they reach you: `lan`, `cloud`.
    pub sources: Vec<String>,
    pub added_ms: i64,
}

/// One thing shared with one person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShareRow {
    pub person_id: String,
    pub kind: String,
    pub r#ref: String,
    pub mode: String,
    pub granted_by: String,
    pub granted_ms: i64,
    pub note: String,
}

/// A person id is `acct:` or `loc:` and something, one token.
pub fn valid_person_id(id: &str) -> bool {
    let rest = id.strip_prefix("acct:").or_else(|| id.strip_prefix("loc:"));
    id.len() <= MAX_LEN && rest.is_some_and(|r| !r.is_empty()) && !id.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn valid_ref(kind: &str, r: &str) -> bool {
    if r.is_empty() || r.len() > MAX_LEN || r.chars().any(|c| c == '\0') {
        return false;
    }
    // `*` (everything of the kind) is for the Atlas map alone: a board, a path or an agent is always named.
    if r == "*" && kind != "atlas" {
        return false;
    }
    // A shared path is written the way the Editor route resolves it (absolute, no dot segments); the route that
    // takes the grant makes it canonical (`server::people_editor_path::grant_ref`), this keeps any other caller honest.
    kind != "editor_path" || absolute_path_ref(r)
}

/// Whether `r` is an absolute path with no `.` or `..` segment, by text alone (so it holds on every platform).
fn absolute_path_ref(r: &str) -> bool {
    let b = r.as_bytes();
    let rest = if b.first() == Some(&b'/') {
        &r[1..]
    } else if b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\') {
        &r[3..]
    } else {
        return false;
    };
    !rest.split(['/', '\\']).any(|seg| seg == ".." || seg == ".")
}

/// Whether `s` is a Windows drive path (`C:\x` or `C:/x`). Only there is `\` a separator: on Linux and macOS it is an
/// ordinary character in a name, so `/x/docs\secret` is one file in `/x`, not a file inside `/x/docs/`.
fn is_drive_path(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'/' || b[2] == b'\\')
}

/// Whether the folder `folder` (written with a trailing `/`) contains `path`, by components. Both must already be
/// canonical (the route resolves links before it asks); a `..` in `path` is never contained.
fn path_within(folder: &str, path: &str) -> bool {
    let norm = |s: &str| if is_drive_path(s) { s.replace('\\', "/") } else { s.to_string() };
    let (folder, path) = (norm(folder), norm(path));
    if path.split('/').any(|c| c == "..") {
        return false;
    }
    path.starts_with(&folder) && path.len() > folder.len()
}

/// Whether a stored ref covers the ref a request names.
fn ref_covers(kind: &str, stored: &str, asked: &str) -> bool {
    if stored == asked {
        return true;
    }
    match kind {
        "atlas" => stored == "*",
        // A folder is a stored path with a trailing `/`; a file is exact.
        "editor_path" => (stored.ends_with('/') || (is_drive_path(stored) && stored.ends_with('\\'))) && path_within(stored, asked),
        _ => false,
    }
}

fn person_from_row(r: &Row) -> rusqlite::Result<PersonRow> {
    let sources: String = r.get("sources")?;
    Ok(PersonRow {
        person_id: r.get("person_id")?,
        name: r.get("name")?,
        nickname: r.get("nickname")?,
        sources: sources.split(',').filter(|s| !s.is_empty()).map(String::from).collect(),
        added_ms: r.get("added_ms")?,
    })
}

fn share_from_row(r: &Row) -> rusqlite::Result<ShareRow> {
    Ok(ShareRow {
        person_id: r.get("person_id")?,
        kind: r.get("kind")?,
        r#ref: r.get("ref")?,
        mode: r.get("mode")?,
        granted_by: r.get("granted_by")?,
        granted_ms: r.get("granted_ms")?,
        note: r.get("note")?,
    })
}

fn join_sources(list: &[String]) -> String {
    let mut seen: Vec<&str> = Vec::new();
    for s in list {
        let s = s.trim();
        if !s.is_empty() && !s.contains(',') && !seen.contains(&s) {
            seen.push(s);
        }
    }
    seen.sort_unstable();
    seen.join(",")
}

const SHARE_COLS: &str = "person_id, kind, ref, mode, granted_by, granted_ms, note";
const PERSON_COLS: &str = "person_id, name, nickname, sources, added_ms";

fn bad(msg: impl Into<String>) -> StoreError {
    StoreError::Other(format!("INVALID_ARG: {}", msg.into()))
}

impl Store {
    /// Add a person, or update what is known of one: the claimed name and the routes they reach you by (the routes
    /// only grow here). The nickname and the time they were added are kept. Called when a pairing completes or a
    /// cloud invitation is accepted, never by a request from the person themselves.
    pub fn people_person_upsert(&self, p: &PersonRow, now: i64) -> Result<PersonRow, StoreError> {
        if !valid_person_id(&p.person_id) {
            return Err(bad("person_id is acct:… or loc:…"));
        }
        let conn = self.conn.lock().unwrap();
        let existing: Option<PersonRow> = conn
            .query_row(&format!("SELECT {PERSON_COLS} FROM db_people_person WHERE person_id = ?1"), params![p.person_id], person_from_row)
            .optional()?;
        let mut sources = existing.as_ref().map(|e| e.sources.clone()).unwrap_or_default();
        sources.extend(p.sources.iter().cloned());
        let sources = join_sources(&sources);
        let name = if p.name.trim().is_empty() { existing.as_ref().map(|e| e.name.clone()).unwrap_or_default() } else { p.name.trim().to_string() };
        conn.execute(
            "INSERT INTO db_people_person (person_id, name, nickname, sources, added_ms) VALUES (?1, ?2, '', ?3, ?4) \
             ON CONFLICT(person_id) DO UPDATE SET name = excluded.name, sources = excluded.sources",
            params![p.person_id, name, sources, now],
        )?;
        Ok(conn.query_row(&format!("SELECT {PERSON_COLS} FROM db_people_person WHERE person_id = ?1"), params![p.person_id], person_from_row)?)
    }

    /// Every person, oldest first.
    pub fn people_person_list(&self) -> Result<Vec<PersonRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {PERSON_COLS} FROM db_people_person ORDER BY added_ms, person_id"))?;
        let rows = stmt.query_map([], person_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// One person, if they are one of your people.
    pub fn people_person_get(&self, person_id: &str) -> Result<Option<PersonRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(&format!("SELECT {PERSON_COLS} FROM db_people_person WHERE person_id = ?1"), params![person_id], person_from_row)
            .optional()?)
    }

    /// Set your own name for a person. An empty nickname clears it. `false` if they are not one of your people.
    pub fn people_set_nickname(&self, person_id: &str, nickname: &str) -> Result<bool, StoreError> {
        let nickname = nickname.trim();
        if nickname.len() > 200 {
            return Err(bad("a nickname is at most 200 characters"));
        }
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute("UPDATE db_people_person SET nickname = ?2 WHERE person_id = ?1", params![person_id, nickname])? > 0)
    }

    /// `person_id` and every id merged into it, at any depth: the ids one entry in People stands for.
    pub fn people_ids_of(&self, person_id: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "WITH RECURSIVE ids(id) AS (VALUES(?1) UNION SELECT m.from_id FROM db_people_merged m JOIN ids ON m.into_id = ids.id) \
             SELECT id FROM ids",
        )?;
        let rows = stmt.query_map(params![person_id], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Whether People keeps anything under `person_id`: an entry, an id merged into another, or a share.
    pub fn people_knows(&self, person_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM db_people_person WHERE person_id = ?1)
                 OR EXISTS(SELECT 1 FROM db_people_merged WHERE from_id = ?1)
                 OR EXISTS(SELECT 1 FROM db_people_share WHERE person_id = ?1)",
            params![person_id],
            |r| r.get(0),
        )?)
    }

    /// The entry `person_id` is listed under now: itself, or the one it was merged into. `person_id` when neither is listed.
    pub fn people_entry_of(&self, person_id: &str) -> Result<String, StoreError> {
        let conn = self.conn.lock().unwrap();
        let entry = conn
            .query_row(
                "WITH RECURSIVE up(id) AS (VALUES(?1) UNION SELECT m.into_id FROM db_people_merged m JOIN up ON m.from_id = up.id) \
                 SELECT id FROM up WHERE id IN (SELECT person_id FROM db_people_person) LIMIT 1",
                params![person_id],
                |r| r.get::<_, String>(0),
            )
            .optional()?;
        Ok(entry.unwrap_or_else(|| person_id.to_string()))
    }

    /// Remove a person and every grant made to them, together or not at all (the Unpair of the LAN spec §8).
    /// `false` if they were not one of your people.
    pub fn people_remove(&self, person_id: &str) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM db_people_share WHERE person_id = ?1", params![person_id])?;
        tx.execute("DELETE FROM db_people_merged WHERE into_id = ?1 OR from_id = ?1", params![person_id])?;
        let removed = tx.execute("DELETE FROM db_people_person WHERE person_id = ?1", params![person_id])? > 0;
        tx.commit()?;
        Ok(removed)
    }

    /// Grant a person a mode on a thing. Granting again changes the mode and clears a revoke. The person must
    /// already be one of your people, and the kind must be one this build can share at that mode.
    pub fn people_grant(&self, person_id: &str, kind: &str, r#ref: &str, mode: &str, by: &str, note: &str, now: i64) -> Result<ShareRow, StoreError> {
        if NEVER_SHAREABLE.contains(&kind) {
            return Err(bad(format!("{kind} is never shared with another person")));
        }
        if !KINDS.contains(&kind) {
            return Err(bad(format!("unknown kind {kind}")));
        }
        let m = Mode::parse(mode).ok_or_else(|| bad(format!("unknown mode {mode}")))?;
        if !grantable_modes(kind).contains(&m) {
            return Err(bad(format!("{kind} cannot be shared with mode {mode} yet")));
        }
        if !valid_ref(kind, r#ref) {
            return Err(bad("ref is empty, too long, or * for a kind that is always named"));
        }
        let conn = self.conn.lock().unwrap();
        let known: bool = conn.query_row("SELECT 1 FROM db_people_person WHERE person_id = ?1", params![person_id], |_| Ok(true)).optional()?.unwrap_or(false);
        if !known {
            return Err(bad("not one of your people"));
        }
        conn.execute(
            "INSERT INTO db_people_share (person_id, kind, ref, mode, granted_by, granted_ms, revoked_ms, note) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, NULL, ?7) \
             ON CONFLICT(person_id, kind, ref) DO UPDATE SET mode = excluded.mode, granted_by = excluded.granted_by, \
             granted_ms = excluded.granted_ms, revoked_ms = NULL, note = excluded.note",
            params![person_id, kind, r#ref, m.as_str(), by, now, note],
        )?;
        Ok(conn.query_row(&format!("SELECT {SHARE_COLS} FROM db_people_share WHERE person_id = ?1 AND kind = ?2 AND ref = ?3"), params![person_id, kind, r#ref], share_from_row)?)
    }

    /// Stop sharing a thing with a person, from the next request. `false` if it was not shared.
    pub fn people_revoke(&self, person_id: &str, kind: &str, r#ref: &str, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_people_share SET revoked_ms = ?4 WHERE person_id = ?1 AND kind = ?2 AND ref = ?3 AND revoked_ms IS NULL",
            params![person_id, kind, r#ref, now],
        )? > 0)
    }

    /// Undo a revoke made in the last [`RESTORE_WINDOW_MS`]: the same row, with its original time and mode.
    /// `false` if it was not revoked, or too long ago (grant it again instead).
    pub fn people_restore(&self, person_id: &str, kind: &str, r#ref: &str, now: i64) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_people_share SET revoked_ms = NULL WHERE person_id = ?1 AND kind = ?2 AND ref = ?3 \
             AND revoked_ms IS NOT NULL AND ?4 - revoked_ms <= ?5",
            params![person_id, kind, r#ref, now, RESTORE_WINDOW_MS],
        )? > 0)
    }

    /// What is shared with a person now (revoked rows are not listed), oldest first.
    pub fn people_shares(&self, person_id: &str) -> Result<Vec<ShareRow>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {SHARE_COLS} FROM db_people_share WHERE person_id = ?1 AND revoked_ms IS NULL ORDER BY granted_ms, kind, ref"
        ))?;
        let rows = stmt.query_map(params![person_id], share_from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// How many things are shared with each person now.
    pub fn people_share_counts(&self) -> Result<HashMap<String, i64>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT person_id, COUNT(*) FROM db_people_share WHERE revoked_ms IS NULL GROUP BY person_id")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?.collect::<rusqlite::Result<HashMap<_, _>>>()?;
        Ok(rows)
    }

    /// Who a thing is shared with now: the person ids with a live grant on exactly this `kind` and `ref`, oldest
    /// grant first. A person who is no longer one of your people is not listed.
    pub fn people_with(&self, kind: &str, r#ref: &str) -> Result<Vec<String>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT s.person_id FROM db_people_share s JOIN db_people_person p ON p.person_id = s.person_id              WHERE s.kind = ?1 AND s.ref = ?2 AND s.revoked_ms IS NULL ORDER BY s.granted_ms, s.person_id",
        )?;
        let rows = stmt.query_map(params![kind, r#ref], |r| r.get::<_, String>(0))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The agents of yours a person may message (the LAN spec's per-person list of shared agents).
    pub fn people_agents(&self, person_id: &str) -> Result<Vec<String>, StoreError> {
        Ok(self.people_shares(person_id)?.into_iter().filter(|s| s.kind == "agent_message").map(|s| s.r#ref).collect())
    }

    /// **The check.** May `person_id` do `mode` to the thing `r#ref` of `kind`? True only for a person who is one of
    /// your people with an unrevoked grant that covers the request; false for everything else, and on any error.
    /// A `read` request is covered by a read grant (or a wider one); `message` only by a message grant.
    pub fn people_may(&self, person_id: &str, kind: &str, r#ref: &str, mode: &str) -> bool {
        self.people_may_inner(person_id, kind, r#ref, mode).unwrap_or(false)
    }

    fn people_may_inner(&self, person_id: &str, kind: &str, r#ref: &str, mode: &str) -> Result<bool, StoreError> {
        let (Some(wanted), true, true) = (Mode::parse(mode), KINDS.contains(&kind), valid_person_id(person_id)) else {
            return Ok(false);
        };
        if r#ref.is_empty() || r#ref.len() > MAX_LEN {
            return Ok(false);
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT s.ref, s.mode FROM db_people_share s JOIN db_people_person p ON p.person_id = s.person_id \
             WHERE s.person_id = ?1 AND s.kind = ?2 AND s.revoked_ms IS NULL",
        )?;
        let rows = stmt.query_map(params![person_id, kind], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows.iter().any(|(stored, m)| Mode::parse(m).is_some_and(|g| g.covers(wanted)) && ref_covers(kind, stored, r#ref)))
    }

    /// Fold one person into another who is the same human (the same person reached by two ids): the grants move to
    /// `into`, the routes join, and what is needed to split them again is kept. Where `into` already has a grant
    /// for the same thing it keeps its own. `false` if either is not one of your people, or they are the same.
    pub fn people_merge(&self, from_id: &str, into_id: &str, now: i64) -> Result<bool, StoreError> {
        if from_id == into_id {
            return Ok(false);
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let get = |id: &str| -> Result<Option<PersonRow>, rusqlite::Error> {
            tx.query_row(&format!("SELECT {PERSON_COLS} FROM db_people_person WHERE person_id = ?1"), params![id], person_from_row).optional()
        };
        let (Some(from), Some(into)) = (get(from_id)?, get(into_id)?) else {
            return Ok(false);
        };
        tx.execute(
            "INSERT OR REPLACE INTO db_people_merged (into_id, from_id, name, nickname, sources, added_ms, merged_ms) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![into_id, from_id, from.name, from.nickname, join_sources(&from.sources), from.added_ms, now],
        )?;
        // Moved rows remember where they came from; a row `into` already holds stays as it is and `from`'s is
        // dropped (a split cannot bring that one back, and it said the same thing).
        tx.execute(
            "UPDATE OR IGNORE db_people_share SET origin_person_id = person_id, person_id = ?2 WHERE person_id = ?1",
            params![from_id, into_id],
        )?;
        tx.execute("DELETE FROM db_people_share WHERE person_id = ?1", params![from_id])?;
        let mut sources = into.sources.clone();
        sources.extend(from.sources.iter().cloned());
        tx.execute("UPDATE db_people_person SET sources = ?2 WHERE person_id = ?1", params![into_id, join_sources(&sources)])?;
        tx.execute("DELETE FROM db_people_person WHERE person_id = ?1", params![from_id])?;
        tx.commit()?;
        Ok(true)
    }

    /// Undo a [`Store::people_merge`]: `from_id` is a person again, with the grants that came from them. `false`
    /// if there is no merge of `from_id` into `into_id` to undo.
    pub fn people_split(&self, from_id: &str, into_id: &str) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let Some(m): Option<PersonRow> = tx
            .query_row(
                "SELECT from_id AS person_id, name, nickname, sources, added_ms FROM db_people_merged WHERE into_id = ?1 AND from_id = ?2",
                params![into_id, from_id],
                person_from_row,
            )
            .optional()?
        else {
            return Ok(false);
        };
        let taken: bool = tx.query_row("SELECT 1 FROM db_people_person WHERE person_id = ?1", params![from_id], |_| Ok(true)).optional()?.unwrap_or(false);
        if taken {
            return Ok(false);
        }
        tx.execute(
            "INSERT INTO db_people_person (person_id, name, nickname, sources, added_ms) VALUES (?1, ?2, ?3, ?4, ?5)",
            params![from_id, m.name, m.nickname, join_sources(&m.sources), m.added_ms],
        )?;
        tx.execute(
            "UPDATE db_people_share SET person_id = ?1, origin_person_id = '' WHERE person_id = ?2 AND origin_person_id = ?1",
            params![from_id, into_id],
        )?;
        tx.execute("DELETE FROM db_people_merged WHERE into_id = ?1 AND from_id = ?2", params![into_id, from_id])?;
        tx.commit()?;
        Ok(true)
    }
}

#[cfg(test)]
#[path = "people_tests.rs"]
mod tests;
