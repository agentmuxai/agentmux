// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which notes may be offered to another agent, and to whom (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §2 to §5, step P1). Pure, so every rule is tested without a server or a model:
//!
//! - **What may move** (`classify`, §2.2, §2.3): a `project` or `reference` note, not one marked `pollinate: false`, not one that
//!   was itself received, not one that holds anything shaped like a credential. A note whose text trips a risk flag, or that is too
//!   long for an offer, may only be offered as a *pointer* (its name and one-line description, never its text).
//! - **Whom it may go to** (`shortlist`, §3.1): a plain overlap of the note's words with each other agent's area, qualifier and
//!   name, the source's own area taken out, kept to the top few above a floor. An agent with no area neither sends nor receives.
//! - **No echo** (`may_offer`, §5.4): not while an offer for the same text to the same agent is open, nor for 90 days after the agent
//!   declined it.
//!
//! The model never sees an agent that is not on a note's shortlist, and srv checks the model's pick against the shortlist.

use std::collections::BTreeSet;

use super::dream_proposal::risk_flags;
use super::native_files::parse_frontmatter_type;

/// The longest note an offer carries whole, in characters (a longer one is never cut: it becomes a pointer).
pub const MAX_OFFER_CHARS: usize = 2000;
/// How many receivers a note's shortlist names.
pub const SHORTLIST_LEN: usize = 5;
/// The fewest words a note and an agent's area must share for the agent to be named: one shared word is as likely luck as a match.
pub const MIN_SCORE: usize = 2;
/// How long an offer stays open, and how long a declined text is remembered, in milliseconds.
pub const OPEN_MS: i64 = 30 * 24 * 60 * 60 * 1000;
pub const DECLINED_MS: i64 = 90 * 24 * 60 * 60 * 1000;

/// What an offer carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The note's own text, whole.
    Fact,
    /// Only the note's name and one-line description: for text a risk flag marks and for a note too long for an offer.
    Pointer,
}

/// What may be offered of a note.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    Offer(Kind),
    /// Never offered, with why (shown to the person).
    Never(&'static str),
}

/// A frontmatter value read the way `parse_frontmatter_type` reads the type: blank space before the block is allowed, the key may
/// be nested, and either kind of quote is taken off. `Some("")` is a key that is there with nothing in it: unlike
/// `fit::frontmatter_value`, a key with no value is still found, because the opt-out must not be lost to an empty value.
pub(super) fn front(text: &str, key: &str) -> Option<String> {
    let rest = text.trim_start().strip_prefix("---")?.strip_prefix(['\r', '\n'])?;
    let prefix = format!("{key}:");
    for line in rest.lines() {
        if line.trim_end() == "---" {
            return None;
        }
        if let Some(value) = line.trim_start().strip_prefix(prefix.as_str()) {
            return Some(value.trim().trim_matches(['"', '\'']).trim().to_string());
        }
    }
    None
}

/// What kind of offer a note may be, or why it may not be one.
pub fn classify(name: &str, text: &str) -> Verdict {
    match parse_frontmatter_type(text).as_deref() {
        Some("project" | "reference") => {}
        Some("user") => return Verdict::Never("a note about the person is never offered"),
        Some("feedback") => return Verdict::Never("a note of the person's guidance to this agent is never offered"),
        _ => return Verdict::Never("only a note typed project or reference is offered"),
    }
    // Anything but a plain yes after `pollinate:` keeps the note home: a value that cannot be read is not a permission.
    if front(text, "pollinate").is_some_and(|v| !(v.eq_ignore_ascii_case("true") || v.eq_ignore_ascii_case("yes"))) {
        return Verdict::Never("the note says it is not to be offered");
    }
    if front(text, "pollinated_from").is_some() {
        return Verdict::Never("a note another agent offered is not offered onward");
    }
    if agentmux_common::redact::redact_secrets(text) != text {
        return Verdict::Never("the note holds something shaped like a credential");
    }
    if text.chars().count() > MAX_OFFER_CHARS || !risk_flags(name, text).is_empty() {
        return Verdict::Offer(Kind::Pointer);
    }
    Verdict::Offer(Kind::Fact)
}

