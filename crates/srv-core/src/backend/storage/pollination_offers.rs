// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The record of offers between agents (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §4,
//! §5.4, §10.1, build step P1): one row per offer of a note from a source agent to a receiver, with the text, its hash, why the
//! source offered it, where it stands, and what the receiver did with it.
//!
//! An offer is a row, never a file in either memory. The rules that hold whatever the caller does are enforced here, in one
//! transaction, so two passes at once cannot slip past them: a pass makes at most 6 offers, an agent has at most 20 open ones
//! waiting, a text is not offered to an agent while an offer of it is open or for 90 days after the agent declined it, and a
//! fact is never offered back to the agent it came from. Nothing here deletes a row or touches a memory: moving an offer
//! changes only its state.
//!
//! It lives in the always-global identity store beside the record of Dreams, created on every open with no schema version bump:
//! an older build ignores the table.

use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};

use super::agent_native_memory_versions::content_hash;
use super::store::Store;
use super::StoreError;
use crate::backend::memory::pollination_match::{may_offer, Prior, MAX_OFFER_CHARS, OPEN_MS};

/// Where an offer stands.
pub mod state {
    /// Waiting for the receiver's next pass (open for 30 days).
    pub const OFFERED: &str = "offered";
    /// The receiver kept it as a new note.
    pub const ACCEPTED: &str = "accepted";
    /// The receiver folded it into a note it already had.
    pub const MERGED: &str = "merged";
    /// The receiver declined it, with a reason.
    pub const DECLINED: &str = "declined";
    /// Nobody decided in 30 days.
    pub const EXPIRED: &str = "expired";
    /// The source's note changed, or the source took it back.
    pub const WITHDRAWN: &str = "withdrawn";
    /// The receiver's keep or merge was undone.
    pub const UNDONE: &str = "undone";
}

/// What an offer carries.
pub mod kind {
    /// The note's own text, whole.
    pub const FACT: &str = "fact";
    /// Only the note's name and one-line description.
    pub const POINTER: &str = "pointer";
}

/// What the source means by it.
pub mod intent {
    /// The source keeps its note; the receiver gains a copy.
    pub const SHARE: &str = "share";
    /// The source may shrink its note to a pointer once the receiver holds the text.
    pub const HAND_OVER: &str = "hand_over";
}

/// The most offers one source pass makes.
pub const MAX_PER_SOURCE_PASS: i64 = 6;
/// The most open offers one receiver pass is given.
pub const RECEIVER_PASS_LIMIT: usize = 8;
/// The most open offers an agent has waiting.
pub const MAX_OPEN_PER_AGENT: i64 = 20;

pub(crate) const SCHEMA: &str = "
    CREATE TABLE IF NOT EXISTS db_pollination_offers (
        id                TEXT PRIMARY KEY,
        source_agent      TEXT NOT NULL,
        receiver_agent    TEXT NOT NULL,
        source_note       TEXT NOT NULL,
        source_version    TEXT NOT NULL DEFAULT '',
        text              TEXT NOT NULL,
        text_hash         TEXT NOT NULL,
        kind              TEXT NOT NULL,
        intent            TEXT NOT NULL,
        reason            TEXT NOT NULL DEFAULT '',
        source_dream_id   TEXT NOT NULL,
        source_op_id      TEXT NOT NULL DEFAULT '',
        receiver_dream_id TEXT NOT NULL DEFAULT '',
        receiver_op_id    TEXT NOT NULL DEFAULT '',
        state             TEXT NOT NULL,
        outcome_reason    TEXT NOT NULL DEFAULT '',
        receipt           TEXT NOT NULL DEFAULT '',
        created_at_ms     INTEGER NOT NULL,
        expires_at_ms     INTEGER NOT NULL,
        decided_at_ms     INTEGER NOT NULL DEFAULT 0
    );
    CREATE INDEX IF NOT EXISTS idx_ids_pollination_offers_receiver ON db_pollination_offers(receiver_agent, state, created_at_ms);
    CREATE INDEX IF NOT EXISTS idx_ids_pollination_offers_source ON db_pollination_offers(source_agent, created_at_ms);
    CREATE INDEX IF NOT EXISTS idx_ids_pollination_offers_pass ON db_pollination_offers(source_dream_id);
    CREATE INDEX IF NOT EXISTS idx_ids_pollination_offers_hash ON db_pollination_offers(receiver_agent, text_hash);";

