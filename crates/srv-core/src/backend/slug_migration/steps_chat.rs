// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! S6 for Chat and the Kanban boards, which key an agent by its slug: its memberships, the messages it wrote, its
//! reactions and the boards whose agent list names it move to the new slug, so it stays in its conversations and on those boards.

use std::path::Path;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use super::home::{fold, table_exists};
use super::steps::Agent;

/// One membership, as it was.
#[derive(Debug, Serialize, Deserialize)]
struct Member {
    db: String,
    conversation: String,
    id: String,
    name: String,
    role: String,
    joined: i64,
    muted: i64,
    read_seq: i64,
    join_seq: i64,
    /// The new slug was already a member of this conversation, so the undo leaves that membership.
    new_existed: bool,
}

/// A message the agent wrote, and the id it was written under.
#[derive(Debug, Serialize, Deserialize)]
struct Message {
    db: String,
    id: String,
    author: String,
}

/// One reaction of the agent's, as it was.
#[derive(Debug, Serialize, Deserialize)]
struct Reaction {
    db: String,
    message: String,
    emoji: String,
    id: String,
    at: i64,
    /// The new slug had already reacted so, so the undo leaves that reaction.
    new_existed: bool,
}

/// A board's agent list, as it was and as S6 writes it.
#[derive(Debug, Serialize, Deserialize)]
struct Board {
    db: String,
    board: String,
    before: String,
    after: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub(super) struct ChatBefore {
    members: Vec<Member>,
    messages: Vec<Message>,
    reactions: Vec<Reaction>,
    boards: Vec<Board>,
}

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn delete_member(c: &Connection, conversation: &str, id: &str) -> Result<usize, String> {
    c.execute("DELETE FROM chat_member WHERE conversation = ?1 AND kind = 'agent' AND id = ?2", [conversation, id]).map_err(err)
}

/// Nothing is written for a conversation that has ended since: `OR IGNORE` does not cover its foreign key.
fn insert_member(c: &Connection, m: &Member, id: &str) -> Result<usize, String> {
    c.execute(
        "INSERT OR IGNORE INTO chat_member (conversation, kind, id, name, role, joined, muted, read_seq, join_seq)
         SELECT ?1, 'agent', ?2, ?3, ?4, ?5, ?6, ?7, ?8 WHERE EXISTS (SELECT 1 FROM chat_conversation WHERE id = ?1)",
        params![m.conversation, id, m.name, m.role, m.joined, m.muted, m.read_seq, m.join_seq],
    )
    .map_err(err)
}

fn delete_reaction(c: &Connection, r: &Reaction, id: &str) -> Result<usize, String> {
    c.execute("DELETE FROM chat_reaction WHERE message = ?1 AND emoji = ?2 AND kind = 'agent' AND id = ?3", [&r.message, &r.emoji, id]).map_err(err)
}

/// Nothing is written for a message that is gone, as for a membership above.
fn insert_reaction(c: &Connection, r: &Reaction, id: &str) -> Result<usize, String> {
    c.execute(
        "INSERT OR IGNORE INTO chat_reaction (message, emoji, kind, id, at)
         SELECT ?1, ?2, 'agent', ?3, ?4 WHERE EXISTS (SELECT 1 FROM chat_message WHERE id = ?1)",
        params![r.message, r.emoji, id, r.at],
    )
    .map_err(err)
}

/// The agent list `list` with the agent's old slug replaced, each name once.
fn relisted(list: Vec<String>, a: &Agent) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for name in list {
        let name = if fold(&name) == fold(&a.old) { fold(&a.new) } else { name };
        if !out.contains(&name) {
            out.push(name);
        }
    }
    out
}

impl ChatBefore {
    /// Add what `conn`, the database at `db`, holds under the agent's old slug.
    pub(super) fn read(&mut self, conn: &Connection, db: &Path, a: &Agent) -> Result<(), String> {
        let db = db.to_string_lossy().to_string();
        self.read_members(conn, &db, a)?;
        self.read_messages(conn, &db, a)?;
        self.read_reactions(conn, &db, a)?;
        self.read_boards(conn, &db, a)
    }

