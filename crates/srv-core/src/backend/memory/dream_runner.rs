// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One Dreams pass, from a queued dream to a proposal waiting for review (SPEC_DREAMS §2, §8).
//!
//! The runner takes what the pass read (the caller's job: files from the store, session text from the history), builds
//! the prompt (`dream_prompt`), makes the one model call through a function the caller supplies, checks the answer
//! (`dream_proposal`) and records the proposal and what the pass cost. It never writes a memory file: a proposal waits
//! in the record until a person applies it, and applying is a later step.
//!
//! The model call is a parameter, so the runner has no account, no CLI and no spend of its own; a test passes a fake.
//! The one real call site is the next step, with the account decision (§2.4, D5).
//!
//! How a pass ends, so a dream never stays `running`:
//! - `ready`: the answer was the schema; its operations (possibly none) are recorded;
//! - `held`: nothing was sent because a rule said wait (the spend cap would be crossed, or there is nothing to read),
//!   so the dream can be queued again;
//! - `failed`: the prompt could not be built, the call failed, or the answer was not the schema. What the call cost is
//!   recorded either way, because the spend happened.

use std::future::Future;

use super::dream_prompt::{self, Built, Caps, Input, Refused};
use super::dream_proposal::{self, Context, MemoryFile, Source};
use crate::backend::storage::dreams::{state, DreamResult};
use crate::backend::storage::store::Store;

/// What the model call returned.
#[derive(Debug, Clone, Default)]
pub struct ModelAnswer {
    pub text: String,
    pub model: String,
    pub account_id: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    /// `None` when the price is not known (a login's quota is not dollars).
    pub cost_usd: Option<f64>,
}

/// A model call that failed. When the call was made and billed before it failed (a timeout after the reply started, a
/// refused reply), `spent` carries what it used, so the entry still shows the spend; its `text` is ignored.
#[derive(Debug, Clone, Default)]
pub struct CallFailed {
    pub reason: String,
    pub spent: Option<ModelAnswer>,
    /// The pass cannot run on the account it was given (signed out, at its usage limit) and must not borrow another:
    /// it is held with this reason, not failed, and a later trigger tries again.
    pub skip: bool,
}

impl From<String> for CallFailed {
    fn from(reason: String) -> Self {
        Self { reason, spent: None, skip: false }
    }
}

/// What the pass reads and the limits it works under.
pub struct Pass<'a> {
    pub dream_id: &'a str,
    pub memory_kind: &'a str,
    /// The memory's files, newest change first.
    pub files: &'a [MemoryFile],
    /// Session text since the last pass, oldest first (person and agent text only).
    pub sessions: &'a [Source],
    pub protected: &'a [String],
    pub caps: Caps,
    /// The most a written file may hold, in bytes.
    pub max_file_bytes: usize,
    /// The most one pass may cost, in millionths of a dollar, checked before the call from the token counts.
    pub spend_cap_micro_usd: u64,
    /// The small model's prices per million tokens, in millionths of a dollar.
    pub in_price_per_m: u64,
    pub out_price_per_m: u64,
}

/// Where the dream is when `run` returns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// Proposal recorded, waiting for a person: how many operations, and how many the check dropped.
    Ready { ops: usize, dropped: usize },
    Held(String),
    Failed(String),
    /// The dream was no longer queued (another caller took it), so nothing ran.
    NotQueued,
}

fn read_set_json(built: &Built) -> String {
    let rows: Vec<_> = built
        .sources
        .iter()
        .map(|s| serde_json::json!({ "kind": s.label, "name": s.name, "bytes": s.text.len() }))
        .collect();
    serde_json::Value::Array(rows).to_string()
}

/// What the pass read and what the call used, written when the call ends. An unknown dream is an error, not a no-op.
fn record_result(store: &Store, dream_id: &str, built: &Built, caps_hit: &[String], used: &ModelAnswer) -> Result<(), String> {
    let result = DreamResult {
        model: used.model.clone(),
        account_id: used.account_id.clone(),
        read_set: read_set_json(built),
        caps_hit: serde_json::json!(caps_hit).to_string(),
        input_tokens: used.input_tokens as i64,
        output_tokens: used.output_tokens as i64,
        cost: used.cost_usd,
    };
    if store.dream_set_result(dream_id, &result).map_err(|e| e.to_string())? {
        Ok(())
    } else {
        Err(format!("dream {dream_id} is not in the record"))
    }
}

