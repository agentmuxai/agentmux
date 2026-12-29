// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Chat's tables (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.1): conversations, members, messages,
//! reactions and attachment references. They live in this AgentMux's own object store (the instance's data dir), not
//! in the shared identity store, so each instance keeps its own chats. Created on every open with no schema version
//! bump (every statement is `IF NOT EXISTS`), like the other tables added after the schema was fixed.
//!
//! The rules (who may add whom, who may edit or delete) are here too: the store is the one place that decides them, so
//! the pane, the RPC and the agent tool cannot differ. Nothing here delivers a message anywhere.

use rusqlite::{params, Connection, OptionalExtension, Row};

use super::store::Store;
use crate::backend::chat::rules::{
    clean_body, clean_line, new_message_id, search_match, valid_hash, valid_principal_id, MAX_ATTACHMENTS, MAX_CLIENT_ID_CHARS, MAX_EMOJI_CHARS, MAX_FILE_NAME_CHARS,
    MAX_MEMBERS, MAX_MENTIONS, MAX_NAME_CHARS, MAX_TOPIC_CHARS,
};
use crate::backend::chat::{
    local_person, ChatAttachment, ChatAttachmentKind, ChatAttachmentRef, ChatConversation, ChatConversationKind, ChatError, ChatMember, ChatMessage,
    ChatMessageState, ChatPrincipal, ChatPrincipalKind, ChatReaction, ChatRole, ChatUnread,
};

/// The tables, created on every open of the object store.
pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS chat_conversation (
        id              TEXT PRIMARY KEY,
        kind            TEXT NOT NULL,
        name            TEXT NOT NULL DEFAULT '',
        name_key        TEXT NOT NULL DEFAULT '',
        topic           TEXT NOT NULL DEFAULT '',
        home_instance   TEXT NOT NULL DEFAULT '',
        created         INTEGER NOT NULL,
        retention_days  INTEGER NOT NULL DEFAULT 0,
        system_ref      TEXT,
        last_message_at INTEGER NOT NULL DEFAULT 0
    );
    CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_conversation_system_ref ON chat_conversation(system_ref) WHERE system_ref IS NOT NULL;
    CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_conversation_channel_name ON chat_conversation(name_key) WHERE kind = 'channel';
    CREATE TABLE IF NOT EXISTS chat_member (
        conversation TEXT NOT NULL REFERENCES chat_conversation(id) ON DELETE CASCADE,
        kind         TEXT NOT NULL,
        id           TEXT NOT NULL,
        name         TEXT NOT NULL DEFAULT '',
        role         TEXT NOT NULL DEFAULT 'member',
        joined       INTEGER NOT NULL,
        muted        INTEGER NOT NULL DEFAULT 0,
        read_seq     INTEGER NOT NULL DEFAULT 0,
        join_seq     INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY (conversation, kind, id)
    );
    CREATE INDEX IF NOT EXISTS idx_chat_member_principal ON chat_member(kind, id);
    CREATE TABLE IF NOT EXISTS chat_message (
        seq          INTEGER PRIMARY KEY AUTOINCREMENT,
        id           TEXT NOT NULL UNIQUE,
        conversation TEXT NOT NULL REFERENCES chat_conversation(id) ON DELETE CASCADE,
        author_kind  TEXT NOT NULL,
        author_id    TEXT NOT NULL,
        author_name  TEXT NOT NULL DEFAULT '',
        body         TEXT NOT NULL DEFAULT '',
        reply_to     TEXT,
        created      INTEGER NOT NULL,
        edited       INTEGER,
        deleted      INTEGER NOT NULL DEFAULT 0,
        state        TEXT NOT NULL DEFAULT 'delivered',
        via          TEXT,
        client_id    TEXT,
        mentions     TEXT NOT NULL DEFAULT ''
    );
    CREATE INDEX IF NOT EXISTS idx_chat_message_conversation ON chat_message(conversation, seq);
    CREATE INDEX IF NOT EXISTS idx_chat_message_written ON chat_message(conversation, id);
    CREATE UNIQUE INDEX IF NOT EXISTS idx_chat_message_client ON chat_message(conversation, author_kind, author_id, client_id) WHERE client_id IS NOT NULL;
    CREATE TABLE IF NOT EXISTS chat_reaction (
        message TEXT NOT NULL REFERENCES chat_message(id) ON DELETE CASCADE,
        emoji   TEXT NOT NULL,
        kind    TEXT NOT NULL,
        id      TEXT NOT NULL,
        at      INTEGER NOT NULL,
        PRIMARY KEY (message, emoji, kind, id)
    );
    CREATE TABLE IF NOT EXISTS chat_attachment (
        message TEXT NOT NULL REFERENCES chat_message(id) ON DELETE CASCADE,
        hash    TEXT NOT NULL,
        name    TEXT NOT NULL,
        mime    TEXT NOT NULL DEFAULT '',
        size    INTEGER NOT NULL DEFAULT 0,
        kind    TEXT NOT NULL DEFAULT 'file',
        PRIMARY KEY (message, hash)
    );
    CREATE TABLE IF NOT EXISTS chat_sync_cursor (
        conversation TEXT PRIMARY KEY REFERENCES chat_conversation(id) ON DELETE CASCADE,
        after_id     TEXT NOT NULL
    );
    CREATE TABLE IF NOT EXISTS chat_outbox (
        id         INTEGER PRIMARY KEY AUTOINCREMENT,
        install_id TEXT NOT NULL,
        payload    TEXT NOT NULL,
        message    TEXT,
        created    INTEGER NOT NULL,
        tries      INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_chat_outbox_install ON chat_outbox(install_id, id);
    CREATE VIRTUAL TABLE IF NOT EXISTS chat_search USING fts5(body, content='chat_message', content_rowid='seq', tokenize='unicode61 remove_diacritics 2');
    CREATE TRIGGER IF NOT EXISTS chat_search_insert AFTER INSERT ON chat_message BEGIN
        INSERT INTO chat_search(rowid, body) VALUES (new.seq, new.body);
    END;
    CREATE TRIGGER IF NOT EXISTS chat_search_delete AFTER DELETE ON chat_message BEGIN
        INSERT INTO chat_search(chat_search, rowid, body) VALUES ('delete', old.seq, old.body);
    END;
    CREATE TRIGGER IF NOT EXISTS chat_search_update AFTER UPDATE OF body ON chat_message BEGIN
        INSERT INTO chat_search(chat_search, rowid, body) VALUES ('delete', old.seq, old.body);
        INSERT INTO chat_search(rowid, body) VALUES (new.seq, new.body);
    END;";

/// A direct message has no home (each side keeps its own): a stored one that names another machine as its home goes, with
/// what still waited to be sent from it.
const DROP_HOMED_DMS: &str = "
    DELETE FROM chat_outbox WHERE message IN (SELECT m.id FROM chat_message m JOIN chat_conversation c ON c.id = m.conversation WHERE c.kind = 'dm' AND c.home_instance <> '');
    DELETE FROM chat_conversation WHERE kind = 'dm' AND home_instance <> '';";

/// Create the tables (on an open connection), and index the messages stored before the search index existed.
pub(crate) fn apply_schema(conn: &Connection) -> Result<(), rusqlite::Error> {
    conn.execute_batch(SCHEMA)?;
    conn.execute_batch(DROP_HOMED_DMS)?;
    let (messages, indexed): (i64, i64) =
        conn.query_row("SELECT (SELECT COUNT(*) FROM chat_message), (SELECT COUNT(*) FROM chat_search_docsize)", [], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if messages > 0 && indexed == 0 {
        conn.execute("INSERT INTO chat_search(chat_search) VALUES ('rebuild')", [])?;
    }
    super::chat_departed::end_deleted_agents_memberships(conn, None)?;
    Ok(())
}

/// The most messages one `chat_read` returns.
pub const MAX_PAGE: u32 = 200;
pub const DEFAULT_PAGE: u32 = 50;
/// The most matches one `chat_search` returns.
pub const MAX_SEARCH_PAGE: u32 = 50;
pub const DEFAULT_SEARCH_PAGE: u32 = 20;

/// What a new conversation is.
#[derive(Debug, Clone)]
pub struct NewConversation {
    pub kind: ChatConversationKind,
    pub name: Option<String>,
    pub topic: Option<String>,
    /// The members other than the creator.
    pub members: Vec<ChatPrincipal>,
}

/// A message to store. `client_id` makes it idempotent.
#[derive(Debug, Clone, Default)]
pub struct NewMessage {
    pub body: String,
    pub reply_to: Option<String>,
    pub client_id: Option<String>,
    pub mentions: Vec<String>,
    pub attachments: Vec<ChatAttachmentRef>,
    /// What the attachment store says about each of `attachments` (`chat::attachments::resolve`): its type, size and
    /// whether it is an image. A file with no entry here is stored as the name alone.
    pub details: Vec<ChatAttachment>,
    /// What brought it in when it was not typed in the pane (`chat` for a jekt, a drone id).
    pub via: Option<String>,
    /// The id the author's own machine gave it, when it comes from another machine (a retry stores nothing twice). Made here otherwise.
    pub id: Option<String>,
    /// When the author's machine wrote it, when it comes from another machine; never later than a few minutes from now.
    pub created: Option<i64>,
    /// Stored as `sending`: it waits for the conversation's home to take it (the home is another machine).
    pub sending: bool,
}

/// How far ahead of this machine's clock a message from another machine may be dated.
const MAX_CLOCK_AHEAD_MS: i64 = 5 * 60 * 1000;

/// A page of a conversation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessagePage {
    pub messages: Vec<ChatMessage>,
    pub has_older: bool,
    pub has_newer: bool,
}

/// A page of matches, newest first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchPage {
    pub messages: Vec<ChatMessage>,
    pub has_more: bool,
}

