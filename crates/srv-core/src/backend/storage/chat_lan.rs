// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What Chat keeps for a conversation that more than one machine has (spec 3.4.4): the copy a member's machine holds of a
//! conversation another machine started (its home), and the outbox of what is still to be told to a peer. The rules about who
//! may say what to whom are the caller's (`crates/srv/src/server/chat_lan.rs`, which knows the pairing); this file keeps the
//! data and refuses what would break the tables' own rules.

use rusqlite::{params, OptionalExtension};

use super::chat::{conversation_of, has_remote_people, home_of, insert_member, message_by_id, role_in};
use super::store::Store;
use crate::backend::chat::rules::{clean_line, MAX_MEMBERS, MAX_NAME_CHARS, MAX_TOPIC_CHARS};
use crate::backend::chat::wire::WireOp;
use crate::backend::chat::{local_person, ChatConversation, ChatConversationKind, ChatError, ChatMessage, ChatMessageState, ChatPrincipal, ChatPrincipalKind, ChatRole};

/// The most things waiting in the outbox for one peer; the oldest go first when it is full.
pub const MAX_OUTBOX_PER_INSTALL: i64 = 500;
/// How long a thing waits in the outbox for a peer that does not answer (the jekt mailbox's 24 hours).
pub const OUTBOX_KEEP_MS: i64 = 24 * 60 * 60 * 1000;

/// A conversation as its home says it is, with its members already named as principals here.
#[derive(Debug, Clone)]
pub struct Mirror {
    pub id: String,
    pub kind: ChatConversationKind,
    pub name: String,
    pub topic: String,
    pub created: i64,
    pub members: Vec<(ChatPrincipal, ChatRole)>,
}

/// One thing to tell a peer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutboxRow {
    pub id: i64,
    pub install_id: String,
    pub payload: String,
    /// The message this carries, when it is a post to a home: its state follows the answer.
    pub message: Option<String>,
    pub created: i64,
    pub tries: i64,
}

impl Store {
    /// The install that is a conversation's home when it is not this one; None for one this machine started.
    pub fn chat_home(&self, conversation: &str) -> Result<Option<String>, ChatError> {
        let conn = self.conn().lock().unwrap();
        home_of(&conn, conversation)
    }

