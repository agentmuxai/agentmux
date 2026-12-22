// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Deleting an agent ends its Chat memberships. A member is known by its agent's name, so an agent made later under the
//! name would otherwise be in the dead one's conversations and read their history.

use rusqlite::{params, Connection};

/// Ends every membership of a deleted agent in the conversations this AgentMux is home to: one held under a tombstoned
/// name (`db_agent_key_tombstones`) and joined before that deletion. One joined later belongs to a newer agent of the name.
/// Run by a delete, and at every open for the agents deleted before a delete did this. Returns how many ended.
///
/// A tombstone is also written for the old name of an agent that was given a new id and lives on. One whose agent is
/// still there ends nothing; `deleting` is the agent a delete is about to remove, whose row is still there.
///
/// A conversation left with no member ends. A channel whose owner it was goes to the person who joined first; with no
/// person in it, it stays as it is, so the agents still in it keep it.
pub(crate) fn end_deleted_agents_memberships(conn: &Connection, deleting: Option<&str>) -> Result<usize, rusqlite::Error> {
    if !crate::migrations::table_exists(conn, "chat_member")? || !crate::migrations::table_exists(conn, "db_agent_key_tombstones")? {
        return Ok(0);
    }
    let departed: Vec<(String, String, String)> = conn
        .prepare(
            "SELECT m.conversation, m.id, m.role FROM chat_member m
               JOIN db_agent_key_tombstones t ON t.name = m.id
               JOIN chat_conversation c ON c.id = m.conversation
              WHERE m.kind = 'agent' AND c.home_instance = '' AND m.joined < (t.deleted_at + 1) * 1000
                AND NOT EXISTS (SELECT 1 FROM db_agents a WHERE a.id = t.deleted_uid AND a.id <> ?1)",
        )?
        .query_map(params![deleting.unwrap_or_default()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
        .collect::<Result<_, _>>()?;
    for (conversation, id, role) in &departed {
        conn.execute("DELETE FROM chat_member WHERE conversation = ?1 AND kind = 'agent' AND id = ?2", params![conversation, id])?;
        conn.execute(
            "DELETE FROM chat_conversation WHERE id = ?1 AND kind <> 'system' AND NOT EXISTS (SELECT 1 FROM chat_member WHERE conversation = ?1)",
            params![conversation],
        )?;
        if role == "owner" {
            conn.execute(
                "UPDATE chat_member SET role = 'owner' WHERE conversation = ?1 AND (kind, id) = (
                     SELECT kind, id FROM chat_member WHERE conversation = ?1 AND kind = 'person' ORDER BY joined ASC, id ASC LIMIT 1)",
                params![conversation],
            )?;
        }
    }
    if !departed.is_empty() {
        tracing::info!(ended = departed.len(), "chat: ended the memberships of deleted agents");
    }
    Ok(departed.len())
}