fn principal_of(kind: &str, id: String, name: String) -> ChatPrincipal {
    ChatPrincipal { kind: ChatPrincipalKind::parse(kind).unwrap_or(ChatPrincipalKind::Person), id, name }
}

fn role_of(s: &str) -> ChatRole {
    if s == "owner" {
        ChatRole::Owner
    } else {
        ChatRole::Member
    }
}

fn mention_column(keys: &[String]) -> String {
    if keys.is_empty() {
        String::new()
    } else {
        format!(",{},", keys.join(","))
    }
}

fn split_mentions(col: &str) -> Vec<String> {
    col.split(',').filter(|s| !s.is_empty()).map(str::to_string).collect()
}

/// The `key` of a principal key string (`person:local`) as (kind, id).
fn split_key(key: &str) -> Option<(ChatPrincipalKind, String)> {
    let (kind, id) = key.split_once(':')?;
    if !valid_principal_id(id) {
        return None;
    }
    Some((ChatPrincipalKind::parse(kind)?, id.to_string()))
}

impl Store {
    // ------------------------------------------------------------------ conversations

    /// Make a conversation with `creator` in it. A channel needs a name (unique, case-insensitively) and has `creator`
    /// as its owner; a direct message is between `creator` and one other, and answers the one that exists; a group has
    /// three or more members and no owner role beyond the creator's.
    pub fn chat_conversation_create(&self, new: &NewConversation, creator: &ChatPrincipal, now_ms: i64) -> Result<ChatConversation, ChatError> {
        let mut others: Vec<ChatPrincipal> = Vec::new();
        for m in &new.members {
            if !valid_principal_id(&m.id) {
                return Err(ChatError::Invalid("a member needs an id of letters, digits and dashes".to_string()));
            }
            if m.key() != creator.key() && !others.iter().any(|o| o.key() == m.key()) {
                others.push(m.clone());
            }
        }
        if others.len() + 1 > MAX_MEMBERS {
            return Err(ChatError::Invalid(format!("a conversation has at most {MAX_MEMBERS} members")));
        }
        // Only a person brings agents or drones in (spec 4.4): an agent may start a conversation only with the people it answers.
        if creator.kind != ChatPrincipalKind::Person && others.iter().any(|o| o.kind != ChatPrincipalKind::Person) {
            return Err(ChatError::Forbidden("only a person brings agents or drones into a conversation".to_string()));
        }
        let name = new.name.as_deref().map(|n| clean_line(n, MAX_NAME_CHARS, "a name")).transpose()?.unwrap_or_default();
        let topic = new.topic.as_deref().map(|t| clean_line(t, MAX_TOPIC_CHARS, "a topic")).transpose()?.unwrap_or_default();
        match new.kind {
            ChatConversationKind::System => return Err(ChatError::Forbidden("a system conversation is made by AgentMux".to_string())),
            ChatConversationKind::Channel => {
                if name.is_empty() {
                    return Err(ChatError::Invalid("a channel needs a name".to_string()));
                }
            }
            ChatConversationKind::Dm => {
                if others.len() != 1 {
                    return Err(ChatError::Invalid("a direct message is between you and one other".to_string()));
                }
            }
            ChatConversationKind::Group => {
                if others.len() < 2 {
                    return Err(ChatError::Invalid("a group has you and at least two others".to_string()));
                }
            }
        }
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        if new.kind == ChatConversationKind::Dm {
            if let Some(existing) = dm_between(&tx, creator, &others[0])? {
                tx.commit()?;
                drop(conn);
                return self.chat_conversation_for(&existing, creator);
            }
        }
        let id = new_message_id();
        let name_key = if new.kind == ChatConversationKind::Channel { name.to_lowercase() } else { String::new() };
        let inserted = tx.execute(
            "INSERT INTO chat_conversation (id, kind, name, name_key, topic, created, last_message_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
            params![id, new.kind.as_str(), name, name_key, topic, now_ms],
        );
        if let Err(rusqlite::Error::SqliteFailure(e, _)) = &inserted {
            if e.code == rusqlite::ErrorCode::ConstraintViolation {
                return Err(ChatError::Invalid(format!("there is already a channel named {name}")));
            }
        }
        inserted?;
        let creator_role = if new.kind == ChatConversationKind::Channel { "owner" } else { "member" };
        insert_member(&tx, &id, creator, creator_role, now_ms)?;
        for m in &others {
            insert_member(&tx, &id, m, "member", now_ms)?;
        }
        tx.commit()?;
        drop(conn);
        self.chat_conversation_for(&id, creator)
    }