/// The one-line description a pointer carries, or `None` when the note has none or the description itself trips a risk flag
/// (the offer is then declined, §5.3).
pub fn pointer_description(name: &str, text: &str) -> Option<String> {
    let description = front(text, "description").filter(|d| !d.is_empty())?;
    risk_flags(name, &description).is_empty().then_some(description)
}

/// An agent as matching sees it: its seat's area and qualifier, and its name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Receiver {
    pub id: String,
    pub name: String,
    pub area: String,
    pub qualifier: String,
}

/// A receiver named on a note's shortlist.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub score: usize,
}

/// Words too common, or too much the note's own furniture, to say what a note is about.
const STOP_WORDS: &[&str] = &[
    "the", "and", "for", "with", "that", "this", "from", "are", "was", "were", "not", "but", "you", "your", "all", "any", "can", "has", "have",
    "had", "its", "one", "our", "out", "who", "how", "why", "when", "what", "will", "use", "uses", "used", "into", "than", "then", "them",
    "they", "there", "their", "also", "only", "just", "each", "per", "via", "see", "note", "notes", "agent", "agents", "name", "description",
    "metadata", "type", "project", "reference",
];

/// The words of a text that say what it is about: lowercase, letters and digits, at least three characters, not a stop word, not
/// all digits.
pub fn words(text: &str) -> BTreeSet<String> {
    text.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() >= 3 && !STOP_WORDS.contains(w) && !w.chars().all(|c| c.is_ascii_digit()))
        .map(str::to_string)
        .collect()
}

fn receiver_words(r: &Receiver) -> BTreeSet<String> {
    let mut all = words(&r.area);
    all.extend(words(&r.qualifier));
    all.extend(words(&r.name));
    all
}

/// The receivers a note may be offered to, best first: those whose area, qualifier and name share at least `MIN_SCORE` of the
/// note's words once the source's own are taken out; never the source; never an agent with no area. At most `SHORTLIST_LEN`, ties
/// broken by id so the choice is stable.
pub fn shortlist(note_name: &str, note_text: &str, source: &Receiver, receivers: &[Receiver]) -> Vec<Candidate> {
    let own = receiver_words(source);
    let mut note = words(note_name);
    note.extend(words(note_text));
    let note: BTreeSet<String> = note.difference(&own).cloned().collect();
    let mut out: Vec<Candidate> = receivers
        .iter()
        .filter(|r| r.id != source.id && !r.area.trim().is_empty())
        .map(|r| Candidate { id: r.id.clone(), score: receiver_words(r).intersection(&note).count() })
        .filter(|c| c.score >= MIN_SCORE)
        .collect();
    out.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.id.cmp(&b.id)));
    out.truncate(SHORTLIST_LEN);
    out
}

/// An offer made before, as the no-echo rule reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Prior {
    pub receiver_id: String,
    pub text_hash: String,
    /// `offered`, `declined`, or any other state (which does not hold the text back).
    pub state: String,
    /// When the offer was made (`offered`) or decided (`declined`).
    pub at_ms: i64,
}

/// Whether a text may be offered to a receiver now: not while an offer for it is open, nor for 90 days after the receiver
/// declined it. `Err` is why not.
pub fn may_offer(prior: &[Prior], receiver_id: &str, text_hash: &str, now_ms: i64) -> Result<(), &'static str> {
    for p in prior.iter().filter(|p| p.receiver_id == receiver_id && p.text_hash == text_hash) {
        match p.state.as_str() {
            "offered" if now_ms < p.at_ms + OPEN_MS => return Err("an offer of this text to this agent is already open"),
            "declined" if now_ms < p.at_ms + DECLINED_MS => return Err("this agent declined this text less than 90 days ago"),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "pollination_match_tests.rs"]
mod tests;