    fn read_members(&mut self, conn: &Connection, db: &str, a: &Agent) -> Result<(), String> {
        if !table_exists(conn, "chat_member") {
            return Ok(());
        }
        let mut stmt = conn
            .prepare(
                "SELECT conversation, id, name, role, joined, muted, read_seq, join_seq,
                        EXISTS (SELECT 1 FROM chat_member n WHERE n.conversation = m.conversation AND n.kind = 'agent' AND n.id = ?2)
                 FROM chat_member m WHERE kind = 'agent' AND id = ?1 COLLATE NOCASE",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map([&fold(&a.old), &fold(&a.new)], |r| {
                Ok(Member {
                    db: db.to_string(),
                    conversation: r.get(0)?,
                    id: r.get(1)?,
                    name: r.get(2)?,
                    role: r.get(3)?,
                    joined: r.get(4)?,
                    muted: r.get(5)?,
                    read_seq: r.get(6)?,
                    join_seq: r.get(7)?,
                    new_existed: r.get(8)?,
                })
            })
            .map_err(err)?;
        for row in rows {
            self.members.push(row.map_err(err)?);
        }
        Ok(())
    }

    fn read_messages(&mut self, conn: &Connection, db: &str, a: &Agent) -> Result<(), String> {
        if !table_exists(conn, "chat_message") {
            return Ok(());
        }
        let mut stmt = conn.prepare("SELECT id, author_id FROM chat_message WHERE author_kind = 'agent' AND author_id = ?1 COLLATE NOCASE").map_err(err)?;
        let rows = stmt.query_map([&fold(&a.old)], |r| Ok(Message { db: db.to_string(), id: r.get(0)?, author: r.get(1)? })).map_err(err)?;
        for row in rows {
            self.messages.push(row.map_err(err)?);
        }
        Ok(())
    }

    fn read_reactions(&mut self, conn: &Connection, db: &str, a: &Agent) -> Result<(), String> {
        if !table_exists(conn, "chat_reaction") {
            return Ok(());
        }
        let mut stmt = conn
            .prepare(
                "SELECT message, emoji, id, at,
                        EXISTS (SELECT 1 FROM chat_reaction n WHERE n.message = r.message AND n.emoji = r.emoji AND n.kind = 'agent' AND n.id = ?2)
                 FROM chat_reaction r WHERE kind = 'agent' AND id = ?1 COLLATE NOCASE",
            )
            .map_err(err)?;
        let rows = stmt
            .query_map([&fold(&a.old), &fold(&a.new)], |r| {
                Ok(Reaction { db: db.to_string(), message: r.get(0)?, emoji: r.get(1)?, id: r.get(2)?, at: r.get(3)?, new_existed: r.get(4)? })
            })
            .map_err(err)?;
        for row in rows {
            self.reactions.push(row.map_err(err)?);
        }
        Ok(())
    }

    fn read_boards(&mut self, conn: &Connection, db: &str, a: &Agent) -> Result<(), String> {
        if !table_exists(conn, "db_boards") {
            return Ok(());
        }
        let mut stmt = conn.prepare("SELECT id, agents FROM db_boards WHERE agents <> ''").map_err(err)?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(err)?;
        for row in rows {
            let (board, before) = row.map_err(err)?;
            let list: Vec<String> = serde_json::from_str(&before).unwrap_or_default();
            if !list.iter().any(|name| fold(name) == fold(&a.old)) {
                continue;
            }
            let after = serde_json::to_string(&relisted(list, a)).map_err(err)?;
            self.boards.push(Board { db: db.to_string(), board, before, after });
        }
        Ok(())
    }

    /// The databases with anything to change.
    pub(super) fn dbs(&self) -> impl Iterator<Item = String> + '_ {
        let members = self.members.iter().map(|m| m.db.clone());
        let written = self.messages.iter().map(|m| m.db.clone()).chain(self.reactions.iter().map(|r| r.db.clone()));
        members.chain(written).chain(self.boards.iter().map(|b| b.db.clone()))
    }

    /// Move what `db` holds to the new slug; how many rows changed (none when applied again).
    pub(super) fn apply(&self, c: &Connection, db: &str, a: &Agent) -> Result<usize, String> {
        let mut n = 0;
        for m in self.members.iter().filter(|m| m.db == db) {
            n += delete_member(c, &m.conversation, &m.id)?;
            insert_member(c, m, &fold(&a.new))?;
        }
        for m in self.messages.iter().filter(|m| m.db == db) {
            n += c.execute("UPDATE OR IGNORE chat_message SET author_id = ?1 WHERE id = ?2 AND author_id = ?3", [&fold(&a.new), &m.id, &m.author]).map_err(err)?;
        }
        for r in self.reactions.iter().filter(|r| r.db == db) {
            n += delete_reaction(c, r, &r.id)?;
            insert_reaction(c, r, &fold(&a.new))?;
        }
        for b in self.boards.iter().filter(|b| b.db == db) {
            n += c.execute("UPDATE db_boards SET agents = ?1 WHERE id = ?2 AND agents = ?3", [&b.after, &b.board, &b.before]).map_err(err)?;
        }
        Ok(n)
    }

    /// Put `db` back as it was read; a board list changed since is left as it is now.
    pub(super) fn undo(&self, c: &Connection, db: &str, a: &Agent) -> Result<(), String> {
        for m in self.members.iter().filter(|m| m.db == db) {
            insert_member(c, m, &m.id)?;
            if !m.new_existed {
                delete_member(c, &m.conversation, &fold(&a.new))?;
            }
        }
        for m in self.messages.iter().filter(|m| m.db == db) {
            c.execute("UPDATE OR IGNORE chat_message SET author_id = ?1 WHERE id = ?2 AND author_id = ?3", [&m.author, &m.id, &fold(&a.new)]).map_err(err)?;
        }
        for r in self.reactions.iter().filter(|r| r.db == db) {
            insert_reaction(c, r, &r.id)?;
            if !r.new_existed {
                delete_reaction(c, r, &fold(&a.new))?;
            }
        }
        for b in self.boards.iter().filter(|b| b.db == db) {
            c.execute("UPDATE db_boards SET agents = ?1 WHERE id = ?2 AND agents = ?3", [&b.before, &b.board, &b.after]).map_err(err)?;
        }
        Ok(())
    }
}