fn finish(store: &Store, dream_id: &str, to: &str, detail: &str, now_ms: i64) -> Result<(), String> {
    let moved = store.dream_move(dream_id, state::RUNNING, to, detail, "", now_ms).map_err(|e| e.to_string())?;
    if moved { Ok(()) } else { Err(format!("dream {dream_id} was not running when it ended")) }
}

/// Run one queued dream. `call` receives the prompt and makes the model call; it is not called when a rule holds the
/// pass back. An `Err` is a store failure the caller should log: the dream is moved to `failed` on a best effort, so
/// it does not stay `running` (nothing moves a running dream back to the queue).
pub async fn run<F, Fut>(store: &Store, pass: &Pass<'_>, now_ms: i64, call: F) -> Result<End, String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    if !store.dream_move(pass.dream_id, state::QUEUED, state::RUNNING, "", "", now_ms).map_err(|e| e.to_string())? {
        return Ok(End::NotQueued);
    }
    let ended = run_started(store, pass, now_ms, call).await;
    if let Err(why) = &ended {
        // Best effort: if the store is what failed, this may fail too, and the caller has the error to log.
        let _ = finish(store, pass.dream_id, state::FAILED, &format!("the record could not be written: {why}"), now_ms);
    }
    ended
}

/// The dream is `running`.
async fn run_started<F, Fut>(store: &Store, pass: &Pass<'_>, now_ms: i64, call: F) -> Result<End, String>
where
    F: FnOnce(String) -> Fut,
    Fut: Future<Output = Result<ModelAnswer, CallFailed>>,
{
    let input = Input {
        dream_id: pass.dream_id,
        memory_kind: pass.memory_kind,
        files: pass.files,
        sessions: pass.sessions,
        protected: pass.protected,
    };
    let built = match dream_prompt::build(&input, &pass.caps) {
        Ok(b) => b,
        Err(Refused::Nothing) => {
            finish(store, pass.dream_id, state::HELD, "nothing to read", now_ms)?;
            return Ok(End::Held("nothing to read".into()));
        }
        Err(e) => {
            let why = format!("the prompt was not built: {e:?}");
            finish(store, pass.dream_id, state::FAILED, &why, now_ms)?;
            return Ok(End::Failed(why));
        }
    };
    let worst = dream_prompt::worst_case_micro_usd(built.input_tokens, &pass.caps, pass.in_price_per_m, pass.out_price_per_m);
    if worst > pass.spend_cap_micro_usd {
        let why = format!("over the spend cap: at most {worst} millionths of a dollar against {}", pass.spend_cap_micro_usd);
        finish(store, pass.dream_id, state::HELD, &why, now_ms)?;
        return Ok(End::Held(why));
    }

    let answer = match call(built.prompt.clone()).await {
        Ok(a) => a,
        Err(e) => {
            if let Some(spent) = &e.spent {
                record_result(store, pass.dream_id, &built, &built.caps_hit, spent)?;
            }
            if e.skip {
                let why = format!("skipped: {}", e.reason);
                finish(store, pass.dream_id, state::HELD, &why, now_ms)?;
                return Ok(End::Held(why));
            }
            let why = format!("the model call failed: {}", e.reason);
            finish(store, pass.dream_id, state::FAILED, &why, now_ms)?;
            return Ok(End::Failed(why));
        }
    };

    let omitted: Vec<String> =
        pass.files.iter().filter(|f| !built.included.iter().any(|i| i.name == f.name)).map(|f| f.name.clone()).collect();
    let ctx = Context {
        files: &built.included,
        omitted: &omitted,
        sources: &built.sources,
        protected: pass.protected,
        max_file_bytes: pass.max_file_bytes,
        max_ops: pass.caps.max_ops,
    };
    let checked = dream_proposal::validate(&answer.text, pass.dream_id, &ctx);
    let mut caps_hit = built.caps_hit.clone();
    if let Ok(o) = &checked {
        caps_hit.extend(o.dropped.iter().map(|d| format!("operation {} dropped: {}", d.index, d.why)));
    }
    record_result(store, pass.dream_id, &built, &caps_hit, &answer)?;

    match checked {
        Err(why) => {
            let why = format!("the answer was refused: {why}");
            finish(store, pass.dream_id, state::FAILED, &why, now_ms)?;
            Ok(End::Failed(why))
        }
        Ok(outcome) => {
            store.dream_ops_insert(pass.dream_id, &outcome.ops).map_err(|e| e.to_string())?;
            finish(store, pass.dream_id, state::READY, "", now_ms)?;
            Ok(End::Ready { ops: outcome.ops.len(), dropped: outcome.dropped.len() })
        }
    }
}

#[cfg(test)]
#[path = "dream_runner_tests.rs"]
mod tests;