/// Columns added after the table's first shape: a table an earlier build created gains them.
const COLUMNS: [&str; 2] = [
    "ALTER TABLE db_pollination_offers ADD COLUMN pointer_dream_id TEXT NOT NULL DEFAULT ''",
    "ALTER TABLE db_pollination_offers ADD COLUMN pointer_op_id TEXT NOT NULL DEFAULT ''",
];

/// Create the table (a build with no such table is the only older one, which ignores it), then add any column it lacks.
pub(crate) fn apply_schema(conn: &rusqlite::Connection) -> Result<(), StoreError> {
    conn.execute_batch(SCHEMA)?;
    super::migrations::apply_additive_columns(conn, COLUMNS)
}

/// One offer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub source_agent: String,
    pub receiver_agent: String,
    /// The source note's file name and the version it was copied from.
    pub source_note: String,
    pub source_version: String,
    /// What the offer carries: the note's text for a fact, its name and description for a pointer.
    pub text: String,
    pub text_hash: String,
    pub kind: String,
    pub intent: String,
    /// The source's claim of why: shown to the receiver as the source's, never as fact.
    pub reason: String,
    /// The pass and operation of the source that made the offer.
    pub source_dream_id: String,
    pub source_op_id: String,
    /// The pass and operation of the receiver that decided it.
    pub receiver_dream_id: String,
    pub receiver_op_id: String,
    pub state: String,
    /// Why it was declined or withdrawn.
    pub outcome_reason: String,
    /// What the source holds to proceed on a hand over: the receiver's note and the hash of the text it holds.
    pub receipt: String,
    /// The pass and operation of the source that replaced its fact with a pointer once a receiver held it (a hand over).
    pub pointer_dream_id: String,
    pub pointer_op_id: String,
    pub created_at_ms: i64,
    pub expires_at_ms: i64,
    /// When it was last decided (`0` while it is open).
    pub decided_at_ms: i64,
}

/// An offer a source pass wants to make.
#[derive(Debug, Clone)]
pub struct NewOffer<'a> {
    pub source_agent: &'a str,
    pub receiver_agent: &'a str,
    pub source_note: &'a str,
    pub source_version: &'a str,
    pub text: &'a str,
    pub kind: &'a str,
    pub intent: &'a str,
    pub reason: &'a str,
    pub source_dream_id: &'a str,
    pub source_op_id: &'a str,
    pub now_ms: i64,
}

/// What came of asking to make an offer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Placed {
    /// The offer is recorded and open.
    Placed(Offer),
    /// A rule held it back, and why (shown to the person, and told to the source's pass).
    Refused(&'static str),
}

/// What a receiver's pass records when it moves an offer. Empty fields leave what is already there.
#[derive(Debug, Clone, Default)]
pub struct Outcome<'a> {
    pub reason: &'a str,
    pub receiver_dream_id: &'a str,
    pub receiver_op_id: &'a str,
    pub receipt: &'a str,
}

/// Whether an offer in `from` may move to `to`: an open offer is decided, expires or is withdrawn; a kept or merged one may be
/// undone; nothing else moves.
pub fn can_move(from: &str, to: &str) -> bool {
    matches!(
        (from, to),
        (state::OFFERED, state::ACCEPTED | state::MERGED | state::DECLINED | state::EXPIRED | state::WITHDRAWN)
            | (state::ACCEPTED | state::MERGED, state::UNDONE)
    )
}

/// A condition on an offer row: it is not tied to an operation of a dream that is still going to be decided. An offer a pass
/// keeps or merges stays open, tied to that operation, until the operation is applied; while that dream can still be applied no
/// other pass is given the offer or may take it over (the note would be written twice, and the first apply would find no offer).
/// A dream that was rejected, refused, failed or reverted frees it again. `also` is another way for the row to pass.
fn not_pending(also: &str) -> String {
    use super::dreams::state as d;
    format!(
        "({also}receiver_op_id = '' OR NOT EXISTS (SELECT 1 FROM db_dreams WHERE db_dreams.id = db_pollination_offers.receiver_dream_id
         AND db_dreams.state IN ('{}', '{}', '{}', '{}', '{}')))",
        d::QUEUED, d::RUNNING, d::CHECKING, d::READY, d::HELD
    )
}