    /// The conversation a repository or the System feed stands for (`system_ref`), made if it is not there. Its members
    /// are not listed: everyone who may see this AgentMux's chats reads it.
    pub fn chat_system_ensure(&self, system_ref: &str, name: &str, retention_days: i64, now_ms: i64) -> Result<String, ChatError> {
        let conn = self.conn().lock().unwrap();
        if let Some(id) = conn
            .query_row("SELECT id FROM chat_conversation WHERE system_ref = ?1", params![system_ref], |r| r.get::<_, String>(0))
            .optional()?
        {
            return Ok(id);
        }
        let id = new_message_id();
        conn.execute(
            "INSERT INTO chat_conversation (id, kind, name, topic, created, last_message_at, retention_days, system_ref)
             VALUES (?1, 'system', ?2, '', ?3, ?3, ?4, ?5)",
            params![id, clean_line(name, MAX_NAME_CHARS, "a name")?, now_ms, retention_days, system_ref],
        )?;
        Ok(id)
    }

    /// Whether this machine's own Chat keeps anything under the person `id`: a membership, a message or a reaction in a
    /// conversation kept here (a direct message is one), or a block on them. A copy of a conversation another computer
    /// keeps lists whoever its keeper lists, so it does not count.
    pub fn chat_knows_person(&self, id: &str) -> Result<bool, ChatError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM chat_member m JOIN chat_conversation c ON c.id = m.conversation
                            WHERE c.home_instance = '' AND m.kind = ?1 AND m.id = ?2)
                 OR EXISTS(SELECT 1 FROM chat_message g JOIN chat_conversation c ON c.id = g.conversation
                            WHERE c.home_instance = '' AND g.author_kind = ?1 AND g.author_id = ?2)
                 OR EXISTS(SELECT 1 FROM chat_reaction r JOIN chat_message g ON g.id = r.message
                            JOIN chat_conversation c ON c.id = g.conversation WHERE c.home_instance = '' AND r.kind = ?1 AND r.id = ?2)
                 OR EXISTS(SELECT 1 FROM chat_block WHERE kind = ?1 AND id = ?2)",
            params![ChatPrincipalKind::Person.as_str(), id],
            |r| r.get(0),
        )?)
    }

    /// The ids of the conversations `who` is a member of (not the system ones): where a drone posts its runs.
    pub fn chat_member_conversations(&self, who: &ChatPrincipal) -> Result<Vec<String>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT conversation FROM chat_member WHERE kind = ?1 AND id = ?2 ORDER BY conversation ASC")?;
        let ids = stmt.query_map(params![who.kind.as_str(), who.id], |r| r.get(0))?.collect::<Result<Vec<String>, _>>()?;
        Ok(ids)
    }

    /// Every conversation `me` is in (and the system ones), newest activity first, with `me`'s counts.
    pub fn chat_conversations(&self, me: &ChatPrincipal) -> Result<Vec<ChatConversation>, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT c.id FROM chat_conversation c
              WHERE c.kind = 'system'
                 OR EXISTS (SELECT 1 FROM chat_member m WHERE m.conversation = c.id AND m.kind = ?1 AND m.id = ?2)
              ORDER BY c.last_message_at DESC, c.id DESC",
        )?;
        let ids: Vec<String> = stmt.query_map(params![me.kind.as_str(), me.id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        drop(stmt);
        ids.iter().map(|id| conversation_of(&conn, id, me)).collect()
    }

    /// One conversation as `me` sees it.
    pub fn chat_conversation_for(&self, id: &str, me: &ChatPrincipal) -> Result<ChatConversation, ChatError> {
        let conn = self.conn().lock().unwrap();
        require_visible(&conn, id, me)?;
        conversation_of(&conn, id, me)
    }

    // ------------------------------------------------------------------ messages

    /// Store a message from `author`, who must be a member (anyone may post in a system conversation). The same
    /// `client_id` from the same author in the same conversation answers the message already stored (`false`).
    pub fn chat_post(&self, conversation: &str, author: &ChatPrincipal, new: &NewMessage, now_ms: i64) -> Result<(ChatMessage, bool), ChatError> {
        // A message may be only files: the text is then empty (anything else wrong with it is still refused).
        let body = match clean_body(&new.body) {
            Err(ChatError::Invalid(_)) if new.body.trim().is_empty() && !new.attachments.is_empty() => String::new(),
            other => other?,
        };
        if new.attachments.len() > MAX_ATTACHMENTS {
            return Err(ChatError::Invalid(format!("a message has at most {MAX_ATTACHMENTS} attachments")));
        }
        let mut mentions: Vec<String> = new.mentions.iter().filter(|k| split_key(k).is_some()).cloned().collect();
        mentions.sort();
        mentions.dedup();
        mentions.truncate(MAX_MENTIONS);
        let client_id = new.client_id.as_deref().filter(|c| !c.is_empty());
        if client_id.is_some_and(|c| c.chars().count() > MAX_CLIENT_ID_CHARS) {
            return Err(ChatError::Invalid(format!("a client id is at most {MAX_CLIENT_ID_CHARS} characters")));
        }
        if new.id.as_deref().is_some_and(|i| !valid_hash(i)) {
            return Err(ChatError::Invalid("a message id is letters, digits, dashes and underscores".to_string()));
        }
        let mut attachments: Vec<(String, String, String, i64, ChatAttachmentKind)> = Vec::new();
        for a in &new.attachments {
            if !valid_hash(&a.hash) {
                return Err(ChatError::Invalid("an attachment is named by the hash of a file in the attachment store".to_string()));
            }
            let name = clean_line(&a.name.replace(['/', '\\'], " "), MAX_FILE_NAME_CHARS, "a file name")?;
            let name = if name.is_empty() { a.hash.clone() } else { name };
            let (mime, size, kind) = match new.details.iter().find(|d| d.hash == a.hash) {
                Some(d) => (d.mime.clone(), d.size, d.kind),
                None => (String::new(), 0, kind_of_name(&name)),
            };
            attachments.push((a.hash.clone(), name, mime, size, kind));
        }
        let mut conn = self.conn().lock().unwrap();
        require_visible(&conn, conversation, author)?;
        let tx = conn.transaction()?;
        if let Some(already) = already_stored(&tx, conversation, author, new.id.as_deref(), client_id)? {
            tx.commit()?;
            return Ok((already, false));
        }
        if let Some(reply) = new.reply_to.as_deref() {
            let same: bool = tx
                .query_row("SELECT 1 FROM chat_message WHERE id = ?1 AND conversation = ?2", params![reply, conversation], |_| Ok(true))
                .optional()?
                .unwrap_or(false);
            if !same {
                return Err(ChatError::Invalid("the message you answer is not in this conversation".to_string()));
            }
        }
        let id = new.id.clone().unwrap_or_else(new_message_id);
        let created = new.created.map_or(now_ms, |c| c.clamp(0, now_ms + MAX_CLOCK_AHEAD_MS));
        let state = if new.sending { ChatMessageState::Sending } else { ChatMessageState::Delivered };
        tx.execute(
            "INSERT INTO chat_message (id, conversation, author_kind, author_id, author_name, body, reply_to, created, state, via, client_id, mentions)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?12, ?9, ?10, ?11)",
            params![
                id,
                conversation,
                author.kind.as_str(),
                author.id,
                author.name,
                body,
                new.reply_to,
                created,
                new.via,
                client_id,
                mention_column(&mentions),
                state.as_str()
            ],
        )?;
        for (hash, name, mime, size, kind) in &attachments {
            tx.execute(
                "INSERT OR IGNORE INTO chat_attachment (message, hash, name, mime, size, kind) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                params![id, hash, name, mime, size, attachment_kind_str(*kind)],
            )?;
        }
        tx.execute("UPDATE chat_conversation SET last_message_at = MAX(last_message_at, ?2) WHERE id = ?1", params![conversation, created])?;
        // The author has read what they wrote, and a name seen again is kept.
        tx.execute(
            "UPDATE chat_member SET read_seq = (SELECT seq FROM chat_message WHERE id = ?4), name = CASE WHEN ?5 <> '' THEN ?5 ELSE name END
              WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![conversation, author.kind.as_str(), author.id, id, author.name],
        )?;
        tx.commit()?;
        Ok((message_by_id(&conn, &id)?, true))
    }

    /// A page of `conversation` for `me`, oldest first, from the message after the newest there was when `me` joined. With neither cursor, the newest
    /// `limit`; `before` the page of older messages ending just before that id; `after` the page of newer ones from just
    /// after it.
    pub fn chat_read(
        &self,
        conversation: &str,
        me: &ChatPrincipal,
        before: Option<&str>,
        after: Option<&str>,
        limit: Option<u32>,
    ) -> Result<MessagePage, ChatError> {
        let limit = limit.unwrap_or(DEFAULT_PAGE).clamp(1, MAX_PAGE) as i64;
        let conn = self.conn().lock().unwrap();
        require_visible(&conn, conversation, me)?;
        let joined = join_seq_of(&conn, conversation, me)?;
        // A page of history is in the order the messages were written (their ids), not the order they arrived (`seq`): a
        // computer that was away gets older messages after newer ones. `seq` still says what arrived after `me` joined, and an
        // `after` page is in that order, so that its last message is the one to go on from.
        let known = |id: &str| -> Result<(), ChatError> {
            conn.query_row("SELECT 1 FROM chat_message WHERE id = ?1 AND conversation = ?2", params![id, conversation], |_| Ok(()))
                .optional()?
                .ok_or_else(|| ChatError::NotFound("that message".to_string()))
        };
        let seqs: Vec<i64> = if let Some(a) = after {
            // `after` is what has arrived since that message, not what was written since: a late one is not missed.
            let from: i64 = conn
                .query_row("SELECT seq FROM chat_message WHERE id = ?1 AND conversation = ?2", params![a, conversation], |r| r.get(0))
                .optional()?
                .ok_or_else(|| ChatError::NotFound("that message".to_string()))?;
            let mut stmt = conn.prepare("SELECT seq FROM chat_message WHERE conversation = ?1 AND seq > ?2 AND seq > ?3 ORDER BY seq ASC LIMIT ?4")?;
            let rows = stmt.query_map(params![conversation, from, joined, limit], |r| r.get(0))?;
            rows.collect::<Result<_, _>>()?
        } else {
            if let Some(b) = before {
                known(b)?;
            }
            let mut stmt = conn.prepare("SELECT seq FROM chat_message WHERE conversation = ?1 AND (?2 IS NULL OR id < ?2) AND seq > ?3 ORDER BY id DESC LIMIT ?4")?;
            let rows = stmt.query_map(params![conversation, before, joined, limit], |r| r.get(0))?;
            let mut newest_first: Vec<i64> = rows.collect::<Result<_, _>>()?;
            newest_first.reverse();
            newest_first
        };
        let mut messages = seqs.iter().map(|s| message_by_seq(&conn, *s)).collect::<Result<Vec<_>, _>>()?;
        super::chat_block::mark_collapsed(&conn, me, &mut messages)?;
        let has_older = messages.iter().map(|m| &m.id).min().is_some_and(|first| exists_before(&conn, conversation, first, joined));
        let has_newer = match after {
            Some(_) => seqs.iter().max().is_some_and(|last| exists_arrived_after(&conn, conversation, *last)),
            None => messages.last().is_some_and(|last| exists_after(&conn, conversation, &last.id, joined)),
        };
        Ok(MessagePage { messages, has_older, has_newer })
    }

    /// The messages of `conversation` that hold every word of `query`, newest first, from the message after the newest there was when `me`
    /// joined (as `chat_read`: a late joiner never finds older history). `before` is the page after the one that ended with that
    /// message. A deleted message is not found: its text is gone from the index with it.
    pub fn chat_search(&self, conversation: &str, me: &ChatPrincipal, query: &str, before: Option<&str>, limit: Option<u32>) -> Result<SearchPage, ChatError> {
        let limit = limit.unwrap_or(DEFAULT_SEARCH_PAGE).clamp(1, MAX_SEARCH_PAGE) as i64;
        let expression = search_match(query)?;
        let conn = self.conn().lock().unwrap();
        require_visible(&conn, conversation, me)?;
        let Some(expression) = expression else {
            return Ok(SearchPage { messages: vec![], has_more: false });
        };
        let joined = join_seq_of(&conn, conversation, me)?;
        if let Some(id) = before {
            conn.query_row("SELECT 1 FROM chat_message WHERE id = ?1 AND conversation = ?2", params![id, conversation], |_| Ok(()))
                .optional()?
                .ok_or_else(|| ChatError::NotFound("that message".to_string()))?;
        }
        // One more than a page, to know whether there is another. The expression is a bound parameter, never part of the SQL.
        let mut stmt = conn.prepare(
            "SELECT m.seq FROM chat_search JOIN chat_message m ON m.seq = chat_search.rowid
              WHERE chat_search MATCH ?1 AND m.conversation = ?2 AND m.seq > ?3 AND (?4 IS NULL OR m.id < ?4) AND m.deleted = 0
              ORDER BY m.id DESC LIMIT ?5",
        )?;
        let rows = stmt.query_map(params![expression, conversation, joined, before, limit + 1], |r| r.get::<_, i64>(0))?;
        let mut seqs: Vec<i64> = rows.collect::<Result<_, _>>()?;
        let has_more = seqs.len() as i64 > limit;
        seqs.truncate(limit as usize);
        let mut messages = seqs.iter().map(|s| message_by_seq(&conn, *s)).collect::<Result<Vec<_>, _>>()?;
        super::chat_block::mark_collapsed(&conn, me, &mut messages)?;
        Ok(SearchPage { messages, has_more })
    }

    /// One message by id, for a member of its conversation.
    pub fn chat_message(&self, id: &str, me: &ChatPrincipal) -> Result<ChatMessage, ChatError> {
        let conn = self.conn().lock().unwrap();
        let mut message = message_by_id(&conn, id)?;
        require_visible(&conn, &message.conversation, me)?;
        super::chat_block::mark_collapsed(&conn, me, std::slice::from_mut(&mut message))?;
        Ok(message)
    }

    /// Everything up to and including `up_to` is read by `me`. Never moves back.
    pub fn chat_mark_read(&self, conversation: &str, me: &ChatPrincipal, up_to: &str) -> Result<ChatUnread, ChatError> {
        let conn = self.conn().lock().unwrap();
        require_visible(&conn, conversation, me)?;
        conn.query_row("SELECT 1 FROM chat_message WHERE id = ?1 AND conversation = ?2", params![up_to, conversation], |_| Ok(()))
            .optional()?
            .ok_or_else(|| ChatError::NotFound("that message".to_string()))?;
        // A reader sees messages in id order, and an id carries its author's clock: what is shown above `up_to` may have
        // arrived after it. Read through the latest arrival of them all, or it stays unread for ever.
        let seq: i64 = conn.query_row("SELECT MAX(seq) FROM chat_message WHERE conversation = ?1 AND id <= ?2", params![conversation, up_to], |r| r.get(0))?;
        conn.execute(
            "UPDATE chat_member SET read_seq = MAX(read_seq, ?4) WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![conversation, me.kind.as_str(), me.id, seq],
        )?;
        let (unread, mentions) = counts(&conn, conversation, me)?;
        Ok(ChatUnread { conversation: conversation.to_string(), unread, mentions })
    }

    /// `me`'s counts in a conversation now.
    pub fn chat_unread(&self, conversation: &str, me: &ChatPrincipal) -> Result<ChatUnread, ChatError> {
        let conn = self.conn().lock().unwrap();
        let (unread, mentions) = counts(&conn, conversation, me)?;
        Ok(ChatUnread { conversation: conversation.to_string(), unread, mentions })
    }

    /// Replace the text of the author's own message. A deleted message cannot be edited.
    pub fn chat_edit(&self, message_id: &str, by: &ChatPrincipal, body: &str, now_ms: i64) -> Result<ChatMessage, ChatError> {
        let body = clean_body(body)?;
        let conn = self.conn().lock().unwrap();
        let message = message_by_id(&conn, message_id)?;
        require_visible(&conn, &message.conversation, by)?;
        if message.author.key() != by.key() {
            return Err(ChatError::Forbidden("you can edit only your own messages".to_string()));
        }
        if message.deleted {
            return Err(ChatError::Forbidden("a deleted message cannot be edited".to_string()));
        }
        conn.execute("UPDATE chat_message SET body = ?2, edited = ?3 WHERE id = ?1", params![message_id, body, now_ms])?;
        read_by(&conn, message_id, by)
    }

    /// Delete a message: the author's own, or any in a channel the caller owns. The text and attachments go and a
    /// tombstone stays.
    pub fn chat_delete(&self, message_id: &str, by: &ChatPrincipal, now_ms: i64) -> Result<ChatMessage, ChatError> {
        let conn = self.conn().lock().unwrap();
        let message = message_by_id(&conn, message_id)?;
        require_visible(&conn, &message.conversation, by)?;
        let mine = message.author.key() == by.key();
        if !mine && role_in(&conn, &message.conversation, by)? != Some(ChatRole::Owner) {
            return Err(ChatError::Forbidden("you can delete only your own messages, or any in a channel you own".to_string()));
        }
        conn.execute("UPDATE chat_message SET body = '', deleted = 1, edited = ?2 WHERE id = ?1", params![message_id, now_ms])?;
        conn.execute("DELETE FROM chat_attachment WHERE message = ?1", params![message_id])?;
        conn.execute("DELETE FROM chat_reaction WHERE message = ?1", params![message_id])?;
        read_by(&conn, message_id, by)
    }

    /// Put `who`'s reaction on a message (`on`), or take it off.
    pub fn chat_react(&self, message_id: &str, who: &ChatPrincipal, emoji: &str, on: bool, now_ms: i64) -> Result<ChatMessage, ChatError> {
        let emoji = emoji.trim();
        if emoji.is_empty() || emoji.chars().count() > MAX_EMOJI_CHARS || emoji.chars().any(char::is_control) {
            return Err(ChatError::Invalid("a reaction is one emoji".to_string()));
        }
        let conn = self.conn().lock().unwrap();
        let message = message_by_id(&conn, message_id)?;
        require_visible(&conn, &message.conversation, who)?;
        if message.deleted {
            return Err(ChatError::Forbidden("a deleted message cannot be reacted to".to_string()));
        }
        if on {
            conn.execute(
                "INSERT OR IGNORE INTO chat_reaction (message, emoji, kind, id, at) VALUES (?1, ?2, ?3, ?4, ?5)",
                params![message_id, emoji, who.kind.as_str(), who.id, now_ms],
            )?;
        } else {
            conn.execute(
                "DELETE FROM chat_reaction WHERE message = ?1 AND emoji = ?2 AND kind = ?3 AND id = ?4",
                params![message_id, emoji, who.kind.as_str(), who.id],
            )?;
        }
        read_by(&conn, message_id, who)
    }

    // ------------------------------------------------------------------ members

    pub fn chat_mute(&self, conversation: &str, me: &ChatPrincipal, muted: bool) -> Result<ChatConversation, ChatError> {
        let conn = self.conn().lock().unwrap();
        require_visible(&conn, conversation, me)?;
        conn.execute(
            "UPDATE chat_member SET muted = ?4 WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![conversation, me.kind.as_str(), me.id, muted],
        )?;
        conversation_of(&conn, conversation, me)
    }

    /// Add `member` to a conversation. The owner of a channel and any member of a group may add; only a person may add
    /// an agent, and an agent adds nobody; a direct message takes no one.
    pub fn chat_add_member(&self, conversation: &str, by: &ChatPrincipal, member: &ChatPrincipal, now_ms: i64) -> Result<ChatConversation, ChatError> {
        if !valid_principal_id(&member.id) {
            return Err(ChatError::Invalid("a member needs an id of letters, digits and dashes".to_string()));
        }
        let conn = self.conn().lock().unwrap();
        require_visible(&conn, conversation, by)?;
        reject_mirror(&conn, conversation)?;
        let kind = conversation_kind(&conn, conversation)?;
        match kind {
            ChatConversationKind::Dm => return Err(ChatError::Forbidden("a direct message is between two; start a group instead".to_string())),
            ChatConversationKind::System => return Err(ChatError::Forbidden("a system conversation has no member list".to_string())),
            ChatConversationKind::Channel => {
                if role_in(&conn, conversation, by)? != Some(ChatRole::Owner) {
                    return Err(ChatError::Forbidden("only the channel's owner adds members".to_string()));
                }
            }
            ChatConversationKind::Group => {}
        }
        if by.kind != ChatPrincipalKind::Person {
            return Err(ChatError::Forbidden("only a person adds members".to_string()));
        }
        // A conversation shared with other computers takes nobody new once this computer's person has left it: the newcomer's
        // computer would refuse one without them.
        if has_remote_people(&conn, conversation)? && role_in(&conn, conversation, &local_person())?.is_none() {
            let what = if kind == ChatConversationKind::Channel { "channel" } else { "group" };
            return Err(ChatError::Forbidden(format!("The person whose computer keeps this {what} has left it, so nobody can be added. Start a new {what}.")));
        }
        let count: i64 = conn.query_row("SELECT COUNT(*) FROM chat_member WHERE conversation = ?1", params![conversation], |r| r.get(0))?;
        let already = role_in(&conn, conversation, member)?.is_some();
        if !already && count as usize >= MAX_MEMBERS {
            return Err(ChatError::Invalid(format!("a conversation has at most {MAX_MEMBERS} members")));
        }
        if !already {
            insert_member(&conn, conversation, member, "member", now_ms)?;
        }
        conversation_of(&conn, conversation, by)
    }

    /// Take a member out (or leave: `principal` is the caller's own key). The owner of a channel removes others; a
    /// group's members leave on their own. A channel's owner who leaves hands it to the person who joined first; a channel with no
    /// person left, or no member left, ends. A direct message cannot be left. Returns the conversation as `by` now
    /// sees it, or None when `by` is no longer in it.
    pub fn chat_remove_member(&self, conversation: &str, by: &ChatPrincipal, principal_key: &str) -> Result<Option<ChatConversation>, ChatError> {
        let (kind, id) = split_key(principal_key).ok_or_else(|| ChatError::Invalid("a member is named kind:id".to_string()))?;
        let target = ChatPrincipal { kind, id, name: String::new() };
        let conn = self.conn().lock().unwrap();
        require_visible(&conn, conversation, by)?;
        reject_mirror(&conn, conversation)?;
        match conversation_kind(&conn, conversation)? {
            ChatConversationKind::Dm => return Err(ChatError::Forbidden("a direct message cannot be left".to_string())),
            ChatConversationKind::System => return Err(ChatError::Forbidden("a system conversation has no member list".to_string())),
            _ => {}
        }
        let own = target.key() == by.key();
        if !own && role_in(&conn, conversation, by)? != Some(ChatRole::Owner) {
            return Err(ChatError::Forbidden("only the owner removes another member".to_string()));
        }
        if role_in(&conn, conversation, &target)?.is_none() {
            return Err(ChatError::NotFound("that member".to_string()));
        }
        let was_owner = role_in(&conn, conversation, &target)? == Some(ChatRole::Owner);
        conn.execute(
            "DELETE FROM chat_member WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![conversation, target.kind.as_str(), target.id],
        )?;
        let left: i64 = conn.query_row("SELECT COUNT(*) FROM chat_member WHERE conversation = ?1", params![conversation], |r| r.get(0))?;
        if left == 0 {
            conn.execute("DELETE FROM chat_conversation WHERE id = ?1", params![conversation])?;
            return Ok(None);
        }
        if was_owner {
            // Only a person takes a channel over (an agent adds nobody, so an agent owner could never add a member again).
            // A channel left with agents only ends.
            let handed = conn.execute(
                "UPDATE chat_member SET role = 'owner' WHERE conversation = ?1 AND (kind, id) = (
                     SELECT kind, id FROM chat_member WHERE conversation = ?1 AND kind = 'person' ORDER BY joined ASC, id ASC LIMIT 1)",
                params![conversation],
            )?;
            if handed == 0 {
                conn.execute("DELETE FROM chat_conversation WHERE id = ?1", params![conversation])?;
                return Ok(None);
            }
        }
        if own {
            return Ok(None);
        }
        Ok(Some(conversation_of(&conn, conversation, by)?))
    }
}

