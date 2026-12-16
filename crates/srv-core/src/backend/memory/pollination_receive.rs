// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What srv writes when an agent keeps or merges an offered note, and the rule that holds a source to its receipt
//! (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md §5.2, §5.3, §6.1, step P1). Pure, so every
//! rule is tested without a server or a model:
//!
//! - **The model never writes the text.** A receiver's proposer says *keep this offer as a note with this name*, *merge it into
//!   that note*, or *decline it*; srv builds the note from the offer, byte for byte, under a line it adds itself ("Reported by X on
//!   DATE (offer ID); not checked by this agent."), and marks the note as received so it is never offered onward.
//! - **What arrives is checked again.** The offer was classified at the source, but a receiver does not rely on it: the same rules
//!   run on the text it is about to write (a credential, a risk flag, a received note, an over-long note, a pointer whose description
//!   trips a flag all refuse it).
//! - **No fact leaves its source before a receiver holds it** (§6.1): a note handed over may be dropped by its source only when a
//!   receiver's note still contains the offered text.

use super::native_files::parse_frontmatter_type;
use super::pollination_match::{classify, front, Kind, Verdict};
use super::dream_proposal::risk_flags;

/// The longest description a pointer carries, in characters.
pub const MAX_POINTER_CHARS: usize = 300;
/// The longest label of an agent or a note name srv writes into a line of its own.
const MAX_LABEL_CHARS: usize = 80;

/// An offer as a receiver's note is built from it.
#[derive(Debug, Clone, Copy)]
pub struct Offered<'a> {
    pub id: &'a str,
    /// The source agent's name, as the person knows it.
    pub source_name: &'a str,
    /// The file name of the source's note.
    pub source_note: &'a str,
    pub kind: Kind,
    /// The source note's whole text for a fact, its one-line description for a pointer.
    pub text: &'a str,
}

/// One line of a label: spaces collapsed, no line break, cut at a fixed length.
fn label(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    one.chars().take(MAX_LABEL_CHARS).collect()
}

/// The text after a note's frontmatter, trimmed (the whole text when it has none).
pub fn body_of(text: &str) -> &str {
    let t = text.trim_start();
    let Some(rest) = t.strip_prefix("---") else { return text.trim() };
    let Some(rest) = rest.strip_prefix('\n').or_else(|| rest.strip_prefix("\r\n")) else { return text.trim() };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        offset += line.len();
        if line.trim_end() == "---" {
            return rest[offset..].trim();
        }
    }
    text.trim()
}

/// The line srv puts above a received fact.
pub fn origin_line(source_name: &str, date: &str, offer_id: &str) -> String {
    format!("Reported by {} on {} (offer {}); not checked by this agent.", label(source_name), label(date), label(offer_id))
}

