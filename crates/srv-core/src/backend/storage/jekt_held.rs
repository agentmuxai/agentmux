// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Jekts held for an absent agent — `SPEC_DURABLE_JEKT_DELIVERY_2026_09_24.md`
//! Phase 1. A message to a known agent of this channel that no delivery tier
//! could take is kept here for up to 24 h and replayed when the agent
//! registers. The trust verdicts it was accepted with are explicit columns:
//! on `InjectionRequest` they are `skip_deserializing`, so they would not
//! survive a JSON round-trip.

use rusqlite::{params, OptionalExtension, Row};

use agentmux_common::jekt_windows::HELD_TTL_MS;

use super::error::StoreError;
use super::store::Store;

/// Held messages per target UID, and per channel (§2.2).
pub const HELD_PER_TARGET: i64 = 64;
pub const HELD_PER_CHANNEL: i64 = 1000;
/// How long a replay pass's claim on a row holds before the inbox (or another pass) may take it: a
/// delivery in flight is far shorter than this, and a claim left by a crashed srv clears on its own.
pub const CLAIM_TTL_MS: i64 = 5 * 60 * 1000;
/// The most file bytes held for one agent for messages from other machines: the held rows keep the
/// files in the attachment store for the hold, so what a verified peer can park there is bounded.
pub const HELD_PEER_FILE_BYTES_PER_TARGET: u64 = 512 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub struct HeldJekt {
    pub request_id: String,
    pub target_uid: String,
    pub target_agent: String,
    pub source_agent: String,
    pub audit_source_uid: String,
    pub message: String,
    pub priority: String,
    pub jekt_tier: String,
    pub delivery_tier: String,
    pub sig_verified: Option<bool>,
    pub reagent_verified: Option<bool>,
    pub lan_verified: Option<bool>,
    pub channel_verified: Option<bool>,
    /// The accept-time transcript-request fields, restored as they were: a
    /// replay addresses the target by UID, and recomputing them by slug
    /// would lose a forced escalation (review of #3632).
    pub is_transcript_request: bool,
    pub transcript_request_escalate_forced: bool,
    /// When `Message inbox` returned it, epoch ms (0 = unread). A read message is kept for its 24 h
    /// expiry, is never replayed into a conversation, and `inbox`/`peek` no longer return it.
    pub read_at_ms: i64,
    /// When a replay pass claimed it for delivery (0 = free): the inbox skips it meanwhile, and a claim
    /// older than [`CLAIM_TTL_MS`] is treated as gone so a crashed pass cannot strand a row.
    pub claimed_at_ms: i64,
    /// Who holds the claim: `replay`, or `inbox:<uid>` for the reader a message was just handed to. The
    /// reader's own inbox still returns it on a retry (a lost answer), while the replay never takes it.
    pub claimed_by: String,
    /// A send from the local `agentmux jekt` endpoint with no token: replayed as it was accepted,
    /// `TIER=info` and never sensitive (the tmux support spec §7.2).
    pub unproven: bool,
    /// The files sent with it, as the request's manifest JSON; '' for a
    /// text-only jekt (SPEC_JEKT_FILE_TRANSFER_2026_10_05.md §4.5). The
    /// files stay in this instance's attachment store meanwhile: a held
    /// jekt always started here.
    pub files_json: String,
    pub sent_at_ms: i64,
    pub expires_at_ms: i64,
    /// The sender's own expiry for the message, epoch ms (issue #3894): a
    /// review notice matters for ten minutes, not for however long its
    /// recipient was unavailable. `None` — the sender said nothing — keeps
    /// today's behaviour exactly. Checked at delivery time (the replay drops
    /// the row instead of delivering it) and by the expiry sweep, so expired
    /// rows cannot sit filling the per-target and per-channel caps either.
    pub sender_expires_at_ms: Option<i64>,
    pub attempts: i64,
    pub last_error: String,
    /// `idle` for a routine message held because the target's session went
    /// cold (`backend::cold_hold`); '' for the others, which wait for the
    /// agent to be there at all.
    pub hold_reason: String,
    /// The WAN verdict a message from another machine was accepted with, as JSON
    /// (`{"verified":true,"instance":{...}}`); '' for a host or LAN message. Restored on replay,
    /// so a held message keeps its tier and its proof (the cross-machine operations spec, §4.5).
    pub wan_json: String,
}

impl HeldJekt {
    /// Held because the session was cold, and delivered once it is warm.
    pub fn is_idle(&self) -> bool {
        self.hold_reason == crate::backend::cold_hold::REASON_IDLE
    }

    /// Held for a digest (`backend::message_digest`): it goes with others, within ten minutes.
    pub fn is_digest(&self) -> bool {
        self.hold_reason == crate::backend::message_digest::REASON_DIGEST
    }

    /// Held by quota mode, and delivered once the agent is active or the mode is off.
    pub fn is_quota(&self) -> bool {
        self.hold_reason == crate::backend::cold_hold::REASON_QUOTA
    }

    /// When the sweep would drop it: the sender's expiry, else its time in the hold, a whole TTL more for one it waits
    /// longer with.
    pub fn deadline_ms(&self) -> i64 {
        let patient = self.is_idle() || self.is_digest() || self.is_quota();
        let held = if patient { self.expires_at_ms.saturating_add(HELD_TTL_MS) } else { self.expires_at_ms };
        self.sender_expires_at_ms.map_or(held, |at| at.min(held))
    }

    /// Given once more, because the turn it reached did nothing with it (`Store::jekt_held_mark_again`).
    pub fn is_again(&self) -> bool {
        serde_json::from_str::<serde_json::Value>(&self.wan_json).is_ok_and(|kept| kept["again"] == true)
    }

    /// The receipt this machine owes the sender of the message, when its envelope asked for one (kept in `wan_json`).
    pub fn owed(&self) -> Option<crate::backend::jekt_receipts::Owed> {
        owed_in(&self.wan_json)
    }

    /// [`Self::owed`], and what is owed to the senders of copies held as this one row.
    pub fn all_owed(&self) -> Vec<crate::backend::jekt_receipts::Owed> {
        all_owed_in(&self.wan_json)
    }
}

/// The receipt owed that a `wan_json` carries (`{"owed":{...}}`).
fn owed_in(wan_json: &str) -> Option<crate::backend::jekt_receipts::Owed> {
    serde_json::from_value(serde_json::from_str::<serde_json::Value>(wan_json).ok()?.get("owed")?.clone()).ok()
}

fn all_owed_in(wan_json: &str) -> Vec<crate::backend::jekt_receipts::Owed> {
    let copies = serde_json::from_str::<serde_json::Value>(wan_json).ok().and_then(|kept| kept.get("also_owed")?.as_array().cloned());
    owed_in(wan_json).into_iter().chain(copies.into_iter().flatten().filter_map(|owed| serde_json::from_value(owed).ok())).collect()
}

/// Whether a row was kept for a sender that is not the person's own (`jekt_start` notes it in `wan_json`).
fn is_unowned(wan_json: &str) -> bool {
    wan_json.contains(r#""unowned":true"#)
}

/// What decides which of a target's held rows go now (`Store::jekt_held_ready_for`).
#[derive(Debug, Clone, Copy)]
pub struct ReplayGate {
    pub now_ms: i64,
    /// The session is warm: rows held for it being cold go.
    pub warm: bool,
    /// Quota mode is off, or a turn is in flight: rows held for quota go.
    pub quota_open: bool,
    /// When the agent last wrote output: a quota row sent before it goes (the agent has been active since).
    pub active_at_ms: i64,
    /// The waiting digest is due, a turn is in flight, or the digest is off: rows held for a digest go, warm or not.
    pub digest_open: bool,
}

/// One agent's held messages, counted by why they are held, with when the oldest was sent. Counts only: no body, no sender.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldSummaryRow {
    pub target_uid: String,
    pub target_agent: String,
    /// The reason stored with the hold (`idle`, `quota`), or empty for the rest: the agent's state names it then.
    pub hold_reason: String,
    pub count: i64,
    pub oldest_sent_at_ms: i64,
}

/// What [`Store::jekt_held_insert`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HoldOutcome {
    /// Stored now.
    Held,
    /// This `request_id` was already held — nothing stored twice.
    AlreadyHeld,
    /// A cap was reached — nothing stored.
    Full,
}

fn verdict_to_sql(v: Option<bool>) -> Option<i64> {
    v.map(i64::from)
}

fn verdict_from_sql(v: Option<i64>) -> Option<bool> {
    v.map(|n| n != 0)
}

/// The claim owner an inbox hands its rows to: the reader's own retry still sees them, the replay
/// does not.
fn inbox_claim(uid: &str) -> String {
    format!("inbox:{uid}")
}

/// The claim on a held copy that the urgent resend `resend` takes the place of.
fn resend_claim(resend: &str) -> String {
    format!("resend:{resend}")
}

fn drop_replaced(conn: &rusqlite::Connection, resend: &str) -> Result<usize, StoreError> {
    Ok(conn.execute("DELETE FROM db_jekt_held WHERE claimed_by = ?1", params![resend_claim(resend)])?)
}

fn claim_queued_locked(conn: &rusqlite::Connection, request_id: &str, target_uid: &str, now_ms: i64) -> Result<bool, StoreError> {
    let changed = conn.execute(
        "UPDATE db_jekt_held SET claimed_at_ms = ?3, claimed_by = 'queued'
          WHERE request_id = ?1 AND target_uid = ?2 AND read_at_ms = 0",
        params![request_id, target_uid, now_ms],
    )?;
    Ok(changed > 0)
}

fn row_to_held(row: &Row) -> rusqlite::Result<HeldJekt> {
    Ok(HeldJekt {
        request_id: row.get("request_id")?,
        target_uid: row.get("target_uid")?,
        target_agent: row.get("target_agent")?,
        source_agent: row.get("source_agent")?,
        audit_source_uid: row.get("audit_source_uid")?,
        message: row.get("message")?,
        priority: row.get("priority")?,
        jekt_tier: row.get("jekt_tier")?,
        delivery_tier: row.get("delivery_tier")?,
        sig_verified: verdict_from_sql(row.get("sig_verified")?),
        reagent_verified: verdict_from_sql(row.get("reagent_verified")?),
        lan_verified: verdict_from_sql(row.get("lan_verified")?),
        channel_verified: verdict_from_sql(row.get("channel_verified")?),
        is_transcript_request: row.get::<_, i64>("is_transcript_request")? != 0,
        transcript_request_escalate_forced: row.get::<_, i64>("transcript_request_escalate_forced")? != 0,
        read_at_ms: row.get("read_at_ms")?,
        claimed_at_ms: row.get("claimed_at_ms")?,
        claimed_by: row.get("claimed_by")?,
        unproven: row.get::<_, i64>("unproven")? != 0,
        files_json: row.get("files_json")?,
        sent_at_ms: row.get("sent_at_ms")?,
        expires_at_ms: row.get("expires_at_ms")?,
        sender_expires_at_ms: row.get("sender_expires_at_ms")?,
        attempts: row.get("attempts")?,
        last_error: row.get("last_error")?,
        hold_reason: row.get("hold_reason")?,
        wan_json: row.get("wan_json")?,
    })
}

