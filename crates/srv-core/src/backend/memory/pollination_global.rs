// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The second destination of a lesson: Global Memory (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §3.5). A lessons pass that finds something every agent should know does not add it to its own notes: it proposes it as a new
//! entry of Global Memory. Pure, so every rule is tested without a server or a model:
//!
//! - **The model proposes; srv decides what is shown.** It says a title, the instructions, why, and a quote from a session that
//!   it stands on. srv checks the quote is really in a conversation the prompt carried (a person's or the agent's own, never an
//!   offer or a note), runs the rules every proposal for Global Memory meets (`global_dream::proposal_text`), and refuses a
//!   proposal that carries a command, a link, a credential, a marker or a rule that lets an agent act without asking
//!   (`dream_proposal::risk_flags`): a lesson every agent reads has none of those.
//! - **A few a pass.** At most [`MAX_PER_PASS`]; the rest are dropped with why.
//! - **Nothing is written here.** What this returns is what a person is shown; the Global dream that holds it is `ready` and only
//!   a person applies it (§2.5: Global Memory is review-first).

use serde::Deserialize;
use serde_json::json;

use super::dream_proposal::{label, risk_flags, Source, MIN_QUOTE_CHARS};
use super::global_dream::proposal_text;
use crate::backend::storage::dreams::{memory_kind, op, state, trigger, Dream, DreamOp};
use crate::backend::storage::store::Store;

/// What the file of every entry a pass proposes starts with, so the Pollination tab can tell its Global dreams from any other.
pub const ROUTED_PREFIX: &str = "routed-";

/// The most entries one pass may propose for Global Memory.
pub const MAX_PER_PASS: usize = 2;
const MAX_REASON_CHARS: usize = 300;

/// What the model says it proposes: one entry, and the words of a conversation it stands on.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlobalLesson {
    pub title: String,
    pub text: String,
    #[serde(default)]
    pub reason: String,
    /// The id after `SESSION id=` that the quote is from.
    pub source: String,
    pub quote: String,
}

/// A proposal that met the rules: the text of the new entry's file and what a person is shown with it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposed {
    pub title: String,
    /// The entry as its file: `# Title`, a blank line and the instructions.
    pub text: String,
    pub reason: String,
    pub source: String,
    pub quote: String,
}

/// The proposals that met the rules, and each one that did not with why (named by its title). `existing` is the titles Global
/// Memory has now and the ones already proposed and waiting, so a lesson is not proposed twice.
pub fn plan(lessons: &[GlobalLesson], sources: &[Source], existing: &[String]) -> (Vec<Proposed>, Vec<(String, String)>) {
    let mut kept: Vec<Proposed> = Vec::new();
    let mut dropped: Vec<(String, String)> = Vec::new();
    for lesson in lessons {
        let shown: String = lesson.title.chars().take(60).collect();
        if kept.len() >= MAX_PER_PASS {
            dropped.push((shown, format!("at most {MAX_PER_PASS} a pass")));
            continue;
        }
        let titles: Vec<&str> = existing.iter().map(String::as_str).chain(kept.iter().map(|p| p.title.as_str())).collect();
        match check(lesson, sources, &titles) {
            Ok(p) => kept.push(p),
            Err(why) => dropped.push((shown, why)),
        }
    }
    (kept, dropped)
}

fn check(lesson: &GlobalLesson, sources: &[Source], existing: &[&str]) -> Result<Proposed, String> {
    let quote = lesson.quote.trim();
    let from = sources.iter().find(|s| s.name == lesson.source && matches!(s.label, label::PERSON | label::AGENT));
    let stands = quote.chars().count() >= MIN_QUOTE_CHARS && from.is_some_and(|s| s.text.contains(quote));
    if !stands {
        return Err("it does not stand on a quote that is in a conversation the pass read".to_string());
    }
    let text = proposal_text(&lesson.title, &lesson.text, existing)?;
    if let Some(flag) = risk_flags(lesson.title.trim(), &text).first() {
        return Err(format!("it is flagged {flag}: a lesson every agent reads carries no command, link, credential or permission"));
    }
    Ok(Proposed {
        title: lesson.title.trim().to_string(),
        text,
        reason: lesson.reason.trim().chars().take(MAX_REASON_CHARS).collect(),
        source: lesson.source.clone(),
        quote: quote.to_string(),
    })
}

/// Put what a pass proposed in front of a person: one Global dream, `ready`, whose operations each add one entry. Nothing is
/// applied: Global Memory is review-first, and a person applies (or rejects) the dream from the Dreams list. The dream's id is the
/// pass's, so a pass that is recorded twice makes one. A failure here never fails the pass that found the lessons: it is noted on
/// that pass and the lessons are found again next time.
pub fn record(store: &Store, pass_dream_id: &str, source_agent: &str, proposed: &[Proposed], now_ms: i64) {
    if proposed.is_empty() {
        return;
    }
    if let Err(why) = try_record(store, pass_dream_id, source_agent, proposed, now_ms) {
        let _ = store.dream_note(pass_dream_id, &format!("the proposals for Global Memory were not recorded: {why}"));
    }
}

fn try_record(store: &Store, pass_dream_id: &str, source_agent: &str, proposed: &[Proposed], now_ms: i64) -> Result<(), String> {
    let id = format!("{pass_dream_id}-global");
    store.dream_insert(&Dream::queued(&id, memory_kind::GLOBAL, "", trigger::LESSONS, now_ms)).map_err(|e| e.to_string())?;
    let moved = |from: &str, to: &str| store.dream_move(&id, from, to, "", "", now_ms).map_err(|e| e.to_string());
    if !moved(state::QUEUED, state::RUNNING)? {
        return Err("the dream could not be started".to_string());
    }
    let ops: Vec<DreamOp> = proposed
        .iter()
        .enumerate()
        .map(|(n, p)| DreamOp {
            id: format!("{id}-op{n}"),
            dream_id: id.clone(),
            seq: n as i64,
            op: op::ADD.to_string(),
            filename: format!("{ROUTED_PREFIX}{pass_dream_id}-{n}.md"),
            merged_from: "[]".to_string(),
            base_hash: String::new(),
            base_text: String::new(),
            new_text: p.text.clone(),
            reason: format!("From a lessons pass of agent {source_agent}: {}", p.reason),
            evidence: json!([{ "source": p.source, "label": "session", "quote": p.quote, "checked": true }]).to_string(),
            flags: "[]".to_string(),
            applied_version_id: String::new(),
            merged_bases: "[]".to_string(),
        })
        .collect();
    store.dream_ops_insert(&id, &ops).map_err(|e| e.to_string())?;
    if !moved(state::RUNNING, state::READY)? {
        return Err("the dream could not be made ready".to_string());
    }
    for p in proposed {
        let _ = store.dream_note(pass_dream_id, &format!("proposed for Global Memory: {}", p.title));
    }
    Ok(())
}

#[cfg(test)]
#[path = "pollination_global_tests.rs"]
mod tests;
