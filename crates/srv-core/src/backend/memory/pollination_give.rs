// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The source's side of an offer: which notes a pass is shown receivers for, and what becomes of what it says it will give
//! (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §3, §4, step P1). Pure, so every rule is tested
//! without a server or a model:
//!
//! - **The model sees only a shortlist.** For each note of the pass that may be offered at all (`pollination_match::classify`), srv
//!   names the few agents whose area the note's words match (`shortlist`); a note with no one on its list is not mentioned, and the
//!   model never sees an agent that is not on a note's list.
//! - **The model chooses from it and writes no text.** It says *give this note to that agent, as a share or a hand over, and why*;
//!   srv takes the note's text itself (or, for a flagged or over-long note, only its name and description), checks the pick against
//!   the shortlist, and the store holds the caps and the no-echo rule when the offer is placed.

use serde::Deserialize;

use super::dream_index::{is_conflict_copy, is_index};
use super::dream_proposal::MemoryFile;
use super::pollination_match::{classify, pointer_description, shortlist, Kind, Receiver, Verdict};
use crate::backend::storage::pollination_offers::{intent, MAX_PER_SOURCE_PASS};

/// The most notes of one pass that are shown receivers (a long memory is not read note by note for this).
pub const MAX_TARGET_NOTES: usize = 12;
const MAX_REASON_CHARS: usize = 300;

/// What the model says it will give: one note to one agent on its shortlist.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Give {
    pub file: String,
    pub to: String,
    /// `share` (the source keeps its note) or `hand_over` (the source may later shrink it to a pointer); `share` when not said.
    #[serde(default)]
    pub intent: String,
    #[serde(default)]
    pub reason: String,
}

/// A note of the pass that may be offered, and whom it may go to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub file: String,
    /// The version of the note the pass read.
    pub version: String,
    pub kind: Kind,
    /// The shortlist, best first.
    pub candidates: Vec<Receiver>,
}

/// The notes of a pass that may be offered and have at least one receiver on their shortlist, at most `MAX_TARGET_NOTES`, in the
/// order given. An index, a conflict copy and a note `classify` never offers are left out.
pub fn targets_for(files: &[MemoryFile], source: &Receiver, receivers: &[Receiver]) -> Vec<Target> {
    let mut out = Vec::new();
    for f in files {
        if out.len() >= MAX_TARGET_NOTES {
            break;
        }
        if is_index(&f.name) || is_conflict_copy(&f.name) {
            continue;
        }
        let Verdict::Offer(kind) = classify(&f.name, &f.text) else { continue };
        let candidates: Vec<Receiver> =
            shortlist(&f.name, &f.text, source, receivers).iter().filter_map(|c| receivers.iter().find(|r| r.id == c.id).cloned()).collect();
        if !candidates.is_empty() {
            out.push(Target { file: f.name.clone(), version: f.hash.clone(), kind, candidates });
        }
    }
    out
}

/// An offer a pass will make: what the store is asked to place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Planned {
    pub file: String,
    pub version: String,
    pub to: String,
    pub kind: Kind,
    pub intent: &'static str,
    /// The note's text for a fact, its description for a pointer.
    pub text: String,
    pub reason: String,
}

/// Hold what the model said it will give to the rules: the note is one the prompt showed receivers for, the agent is on its
/// shortlist, the intent is one of two, a pointer has a clean description, nothing is given twice, and no more than a pass may
/// make. Returns what will be offered and, for what will not, the note and why.
pub fn plan(gives: &[Give], files: &[MemoryFile], targets: &[Target]) -> (Vec<Planned>, Vec<(String, String)>) {
    let mut planned: Vec<Planned> = Vec::new();
    let mut dropped: Vec<(String, String)> = Vec::new();
    for g in gives {
        let mut no = |why: &str| dropped.push((g.file.clone(), why.to_string()));
        let Some(target) = targets.iter().find(|t| t.file == g.file) else {
            no("this note was not shown with receivers");
            continue;
        };
        if !target.candidates.iter().any(|c| c.id == g.to) {
            no("that agent is not on the note's shortlist");
            continue;
        }
        let intent = match g.intent.trim() {
            "" | "share" => intent::SHARE,
            "hand_over" | "hand over" => intent::HAND_OVER,
            _ => {
                no("an offer is shared or handed over");
                continue;
            }
        };
        if planned.iter().any(|p| p.file == g.file && p.to == g.to) {
            no("the same note is given to the same agent twice");
            continue;
        }
        if planned.len() as i64 >= MAX_PER_SOURCE_PASS {
            no("a pass makes no more offers than it may");
            continue;
        }
        let Some(f) = files.iter().find(|f| f.name == g.file) else {
            no("the note is not in this pass");
            continue;
        };
        let text = match classify(&f.name, &f.text) {
            Verdict::Offer(Kind::Fact) => f.text.clone(),
            Verdict::Offer(Kind::Pointer) => match pointer_description(&f.name, &f.text) {
                Some(d) => d,
                None => {
                    no("the note may only be offered as a pointer and its description cannot be");
                    continue;
                }
            },
            Verdict::Never(why) => {
                no(why);
                continue;
            }
        };
        let kind = if matches!(classify(&f.name, &f.text), Verdict::Offer(Kind::Pointer)) { Kind::Pointer } else { Kind::Fact };
        let reason: String = g.reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_REASON_CHARS).collect();
        planned.push(Planned { file: f.name.clone(), version: f.hash.clone(), to: g.to.clone(), kind, intent, text, reason });
    }
    (planned, dropped)
}

#[cfg(test)]
#[path = "pollination_give_tests.rs"]
mod tests;