// ---------------------------------------------------------------------- helpers

fn attachment_kind_str(kind: ChatAttachmentKind) -> &'static str {
    match kind {
        ChatAttachmentKind::Image => "image",
        ChatAttachmentKind::File => "file",
    }
}

fn kind_of_name(name: &str) -> ChatAttachmentKind {
    let lower = name.to_lowercase();
    if [".png", ".jpg", ".jpeg", ".gif", ".webp"].iter().any(|e| lower.ends_with(e)) {
        ChatAttachmentKind::Image
    } else {
        ChatAttachmentKind::File
    }
}

/// The message a post would store again: the one with the id the author's machine gave it, or the one the same author sent in this conversation
/// under the same client id, or the author's own message the client id names (how a stored message is sent again: its reader has no client id).
/// A given id that belongs to another conversation is refused.
fn already_stored(
    tx: &rusqlite::Transaction<'_>,
    conversation: &str,
    author: &ChatPrincipal,
    given: Option<&str>,
    client_id: Option<&str>,
) -> Result<Option<ChatMessage>, ChatError> {
    if let Some(given) = given {
        let there: Option<String> = tx.query_row("SELECT conversation FROM chat_message WHERE id = ?1", params![given], |r| r.get(0)).optional()?;
        if let Some(there) = there {
            if there != conversation {
                return Err(ChatError::Invalid("that message id is in another conversation".to_string()));
            }
            return Ok(Some(message_by_id(tx, given)?));
        }
    }
    let Some(client_id) = client_id else { return Ok(None) };
    let id: Option<String> = tx
        .query_row(
            "SELECT id FROM chat_message WHERE conversation = ?1 AND author_kind = ?2 AND author_id = ?3 AND (client_id = ?4 OR id = ?4)",
            params![conversation, author.kind.as_str(), author.id, client_id],
            |r| r.get(0),
        )
        .optional()?;
    id.map(|id| message_by_id(tx, &id)).transpose()
}