/// The bytes a row's file list names.
fn file_bytes(files_json: &str) -> u64 {
    serde_json::from_str::<Vec<agentmux_common::jekt_files::JektFile>>(files_json)
        .map(|files| files.iter().map(|f| f.size).sum())
        .unwrap_or(0)
}

/// Hold `held` on `conn`, which the caller has locked: unless its `request_id` is already held or a cap is reached, decided
/// under that one lock, so two concurrent holds cannot both slip under a cap.
fn insert_locked(conn: &rusqlite::Connection, held: &HeldJekt) -> Result<HoldOutcome, StoreError> {
    let exists: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM db_jekt_held WHERE request_id = ?1",
            params![held.request_id],
            |r| r.get(0),
        )
        .optional()?;
    if exists.is_some() {
        return Ok(HoldOutcome::AlreadyHeld);
    }
    if matches!(held.delivery_tier.as_str(), "lan" | "wan") && !held.files_json.is_empty() {
        let mut stmt = conn.prepare("SELECT files_json FROM db_jekt_held WHERE target_uid = ?1 AND files_json != '' AND delivery_tier IN ('lan', 'wan')")?;
        let kept: u64 = stmt
            .query_map(params![held.target_uid], |r| r.get::<_, String>(0))?
            .filter_map(Result::ok)
            .map(|json| file_bytes(&json))
            .sum();
        if kept.saturating_add(file_bytes(&held.files_json)) > HELD_PEER_FILE_BYTES_PER_TARGET {
            return Ok(HoldOutcome::Full);
        }
    }
    let n = conn.execute(
        "INSERT INTO db_jekt_held
            (request_id, target_uid, target_agent, source_agent, audit_source_uid,
             message, priority, jekt_tier, delivery_tier,
             sig_verified, reagent_verified, lan_verified, channel_verified,
             is_transcript_request, transcript_request_escalate_forced, files_json,
             sent_at_ms, expires_at_ms, sender_expires_at_ms, attempts, last_error, hold_reason, wan_json, unproven,
             read_at_ms, claimed_at_ms, claimed_by)
         SELECT ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?18, ?19, ?20, ?14, ?15, ?23, 0, '', ?21, ?22, ?24, 0, 0, ''
          WHERE (SELECT COUNT(*) FROM db_jekt_held WHERE target_uid = ?2 AND read_at_ms = 0) < ?16
            AND (SELECT COUNT(*) FROM db_jekt_held WHERE read_at_ms = 0) < ?17",
        params![
            held.request_id,
            held.target_uid,
            held.target_agent,
            held.source_agent,
            held.audit_source_uid,
            held.message,
            held.priority,
            held.jekt_tier,
            held.delivery_tier,
            verdict_to_sql(held.sig_verified),
            verdict_to_sql(held.reagent_verified),
            verdict_to_sql(held.lan_verified),
            verdict_to_sql(held.channel_verified),
            held.sent_at_ms,
            held.expires_at_ms,
            HELD_PER_TARGET,
            HELD_PER_CHANNEL,
            i64::from(held.is_transcript_request),
            i64::from(held.transcript_request_escalate_forced),
            held.files_json,
            held.hold_reason,
            held.wan_json,
            held.sender_expires_at_ms,
            i64::from(held.unproven),
        ],
    )?;
    Ok(if n > 0 { HoldOutcome::Held } else { HoldOutcome::Full })
}

/// The request id of a message held for `held.target_uid` that says the same thing from the same sender and has not expired
/// at `now_ms`, on its own expiry or its sender's: an expired row the sweep has not reached yet is no copy to keep the new
/// message out for. Nor is a less proven one: unproven or a stranger's words never stand in for a proven sender's.
fn find_same_locked(conn: &rusqlite::Connection, held: &HeldJekt, now_ms: i64) -> Result<Option<String>, StoreError> {
    Ok(conn
        .query_row(
            "SELECT request_id FROM db_jekt_held
              WHERE target_uid = ?1 AND source_agent = ?2 AND audit_source_uid = ?3
                AND message = ?4 AND files_json = ?5 AND request_id != ?6
                AND attempts = 0 AND hold_reason = '' AND read_at_ms = 0
                AND expires_at_ms > ?7 AND (sender_expires_at_ms IS NULL OR sender_expires_at_ms > ?7)
                AND (unproven = 0 OR ?8) AND (?9 OR wan_json NOT LIKE '%\"unowned\":true%')
              ORDER BY sent_at_ms LIMIT 1",
            params![held.target_uid, held.source_agent, held.audit_source_uid, held.message, held.files_json, held.request_id, now_ms, held.unproven, is_unowned(&held.wan_json)],
            |r| r.get(0),
        )
        .optional()?)
}

/// Most copies' receipts one row carries.
const ALSO_OWED_MAX: usize = 16;

/// `copy` is not held beside the row `first`, which says the same: that row now owes the copy's sender the receipt too. A
/// relayed copy also lengthens it, unless less proven: its sender was told it is kept. A local one is told the row's deadline.
fn merge_copy_locked(conn: &rusqlite::Connection, first: &str, copy: &HeldJekt) -> Result<(), StoreError> {
    let (wan_json, unproven): (String, bool) =
        conn.query_row("SELECT wan_json, unproven FROM db_jekt_held WHERE request_id = ?1", params![first], |r| Ok((r.get(0)?, r.get(1)?)))?;
    if let Some(owed) = copy.owed() {
        let mut kept = serde_json::from_str::<serde_json::Map<String, serde_json::Value>>(&wan_json).unwrap_or_default();
        let list = kept.entry("also_owed").or_insert_with(|| serde_json::json!([]));
        if let Some(list) = list.as_array_mut().filter(|list| list.len() < ALSO_OWED_MAX) {
            list.push(serde_json::json!(owed));
            let kept = serde_json::Value::Object(kept).to_string();
            conn.execute("UPDATE db_jekt_held SET wan_json = ?2 WHERE request_id = ?1", params![first, kept])?;
        }
    }
    let less_proven = (copy.unproven && !unproven) || (is_unowned(&copy.wan_json) && !is_unowned(&wan_json));
    if !less_proven && copy.delivery_tier == "wan" {
        conn.execute(
            "UPDATE db_jekt_held SET expires_at_ms = MAX(expires_at_ms, ?2),
                    sender_expires_at_ms = CASE WHEN sender_expires_at_ms IS NULL OR ?3 IS NULL THEN NULL ELSE MAX(sender_expires_at_ms, ?3) END
              WHERE request_id = ?1",
            params![first, copy.expires_at_ms, copy.sender_expires_at_ms],
        )?;
    }
    Ok(())
}

impl Store {
    /// Unread, unexpired rows noted `unowned` (kept from the cloud for a sender that is not the person's own): for
    /// `target_uid`, and in all.
    pub fn jekt_held_count_unowned(&self, target_uid: &str, now_ms: i64) -> Result<(i64, i64), StoreError> {
        let conn = self.conn().lock().unwrap();
        let sql = r#"SELECT COALESCE(SUM(target_uid = ?1), 0), COUNT(*) FROM db_jekt_held
                      WHERE read_at_ms = 0 AND expires_at_ms > ?2 AND (sender_expires_at_ms IS NULL OR sender_expires_at_ms > ?2)
                        AND wan_json LIKE '%"unowned":true%'"#;
        Ok(conn.query_row(sql, params![target_uid, now_ms], |r| Ok((r.get(0)?, r.get(1)?)))?)
    }

    /// Hold `held`, unless its `request_id` is already held or a cap is
    /// reached — decided under the one connection lock, so two concurrent
    /// holds cannot both slip under a cap.
    pub fn jekt_held_insert(&self, held: &HeldJekt) -> Result<HoldOutcome, StoreError> {
        let conn = self.conn().lock().unwrap();
        let outcome = insert_locked(&conn, held)?;
        // An urgent resend that had to be held is now what is kept of the words.
        if outcome != HoldOutcome::Full {
            drop_replaced(&conn, &held.request_id)?;
        }
        Ok(outcome)
    }

    /// [`Self::jekt_held_insert`], unless a message that says the same thing from the same sender is already held for the target
    /// (see [`Self::jekt_held_find_same`]): then nothing is stored and that one's request id comes back. The look and the insert
    /// are under one lock hold, so two copies arriving together are not both kept.
    pub fn jekt_held_insert_once(&self, held: &HeldJekt, now_ms: i64) -> Result<(HoldOutcome, Option<String>), StoreError> {
        let conn = self.conn().lock().unwrap();
        let (outcome, first) = match find_same_locked(&conn, held, now_ms)? {
            Some(first) => {
                merge_copy_locked(&conn, &first, held)?;
                (HoldOutcome::AlreadyHeld, Some(first))
            }
            None => (insert_locked(&conn, held)?, None),
        };
        if outcome != HoldOutcome::Full {
            drop_replaced(&conn, &held.request_id)?;
        }
        Ok((outcome, first))
    }