/// Every column, as a read takes them (the two pointer columns are never written with an offer: a pass sets them later).
const READ_COLS: &str = "id, source_agent, receiver_agent, source_note, source_version, text, text_hash, kind, intent, reason,                     source_dream_id, source_op_id, receiver_dream_id, receiver_op_id, state, outcome_reason, receipt,                     created_at_ms, expires_at_ms, decided_at_ms, pointer_dream_id, pointer_op_id";

const COLS: &str = "id, source_agent, receiver_agent, source_note, source_version, text, text_hash, kind, intent, reason, \
                    source_dream_id, source_op_id, receiver_dream_id, receiver_op_id, state, outcome_reason, receipt, \
                    created_at_ms, expires_at_ms, decided_at_ms";

fn from_row(r: &Row) -> rusqlite::Result<Offer> {
    Ok(Offer {
        id: r.get(0)?,
        source_agent: r.get(1)?,
        receiver_agent: r.get(2)?,
        source_note: r.get(3)?,
        source_version: r.get(4)?,
        text: r.get(5)?,
        text_hash: r.get(6)?,
        kind: r.get(7)?,
        intent: r.get(8)?,
        reason: r.get(9)?,
        source_dream_id: r.get(10)?,
        source_op_id: r.get(11)?,
        receiver_dream_id: r.get(12)?,
        receiver_op_id: r.get(13)?,
        state: r.get(14)?,
        outcome_reason: r.get(15)?,
        receipt: r.get(16)?,
        created_at_ms: r.get(17)?,
        expires_at_ms: r.get(18)?,
        decided_at_ms: r.get(19)?,
        pointer_dream_id: r.get(20)?,
        pointer_op_id: r.get(21)?,
    })
}

impl Store {
    /// Record an offer, unless a rule holds it back. One transaction, so the caps and the no-echo rule hold across passes
    /// running at once.
    pub fn offer_place(&self, n: &NewOffer<'_>) -> Result<Placed, StoreError> {
        if n.source_agent.is_empty() || n.source_agent == n.receiver_agent || n.receiver_agent.is_empty() {
            return Ok(Placed::Refused("an offer goes from one agent to another"));
        }
        if n.kind != kind::FACT && n.kind != kind::POINTER {
            return Ok(Placed::Refused("an offer is a fact or a pointer"));
        }
        if n.intent != intent::SHARE && n.intent != intent::HAND_OVER {
            return Ok(Placed::Refused("an offer is shared or handed over"));
        }
        if n.text.trim().is_empty() {
            return Ok(Placed::Refused("an offer carries some text"));
        }
        if n.text.chars().count() > MAX_OFFER_CHARS {
            return Ok(Placed::Refused("an offer is never longer than the limit, and is never cut"));
        }
        if n.source_dream_id.is_empty() {
            return Ok(Placed::Refused("an offer is made inside a pass"));
        }
        let hash = content_hash(n.text);
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let in_pass: i64 = tx.query_row("SELECT COUNT(*) FROM db_pollination_offers WHERE source_dream_id = ?1", params![n.source_dream_id], |r| r.get(0))?;
        if in_pass >= MAX_PER_SOURCE_PASS {
            return Ok(Placed::Refused("this pass has made as many offers as a pass may"));
        }
        let open: i64 = tx.query_row(
            "SELECT COUNT(*) FROM db_pollination_offers WHERE receiver_agent = ?1 AND state = ?2 AND expires_at_ms > ?3",
            params![n.receiver_agent, state::OFFERED, n.now_ms],
            |r| r.get(0),
        )?;
        if open >= MAX_OPEN_PER_AGENT {
            return Ok(Placed::Refused("that agent already has as many open offers as an agent may"));
        }
        // A fact is never offered back to the agent it came from.
        let came_from: i64 = tx.query_row(
            "SELECT COUNT(*) FROM db_pollination_offers WHERE source_agent = ?1 AND receiver_agent = ?2 AND text_hash = ?3 AND state IN (?4, ?5)",
            params![n.receiver_agent, n.source_agent, hash, state::ACCEPTED, state::MERGED],
            |r| r.get(0),
        )?;
        if came_from > 0 {
            return Ok(Placed::Refused("this text came from that agent"));
        }
        let prior = {
            let mut stmt = tx.prepare("SELECT receiver_agent, text_hash, state, created_at_ms, decided_at_ms FROM db_pollination_offers WHERE receiver_agent = ?1 AND text_hash = ?2 AND state IN (?3, ?4)")?;
            let rows = stmt
                .query_map(params![n.receiver_agent, hash, state::OFFERED, state::DECLINED], |r| {
                    let st: String = r.get(2)?;
                    let at = if st == state::OFFERED { r.get::<_, i64>(3)? } else { r.get::<_, i64>(4)? };
                    Ok(Prior { receiver_id: r.get(0)?, text_hash: r.get(1)?, state: st, at_ms: at })
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            rows
        };
        if let Err(why) = may_offer(&prior, n.receiver_agent, &hash, n.now_ms) {
            return Ok(Placed::Refused(why));
        }
        let offer = Offer {
            id: uuid::Uuid::new_v4().to_string(),
            source_agent: n.source_agent.to_string(),
            receiver_agent: n.receiver_agent.to_string(),
            source_note: n.source_note.to_string(),
            source_version: n.source_version.to_string(),
            text: n.text.to_string(),
            text_hash: hash,
            kind: n.kind.to_string(),
            intent: n.intent.to_string(),
            reason: n.reason.to_string(),
            source_dream_id: n.source_dream_id.to_string(),
            source_op_id: n.source_op_id.to_string(),
            receiver_dream_id: String::new(),
            receiver_op_id: String::new(),
            state: state::OFFERED.to_string(),
            outcome_reason: String::new(),
            receipt: String::new(),
            created_at_ms: n.now_ms,
            expires_at_ms: n.now_ms + OPEN_MS,
            decided_at_ms: 0,
            pointer_dream_id: String::new(),
            pointer_op_id: String::new(),
        };
        tx.execute(
            &format!("INSERT INTO db_pollination_offers ({COLS}) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20)"),
            params![
                offer.id, offer.source_agent, offer.receiver_agent, offer.source_note, offer.source_version, offer.text, offer.text_hash,
                offer.kind, offer.intent, offer.reason, offer.source_dream_id, offer.source_op_id, offer.receiver_dream_id,
                offer.receiver_op_id, offer.state, offer.outcome_reason, offer.receipt, offer.created_at_ms, offer.expires_at_ms,
                offer.decided_at_ms,
            ],
        )?;
        tx.commit()?;
        Ok(Placed::Placed(offer))
    }

    pub fn offer_get(&self, id: &str) -> Result<Option<Offer>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.query_row(&format!("SELECT {READ_COLS} FROM db_pollination_offers WHERE id = ?1"), params![id], from_row).optional()?)
    }