/// Whether what arrived may be written at all: the rules of the source run again on it. `Err` is why not (the receiver declines).
pub fn recheck(o: &Offered<'_>) -> Result<(), &'static str> {
    if label(o.source_name).is_empty() || o.id.trim().is_empty() {
        return Err("the offer does not say who made it");
    }
    match o.kind {
        Kind::Fact => match classify(o.source_note, o.text) {
            Verdict::Offer(Kind::Fact) => {
                if body_of(o.text).is_empty() {
                    Err("the offered note has no text")
                } else {
                    Ok(())
                }
            }
            Verdict::Offer(Kind::Pointer) => Err("the offered text trips a risk flag or is longer than an offer may be"),
            Verdict::Never(why) => Err(why),
        },
        Kind::Pointer => {
            let d = o.text.trim();
            if d.is_empty() {
                Err("the pointer has no description")
            } else if d.chars().count() > MAX_POINTER_CHARS || d.contains('\n') {
                Err("a pointer's description is one short line")
            } else if agentmux_common::redact::redact_secrets(d) != d {
                Err("the pointer holds something shaped like a credential")
            } else if !risk_flags(o.source_note, d).is_empty() {
                Err("the pointer's description trips a risk flag")
            } else {
                Ok(())
            }
        }
    }
}

/// What a received fact says under the origin line: the source's text, or for a pointer the subject and where it is held.
fn received_body(o: &Offered<'_>) -> String {
    match o.kind {
        Kind::Fact => body_of(o.text).to_string(),
        Kind::Pointer => format!("{}: held by {}, note {}.", label(o.text), label(o.source_name), label(o.source_note)),
    }
}

/// The new note a receiver keeps: srv's frontmatter (marked received), the origin line, and the offered text. `name` is the file
/// name the receiver chose and has already been checked as a plain note name.
pub fn received_note(o: &Offered<'_>, name: &str, date: &str) -> Result<String, &'static str> {
    recheck(o)?;
    let stem = name.strip_suffix(".md").unwrap_or(name);
    let title = match o.kind {
        Kind::Fact => front(o.text, "name").map(|n| label(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| label(stem)),
        Kind::Pointer => label(stem),
    };
    let description = match o.kind {
        Kind::Fact => front(o.text, "description").map(|d| label(&d)).filter(|d| !d.is_empty()),
        Kind::Pointer => Some(label(o.text)),
    }
    .unwrap_or_else(|| format!("Reported by {}", label(o.source_name)));
    let kind = match o.kind {
        Kind::Fact => parse_frontmatter_type(o.text).unwrap_or_else(|| "reference".to_string()),
        Kind::Pointer => "reference".to_string(),
    };
    Ok(format!(
        "---\nname: {title}\ndescription: {description}\nmetadata:\n  type: {kind}\n  pollinated_from: {}\n  offer: {}\n---\n{}\n\n{}\n",
        label(o.source_name),
        label(o.id),
        origin_line(o.source_name, date, o.id),
        received_body(o)
    ))
}

/// The receiver's own note with an offer folded in: the offered text goes under its own origin line at the end, and the note is
/// marked as received (so it is not offered onward). Nothing already in the note is changed. `Err` when the note has no
/// frontmatter to mark.
pub fn merged_note(existing: &str, o: &Offered<'_>, date: &str) -> Result<String, &'static str> {
    recheck(o)?;
    let marked = mark_received(existing, o.source_name, o.id).ok_or("the note to merge into has no frontmatter to mark")?;
    Ok(format!("{}\n\n{}\n\n{}\n", marked.trim_end(), origin_line(o.source_name, date, o.id), received_body(o)))
}

/// `text` with `pollinated_from` and `offer` added to its frontmatter, unless it already has them.
fn mark_received(text: &str, source_name: &str, offer_id: &str) -> Option<String> {
    let lead = text.len() - text.trim_start().len();
    let rest = &text[lead..];
    let mut lines: Vec<String> = rest.split('\n').map(str::to_string).collect();
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return None;
    }
    let close = lines.iter().skip(1).position(|l| l.trim_end() == "---")? + 1;
    if front(rest, "pollinated_from").is_none() {
        let add = [format!("  pollinated_from: {}", label(source_name)), format!("  offer: {}", label(offer_id))];
        let at = lines[1..close].iter().position(|l| l.trim_end() == "metadata:");
        match at {
            Some(at) => {
                for (i, line) in add.into_iter().enumerate() {
                    lines.insert(1 + at + 1 + i, line);
                }
            }
            None => {
                lines.insert(close, "metadata:".to_string());
                for (i, line) in add.into_iter().enumerate() {
                    lines.insert(close + 1 + i, line);
                }
            }
        }
    }
    Some(format!("{}{}", &text[..lead], lines.join("\n")))
}

/// Whether a receiver's note still holds the offered text.
pub fn holds(receiver_note: &str, o: &Offered<'_>) -> bool {
    let body = received_body(o);
    !body.is_empty() && receiver_note.contains(body.as_str())
}

/// An offer of a note that was handed over, and what the receiver holds now.
#[derive(Debug, Clone, Copy)]
pub struct HandOver<'a> {
    pub offer: Offered<'a>,
    /// `accepted`, `merged`, or any other state (which is no receipt).
    pub state: &'a str,
    /// The receiver's note as it is now, or `None` when it no longer exists.
    pub receiver_note: Option<&'a str>,
}

/// Whether a source may drop a note it handed over. With no offer of it for hand over there is nothing to hold it to. With one,
/// some receiver must have kept or merged it and its note must still contain the offered text: a declined offer, an open one, a
/// receiver whose note was removed or lost the text each leave the fact where it is.
pub fn may_drop(offers: &[HandOver<'_>]) -> Result<(), &'static str> {
    if offers.is_empty() {
        return Ok(());
    }
    let receipt = offers.iter().any(|h| matches!(h.state, "accepted" | "merged") && h.receiver_note.is_some_and(|n| holds(n, &h.offer)));
    if receipt {
        Ok(())
    } else {
        Err("this note was offered to be handed over and no agent holds it yet")
    }
}

#[cfg(test)]
#[path = "pollination_receive_tests.rs"]
mod tests;
