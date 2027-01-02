// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pointer a source writes once a receiver holds a note it handed over (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §6.2, step P1d). The note stays the source's, but says only what it is about and where it is held now: *SUBJECT: now held by
//! NAME, note N*. srv writes the line from the receipt; the model is never asked and writes none of it.
//!
//! The pointer is an ordinary `rewrite` of the source's note, with the note's own opening words as its evidence, so the same
//! checks, the second model, review mode, apply and undo hold it as they hold any operation. It is added after the rules that
//! stop a rewrite from shrinking, because it only exists with the receipt in hand (§6.1).

use super::dream_proposal::{check_built, Context};
use super::native_files::parse_frontmatter_type;
use super::pollination_match::{front, pointer_description};
use super::pollination_receive::{body_of, label, MAX_POINTER_CHARS};
use crate::backend::storage::dreams::{op, DreamOp};

/// The most pointers one pass writes.
pub const MAX_POINTERS_PER_PASS: usize = 6;

/// A handed-over note whose fact the source may now replace with a pointer: a receiver kept or merged it and holds it still.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    pub offer_id: String,
    /// The source's note.
    pub file: String,
    /// The receiver's name, as the person knows it, and the note that holds the fact.
    pub receiver_name: String,
    pub receiver_note: String,
    /// The note already is a pointer srv wrote, and the receiver is now named otherwise: the line is written again (§6.2).
    pub refresh: bool,
}

/// The source's note as a pointer: its name, its description as the subject, and where the fact is held. `Err` when the note has
/// no description a pointer may carry (none, or one that trips a risk flag) or the receiver is not named.
pub fn pointer_note(file: &str, text: &str, receiver_name: &str, receiver_note: &str) -> Result<String, &'static str> {
    let subject = pointer_description(file, text).ok_or("the note has no description a pointer may carry")?;
    let subject: String = subject.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(MAX_POINTER_CHARS).collect();
    let (who, held_in) = (label(receiver_name), label(receiver_note));
    if subject.is_empty() || who.is_empty() || held_in.is_empty() {
        return Err("a pointer says what it is about and who holds it");
    }
    let stem = file.strip_suffix(".md").unwrap_or(file);
    let title = front(text, "name").map(|n| label(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| label(stem));
    let kind = parse_frontmatter_type(text).unwrap_or_else(|| "reference".to_string());
    Ok(format!("---\nname: {title}\ndescription: {subject}\nmetadata:\n  type: {kind}\n---\n{subject}: now held by {who}, note {held_in}.\n"))
}

/// Whether `text` is exactly what `pointer_note` writes: the line is read back and the note rebuilt from it.
pub fn is_pointer(file: &str, text: &str) -> bool {
    let line = body_of(text).lines().last().and_then(|l| l.rsplit_once(": now held by "));
    let held = line.and_then(|(_, held)| held.strip_suffix('.')?.rsplit_once(", note "));
    held.is_some_and(|(who, held_in)| pointer_note(file, text, who, held_in).is_ok_and(|built| built == text))
}

/// A pointer srv wrote, written again for the receiver's name and note as they are now (§6.2: a rename makes the line stale). Only
/// an exact pointer is touched ([`is_pointer`]), so a note anyone edited since is never rewritten here. `None` when it is not
/// one, or the line already says what it should.
pub fn refreshed(file: &str, text: &str, receiver_name: &str, receiver_note: &str) -> Option<String> {
    if !is_pointer(file, text) {
        return None;
    }
    let now = pointer_note(file, text, receiver_name, receiver_note).ok()?;
    (now != text).then_some(now)
}

/// What the pointers of a pass came to.
#[derive(Debug, Default, PartialEq)]
pub struct Planned {
    /// The operations to add to the pass.
    pub ops: Vec<DreamOp>,
    /// Each offer and the operation that carries its pointer out.
    pub linked: Vec<(String, String)>,
    /// Offers whose pointer was not written, and why (the note stays as it is).
    pub dropped: Vec<(String, String)>,
}

/// One `rewrite` per handed-over note, numbered from `first_index`. `touched` are the files the pass's other operations name:
/// a note one of them changes is left to it.
pub fn plan(wanted: &[Wanted], dream_id: &str, first_index: usize, touched: &[String], ctx: &Context<'_>) -> Planned {
    let mut out = Planned::default();
    let mut used: Vec<String> = touched.to_vec();
    for w in wanted.iter().take(MAX_POINTERS_PER_PASS) {
        let Some(note) = ctx.files.iter().find(|f| f.name == w.file) else {
            out.dropped.push((w.offer_id.clone(), "the note is not in this pass".into()));
            continue;
        };
        if used.contains(&w.file) {
            out.dropped.push((w.offer_id.clone(), "another operation of this pass changes the note".into()));
            continue;
        }
        let made = if w.refresh {
            refreshed(&w.file, &note.text, &w.receiver_name, &w.receiver_note).ok_or("the note is no longer a pointer srv wrote, or says who holds it already")
        } else {
            pointer_note(&w.file, &note.text, &w.receiver_name, &w.receiver_note)
        };
        let text = match made {
            Ok(text) => text,
            Err(why) => {
                out.dropped.push((w.offer_id.clone(), why.to_string()));
                continue;
            }
        };
        let quote: String = body_of(&note.text).chars().take(200).collect();
        let why = if w.refresh {
            format!("{} is now named or held otherwise: the pointer says where the note is now.", label(&w.receiver_name))
        } else {
            format!("Handed over to {}, who now holds it.", label(&w.receiver_name))
        };
        match check_built(op::REWRITE, &w.file, text, &why, &w.file, &quote, ctx, &used) {
            Ok(mut o) => {
                o.id = format!("{dream_id}-op{}", first_index + out.ops.len());
                o.dream_id = dream_id.to_string();
                used.push(w.file.clone());
                // A refresh is not tied to the offer: the offer keeps the pointer that replaced the fact, so a receiver's undo still
                // finds it (and asks, as the note was changed since, before it puts the fact back).
                if !w.refresh {
                    out.linked.push((w.offer_id.clone(), o.id.clone()));
                }
                out.ops.push(o);
            }
            Err(why) => out.dropped.push((w.offer_id.clone(), why)),
        }
    }
    out
}

#[cfg(test)]
#[path = "pollination_pointer_tests.rs"]
mod tests;