    /// A conversation as its earliest member sees it: for a caller that tells the others who is in it when the local person has just left.
    pub fn chat_conversation_any(&self, conversation: &str) -> Result<ChatConversation, ChatError> {
        let conn = self.conn().lock().unwrap();
        let viewer: Option<(String, String)> = conn
            .query_row("SELECT kind, id FROM chat_member WHERE conversation = ?1 ORDER BY joined ASC, kind ASC, id ASC LIMIT 1", params![conversation], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        let (kind, id) = viewer.ok_or_else(|| ChatError::NotFound("that conversation".to_string()))?;
        let kind = ChatPrincipalKind::parse(&kind).unwrap_or(ChatPrincipalKind::Person);
        conversation_of(&conn, conversation, &ChatPrincipal { kind, id, name: String::new() })
    }

    /// Where a copy's next sync starts from: after the last message a sync answer reached; None, from the start, for a copy no sync has
    /// answered. A message the home told of as it was written does not move this: one that came after a gap would put the gap behind it.
    pub fn chat_sync_after(&self, conversation: &str) -> Result<Option<String>, ChatError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.query_row("SELECT after_id FROM chat_sync_cursor WHERE conversation = ?1", params![conversation], |r| r.get(0)).optional()?)
    }

    /// A page of a sync for the member `who`: up to `limit` messages after `after`, oldest first, and whether there are more. From where
    /// they joined when there is no `after`, or the conversation does not have it (a home rolled back).
    pub fn chat_sync_page(&self, conversation: &str, who: &ChatPrincipal, after: Option<&str>, limit: u32) -> Result<(Vec<ChatMessage>, bool), ChatError> {
        let conn = self.conn().lock().unwrap();
        let joined: i64 = conn
            .query_row("SELECT join_seq FROM chat_member WHERE conversation = ?1 AND kind = ?2 AND id = ?3", params![conversation, who.kind.as_str(), who.id], |r| r.get(0))
            .optional()?
            .ok_or(ChatError::NotMember)?;
        let from: i64 = match after {
            Some(id) => conn.query_row("SELECT seq FROM chat_message WHERE id = ?1 AND conversation = ?2", params![id, conversation], |r| r.get(0)).optional()?.unwrap_or(0),
            None => 0,
        };
        let mut stmt = conn.prepare("SELECT id FROM chat_message WHERE conversation = ?1 AND seq > ?2 ORDER BY seq ASC LIMIT ?3")?;
        let mut ids = stmt.query_map(params![conversation, from.max(joined), i64::from(limit) + 1], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
        let more = ids.len() > limit as usize;
        ids.truncate(limit as usize);
        let messages = ids.iter().map(|id| message_by_id(&conn, id)).collect::<Result<Vec<_>, _>>()?;
        Ok((messages, more))
    }

    /// A sync answer was taken up to the message `id`.
    pub fn chat_sync_reached(&self, conversation: &str, id: &str) -> Result<(), ChatError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO chat_sync_cursor (conversation, after_id) VALUES (?1, ?2) ON CONFLICT(conversation) DO UPDATE SET after_id = excluded.after_id",
            params![conversation, id],
        )?;
        Ok(())
    }

    /// The copies this machine keeps: each conversation and the install that is its home.
    pub fn chat_copies(&self) -> Result<Vec<(String, String)>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, home_instance FROM chat_conversation WHERE home_instance <> '' ORDER BY id ASC")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Let go of a copy whose home says it is not kept for this machine any more. Only the copy of that home: a conversation of this machine's own
    /// is never dropped this way.
    pub fn chat_copy_drop(&self, conversation: &str, home: &str) -> Result<bool, ChatError> {
        let conn = self.conn().lock().unwrap();
        let gone = conn.execute("DELETE FROM chat_conversation WHERE id = ?1 AND home_instance = ?2 AND home_instance <> ''", params![conversation, home])?;
        Ok(gone > 0)
    }

    /// Whether another machine has a part in a conversation: it is a copy of one, or a person of another machine is in it.
    pub fn chat_is_shared(&self, conversation: &str) -> Result<bool, ChatError> {
        let conn = self.conn().lock().unwrap();
        Ok(home_of(&conn, conversation)?.is_some() || has_remote_people(&conn, conversation)?)
    }

    /// Make or update this machine's copy of a conversation whose home is `home`: the home says who is in it. A conversation of that id
    /// that has another home (or none) is refused, so one machine cannot take another's conversation over. When the local person
    /// is no longer listed, the copy goes (the person was taken out) and the answer is None.
    pub fn chat_mirror_conversation(&self, mirror: &Mirror, home: &str, me: &ChatPrincipal, now_ms: i64) -> Result<Option<ChatConversation>, ChatError> {
        if home.is_empty() {
            return Err(ChatError::Invalid("a conversation's home is an install".to_string()));
        }
        if mirror.kind == ChatConversationKind::System {
            return Err(ChatError::Forbidden("a system conversation is made by AgentMux".to_string()));
        }
        // Each side keeps its own direct message (`chat_lan.rs` `dm_received`): no other machine is ever its home.
        if mirror.kind == ChatConversationKind::Dm {
            return Err(ChatError::Forbidden("a direct message is not copied from another machine".to_string()));
        }
        if mirror.members.len() > MAX_MEMBERS {
            return Err(ChatError::Invalid(format!("a conversation has at most {MAX_MEMBERS} members")));
        }
        let name = clean_line(&mirror.name, MAX_NAME_CHARS, "a name")?;
        let topic = clean_line(&mirror.topic, MAX_TOPIC_CHARS, "a topic")?;
        let mut conn = self.conn().lock().unwrap();
        let there: Option<(String, String)> = conn
            .query_row("SELECT home_instance, kind FROM chat_conversation WHERE id = ?1", params![mirror.id], |r| Ok((r.get(0)?, r.get(1)?)))
            .optional()?;
        if let Some((existing_home, kind)) = &there {
            if existing_home != home || kind != mirror.kind.as_str() {
                return Err(ChatError::Forbidden("that conversation belongs to another machine".to_string()));
            }
        }
        let listed = mirror.members.iter().any(|(p, _)| p.key() == me.key());
        let tx = conn.transaction()?;
        if !listed {
            if there.is_some() {
                tx.execute("DELETE FROM chat_conversation WHERE id = ?1", params![mirror.id])?;
            }
            tx.commit()?;
            return Ok(None);
        }
        if there.is_none() {
            // A channel's name is unique here by `name_key`; a copy's key carries its home so it never takes a name a local channel has.
            let name_key = if mirror.kind == ChatConversationKind::Channel { format!("{}\u{1}{home}", name.to_lowercase()) } else { String::new() };
            tx.execute(
                "INSERT INTO chat_conversation (id, kind, name, name_key, topic, home_instance, created, last_message_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7)",
                params![mirror.id, mirror.kind.as_str(), name, name_key, topic, home, mirror.created.clamp(0, now_ms)],
            )?;
        } else {
            tx.execute("UPDATE chat_conversation SET name = ?2, topic = ?3 WHERE id = ?1", params![mirror.id, name, topic])?;
        }
        for (who, role) in &mirror.members {
            let role_text = if *role == ChatRole::Owner { "owner" } else { "member" };
            insert_member(&tx, &mirror.id, who, role_text, now_ms)?;
            tx.execute(
                "UPDATE chat_member SET role = ?4, name = CASE WHEN ?5 <> '' THEN ?5 ELSE name END WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
                params![mirror.id, who.kind.as_str(), who.id, role_text, who.name],
            )?;
        }
        let keep: Vec<String> = mirror.members.iter().map(|(p, _)| p.key()).collect();
        let mut stmt = tx.prepare("SELECT kind, id FROM chat_member WHERE conversation = ?1")?;
        let have: Vec<(String, String)> = stmt.query_map(params![mirror.id], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        drop(stmt);
        for (kind, id) in have {
            if !keep.contains(&format!("{kind}:{id}")) {
                tx.execute("DELETE FROM chat_member WHERE conversation = ?1 AND kind = ?2 AND id = ?3", params![mirror.id, kind, id])?;
            }
        }
        tx.commit()?;
        Ok(Some(conversation_of(&conn, &mirror.id, me)?))
    }

    /// Whether `who` may read the file `hash`: it is attached to a message of a conversation they are in, after the point they joined at (the rule reads and syncs use), and not deleted.
    /// For a person of another machine the message must also be one they did not write, and in a conversation another machine keeps, one written here.
    /// A file in a conversation another machine keeps is read only from that machine: `asking` is the install that asks.
    pub fn chat_file_visible(&self, hash: &str, who: &ChatPrincipal, asking: &str) -> Result<bool, ChatError> {
        let me = local_person();
        let conn = self.conn().lock().unwrap();
        Ok(conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM chat_attachment a
                              JOIN chat_message m ON m.id = a.message
                              JOIN chat_conversation c ON c.id = m.conversation
                              JOIN chat_member cm ON cm.conversation = m.conversation
                             WHERE a.hash = ?1 AND cm.kind = ?2 AND cm.id = ?3 AND m.seq > cm.join_seq
                               AND (c.home_instance = '' OR c.home_instance = ?7)
                               AND (?4 OR (NOT (m.author_kind = ?2 AND m.author_id = ?3)
                                           AND (c.home_instance = '' OR (m.author_kind = ?5 AND m.author_id = ?6)))))",
            params![hash, who.kind.as_str(), who.id, who.key() == me.key(), me.kind.as_str(), me.id, asking],
            |r| r.get::<_, bool>(0),
        )?)
    }

    /// Where a message is now, for one of this machine's own messages waiting on its home.
    pub fn chat_message_state_set(&self, message_id: &str, state: ChatMessageState) -> Result<ChatMessage, ChatError> {
        let conn = self.conn().lock().unwrap();
        // Once one machine took a message it is delivered: another machine of the same person that does not answer (a direct message goes to each) does not undo that.
        conn.execute("UPDATE chat_message SET state = ?2 WHERE id = ?1 AND (state != 'delivered' OR ?2 = 'delivered')", params![message_id, state.as_str()])?;
        message_by_id(&conn, message_id)
    }

    /// Put a thing to tell `install_id` in the outbox. A peer's outbox holds the newest [`MAX_OUTBOX_PER_INSTALL`]; what falls out is
    /// returned (the messages it carried, which the caller marks failed).
    pub fn chat_outbox_add(&self, install_id: &str, payload: &str, message: Option<&str>, now_ms: i64) -> Result<Vec<String>, ChatError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "INSERT INTO chat_outbox (install_id, payload, message, created) VALUES (?1, ?2, ?3, ?4)",
            params![install_id, payload, message, now_ms],
        )?;
        let mut dropped = Vec::new();
        let mut stmt = conn.prepare(
            "SELECT id, message FROM chat_outbox WHERE install_id = ?1 AND id NOT IN (SELECT id FROM chat_outbox WHERE install_id = ?1 ORDER BY id DESC LIMIT ?2)",
        )?;
        let rows: Vec<(i64, Option<String>)> = stmt.query_map(params![install_id, MAX_OUTBOX_PER_INSTALL], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?;
        drop(stmt);
        for (id, message) in rows {
            conn.execute("DELETE FROM chat_outbox WHERE id = ?1", params![id])?;
            dropped.extend(message);
        }
        Ok(dropped)
    }

    /// What is waiting for one peer, oldest first.
    pub fn chat_outbox_for(&self, install_id: &str, limit: i64) -> Result<Vec<OutboxRow>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, install_id, payload, message, created, tries FROM chat_outbox WHERE install_id = ?1 ORDER BY id ASC LIMIT ?2")?;
        let rows = stmt.query_map(params![install_id, limit], outbox_row)?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// The peers something is waiting for.
    pub fn chat_outbox_installs(&self) -> Result<Vec<String>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT DISTINCT install_id FROM chat_outbox ORDER BY install_id ASC")?;
        let ids = stmt.query_map([], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }

    /// Told: it leaves the outbox.
    pub fn chat_outbox_done(&self, id: i64) -> Result<(), ChatError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM chat_outbox WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Tried and not told: counted, and it stays.
    pub fn chat_outbox_tried(&self, id: i64) -> Result<(), ChatError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE chat_outbox SET tries = tries + 1 WHERE id = ?1", params![id])?;
        Ok(())
    }

    /// Nothing for a peer that is no longer paired: what it carried is returned (to be marked failed).
    pub fn chat_outbox_forget(&self, install_id: &str) -> Result<Vec<String>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT message FROM chat_outbox WHERE install_id = ?1 AND message IS NOT NULL")?;
        let messages = stmt.query_map(params![install_id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        drop(stmt);
        conn.execute("DELETE FROM chat_outbox WHERE install_id = ?1", params![install_id])?;
        Ok(messages)
    }

    /// What has waited longer than [`OUTBOX_KEEP_MS`] goes; the messages it carried are returned (to be marked failed).
    /// A change to a message (an edit, a delete, a reaction) stays until it is taken or the peer is unpaired: no sync reads
    /// an old message again, so nothing else would ever tell that machine.
    pub fn chat_outbox_expire(&self, now_ms: i64) -> Result<Vec<String>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT id, payload, message FROM chat_outbox WHERE created < ?1")?;
        let old: Vec<(i64, String, Option<String>)> =
            stmt.query_map(params![now_ms - OUTBOX_KEEP_MS], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?.collect::<Result<_, _>>()?;
        drop(stmt);
        let mut messages = Vec::new();
        for (id, payload, message) in old {
            if is_change(&payload) {
                continue;
            }
            conn.execute("DELETE FROM chat_outbox WHERE id = ?1", params![id])?;
            messages.extend(message);
        }
        Ok(messages)
    }

    /// The role a principal has in a conversation, for a caller that has to decide who may speak.
    pub fn chat_role(&self, conversation: &str, who: &ChatPrincipal) -> Result<Option<ChatRole>, ChatError> {
        let conn = self.conn().lock().unwrap();
        role_in(&conn, conversation, who)
    }
}

/// Whether a queued payload changes a message that is already there.
fn is_change(payload: &str) -> bool {
    matches!(serde_json::from_str::<WireOp>(payload), Ok(WireOp::Change { .. } | WireOp::Changed { .. } | WireOp::DmChange { .. }))
}

fn outbox_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OutboxRow> {
    Ok(OutboxRow { id: r.get(0)?, install_id: r.get(1)?, payload: r.get(2)?, message: r.get(3)?, created: r.get(4)?, tries: r.get(5)? })
}
