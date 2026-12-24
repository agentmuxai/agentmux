// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How long what a drone run read is kept (SPEC_DRONE_GENERAL_AUTOMATION_2026_11_11 §3.3, G17). The bodies (state
//! values, trigger payloads, step and run output, API responses) can hold a log with a leaked token or personal data,
//! so once a run has been over for [`BODIES_KEPT_MS`] each is replaced by its hash and size. The run's row, its steps'
//! outcomes and times, and the hashes stay. Such a run can be read but not replayed.

use rusqlite::params;
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::backend::storage::error::StoreError;
use crate::backend::storage::store::Store;

/// How long after a run ends its bodies are kept: 30 days.
pub const BODIES_KEPT_MS: i64 = 30 * 24 * 3_600_000;

/// The kind of a checkpoint row whose body was removed: what is left in it is the body's hash and size.
pub const DROPPED_KIND: &str = "dropped";

const MARK: &str = "[removed 30 days after the run ended: ";

fn hash_of(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// What stands where `text` was.
fn mark(text: &str) -> String {
    format!(
        "{MARK}{} bytes, sha256 {}]",
        text.len(),
        hash_of(text.as_bytes())
    )
}

/// Whether `text` is exactly a [`mark`]: nothing else can pass for one and so be kept.
fn is_mark(text: &str) -> bool {
    let parts = text
        .strip_prefix(MARK)
        .and_then(|t| t.strip_suffix(']'))
        .and_then(|t| t.split_once(" bytes, sha256 "));
    parts.is_some_and(|(size, hash)| {
        !size.is_empty()
            && size.bytes().all(|b| b.is_ascii_digit())
            && hash.len() == 64
            && hash.bytes().all(|b| b.is_ascii_hexdigit())
    })
}

/// `block_states` with each step's output replaced, or `None` when there is nothing to replace.
fn without_outputs(block_states: &str) -> Option<String> {
    let mut states: Value = serde_json::from_str(block_states).ok()?;
    let mut changed = false;
    for step in states.as_object_mut()?.values_mut() {
        let Some(output) = step.get_mut("output").filter(|o| !o.is_null()) else {
            continue;
        };
        if output.as_str().is_some_and(is_mark) {
            continue;
        }
        let text = output
            .as_str()
            .map_or_else(|| output.to_string(), str::to_string);
        *output = Value::String(mark(&text));
        changed = true;
    }
    changed.then(|| states.to_string())
}

impl Store {
    /// Replaces what the runs that ended before `ended_before_ms` read by its hash and size. A run that is going,
    /// waiting or asking what to do is left alone, whatever its times say. Returns how many runs lost something.
    pub fn drone_run_bodies_drop(&self, ended_before_ms: i64) -> Result<usize, StoreError> {
        let ended: Vec<String> = {
            let conn = self.conn().lock().unwrap();
            let mut stmt = conn.prepare(
                "SELECT id FROM db_drone_runs WHERE status IN ('done', 'failed', 'cancelled') AND ended_at > 0 AND ended_at < ?1",
            )?;
            let ids = stmt.query_map(params![ended_before_ms], |r| r.get(0))?;
            ids.collect::<Result<_, _>>()?
        };
        let mut dropped = 0;
        for id in ended {
            dropped += usize::from(self.drop_bodies_of(&id)?);
        }
        Ok(dropped)
    }

    /// One run's bodies, all or none; whether it had any left. The store is locked for one run at a time.
    fn drop_bodies_of(&self, run_id: &str) -> Result<bool, StoreError> {
        let mut conn = self.conn().lock().unwrap();
        let tx = conn.transaction()?;
        let rows: Vec<(u32, Vec<u8>)> = {
            let mut stmt = tx.prepare(
                "SELECT step, body FROM db_drone_checkpoints WHERE run_id = ?1 AND kind != ?2",
            )?;
            let rows = stmt.query_map(params![run_id, DROPPED_KIND], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })?;
            rows.collect::<Result<_, _>>()?
        };
        for (step, body) in &rows {
            let left =
                serde_json::json!({ "sha256": hash_of(body), "size": body.len() }).to_string();
            tx.execute(
                "UPDATE db_drone_checkpoints SET kind = ?3, body = ?4 WHERE run_id = ?1 AND step = ?2",
                params![run_id, step, DROPPED_KIND, left.as_bytes()],
            )?;
        }
        let (block_states, output): (String, String) = tx.query_row(
            "SELECT block_states, output FROM db_drone_runs WHERE id = ?1",
            params![run_id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        let states_left = without_outputs(&block_states);
        let output_left = (!output.is_empty() && !is_mark(&output)).then(|| mark(&output));
        let changed = !rows.is_empty() || states_left.is_some() || output_left.is_some();
        if states_left.is_some() || output_left.is_some() {
            tx.execute(
                "UPDATE db_drone_runs SET block_states = ?2, output = ?3 WHERE id = ?1",
                params![
                    run_id,
                    states_left.unwrap_or(block_states),
                    output_left.unwrap_or(output)
                ],
            )?;
        }
        tx.commit()?;
        Ok(changed)
    }
}