pub(super) fn insert_member(conn: &Connection, conversation: &str, who: &ChatPrincipal, role: &str, now_ms: i64) -> Result<(), rusqlite::Error> {
    // The history from before the join is neither shown to the new member nor counted as unread: both marks start at the
    // newest message there is.
    conn.execute(
        "INSERT OR IGNORE INTO chat_member (conversation, kind, id, name, role, joined, read_seq, join_seq)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, m.s, m.s FROM (SELECT COALESCE(MAX(seq), 0) AS s FROM chat_message WHERE conversation = ?1) m",
        params![conversation, who.kind.as_str(), who.id, who.name, role, now_ms],
    )?;
    Ok(())
}

fn dm_between(conn: &Connection, a: &ChatPrincipal, b: &ChatPrincipal) -> Result<Option<String>, rusqlite::Error> {
    conn.query_row(
        "SELECT c.id FROM chat_conversation c
          WHERE c.kind = 'dm' AND c.home_instance = ''
            AND EXISTS (SELECT 1 FROM chat_member m WHERE m.conversation = c.id AND m.kind = ?1 AND m.id = ?2)
            AND EXISTS (SELECT 1 FROM chat_member m WHERE m.conversation = c.id AND m.kind = ?3 AND m.id = ?4)
          LIMIT 1",
        params![a.kind.as_str(), a.id, b.kind.as_str(), b.id],
        |r| r.get(0),
    )
    .optional()
}