    /// The request id of a message already held for `held.target_uid` that says the same thing from the same sender:
    /// the same text and files, and not yet tried. A sender that was told nothing useful sends it again; the
    /// second copy is not held beside the first, or both would be delivered and the work done twice.
    pub fn jekt_held_find_same(&self, held: &HeldJekt, now_ms: i64) -> Result<Option<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        find_same_locked(&conn, held, now_ms)
    }

    /// Delete held messages past their expiry; returns how many. A message
    /// held for a cold session, by quota mode or for a digest is not dropped at its expiry:
    /// the replay delivers it then, so a quiet agent still gets it. It is dropped a
    /// whole TTL later, if its agent never came back to receive it. A message
    /// whose SENDER'S expiry has passed (issue #3894) is dropped whatever its
    /// hold reason: the sender said delivering it past that point is worth less
    /// than dropping it. A message with no sender expiry (NULL) is unaffected.
    ///
    /// A row an agent's queue holds is left: its sender is not told `expired` while the words may still run. The queue
    /// gives it up at its time (`reactive::queued_copy`), and it is dropped then.
    pub fn jekt_held_delete_expired(&self, now_ms: i64) -> Result<usize, StoreError> {
        Ok(self.jekt_held_delete_expired_owed(now_ms)?.0)
    }

    /// [`Self::jekt_held_delete_expired`], and the receipts owed for the unread messages it dropped because their sender's
    /// expiry passed: the sender is told those `expired`. A message dropped for staying held a whole TTL, or one already read,
    /// owes none: the sender never said it was worth less than waiting.
    ///
    /// The last of the three is each unread message dropped, as `(request_id, target_uid, is it a digest's)`, for who
    /// watches its agent.
    pub fn jekt_held_delete_expired_owed(&self, now_ms: i64) -> Result<(usize, Vec<crate::backend::jekt_receipts::Owed>, Vec<(String, String, bool)>), StoreError> {
        let conn = self.conn().lock().unwrap();
        let fresh = now_ms.saturating_sub(CLAIM_TTL_MS);
        let owed = {
            let mut stmt = conn.prepare("SELECT wan_json FROM db_jekt_held WHERE sender_expires_at_ms <= ?1 AND read_at_ms = 0 AND wan_json != '' AND NOT (claimed_by = 'queued' AND claimed_at_ms >= ?2)")?;
            let rows = stmt.query_map(params![now_ms, fresh], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
            rows.iter().flat_map(|json| all_owed_in(json)).collect()
        };
        // A message held for another computer's agent is owed its ending: noted before the row goes, by the same conditions.
        conn.execute_batch(super::jekt_peer_ends::SCHEMA)?;
        conn.execute(
            "INSERT OR IGNORE INTO db_jekt_peer_ends (request_id, from_agent, to_agent, state, at_ms)
             SELECT request_id, lower(source_agent), target_agent, 'expired', ?1 FROM db_jekt_held
              WHERE target_uid LIKE 'peer:%' AND target_uid NOT LIKE 'peer:person|%' AND source_agent <> '' AND (expires_at_ms <= ?1 OR sender_expires_at_ms <= ?1)
                AND (hold_reason NOT IN (?2, ?4, ?5) OR expires_at_ms + ?3 <= ?1 OR sender_expires_at_ms <= ?1)",
            params![now_ms, crate::backend::cold_hold::REASON_IDLE, HELD_TTL_MS, crate::backend::cold_hold::REASON_QUOTA, crate::backend::message_digest::REASON_DIGEST],
        )?;
        let mut stmt = conn.prepare(
            "DELETE FROM db_jekt_held
              WHERE NOT (claimed_by = 'queued' AND claimed_at_ms >= ?6 AND read_at_ms = 0)
                AND ((read_at_ms > 0 AND expires_at_ms <= ?1)
                 OR (hold_reason NOT IN (?2, ?4, ?5) AND expires_at_ms <= ?1)
                 OR expires_at_ms + ?3 <= ?1
                 OR sender_expires_at_ms <= ?1)
              RETURNING request_id, target_uid, read_at_ms, hold_reason",
        )?;
        let gone = stmt
            .query_map(
                params![now_ms, crate::backend::cold_hold::REASON_IDLE, HELD_TTL_MS, crate::backend::cold_hold::REASON_QUOTA, crate::backend::message_digest::REASON_DIGEST, fresh],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, i64>(2)?, r.get::<_, String>(3)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?;
        let dropped = gone.len();
        let unread = gone
            .into_iter()
            .filter(|(_, _, read_at, _)| *read_at == 0)
            .map(|(id, uid, _, reason)| (id, uid, reason == crate::backend::message_digest::REASON_DIGEST))
            .collect();
        Ok((dropped, owed, unread))
    }

    /// The unread messages for agents here that are past a time limit at `now_ms`, for telling who sent them. Which of them
    /// the expiry drops, it says itself.
    pub fn jekt_held_expiring(&self, now_ms: i64) -> Result<Vec<HeldJekt>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT * FROM db_jekt_held
              WHERE read_at_ms = 0 AND target_uid NOT LIKE 'peer:%' AND (expires_at_ms <= ?1 OR sender_expires_at_ms <= ?1)
                AND NOT (claimed_by = 'queued' AND claimed_at_ms >= ?2)",
        )?;
        let rows = stmt.query_map(params![now_ms, now_ms.saturating_sub(CLAIM_TTL_MS)], row_to_held)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Free what the replay or an agent's queue had claimed. For a start of AgentMux only: one server uses a store, so
    /// whoever held these claims has ended.
    pub fn jekt_held_release_earlier_run(&self) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("UPDATE db_jekt_held SET claimed_at_ms = 0, claimed_by = '' WHERE claimed_by IN ('replay', 'queued')", [])?)
    }

    /// How many of `target_uid`'s unread messages wait in a digest, and when the oldest of them was sent.
    pub fn jekt_held_digest_waiting(&self, target_uid: &str) -> Result<Option<(i64, i64)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let (count, oldest): (i64, Option<i64>) = conn.query_row(
            "SELECT COUNT(*), MIN(sent_at_ms) FROM db_jekt_held WHERE target_uid = ?1 AND hold_reason = ?2 AND read_at_ms = 0",
            params![target_uid, crate::backend::message_digest::REASON_DIGEST],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(oldest.map(|oldest| (count, oldest)))
    }

    /// Whether any message of any agent waits in a digest.
    pub fn jekt_held_any_digest(&self) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM db_jekt_held WHERE hold_reason = ?1 AND read_at_ms = 0 LIMIT 1",
                params![crate::backend::message_digest::REASON_DIGEST],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    /// The messages of `source_agent` waiting in a digest for `target_uid`, oldest first, none of them claimed.
    pub fn jekt_held_digest_from(&self, target_uid: &str, source_agent: &str, now_ms: i64) -> Result<Vec<HeldJekt>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT * FROM db_jekt_held
              WHERE target_uid = ?1 AND source_agent = ?2 AND hold_reason = ?3 AND read_at_ms = 0
                AND (claimed_at_ms = 0 OR claimed_at_ms < ?4)
              ORDER BY sent_at_ms ASC, request_id ASC",
        )?;
        let rows = stmt.query_map(
            params![target_uid, source_agent, crate::backend::message_digest::REASON_DIGEST, now_ms.saturating_sub(CLAIM_TTL_MS)],
            row_to_held,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// Every target UID with a held message, the one waiting longest first.
    pub fn jekt_held_targets(&self) -> Result<Vec<String>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT target_uid FROM db_jekt_held WHERE read_at_ms = 0 GROUP BY target_uid ORDER BY MIN(sent_at_ms)",
        )?;
        let rows = stmt.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<Vec<String>, _>>()?)
    }

    /// Every agent's held messages as counts: per target and stored reason, how many and since when the oldest. Reads no
    /// message body. The agent with the oldest message first.
    pub fn jekt_held_summary(&self) -> Result<Vec<HeldSummaryRow>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT target_uid, MAX(target_agent), hold_reason, COUNT(*), MIN(sent_at_ms)
               FROM db_jekt_held WHERE read_at_ms = 0 GROUP BY target_uid, hold_reason ORDER BY MIN(sent_at_ms)",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(HeldSummaryRow {
                target_uid: r.get(0)?,
                target_agent: r.get(1)?,
                hold_reason: r.get(2)?,
                count: r.get(3)?,
                oldest_sent_at_ms: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// One target's held messages, oldest first, at most `limit`.
    pub fn jekt_held_for_target(&self, target_uid: &str, limit: usize) -> Result<Vec<HeldJekt>, StoreError> {
        self.jekt_held_ready(target_uid, limit, true, 0)
    }

    /// One target's held messages that are ready to go, oldest first, at most
    /// `limit`: all of them when `warm`, otherwise (its session is still
    /// cold) only those not held for the cold session, and those that have
    /// waited out their expiry at `now_ms`.
    pub fn jekt_held_ready(&self, target_uid: &str, limit: usize, warm: bool, now_ms: i64) -> Result<Vec<HeldJekt>, StoreError> {
        self.jekt_held_ready_for(target_uid, limit, &ReplayGate { now_ms, warm, quota_open: warm, active_at_ms: 0, digest_open: warm })
    }

    /// [`Self::jekt_held_ready`] with the quota gate: a row held by quota mode goes when
    /// `gate.quota_open`, when the agent wrote output after it was sent, or at its expiry.
    ///
    /// A row held for a digest goes when `gate.digest_open`, warm or not (it has waited as long as its sender was told
    /// it would); while the agent is warm, when its sender has a later message for the agent that does not wait in one
    /// (a sender's messages keep their order); or at its expiry.
    ///
    /// Never a row `Message inbox` marked read (it is kept for its expiry, not replayed), and never one
    /// a replay pass has claimed (it is being delivered now).
    ///
    /// Nor one past its keeping time, which the next sweep drops: the hour, quota and digest holds keep theirs a whole
    /// TTL longer (`jekt_held_delete_expired_owed`).
    pub fn jekt_held_ready_for(&self, target_uid: &str, limit: usize, gate: &ReplayGate) -> Result<Vec<HeldJekt>, StoreError> {
        use crate::backend::cold_hold::{REASON_IDLE, REASON_QUOTA};
        use crate::backend::message_digest::REASON_DIGEST;
        let conn = self.conn().lock().unwrap();
        let stale_claim = gate.now_ms.saturating_sub(CLAIM_TTL_MS);
        let mut stmt = conn.prepare(
            "SELECT * FROM db_jekt_held AS h
              WHERE target_uid = ?1
                AND read_at_ms = 0
                AND (claimed_at_ms = 0 OR claimed_at_ms < ?9)
                AND expires_at_ms + ?12 > ?4
                AND (hold_reason IN (?5, ?6, ?10) OR expires_at_ms > ?4)
                AND (hold_reason NOT IN (?5, ?6, ?10)
                     OR (hold_reason = ?5 AND (?3 OR expires_at_ms <= ?4))
                     OR (hold_reason = ?6 AND (?7 OR sent_at_ms <= ?8 OR expires_at_ms <= ?4))
                     OR (hold_reason = ?10 AND (?11 OR expires_at_ms <= ?4
                         OR (?3 AND EXISTS(
                             SELECT 1 FROM db_jekt_held AS later
                              WHERE later.target_uid = h.target_uid AND later.source_agent = h.source_agent
                                AND later.hold_reason != ?10 AND later.read_at_ms = 0 AND later.sent_at_ms >= h.sent_at_ms)))))
              ORDER BY sent_at_ms ASC, request_id ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(
            params![target_uid, limit as i64, gate.warm, gate.now_ms, REASON_IDLE, REASON_QUOTA, gate.quota_open, gate.active_at_ms, stale_claim, REASON_DIGEST, gate.digest_open, HELD_TTL_MS],
            row_to_held,
        )?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// One target's unread, unexpired messages, oldest first, at most `limit` — what `Message peek`
    /// shows. Reads only: nothing is marked or removed. A row a replay pass is delivering is skipped,
    /// but a row the reader's own inbox claimed is shown again (a retry after a lost answer).
    pub fn jekt_held_unread_for_target(&self, target_uid: &str, limit: usize, now_ms: i64) -> Result<Vec<HeldJekt>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let stale_claim = now_ms.saturating_sub(CLAIM_TTL_MS);
        let own = inbox_claim(target_uid);
        let mut stmt = conn.prepare(
            "SELECT * FROM db_jekt_held
              WHERE target_uid = ?1
                AND read_at_ms = 0
                AND (claimed_at_ms = 0 OR claimed_at_ms < ?4 OR claimed_by = ?5)
                AND expires_at_ms > ?2
                AND (sender_expires_at_ms IS NULL OR sender_expires_at_ms > ?2)
              ORDER BY sent_at_ms ASC, request_id ASC LIMIT ?3",
        )?;
        let rows = stmt.query_map(params![target_uid, now_ms, limit as i64, stale_claim, own], row_to_held)?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    /// [`Self::jekt_held_unread_for_target`] for `Message inbox`: the same rows, claimed for the reader
    /// in the same transaction, so the replay cannot take one between the read and the reader's ack.
    /// A claim older than [`CLAIM_TTL_MS`] is free again; the reader's own retry still sees its rows.
    pub fn jekt_held_claim_unread_for_inbox(&self, target_uid: &str, limit: usize, now_ms: i64) -> Result<Vec<HeldJekt>, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let stale_claim = now_ms.saturating_sub(CLAIM_TTL_MS);
        let own = inbox_claim(target_uid);
        let rows: Vec<HeldJekt> = {
            let mut stmt = tx.prepare(
                "SELECT * FROM db_jekt_held
                  WHERE target_uid = ?1
                    AND read_at_ms = 0
                    AND (claimed_at_ms = 0 OR claimed_at_ms < ?4 OR claimed_by = ?5)
                    AND expires_at_ms > ?2
                    AND (sender_expires_at_ms IS NULL OR sender_expires_at_ms > ?2)
                  ORDER BY sent_at_ms ASC, request_id ASC LIMIT ?3",
            )?;
            let rows = stmt.query_map(params![target_uid, now_ms, limit as i64, stale_claim, own], row_to_held)?;
            rows.collect::<Result<Vec<_>, _>>()?
        };
        for row in &rows {
            tx.execute(
                "UPDATE db_jekt_held SET claimed_at_ms = ?2, claimed_by = ?3 WHERE request_id = ?1 AND read_at_ms = 0",
                params![row.request_id, now_ms, inbox_claim(target_uid)],
            )?;
        }
        tx.commit()?;
        Ok(rows)
    }

    /// One row if it is `target_uid`'s and still unread, so the reader can be denied an ack for a
    /// message it was never handed (withheld, or not its own).
    pub fn jekt_held_unread_get(&self, target_uid: &str, request_id: &str) -> Result<Option<HeldJekt>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let row = conn
            .query_row(
                "SELECT * FROM db_jekt_held WHERE request_id = ?1 AND target_uid = ?2 AND read_at_ms = 0",
                params![request_id, target_uid],
                row_to_held,
            )
            .optional()?;
        Ok(row)
    }

    /// Mark messages read, as `Message inbox` does after it has written its answer: each row must be
    /// `target_uid`'s and still unread. They are kept for their 24 h expiry (read rows are never
    /// replayed) and are no longer returned by `inbox` or `peek`. Idempotent.
    pub fn jekt_held_mark_read(&self, target_uid: &str, request_ids: &[String], now_ms: i64) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut changed = 0;
        for request_id in request_ids {
            changed += conn.execute(
                "UPDATE db_jekt_held SET read_at_ms = ?3, claimed_at_ms = 0, claimed_by = '' WHERE request_id = ?1 AND target_uid = ?2 AND read_at_ms = 0",
                params![request_id, target_uid, now_ms],
            )?;
        }
        Ok(changed)
    }

    /// Claim a row for one replay pass (`true` when this call got it). `inbox`/`peek` skip a claimed
    /// row, and a claim older than [`CLAIM_TTL_MS`] is free again, so a crash cannot strand a message.
    /// A row already marked read, or claimed by an inbox, is never claimed.
    pub fn jekt_held_claim_for_replay(&self, request_id: &str, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        let stale_claim = now_ms.saturating_sub(CLAIM_TTL_MS);
        let changed = conn.execute(
            "UPDATE db_jekt_held SET claimed_at_ms = ?2, claimed_by = 'replay'
              WHERE request_id = ?1 AND read_at_ms = 0 AND (claimed_at_ms = 0 OR claimed_at_ms < ?3)",
            params![request_id, now_ms, stale_claim],
        )?;
        Ok(changed > 0)
    }

    /// Claim the row of a message that waits in its agent's queue, and again while it waits. `false`: there is none.
    pub fn jekt_held_claim_queued(&self, request_id: &str, target_uid: &str, now_ms: i64) -> Result<bool, StoreError> {
        claim_queued_locked(&self.conn().lock().unwrap(), request_id, target_uid, now_ms)
    }

    /// [`Self::jekt_held_insert`] for such a message, claimed in the same step so no replay takes it. `false`: not kept.
    pub fn jekt_held_insert_queued(&self, held: &HeldJekt, now_ms: i64) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        insert_locked(&conn, held)?;
        claim_queued_locked(&conn, &held.request_id, &held.target_uid, now_ms)
    }

    /// From now the message says that it is the same one as before. Noted beside what else is kept with the row; why it
    /// was held, which decides how long it is kept, stays. What can't be read is left as it is.
    pub fn jekt_held_mark_again(&self, request_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut found = conn.prepare("SELECT wan_json FROM db_jekt_held WHERE request_id = ?1")?;
        let Some(kept) = found.query_map(params![request_id], |row| row.get::<_, String>(0))?.next().transpose()? else {
            return Ok(());
        };
        let kept = if kept.is_empty() { "{}" } else { kept.as_str() };
        let Ok(serde_json::Value::Object(mut kept)) = serde_json::from_str(kept) else { return Ok(()) };
        kept.insert("again".to_string(), true.into());
        conn.execute("UPDATE db_jekt_held SET wan_json = ?2 WHERE request_id = ?1", params![request_id, serde_json::Value::Object(kept).to_string()])?;
        Ok(())
    }

    /// Give a claim back (the delivery did not happen), so the row can be replayed or read again.
    pub fn jekt_held_release_claim(&self, request_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_jekt_held SET claimed_at_ms = 0, claimed_by = '' WHERE request_id = ?1", params![request_id])?;
        Ok(())
    }

    /// Set aside the held-for-cold and held-by-quota copies of a message the sender has now sent again to wake the agent
    /// (`urgent`, request id `resend`), so it isn't delivered twice. They are claimed for that resend, which the replay and the
    /// inbox pass over, and removed only once it has landed or is itself held ([`Self::jekt_held_drop_replaced`]): a resend that
    /// is refused leaves them, free again when the claim lapses. Returns how many, and the receipts owed for the unread ones:
    /// their words are delivered by the resend, so their senders are told `delivered`.
    pub fn jekt_held_set_aside_idle_copies(
        &self,
        target_uid: &str,
        source_agent: &str,
        message: &str,
        resend: &str,
        now_ms: i64,
    ) -> Result<(usize, Vec<crate::backend::jekt_receipts::Owed>), StoreError> {
        // A resend with no id could never be seen to land, so it takes nothing's place.
        if resend.is_empty() {
            return Ok((0, Vec::new()));
        }
        use crate::muxbus::delivery_status::notes::without_delayed_prefix;
        let conn = self.conn().lock().unwrap();
        // A relayed message that came in late was held with the relay's "(sent .., delivered ..) " in front of its text,
        // so the copies are those that end in the message and are it once that prefix is off.
        let mut stmt = conn.prepare(
            "SELECT request_id, message, wan_json, read_at_ms FROM db_jekt_held
              WHERE target_uid = ?1 AND source_agent = ?2 AND hold_reason IN (?3, ?4, ?7) AND substr(message, -length(?5)) = ?5
                AND (claimed_at_ms = 0 OR claimed_at_ms < ?6 OR claimed_by LIKE 'resend:%')",
        )?;
        let copies: Vec<(String, String, bool)> = stmt
            .query_map(
                params![target_uid, source_agent, crate::backend::cold_hold::REASON_IDLE, crate::backend::cold_hold::REASON_QUOTA, message, now_ms.saturating_sub(CLAIM_TTL_MS), crate::backend::message_digest::REASON_DIGEST],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, String>(2)?, row.get::<_, i64>(3)?)),
            )?
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .filter(|(_, held, _, _)| held == message || without_delayed_prefix(held) == message)
            .map(|(id, _, wan_json, read_at)| (id, wan_json, read_at == 0))
            .collect();
        for (id, _, _) in &copies {
            conn.execute("UPDATE db_jekt_held SET claimed_at_ms = ?2, claimed_by = ?3 WHERE request_id = ?1", params![id, now_ms, resend_claim(resend)])?;
        }
        let owed = copies.iter().filter(|(_, _, unread)| *unread).flat_map(|(_, json, _)| all_owed_in(json)).collect();
        Ok((copies.len(), owed))
    }

    /// Remove the copies set aside for the resend `resend` ([`Self::jekt_held_set_aside_idle_copies`]): it has landed.
    /// Returns how many.
    pub fn jekt_held_drop_replaced(&self, resend: &str) -> Result<usize, StoreError> {
        let conn = self.conn().lock().unwrap();
        drop_replaced(&conn, resend)
    }

    /// Remove one held message (delivered, or dropped).
    pub fn jekt_held_delete(&self, request_id: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("DELETE FROM db_jekt_held WHERE request_id = ?1", params![request_id])?;
        Ok(())
    }

    /// Remove one held message that is still unread, and say whether this call removed it: a message the inbox marked read since
    /// the caller fetched it was received, and is left to its reader.
    pub fn jekt_held_delete_unread(&self, request_id: &str) -> Result<bool, StoreError> {
        let conn = self.conn().lock().unwrap();
        Ok(conn.execute("DELETE FROM db_jekt_held WHERE request_id = ?1 AND read_at_ms = 0", params![request_id])? > 0)
    }

    /// Notes what the last try of a held message met, counting nothing.
    pub fn jekt_held_note_error(&self, request_id: &str, error: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute("UPDATE db_jekt_held SET last_error = ?2 WHERE request_id = ?1", params![request_id, error])?;
        Ok(())
    }

    /// Keeps a message that will not be sent until its sender can be told so: until `until_ms`, whatever its own deadline
    /// was, with `note` in place of the last error.
    pub fn jekt_held_keep_to_tell(&self, request_id: &str, until_ms: i64, note: &str) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_jekt_held SET expires_at_ms = ?2, sender_expires_at_ms = NULL, last_error = ?3 WHERE request_id = ?1",
            params![request_id, until_ms, note],
        )?;
        Ok(())
    }

    /// A note about a failed try of the message is due, or (`heard`) a watcher has it. A later call never takes it back.
    pub fn jekt_held_mark_failed_note(&self, request_id: &str, heard: bool) -> Result<(), StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_jekt_held SET failed_note = MAX(failed_note, ?2) WHERE request_id = ?1",
            params![request_id, if heard { 2 } else { 1 }],
        )?;
        Ok(())
    }

    /// The held messages for which a note about a failed try was due, each with whether a watcher has it.
    pub fn jekt_held_failed_notes(&self) -> Result<Vec<(String, bool)>, StoreError> {
        let conn = self.conn().lock().unwrap();
        let mut stmt = conn.prepare("SELECT request_id, failed_note FROM db_jekt_held WHERE failed_note > 0")?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? >= 2)))?.collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// Count a failed replay; returns the new attempt count.
    pub fn jekt_held_record_failure(&self, request_id: &str, error: &str) -> Result<i64, StoreError> {
        let conn = self.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_jekt_held SET attempts = attempts + 1, last_error = ?2 WHERE request_id = ?1",
            params![request_id, error],
        )?;
        Ok(conn
            .query_row(
                "SELECT attempts FROM db_jekt_held WHERE request_id = ?1",
                params![request_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0))
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A message given again is marked, and kept as long as what it was held for says.
    #[test]
    fn a_message_given_again_keeps_why_it_was_held() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&HeldJekt { hold_reason: "idle".into(), ..held("r-again", "uid-y", 100) }).unwrap();
        s.jekt_held_mark_again("r-again").unwrap();
        let row = s.jekt_held_unread_get("uid-y", "r-again").unwrap().expect("kept");
        assert!(row.is_again() && row.is_idle(), "{} {}", row.hold_reason, row.wan_json);
    }

    #[test]
    fn an_outside_assistants_row_owes_no_receipt() {
        // The sweeps that read `wan_json` for a receipt owed skip a row an assistant's hold wrote, whatever else is in it.
        assert!(owed_in(r#"{"assistant":{"service":"assistant-claude-ab12","kind":"info"}}"#).is_none());
        assert!(owed_in("").is_none());
    }

    pub(crate) fn held(id: &str, target: &str, sent_at_ms: i64) -> HeldJekt {
        HeldJekt {
            request_id: id.into(),
            target_uid: target.into(),
            target_agent: "agenty".into(),
            source_agent: "sender".into(),
            audit_source_uid: "uid-sender".into(),
            message: "hello".into(),
            priority: "normal".into(),
            jekt_tier: String::new(),
            delivery_tier: "host".into(),
            sig_verified: Some(false),
            reagent_verified: None,
            lan_verified: None,
            channel_verified: Some(true),
            is_transcript_request: true,
            transcript_request_escalate_forced: true,
            read_at_ms: 0,
            claimed_at_ms: 0,
            claimed_by: String::new(),
            unproven: false,
            files_json: String::new(),
            sent_at_ms,
            expires_at_ms: sent_at_ms + HELD_TTL_MS,
            sender_expires_at_ms: None,
            attempts: 0,
            last_error: String::new(),
            hold_reason: String::new(),
            wan_json: String::new(),
        }
    }

    fn peer_with_files(id: &str, tier: &str, bytes: u64) -> HeldJekt {
        let files = vec![agentmux_common::jekt_files::JektFile { sha256: "ab".repeat(32), name: "a.bin".into(), size: bytes }];
        HeldJekt { delivery_tier: tier.into(), files_json: serde_json::to_string(&files).unwrap(), ..held(id, "uid-y", 1) }
    }

    /// What a verified peer can park in the attachment store for one agent is bounded; a local sender's
    /// files (already in the store, by hash) are not counted.
    #[test]
    fn a_peers_held_files_are_capped_per_agent() {
        const MIB: u64 = 1024 * 1024;
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.jekt_held_insert(&peer_with_files("p1", "lan", 100 * MIB)).unwrap(), HoldOutcome::Held);
        assert_eq!(s.jekt_held_insert(&peer_with_files("p2", "wan", 200 * MIB)).unwrap(), HoldOutcome::Held);
        assert_eq!(s.jekt_held_insert(&peer_with_files("p3", "lan", 212 * MIB)).unwrap(), HoldOutcome::Held, "512 MiB is the cap, met exactly");
        assert_eq!(s.jekt_held_insert(&peer_with_files("p4", "lan", MIB)).unwrap(), HoldOutcome::Full);
        assert_eq!(s.jekt_held_insert(&peer_with_files("p3", "lan", 212 * MIB)).unwrap(), HoldOutcome::AlreadyHeld);
        assert_eq!(s.jekt_held_insert(&peer_with_files("h1", "host", 200 * MIB)).unwrap(), HoldOutcome::Held, "host-tier files are the sender's own");
        assert_eq!(s.jekt_held_insert(&HeldJekt { delivery_tier: "lan".into(), ..held("t1", "uid-y", 1) }).unwrap(), HoldOutcome::Held, "no files, no weight");
        s.jekt_held_delete("p1").unwrap();
        assert_eq!(s.jekt_held_insert(&peer_with_files("p4", "lan", MIB)).unwrap(), HoldOutcome::Held, "room again once one is delivered");
    }

    #[test]
    fn the_same_text_from_the_same_sender_is_found_while_it_is_held() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&held("r1", "uid-y", 100)).unwrap();
        assert_eq!(s.jekt_held_find_same(&held("r2", "uid-y", 200), 1_000).unwrap().as_deref(), Some("r1"));
        assert_eq!(s.jekt_held_find_same(&held("r1", "uid-y", 100), 1_000).unwrap(), None, "a row is not its own duplicate");
        assert_eq!(s.jekt_held_find_same(&held("r3", "uid-other", 200), 1_000).unwrap(), None, "another target is another message");
        assert_eq!(s.jekt_held_find_same(&HeldJekt { message: "different".into(), ..held("r4", "uid-y", 200) }, 1_000).unwrap(), None);
        assert_eq!(s.jekt_held_find_same(&HeldJekt { source_agent: "someone".into(), ..held("r5", "uid-y", 200) }, 1_000).unwrap(), None);
        s.jekt_held_record_failure("r1", "boom").unwrap();
        assert_eq!(s.jekt_held_find_same(&held("r2", "uid-y", 200), 1_000).unwrap(), None, "a row already tried is not what a resend repeats");
        s.jekt_held_delete("r1").unwrap();
        assert_eq!(s.jekt_held_find_same(&held("r2", "uid-y", 200), 1_000).unwrap(), None, "once delivered, the same text is new again");
        s.jekt_held_insert(&HeldJekt { hold_reason: "idle".into(), ..held("r6", "uid-y", 100) }).unwrap();
        assert_eq!(s.jekt_held_find_same(&held("r7", "uid-y", 200), 1_000).unwrap(), None, "a cold hold is another kind of wait");
    }

    /// The look for a copy and the insert are one step: copies arriving together are not all kept.
    #[test]
    fn copies_arriving_at_once_are_held_once() {
        let s = std::sync::Arc::new(Store::open_in_memory().unwrap());
        let outcomes: Vec<(HoldOutcome, Option<String>)> = (0..8)
            .map(|i| {
                let s = s.clone();
                std::thread::spawn(move || s.jekt_held_insert_once(&held(&format!("r{i}"), "uid-y", 100 + i), 1_000).unwrap())
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|t| t.join().unwrap())
            .collect();
        assert_eq!(outcomes.iter().filter(|(o, _)| *o == HoldOutcome::Held).count(), 1, "{outcomes:?}");
        let kept = s.jekt_held_for_target("uid-y", 20).unwrap();
        assert_eq!(kept.len(), 1, "one row");
        assert!(outcomes.iter().filter(|(o, _)| *o == HoldOutcome::AlreadyHeld).all(|(_, first)| first.as_deref() == Some(kept[0].request_id.as_str())), "the others are told which one stands: {outcomes:?}");
    }

    /// A row past its expiry that the sweep has not reached is not a copy: a fresh resend is held, not dropped for it.
    #[test]
    fn an_expired_row_is_not_matched_as_the_same_message() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&HeldJekt { expires_at_ms: 500, ..held("old", "uid-y", 100) }).unwrap();
        assert_eq!(s.jekt_held_find_same(&held("new", "uid-y", 900), 400).unwrap().as_deref(), Some("old"), "before its expiry it is a copy");
        assert_eq!(s.jekt_held_find_same(&held("new", "uid-y", 900), 1_000).unwrap(), None, "past its own expiry it is not");
        let (outcome, first) = s.jekt_held_insert_once(&held("new", "uid-y", 900), 1_000).unwrap();
        assert_eq!((outcome, first), (HoldOutcome::Held, None), "the resend is held");
        s.jekt_held_delete("new").unwrap();
        s.jekt_held_delete("old").unwrap();
        s.jekt_held_insert(&HeldJekt { sender_expires_at_ms: Some(600), ..held("old2", "uid-y", 100) }).unwrap();
        assert_eq!(s.jekt_held_find_same(&held("new2", "uid-y", 900), 1_000).unwrap(), None, "nor past the sender's expiry");
        assert_eq!(s.jekt_held_find_same(&held("new2", "uid-y", 900), 500).unwrap().as_deref(), Some("old2"));
    }

    #[test]
    fn a_proven_sender_is_not_dropped_for_a_strangers_copy_of_the_words() {
        let s = Store::open_in_memory().unwrap();
        let stranger = |id: &str| HeldJekt { wan_json: r#"{"unowned":true}"#.into(), ..held(id, "uid-y", 100) };
        s.jekt_held_insert_once(&stranger("theirs"), 1_000).unwrap();
        let (outcome, first) = s.jekt_held_insert_once(&held("own", "uid-y", 200), 1_000).unwrap();
        assert_eq!((outcome, first), (HoldOutcome::Held, None), "the person's own is kept");
        let (outcome, first) = s.jekt_held_insert_once(&stranger("again"), 1_000).unwrap();
        assert_eq!(outcome, HoldOutcome::AlreadyHeld, "the other way round is a copy: {first:?}");
    }

    #[test]
    fn a_copy_leaves_its_receipt_and_its_longer_expiry_with_the_row_that_stands() {
        let s = Store::open_in_memory().unwrap();
        let copy = |id: &str, msg: &str, expires: i64| HeldJekt {
            wan_json: format!(r#"{{"owed":{{"msg":"{msg}","env":"e","from":"a","to":"b"}}}}"#),
            sender_expires_at_ms: Some(expires),
            delivery_tier: "wan".into(),
            ..held(id, "uid-y", 100)
        };
        s.jekt_held_insert_once(&copy("first", "m1", 2_000), 1_000).unwrap();
        assert_eq!(s.jekt_held_insert_once(&copy("second", "m2", 5_000), 1_000).unwrap().0, HoldOutcome::AlreadyHeld);
        let kept = s.jekt_held_for_target("uid-y", 20).unwrap();
        assert_eq!(kept[0].all_owed().iter().map(|o| o.msg.as_str()).collect::<Vec<_>>(), ["m1", "m2"]);
        assert_eq!(kept[0].sender_expires_at_ms, Some(5_000));
        let local = HeldJekt { delivery_tier: "host".into(), ..copy("third", "m3", 9_000) };
        assert_eq!(s.jekt_held_insert_once(&local, 1_000).unwrap().0, HoldOutcome::AlreadyHeld);
        assert_eq!(s.jekt_held_for_target("uid-y", 20).unwrap()[0].sender_expires_at_ms, Some(5_000), "a local copy lengthens nothing");
    }

    #[test]
    fn holds_once_round_trips_verdicts_and_orders_oldest_first() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.jekt_held_insert(&held("r2", "uid-y", 200)).unwrap(), HoldOutcome::Held);
        assert_eq!(s.jekt_held_insert(&held("r1", "uid-y", 100)).unwrap(), HoldOutcome::Held);
        assert_eq!(s.jekt_held_insert(&held("r1", "uid-y", 100)).unwrap(), HoldOutcome::AlreadyHeld);
        let rows = s.jekt_held_for_target("uid-y", 10).unwrap();
        assert_eq!(rows.iter().map(|r| r.request_id.as_str()).collect::<Vec<_>>(), ["r1", "r2"]);
        assert_eq!(rows[0].sig_verified, Some(false), "a failed verdict survives");
        assert_eq!(rows[0].channel_verified, Some(true));
        assert_eq!(rows[0].reagent_verified, None);
        assert!(rows[0].is_transcript_request && rows[0].transcript_request_escalate_forced);
        assert_eq!(s.jekt_held_targets().unwrap(), ["uid-y"]);
    }

    /// Deleting the target agent purges what is held for it, through both
    /// deletion paths (Codex P1 on #3632); another agent's held rows stay.
    #[test]
    fn deleting_the_target_purges_its_held_messages() {
        use crate::backend::storage::agents::test_agent_def;
        for via_instance_delete in [false, true] {
            let s = Store::open_in_memory().unwrap();
            for id in ["uid-y", "uid-z"] {
                let mut def = test_agent_def(id, id, "claude", "agent", 1, "");
                s.agent_def_insert(&mut def).unwrap();
            }
            s.jekt_held_insert(&held("for-y", "uid-y", 1)).unwrap();
            s.jekt_held_insert(&held("for-z", "uid-z", 1)).unwrap();
            let deleted = if via_instance_delete {
                s.instance_delete("uid-y").unwrap()
            } else {
                s.agent_def_delete("uid-y").unwrap()
            };
            assert!(deleted);
            assert!(s.jekt_held_for_target("uid-y", 10).unwrap().is_empty(), "instance_delete={via_instance_delete}");
            assert_eq!(s.jekt_held_for_target("uid-z", 10).unwrap().len(), 1);
        }
    }

    #[test]
    fn caps_refuse_rather_than_overflow() {
        let s = Store::open_in_memory().unwrap();
        for i in 0..HELD_PER_TARGET {
            assert_eq!(s.jekt_held_insert(&held(&format!("r{i}"), "uid-y", i)).unwrap(), HoldOutcome::Held);
        }
        assert_eq!(s.jekt_held_insert(&held("one-more", "uid-y", 999)).unwrap(), HoldOutcome::Full);
        assert_eq!(s.jekt_held_insert(&held("other-target", "uid-z", 999)).unwrap(), HoldOutcome::Held);
    }

    #[test]
    fn expiry_failure_count_and_delete() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&held("old", "uid-y", 0)).unwrap();
        s.jekt_held_insert(&held("new", "uid-y", HELD_TTL_MS)).unwrap();
        assert_eq!(s.jekt_held_delete_expired(HELD_TTL_MS).unwrap(), 1);
        assert_eq!(s.jekt_held_record_failure("new", "boom").unwrap(), 1);
        assert_eq!(s.jekt_held_record_failure("new", "boom").unwrap(), 2);
        assert_eq!(s.jekt_held_for_target("uid-y", 10).unwrap()[0].last_error, "boom");
        s.jekt_held_delete("new").unwrap();
        assert!(s.jekt_held_targets().unwrap().is_empty());
    }
}

