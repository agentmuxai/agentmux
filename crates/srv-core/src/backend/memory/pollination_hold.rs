// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The one rule of Pollination that cannot be broken (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §6.1, step P1d): no fact leaves its source before a receiver holds it. A note a source offered for hand over is held where it
//! is until some receiver kept or merged it and that receiver's note still contains the offered text. While it is held, srv drops
//! an operation of the source's pass that would remove it, merge it away, or rewrite it so that the offered text is gone, and
//! says why in the pass's entry. The model is never trusted with this: the rule is applied to what it answered, after the
//! other checks, whatever it wrote.

use super::dream_proposal::{Dropped, Outcome};
use super::pollination_receive::{may_drop, source_text, HandOver};
use crate::backend::storage::dreams::{op, DreamOp};

/// A note of the source's that may not be dropped yet, with the offered text a rewrite of it must keep.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Held {
    pub file: String,
    /// The offered text of the note (its body): a rewrite of the note keeps it.
    pub body: String,
    /// Why the note is held.
    pub why: &'static str,
}

/// Whether a note that was offered for hand over is held, given every such offer of it that still counts (open, kept or merged)
/// and what each receiver holds now. A note with no such offer, or one a receiver holds, is not held.
pub fn held_note(file: &str, offers: &[HandOver<'_>]) -> Option<Held> {
    let first = offers.first()?;
    match may_drop(offers) {
        Ok(()) => None,
        Err(why) => Some(Held { file: file.to_string(), body: source_text(&first.offer), why }),
    }
}

/// Why an operation may not stand, if the notes held make it so.
fn refusal(o: &DreamOp, held: &[Held]) -> Option<String> {
    let merged: Vec<String> = serde_json::from_str(&o.merged_from).unwrap_or_default();
    held.iter().find_map(|h| {
        let drops = match o.op.as_str() {
            op::REMOVE => o.filename == h.file,
            // A merge writes the first file and removes the ones it merges.
            op::MERGE => merged.contains(&h.file) || (o.filename == h.file && !keeps(&o.new_text, &h.body)),
            op::REWRITE => o.filename == h.file && !keeps(&o.new_text, &h.body),
            _ => false,
        };
        drops.then(|| format!("{}: {}", h.file, h.why))
    })
}

/// Whether a rewritten note still carries the offered text. A note offered with no text of its own has nothing to keep.
fn keeps(new_text: &str, body: &str) -> bool {
    body.trim().is_empty() || new_text.contains(body)
}

/// `outcome` with the rule applied: an operation that would drop a held note moves to `dropped`, with why.
pub fn apply(mut outcome: Outcome, held: &[Held]) -> Outcome {
    if held.is_empty() {
        return outcome;
    }
    let mut kept = Vec::new();
    for o in std::mem::take(&mut outcome.ops) {
        match refusal(&o, held) {
            Some(why) => {
                let index = o.id.rsplit_once("-op").and_then(|(_, n)| n.parse().ok()).unwrap_or(usize::MAX);
                outcome.dropped.push(Dropped { index, why });
            }
            None => kept.push(o),
        }
    }
    outcome.ops = kept;
    outcome.dropped.sort_by_key(|d| d.index);
    outcome
}

#[cfg(test)]
#[path = "pollination_hold_tests.rs"]
mod tests;