    /// The open offers waiting for a receiver, oldest first, at most `limit` (a receiver pass is given `RECEIVER_PASS_LIMIT`).
    pub fn offers_open_for(&self, receiver_agent: &str, now_ms: i64, limit: usize) -> Result<Vec<Offer>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let free = not_pending("");
        let mut stmt = conn.prepare(&format!(
            "SELECT {READ_COLS} FROM db_pollination_offers WHERE receiver_agent = ?1 AND state = ?2 AND expires_at_ms > ?3 AND {free}
             ORDER BY created_at_ms, id LIMIT ?4"
        ))?;
        let rows = stmt.query_map(params![receiver_agent, state::OFFERED, now_ms, limit as i64], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// What became of the offers a source made, newest first: those made, or decided, since `since_ms` (the source's next pass is
    /// told, per offer, how it ended).
    pub fn offers_of_source(&self, source_agent: &str, since_ms: i64) -> Result<Vec<Offer>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!(
            "SELECT {READ_COLS} FROM db_pollination_offers WHERE source_agent = ?1 AND (created_at_ms >= ?2 OR decided_at_ms >= ?2)
             ORDER BY created_at_ms DESC, id"
        ))?;
        let rows = stmt.query_map(params![source_agent, since_ms], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// The most recent offers of every agent, newest first (the Pollination tab).
    pub fn offers_recent(&self, limit: usize) -> Result<Vec<Offer>, StoreError> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&format!("SELECT {READ_COLS} FROM db_pollination_offers ORDER BY created_at_ms DESC, id LIMIT ?1"))?;
        let rows = stmt.query_map(params![limit as i64], from_row)?.collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Move an offer to a new state, if `can_move` allows it from where it stands. `false` when it does not exist or may not move
    /// that way (a second pass deciding an offer a first one already did is the usual case).
    pub fn offer_move(&self, id: &str, to: &str, outcome: &Outcome<'_>, now_ms: i64) -> Result<bool, StoreError> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        let from: Option<String> = tx.query_row("SELECT state FROM db_pollination_offers WHERE id = ?1", params![id], |r| r.get(0)).optional()?;
        let Some(from) = from else { return Ok(false) };
        if !can_move(&from, to) {
            return Ok(false);
        }
        let n = tx.execute(
            "UPDATE db_pollination_offers SET state = ?2, decided_at_ms = ?3,
               outcome_reason = CASE WHEN ?4 = '' THEN outcome_reason ELSE ?4 END,
               receiver_dream_id = CASE WHEN ?5 = '' THEN receiver_dream_id ELSE ?5 END,
               receiver_op_id = CASE WHEN ?6 = '' THEN receiver_op_id ELSE ?6 END,
               receipt = CASE WHEN ?7 = '' THEN receipt ELSE ?7 END
             WHERE id = ?1 AND state = ?8",
            params![id, to, now_ms, outcome.reason, outcome.receiver_dream_id, outcome.receiver_op_id, outcome.receipt, from],
        )?;
        tx.commit()?;
        Ok(n == 1)
    }