#[cfg(test)]
mod idle_tests {
    use super::tests::held;
    use super::*;
    use crate::backend::cold_hold::REASON_IDLE;

    fn idle(id: &str, target: &str, sent_at_ms: i64) -> HeldJekt {
        HeldJekt { hold_reason: REASON_IDLE.into(), ..held(id, target, sent_at_ms) }
    }

    #[test]
    fn the_summary_counts_by_agent_and_reason_and_names_the_oldest() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&held("a1", "uid-y", 300)).unwrap();
        s.jekt_held_insert(&held("a2", "uid-y", 200)).unwrap();
        s.jekt_held_insert(&idle("i1", "uid-y", 500)).unwrap();
        s.jekt_held_insert(&held("b1", "uid-z", 100)).unwrap();
        let rows = s.jekt_held_summary().unwrap();
        let key = |r: &HeldSummaryRow| (r.target_uid.clone(), r.hold_reason.clone(), r.count, r.oldest_sent_at_ms);
        assert_eq!(
            rows.iter().map(key).collect::<Vec<_>>(),
            vec![
                ("uid-z".into(), String::new(), 1, 100),
                ("uid-y".into(), String::new(), 2, 200),
                ("uid-y".into(), REASON_IDLE.into(), 1, 500),
            ]
        );
        s.jekt_held_delete("b1").unwrap();
        assert_eq!(s.jekt_held_summary().unwrap().len(), 2);
    }

    #[test]
    fn a_cold_hold_waits_for_a_warm_session_but_the_others_do_not() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&idle("i1", "uid-y", 100)).unwrap();
        s.jekt_held_insert(&held("a1", "uid-y", 200)).unwrap();
        let ids = |warm: bool, now: i64| {
            s.jekt_held_ready("uid-y", 10, warm, now).unwrap().into_iter().map(|r| r.request_id).collect::<Vec<_>>()
        };
        assert_eq!(ids(true, 1000), ["i1", "a1"], "warm: everything, oldest first");
        assert_eq!(ids(false, 1000), ["a1"], "cold: only what was not held for the cold session");
        assert_eq!(ids(false, HELD_TTL_MS + 100), ["i1", "a1"], "waited out its 24 h: delivered anyway");
        let round_trip = s.jekt_held_for_target("uid-y", 10).unwrap();
        assert!(round_trip[0].is_idle() && !round_trip[1].is_idle());
    }

    #[test]
    fn a_cold_hold_is_delivered_at_its_expiry_not_dropped_until_a_ttl_later() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&idle("i1", "uid-y", 0)).unwrap();
        s.jekt_held_insert(&held("a1", "uid-y", 0)).unwrap();
        assert_eq!(s.jekt_held_delete_expired(HELD_TTL_MS).unwrap(), 1, "only the other kind");
        assert_eq!(s.jekt_held_for_target("uid-y", 10).unwrap()[0].request_id, "i1");
        assert_eq!(s.jekt_held_delete_expired(2 * HELD_TTL_MS).unwrap(), 1, "dropped a whole TTL later");
        assert!(s.jekt_held_targets().unwrap().is_empty());
    }

    fn quota(id: &str, target: &str, sent_at_ms: i64) -> HeldJekt {
        HeldJekt { hold_reason: crate::backend::cold_hold::REASON_QUOTA.into(), ..held(id, target, sent_at_ms) }
    }

    fn gate(quota_open: bool, active_at_ms: i64, now_ms: i64) -> ReplayGate {
        ReplayGate { now_ms, warm: false, quota_open, active_at_ms, digest_open: false }
    }

    fn digest(id: &str, source: &str, sent_at_ms: i64) -> HeldJekt {
        HeldJekt { hold_reason: crate::backend::message_digest::REASON_DIGEST.into(), source_agent: source.into(), ..held(id, "uid-y", sent_at_ms) }
    }

    fn open_to(s: &Store, warm: bool, digest_open: bool, now_ms: i64) -> Vec<String> {
        let g = ReplayGate { now_ms, warm, quota_open: false, active_at_ms: 0, digest_open };
        s.jekt_held_ready_for("uid-y", 20, &g).unwrap().into_iter().map(|r| r.request_id).collect()
    }

    #[test]
    fn a_digest_row_goes_when_the_digest_is_open_even_if_the_session_has_gone_cold() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&digest("d1", "qa", 100)).unwrap();
        s.jekt_held_insert(&digest("d2", "ops", 200)).unwrap();
        assert!(open_to(&s, true, false, 1_000).is_empty());
        assert_eq!(open_to(&s, false, true, 1_000), ["d1", "d2"], "due: its senders were told when it goes");
        assert_eq!(open_to(&s, true, true, 1_000), ["d1", "d2"], "oldest first");
        assert_eq!(open_to(&s, false, false, HELD_TTL_MS + 200), ["d1", "d2"], "waited out its 24 h: delivered anyway");
        assert_eq!(s.jekt_held_digest_waiting("uid-y").unwrap(), Some((2, 100)));
        assert!(s.jekt_held_any_digest().unwrap());
        assert!(s.jekt_held_for_target("uid-y", 10).unwrap()[0].is_digest());
    }

    /// An old "ready" must not land behind the same sender's correction.
    #[test]
    fn a_senders_later_message_takes_its_waiting_ones_along_and_no_one_elses() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&digest("d1", "qa", 100)).unwrap();
        s.jekt_held_insert(&digest("d2", "ops", 150)).unwrap();
        s.jekt_held_insert(&HeldJekt { source_agent: "qa".into(), ..held("later", "uid-y", 200) }).unwrap();
        assert_eq!(open_to(&s, true, false, 1_000), ["d1", "later"]);
        let from = s.jekt_held_digest_from("uid-y", "qa", 1_000).unwrap();
        assert_eq!(from.iter().map(|r| r.request_id.as_str()).collect::<Vec<_>>(), ["d1"]);
    }

    #[test]
    fn a_digest_row_outlives_our_own_holding_limit_but_never_its_senders_expiry() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&digest("d1", "qa", 0)).unwrap();
        s.jekt_held_insert(&HeldJekt { sender_expires_at_ms: Some(5_000), ..digest("d2", "qa", 0) }).unwrap();
        assert_eq!(s.jekt_held_delete_expired(4_999).unwrap(), 0);
        assert_eq!(s.jekt_held_delete_expired(5_000).unwrap(), 1, "the sender's expiry");
        assert_eq!(s.jekt_held_delete_expired(HELD_TTL_MS).unwrap(), 0, "our limit does not drop it unsent");
        assert_eq!(s.jekt_held_delete_expired(2 * HELD_TTL_MS).unwrap(), 1, "a whole TTL later");
        assert!(!s.jekt_held_any_digest().unwrap());
    }

    #[test]
    fn an_urgent_resend_takes_the_place_of_a_waiting_copy() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&digest("d1", "qa", 100)).unwrap();
        let words = s.jekt_held_for_target("uid-y", 10).unwrap().remove(0).message;
        assert_eq!(replaced(&s, "uid-y", "qa", &words), 1);
        assert!(s.jekt_held_for_target("uid-y", 10).unwrap().is_empty());
    }

    #[test]
    fn a_quota_hold_goes_when_the_mode_is_off_a_turn_is_in_flight_or_the_agent_wrote_since() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&quota("q1", "uid-y", 100)).unwrap();
        s.jekt_held_insert(&held("a1", "uid-y", 200)).unwrap();
        let ids = |g: ReplayGate| s.jekt_held_ready_for("uid-y", 10, &g).unwrap().into_iter().map(|r| r.request_id).collect::<Vec<_>>();
        assert_eq!(ids(gate(false, 0, 1000)), ["a1"], "tight, quiet: only the other kind goes");
        assert_eq!(ids(gate(false, 99, 1000)), ["a1"], "it last wrote before the message was sent");
        assert_eq!(ids(gate(false, 100, 1000)), ["q1", "a1"], "it wrote since: the next time it is active");
        assert_eq!(ids(gate(true, 0, 1000)), ["q1", "a1"], "mode off, or a turn in flight");
        assert_eq!(ids(gate(false, 0, HELD_TTL_MS + 100)), ["q1", "a1"], "waited out its 24 h: delivered anyway");
        assert!(s.jekt_held_for_target("uid-y", 10).unwrap()[0].is_quota());
    }

    #[test]
    fn a_quota_hold_is_delivered_at_its_expiry_not_dropped_until_a_ttl_later() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&quota("q1", "uid-y", 0)).unwrap();
        s.jekt_held_insert(&held("a1", "uid-y", 0)).unwrap();
        assert_eq!(s.jekt_held_delete_expired(HELD_TTL_MS).unwrap(), 1, "only the other kind");
        assert_eq!(s.jekt_held_for_target("uid-y", 10).unwrap()[0].request_id, "q1");
        assert_eq!(s.jekt_held_delete_expired(2 * HELD_TTL_MS).unwrap(), 1, "dropped a whole TTL later");
    }

    /// Issue #3894: the sender's own expiry is honoured whatever the hold
    /// reason — a cold or quota hold that is normally delivered at its 24 h
    /// expiry is dropped the moment the sender's deadline passes instead of
    /// delivered stale. A row with no sender expiry (None) is unaffected.
    #[test]
    fn a_senders_expiry_drops_a_cold_or_quota_hold_at_its_own_deadline() {
        let s = Store::open_in_memory().unwrap();
        let with_expiry = |mut row: HeldJekt| {
            row.sender_expires_at_ms = Some(1_000);
            row
        };
        s.jekt_held_insert(&with_expiry(idle("i1", "uid-y", 0))).unwrap();
        s.jekt_held_insert(&with_expiry(quota("q1", "uid-y", 0))).unwrap();
        s.jekt_held_insert(&with_expiry(held("a1", "uid-y", 0))).unwrap();
        assert_eq!(s.jekt_held_delete_expired(999).unwrap(), 0, "not yet");
        assert_eq!(s.jekt_held_delete_expired(1_000).unwrap(), 3, "whatever the hold reason");
        assert!(s.jekt_held_for_target("uid-y", 10).unwrap().is_empty());
    }

    /// The copies an urgent resend replaces, gone as they are once it has landed.
    fn replaced(s: &Store, target_uid: &str, source_agent: &str, message: &str) -> usize {
        let (n, _) = s.jekt_held_set_aside_idle_copies(target_uid, source_agent, message, "resend-test", 1_000).unwrap();
        assert_eq!(s.jekt_held_drop_replaced("resend-test").unwrap(), n);
        n
    }

    #[test]
    fn a_resend_that_is_itself_held_takes_the_place_of_the_copies_it_replaces() {
        use crate::backend::cold_hold::REASON_IDLE;
        let s = Store::open_in_memory().unwrap();
        let mut copy = held("copy", "uid-y", 0);
        copy.hold_reason = REASON_IDLE.into();
        s.jekt_held_insert(&copy).unwrap();
        assert_eq!(s.jekt_held_set_aside_idle_copies("uid-y", "sender", "hello", "resend-held", 1_000).unwrap().0, 1);
        // Its agent had no controller, or was signed out: the resend is kept, and only it.
        assert_eq!(s.jekt_held_insert(&held("resend-held", "uid-y", 5)).unwrap(), HoldOutcome::Held);
        assert!(s.jekt_held_unread_get("uid-y", "copy").unwrap().is_none(), "both would be delivered");
        assert!(s.jekt_held_unread_get("uid-y", "resend-held").unwrap().is_some());
        // A resend with no id could never be seen to land: it sets nothing aside.
        s.jekt_held_insert(&copy).unwrap();
        assert_eq!(s.jekt_held_set_aside_idle_copies("uid-y", "sender", "hello", "", 1_000).unwrap(), (0, vec![]));
    }

    #[test]
    fn an_urgent_resend_hands_back_the_receipt_owed_for_each_unread_held_copy_it_replaces() {
        use crate::backend::cold_hold::REASON_IDLE;
        let s = Store::open_in_memory().unwrap();
        let owed = |msg: &str| crate::backend::jekt_receipts::Owed { msg: msg.into(), env: "hash".into(), from: "lazo".into(), to: "sender".into(), ..Default::default() };
        let copy = |id: &str, json: String| {
            let mut row = held(id, "uid-y", 0);
            row.hold_reason = REASON_IDLE.into();
            row.wan_json = json;
            row
        };
        s.jekt_held_insert(&copy("copy-owing", serde_json::json!({ "owed": owed("m-copy") }).to_string())).unwrap();
        s.jekt_held_insert(&copy("copy-asked-nothing", String::new())).unwrap();
        let (n, told) = s.jekt_held_set_aside_idle_copies("uid-y", "sender", "hello", "resend-owed", 1_000).unwrap();
        assert_eq!((n, told), (2, vec![owed("m-copy")]));
        assert_eq!(s.jekt_held_drop_replaced("resend-owed").unwrap(), 2);
        assert_eq!(s.jekt_held_set_aside_idle_copies("uid-y", "sender", "hello", "resend-again", 1_000).unwrap(), (0, vec![]), "gone once it landed");
    }

    #[test]
    fn only_the_call_that_removes_an_unread_message_removes_it() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&held("unread", "uid-y", 0)).unwrap();
        s.jekt_held_insert(&held("read", "uid-y", 0)).unwrap();
        s.jekt_held_mark_read("uid-y", &["read".to_string()], 5).unwrap();
        assert!(!s.jekt_held_delete_unread("read").unwrap(), "received through the inbox: not this call's to remove");
        assert!(s.jekt_held_delete_unread("unread").unwrap());
        assert!(!s.jekt_held_delete_unread("unread").unwrap(), "only once");
    }

    #[test]
    fn the_sweep_hands_back_the_receipt_owed_for_a_message_its_senders_expiry_dropped_and_for_no_other() {
        let s = Store::open_in_memory().unwrap();
        let owed = |msg: &str| crate::backend::jekt_receipts::Owed { msg: msg.into(), env: "hash".into(), from: "lazo".into(), to: "beeb".into(), ..Default::default() };
        let wan_json = |msg: &str| serde_json::json!({ "verified": true, "owed": owed(msg) }).to_string();
        let row = |id: &str, expires: Option<i64>, json: String| {
            let mut row = held(id, "uid-y", 0);
            row.sender_expires_at_ms = expires;
            row.wan_json = json;
            row
        };
        s.jekt_held_insert(&row("sender-expired", Some(1_000), wan_json("m-expired"))).unwrap();
        s.jekt_held_insert(&row("later", Some(5_000), wan_json("m-later"))).unwrap();
        s.jekt_held_insert(&row("no-expiry", None, wan_json("m-none"))).unwrap();
        s.jekt_held_insert(&row("asked-nothing", Some(1_000), String::new())).unwrap();
        s.jekt_held_insert(&row("verdict-only", Some(1_000), "{\"verified\":true}".into())).unwrap();
        let (dropped, told, mut unread) = s.jekt_held_delete_expired_owed(1_000).unwrap();
        assert_eq!(dropped, 3, "the three the sender's expiry passed for");
        assert_eq!(told, vec![owed("m-expired")], "owed for the one that asked for a receipt");
        unread.sort();
        assert_eq!(unread, ["asked-nothing", "sender-expired", "verdict-only"].map(|id| (id.to_string(), "uid-y".to_string(), false)), "each unread one dropped");
        assert_eq!(s.jekt_held_delete_expired_owed(1_000).unwrap(), (0, vec![], vec![]), "told once");
        assert_eq!(s.jekt_held_for_target("uid-y", 10).unwrap().len(), 2);
        // One the agent already read through the inbox was delivered, and is not told expired.
        s.jekt_held_insert(&row("read", Some(2_000), wan_json("m-read"))).unwrap();
        s.jekt_held_mark_read("uid-y", &["read".to_string()], 1_500).unwrap();
        let (dropped, told, unread) = s.jekt_held_delete_expired_owed(2_000).unwrap();
        assert_eq!((dropped, told, unread), (1, vec![], vec![]), "read, so neither owed nor named");
        let mut digest = row("digest", Some(3_000), String::new());
        digest.hold_reason = crate::backend::message_digest::REASON_DIGEST.to_string();
        s.jekt_held_insert(&digest).unwrap();
        assert_eq!(s.jekt_held_delete_expired_owed(3_000).unwrap().2, [("digest".to_string(), "uid-y".to_string(), true)], "named as a digest's");
    }

    #[test]
    fn a_resend_removes_a_quota_copy_as_well_as_a_cold_one() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&quota("q1", "uid-y", 100)).unwrap();
        s.jekt_held_insert(&idle("i1", "uid-y", 150)).unwrap();
        s.jekt_held_insert(&held("a1", "uid-y", 200)).unwrap();
        assert_eq!(replaced(&s, "uid-y", "sender", "hello"), 2);
        assert_eq!(s.jekt_held_for_target("uid-y", 10).unwrap()[0].request_id, "a1");
    }

    #[test]
    fn a_resend_removes_the_copy_held_with_the_relays_lateness_prefix() {
        let s = Store::open_in_memory().unwrap();
        let late = |id: &str, text: &str| HeldJekt { message: text.into(), ..idle(id, "uid-y", 100) };
        s.jekt_held_insert(&late("late", "(sent 09:01, delivered 09:14) hello")).unwrap();
        s.jekt_held_insert(&late("other", "(sent 09:01, delivered 09:14) hello there")).unwrap();
        s.jekt_held_insert(&late("not-ours", "(sent by hand, delivered later) hello")).unwrap();
        assert_eq!(replaced(&s, "uid-y", "sender", "hello"), 1);
        let mut left: Vec<String> = s.jekt_held_for_target("uid-y", 10).unwrap().into_iter().map(|r| r.request_id).collect();
        left.sort();
        assert_eq!(left, ["not-ours", "other"], "a longer message and a prefix that is not the relay's stay");
    }

    #[test]
    fn identical_cold_copies_from_one_sender_are_removed_by_a_resend() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&idle("i1", "uid-y", 100)).unwrap();
        s.jekt_held_insert(&held("a1", "uid-y", 200)).unwrap();
        assert_eq!(replaced(&s, "uid-y", "sender", "hello"), 1);
        assert_eq!(replaced(&s, "uid-y", "sender", "hello"), 0);
        assert_eq!(s.jekt_held_for_target("uid-y", 10).unwrap()[0].request_id, "a1", "a not-running hold is left alone");
    }

    /// `inbox` and `peek` read the same unread rows; marking read keeps the message for its expiry,
    /// out of both calls and out of the replay. Only the target's own, unexpired rows.
    #[test]
    fn marking_read_keeps_the_message_for_its_expiry_and_out_of_the_replay() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&held("old", "uid-y", 100)).unwrap();
        s.jekt_held_insert(&held("new", "uid-y", 300)).unwrap();
        s.jekt_held_insert(&held("other", "uid-z", 200)).unwrap();
        s.jekt_held_insert(&HeldJekt { expires_at_ms: 50, ..held("expired", "uid-y", 40) }).unwrap();

        let peeked = s.jekt_held_unread_for_target("uid-y", 10, 1_000).unwrap();
        assert_eq!(peeked.iter().map(|r| r.request_id.as_str()).collect::<Vec<_>>(), ["old", "new"], "oldest first, only this target, not the expired one");
        assert_eq!(s.jekt_held_unread_for_target("uid-y", 10, 1_000).unwrap().len(), 2, "peek marked nothing read");

        assert_eq!(s.jekt_held_mark_read("uid-y", &["old".to_string()], 1_000).unwrap(), 1);
        assert_eq!(s.jekt_held_mark_read("uid-y", &["old".to_string()], 1_001).unwrap(), 0, "idempotent");
        let left = s.jekt_held_unread_for_target("uid-y", 10, 1_000).unwrap();
        assert_eq!(left.iter().map(|r| r.request_id.as_str()).collect::<Vec<_>>(), ["new"], "a read one is out of the inbox");
        let gate = ReplayGate { now_ms: 1_000, warm: true, quota_open: true, active_at_ms: 0, digest_open: true };
        assert!(s.jekt_held_ready_for("uid-y", 10, &gate).unwrap().iter().all(|r| r.request_id != "old"), "and never replayed");

        // A read row is kept in the table until its 24 h expiry, then dropped (an idle/quota row that
        // was never read waits a whole TTL longer; a read one does not).
        assert_eq!(s.jekt_held_delete_expired(100 + HELD_TTL_MS).unwrap(), 2, "the read one and the expired one");
        assert_eq!(s.jekt_held_unread_for_target("uid-y", 10, 100 + HELD_TTL_MS).unwrap().len(), 1, "the unread one is still there");

        // A sender's expiry removes a row from both calls, as it does from the replay.
        s.jekt_held_insert(&HeldJekt { sender_expires_at_ms: Some(900), ..held("late", "uid-y", 800) }).unwrap();
        assert!(s.jekt_held_unread_for_target("uid-y", 10, 1_000).unwrap().iter().all(|r| r.request_id != "late"));
    }

    /// The race, both ways: a row a pass claimed is not handed to the inbox, and a row the inbox
    /// handed to its reader is not taken by a pass; the reader's own retry still sees it.
    #[test]
    fn a_replay_claim_and_the_inbox_never_hand_out_the_same_row() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&held("r1", "uid-y", 100)).unwrap();
        let gate = ReplayGate { now_ms: 1_000, warm: true, quota_open: true, active_at_ms: 0, digest_open: true };

        // The replay gets it first: the inbox does not see it.
        assert!(s.jekt_held_claim_for_replay("r1", 1_000).unwrap());
        assert!(s.jekt_held_unread_for_target("uid-y", 10, 1_000).unwrap().is_empty(), "the inbox skips a row being delivered");
        assert!(s.jekt_held_ready_for("uid-y", 10, &gate).unwrap().is_empty(), "and another pass does not take it");
        s.jekt_held_release_claim("r1").unwrap();

        // The inbox gets it first: the replay does not, and the reader's own retry still returns it.
        let claimed = s.jekt_held_claim_unread_for_inbox("uid-y", 10, 1_000).unwrap();
        assert_eq!(claimed.len(), 1);
        assert!(!s.jekt_held_claim_for_replay("r1", 1_000).unwrap(), "the inbox claimed it first");
        assert_eq!(s.jekt_held_unread_for_target("uid-y", 10, 1_000).unwrap().len(), 1, "the reader's own retry sees its row");
        assert!(s.jekt_held_ready_for("uid-y", 10, &gate).unwrap().is_empty(), "the replay still does not take it");

        // Acknowledged: read, and never replayed.
        s.jekt_held_mark_read("uid-y", &["r1".to_string()], 1_000).unwrap();
        assert!(!s.jekt_held_claim_for_replay("r1", 1_000).unwrap(), "a read row is never replayed");
        assert!(s.jekt_held_ready_for("uid-y", 10, &gate).unwrap().is_empty());
    }

    /// A read message stays in the table for its expiry, so it must not use up the caps: an agent that
    /// pulled its inbox and has nothing waiting can still be sent to.
    #[test]
    fn read_messages_do_not_use_up_the_caps() {
        let s = Store::open_in_memory().unwrap();
        let ids: Vec<String> = (0..HELD_PER_TARGET).map(|i| format!("r{i}")).collect();
        for (i, id) in ids.iter().enumerate() {
            s.jekt_held_insert(&held(id, "uid-y", 100 + i as i64)).unwrap();
        }
        assert_eq!(s.jekt_held_insert(&held("full", "uid-y", 200)).unwrap(), HoldOutcome::Full, "the cap is for unread rows");
        s.jekt_held_mark_read("uid-y", &ids, 1_000).unwrap();
        assert_eq!(s.jekt_held_insert(&held("room", "uid-y", 200)).unwrap(), HoldOutcome::Held, "read rows do not use the cap");
    }

    /// A claim left by a pass that crashed mid-delivery frees after `CLAIM_TTL_MS`, so no message is
    /// stranded in the table.
    #[test]
    fn a_claim_left_by_a_crashed_pass_frees_after_its_ttl() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&held("r1", "uid-y", 100)).unwrap();
        assert!(s.jekt_held_claim_for_replay("r1", 1_000).unwrap());
        let later = 1_000 + CLAIM_TTL_MS + 1;
        assert_eq!(s.jekt_held_unread_for_target("uid-y", 10, later).unwrap().len(), 1, "the stale claim is ignored");
        assert!(s.jekt_held_claim_for_replay("r1", later).unwrap(), "and can be taken again");
    }

    /// A no-token message held for an absent agent keeps its unproven label for the replay
    /// (SPEC_TMUX_SUPPORT §7.2): a keyword in its text must not raise it later.
    #[test]
    fn an_unproven_hold_replays_as_unproven() {
        let s = Store::open_in_memory().unwrap();
        s.jekt_held_insert(&HeldJekt {
            message: "the password is hunter2".into(),
            unproven: true,
            ..held("u1", "uid-y", 100)
        })
        .unwrap();
        let row = s.jekt_held_for_target("uid-y", 10).unwrap().remove(0);
        assert!(row.unproven);
        let replay = crate::backend::reactive::held_request::request_from_held(&row);
        assert!(replay.unproven, "the replay keeps it");
    }
}
