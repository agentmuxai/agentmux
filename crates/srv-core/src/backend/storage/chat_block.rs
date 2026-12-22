// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Chat's block list (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.4). A person blocks a person or an agent:
//! what the blocked principal writes is still stored and still seen by everyone else, but the blocker's reads mark it
//! `collapsed`, and it is left out of the blocker's unread and mention counts (and so out of their notifications). The
//! block is the blocker's own: the blocked principal is never told, a post of theirs is never refused (a refusal would say
//! they are blocked), and no membership changes. Only a person has a block list: an agent blocks nobody.

use rusqlite::{params, Connection, OptionalExtension};

use super::store::Store;
use crate::backend::chat::{valid_principal_id, ChatError, ChatMessage, ChatPrincipal, ChatPrincipalKind};

/// The table, created with Chat's others.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS chat_block (
        blocker_kind TEXT NOT NULL,
        blocker_id   TEXT NOT NULL,
        kind         TEXT NOT NULL,
        id           TEXT NOT NULL,
        name         TEXT NOT NULL DEFAULT '',
        created      INTEGER NOT NULL,
        PRIMARY KEY (blocker_kind, blocker_id, kind, id)
    );";

/// Create the table (on an open connection).
pub(crate) fn apply_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(SCHEMA)
}

/// The `kind:id` of a principal key, checked.
fn split(key: &str) -> Result<(ChatPrincipalKind, String), ChatError> {
    let invalid = || ChatError::Invalid("a principal is named kind:id".to_string());
    let (kind, id) = key.split_once(':').ok_or_else(invalid)?;
    if !valid_principal_id(id) {
        return Err(invalid());
    }
    Ok((ChatPrincipalKind::parse(kind).ok_or_else(invalid)?, id.to_string()))
}

/// Marks each of `messages` the reader has blocked the author of. A reader who is not a person blocks nobody.
pub(crate) fn mark_collapsed(conn: &Connection, me: &ChatPrincipal, messages: &mut [ChatMessage]) -> Result<(), ChatError> {
    if me.kind != ChatPrincipalKind::Person || messages.is_empty() {
        return Ok(());
    }
    let mut stmt = conn.prepare("SELECT 1 FROM chat_block WHERE blocker_kind = ?1 AND blocker_id = ?2 AND kind = ?3 AND id = ?4")?;
    for m in messages.iter_mut() {
        m.collapsed = stmt.exists(params![me.kind.as_str(), me.id, m.author.kind.as_str(), m.author.id])?;
    }
    Ok(())
}

impl Store {
    /// `me` blocks `principal_key`. Only a person blocks, and nobody blocks themselves. Blocking again changes nothing.
    pub fn chat_block(&self, me: &ChatPrincipal, principal_key: &str, now_ms: i64) -> Result<(), ChatError> {
        if me.kind != ChatPrincipalKind::Person {
            return Err(ChatError::Forbidden("only a person blocks".to_string()));
        }
        let (kind, id) = split(principal_key)?;
        if kind == me.kind && id == me.id {
            return Err(ChatError::Invalid("you cannot block yourself".to_string()));
        }
        let conn = self.conn().lock().unwrap();
        // The name the person saw them under, kept so the list can show it after they have left every conversation.
        let name: Option<String> = conn
            .query_row("SELECT name FROM chat_member WHERE kind = ?1 AND id = ?2 AND name <> '' LIMIT 1", params![kind.as_str(), id], |r| r.get(0))
            .optional()?;
        conn.execute(
            "INSERT OR IGNORE INTO chat_block (blocker_kind, blocker_id, kind, id, name, created) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![me.kind.as_str(), me.id, kind.as_str(), id, name.unwrap_or_default(), now_ms],
        )?;
        Ok(())
    }

    /// `me` stops blocking `principal_key`. Not blocking them already is not an error.
    pub fn chat_unblock(&self, me: &ChatPrincipal, principal_key: &str) -> Result<(), ChatError> {
        let (kind, id) = split(principal_key)?;
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "DELETE FROM chat_block WHERE blocker_kind = ?1 AND blocker_id = ?2 AND kind = ?3 AND id = ?4",
            params![me.kind.as_str(), me.id, kind.as_str(), id],
        )?;
        Ok(())
    }

    /// Fold, among messages that do not come from the store's own table (a repository's channel, the System feed), those
    /// whose author `me` has blocked.
    pub fn chat_fold(&self, me: &ChatPrincipal, messages: &mut [ChatMessage]) -> Result<(), ChatError> {
        let conn = self.conn().lock().unwrap();
        mark_collapsed(&conn, me, messages)
    }

    /// Who `me` has blocked, the most recent first.
    pub fn chat_blocks(&self, me: &ChatPrincipal) -> Result<Vec<ChatPrincipal>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT kind, id, name FROM chat_block WHERE blocker_kind = ?1 AND blocker_id = ?2 ORDER BY created DESC, id")?;
        let rows = stmt.query_map(params![me.kind.as_str(), me.id], |r| {
            let kind: String = r.get(0)?;
            let id: String = r.get(1)?;
            let name: String = r.get(2)?;
            Ok(ChatPrincipal { kind: ChatPrincipalKind::parse(&kind).unwrap_or(ChatPrincipalKind::Person), name: if name.is_empty() { id.clone() } else { name }, id })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }
}