    /// Tie an open offer to the receiver's pass and the operation that will carry out its keep or merge; the offer stays open until
    /// that operation is applied. `false` when the offer is not open any more.
    pub fn offer_link(&self, id: &str, receiver_dream_id: &str, receiver_op_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let free = not_pending("receiver_dream_id = ?2 OR ");
        let n = conn.execute(
            &format!("UPDATE db_pollination_offers SET receiver_dream_id = ?2, receiver_op_id = ?3 WHERE id = ?1 AND state = ?4 AND {free}"),
            params![id, receiver_dream_id, receiver_op_id, state::OFFERED],
        )?;
        Ok(n == 1)
    }

    /// Tie a handed-over offer to the source's operation that replaces its fact with a pointer, replacing an earlier tie (a pointer
    /// that was never applied is made again). Only after a receiver holds it: `false` when the offer is not kept or merged.
    pub fn offer_set_pointer(&self, id: &str, pointer_dream_id: &str, pointer_op_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn.lock().unwrap();
        let n = conn.execute(
            "UPDATE db_pollination_offers SET pointer_dream_id = ?2, pointer_op_id = ?3
             WHERE id = ?1 AND state IN (?4, ?5)",
            params![id, pointer_dream_id, pointer_op_id, state::ACCEPTED, state::MERGED],
        )?;
        Ok(n == 1)
    }

    /// The offer a receiver's operation carries out, if any (apply and undo move it).
    pub fn offer_of_op(&self, receiver_dream_id: &str, receiver_op_id: &str) -> Result<Option<Offer>, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn
            .query_row(
                &format!("SELECT {READ_COLS} FROM db_pollination_offers WHERE receiver_dream_id = ?1 AND receiver_op_id = ?2"),
                params![receiver_dream_id, receiver_op_id],
                from_row,
            )
            .optional()?)
    }

    /// Mark the open offers nobody decided in time as expired; how many.
    pub fn offers_expire(&self, now_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_pollination_offers SET state = ?1, decided_at_ms = ?2 WHERE state = ?3 AND expires_at_ms <= ?2",
            params![state::EXPIRED, now_ms, state::OFFERED],
        )?)
    }

    /// Withdraw the open fact offers of a source note whose text is no longer `current_hash` (the source's note changed after it
    /// was offered); how many. A pointer carries no text of the note, so it is left.
    pub fn offers_withdraw_changed(&self, source_agent: &str, source_note: &str, current_hash: &str, now_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn.lock().unwrap();
        Ok(conn.execute(
            "UPDATE db_pollination_offers SET state = ?1, decided_at_ms = ?2, outcome_reason = 'the source note changed'
             WHERE source_agent = ?3 AND source_note = ?4 AND state = ?5 AND kind = ?6 AND text_hash != ?7",
            params![state::WITHDRAWN, now_ms, source_agent, source_note, state::OFFERED, kind::FACT, current_hash],
        )?)
    }
}

#[cfg(test)]
#[path = "pollination_offers_tests.rs"]
mod tests;