pub(super) fn conversation_kind(conn: &Connection, id: &str) -> Result<ChatConversationKind, ChatError> {
    let kind: String = conn
        .query_row("SELECT kind FROM chat_conversation WHERE id = ?1", params![id], |r| r.get(0))
        .optional()?
        .ok_or_else(|| ChatError::NotFound("that conversation".to_string()))?;
    ChatConversationKind::parse(&kind).ok_or_else(|| ChatError::Store(format!("unknown conversation kind {kind}")))
}

/// The id of the install that is a conversation's home, when it is not this one (a mirror), else None.
pub(super) fn home_of(conn: &Connection, conversation: &str) -> Result<Option<String>, ChatError> {
    let home: Option<String> = conn.query_row("SELECT home_instance FROM chat_conversation WHERE id = ?1", params![conversation], |r| r.get(0)).optional()?;
    Ok(home.filter(|h| !h.is_empty()))
}

/// Whether a conversation has a person of another machine in it: a member id the LAN names (`acct_…`, `loc_…`).
pub(super) fn has_remote_people(conn: &Connection, conversation: &str) -> Result<bool, ChatError> {
    Ok(conn
        .query_row(
            "SELECT 1 FROM chat_member WHERE conversation = ?1 AND kind = 'person' AND (substr(id, 1, 5) = 'acct_' OR substr(id, 1, 4) = 'loc_') LIMIT 1",
            params![conversation],
            |_| Ok(true),
        )
        .optional()?
        .unwrap_or(false))
}

/// Only a conversation's home changes who is in it (a mirror has no say yet).
fn reject_mirror(conn: &Connection, conversation: &str) -> Result<(), ChatError> {
    if home_of(conn, conversation)?.is_some() {
        return Err(ChatError::Forbidden("only the machine that started this conversation changes who is in it, for now".to_string()));
    }
    Ok(())
}

pub(super) fn role_in(conn: &Connection, conversation: &str, who: &ChatPrincipal) -> Result<Option<ChatRole>, ChatError> {
    let role: Option<String> = conn
        .query_row(
            "SELECT role FROM chat_member WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![conversation, who.kind.as_str(), who.id],
            |r| r.get(0),
        )
        .optional()?;
    Ok(role.map(|r| role_of(&r)))
}

/// The conversation exists and `me` may see and write in it: a member, or any principal for a system conversation.
pub(super) fn require_visible(conn: &Connection, conversation: &str, me: &ChatPrincipal) -> Result<(), ChatError> {
    if conversation_kind(conn, conversation)? == ChatConversationKind::System {
        return Ok(());
    }
    if role_in(conn, conversation, me)?.is_none() {
        return Err(ChatError::NotMember);
    }
    Ok(())
}

fn join_seq_of(conn: &Connection, conversation: &str, me: &ChatPrincipal) -> Result<i64, ChatError> {
    Ok(conn
        .query_row(
            "SELECT join_seq FROM chat_member WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![conversation, me.kind.as_str(), me.id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(0))
}

fn exists_before(conn: &Connection, conversation: &str, id: &str, join_seq: i64) -> bool {
    conn.query_row(
        "SELECT 1 FROM chat_message WHERE conversation = ?1 AND id < ?2 AND seq > ?3 LIMIT 1",
        params![conversation, id, join_seq],
        |_| Ok(true),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or(false)
}

fn exists_after(conn: &Connection, conversation: &str, id: &str, join_seq: i64) -> bool {
    conn.query_row(
        "SELECT 1 FROM chat_message WHERE conversation = ?1 AND id > ?2 AND seq > ?3 LIMIT 1",
        params![conversation, id, join_seq],
        |_| Ok(true),
    )
    .optional()
    .ok()
    .flatten()
    .unwrap_or(false)
}

fn exists_arrived_after(conn: &Connection, conversation: &str, seq: i64) -> bool {
    conn.query_row("SELECT 1 FROM chat_message WHERE conversation = ?1 AND seq > ?2 LIMIT 1", params![conversation, seq], |_| Ok(true))
        .optional()
        .ok()
        .flatten()
        .unwrap_or(false)
}

/// (unread, mentions) for `me`: messages after their read mark, not theirs, not deleted.
fn counts(conn: &Connection, conversation: &str, me: &ChatPrincipal) -> Result<(i64, i64), ChatError> {
    let read_seq: i64 = conn
        .query_row(
            "SELECT read_seq FROM chat_member WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![conversation, me.kind.as_str(), me.id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(i64::MAX);
    let mention = format!(",{},", me.key());
    let row = conn.query_row(
        "SELECT COUNT(*), COALESCE(SUM(CASE WHEN instr(mentions, ?5) > 0 THEN 1 ELSE 0 END), 0) FROM chat_message
          WHERE conversation = ?1 AND seq > ?2 AND deleted = 0 AND NOT (author_kind = ?3 AND author_id = ?4)
            AND NOT EXISTS (SELECT 1 FROM chat_block b WHERE b.blocker_kind = ?3 AND b.blocker_id = ?4 AND b.kind = chat_message.author_kind AND b.id = chat_message.author_id)",
        params![conversation, read_seq, me.kind.as_str(), me.id, mention],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )?;
    Ok(row)
}

pub(super) fn conversation_of(conn: &Connection, id: &str, me: &ChatPrincipal) -> Result<ChatConversation, ChatError> {
    let base = conn
        .query_row(
            "SELECT kind, name, topic, created, last_message_at, retention_days, system_ref FROM chat_conversation WHERE id = ?1",
            params![id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, Option<String>>(6)?,
                ))
            },
        )
        .optional()?
        .ok_or_else(|| ChatError::NotFound("that conversation".to_string()))?;
    let kind = ChatConversationKind::parse(&base.0).ok_or_else(|| ChatError::Store(format!("unknown conversation kind {}", base.0)))?;
    let mut stmt = conn.prepare("SELECT kind, id, name, role, joined FROM chat_member WHERE conversation = ?1 ORDER BY (role = 'owner') DESC, joined ASC, kind ASC, id ASC")?;
    let members: Vec<ChatMember> = stmt
        .query_map(params![id], |r| {
            Ok(ChatMember {
                principal: principal_of(&r.get::<_, String>(0)?, r.get(1)?, r.get(2)?),
                role: role_of(&r.get::<_, String>(3)?),
                joined: r.get(4)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    let muted: bool = conn
        .query_row(
            "SELECT muted FROM chat_member WHERE conversation = ?1 AND kind = ?2 AND id = ?3",
            params![id, me.kind.as_str(), me.id],
            |r| r.get(0),
        )
        .optional()?
        .unwrap_or(false);
    let (unread, mentions) = counts(conn, id, me)?;
    Ok(ChatConversation {
        id: id.to_string(),
        kind,
        name: base.1,
        topic: base.2,
        unread,
        mentions,
        muted,
        last_message_at: base.4.max(base.3),
        retention_days: base.5,
        system_ref: base.6,
        members,
    })
}

const MESSAGE_COLS: &str = "seq, id, conversation, author_kind, author_id, author_name, body, reply_to, created, edited, deleted, state, via, mentions";

fn message_row(conn: &Connection, row: &Row) -> rusqlite::Result<ChatMessage> {
    let id: String = row.get("id")?;
    let reactions = reactions_of(conn, &id)?;
    let attachments = attachments_of(conn, &id)?;
    Ok(ChatMessage {
        id,
        conversation: row.get("conversation")?,
        author: principal_of(&row.get::<_, String>("author_kind")?, row.get("author_id")?, row.get("author_name")?),
        body: row.get("body")?,
        reply_to: row.get("reply_to")?,
        created: row.get("created")?,
        edited: row.get("edited")?,
        deleted: row.get::<_, i64>("deleted")? != 0,
        state: ChatMessageState::parse(&row.get::<_, String>("state")?),
        reactions,
        attachments,
        mentions: split_mentions(&row.get::<_, String>("mentions")?),
        via: row.get("via")?,
        collapsed: false,
    })
}

/// A message as `me` reads it: folded when `me` has blocked its author.
fn read_by(conn: &Connection, id: &str, me: &ChatPrincipal) -> Result<ChatMessage, ChatError> {
    let mut message = message_by_id(conn, id)?;
    super::chat_block::mark_collapsed(conn, me, std::slice::from_mut(&mut message))?;
    Ok(message)
}

pub(super) fn message_by_id(conn: &Connection, id: &str) -> Result<ChatMessage, ChatError> {
    conn.query_row(&format!("SELECT {MESSAGE_COLS} FROM chat_message WHERE id = ?1"), params![id], |r| message_row(conn, r))
        .optional()?
        .ok_or_else(|| ChatError::NotFound("that message".to_string()))
}

fn message_by_seq(conn: &Connection, seq: i64) -> Result<ChatMessage, ChatError> {
    conn.query_row(&format!("SELECT {MESSAGE_COLS} FROM chat_message WHERE seq = ?1"), params![seq], |r| message_row(conn, r))
        .optional()?
        .ok_or_else(|| ChatError::NotFound("that message".to_string()))
}

fn reactions_of(conn: &Connection, message: &str) -> rusqlite::Result<Vec<ChatReaction>> {
    let mut stmt = conn.prepare("SELECT emoji, kind, id FROM chat_reaction WHERE message = ?1 ORDER BY at ASC, emoji ASC, id ASC")?;
    let rows = stmt.query_map(params![message], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?)))?;
    let mut out: Vec<ChatReaction> = Vec::new();
    for row in rows {
        let (emoji, kind, id) = row?;
        let key = format!("{kind}:{id}");
        match out.iter_mut().find(|r| r.emoji == emoji) {
            Some(r) => r.by.push(key),
            None => out.push(ChatReaction { emoji, by: vec![key] }),
        }
    }
    Ok(out)
}

fn attachments_of(conn: &Connection, message: &str) -> rusqlite::Result<Vec<ChatAttachment>> {
    let mut stmt = conn.prepare("SELECT hash, name, mime, size, kind FROM chat_attachment WHERE message = ?1 ORDER BY rowid ASC")?;
    let rows = stmt.query_map(params![message], |r| {
        Ok(ChatAttachment {
            hash: r.get(0)?,
            name: r.get(1)?,
            mime: r.get(2)?,
            size: r.get(3)?,
            kind: if r.get::<_, String>(4)? == "image" { ChatAttachmentKind::Image } else { ChatAttachmentKind::File },
        })
    })?;
    rows.collect()
}
