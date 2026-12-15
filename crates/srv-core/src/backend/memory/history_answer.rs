// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model's answer to a history chunk, checked (SPEC_DREAMS_V2 §5.4). The answer is data: one JSON object, validated field
//! by field, and an entry is kept only when srv can verify where it comes from. Nothing the model says is trusted for what it
//! claims about itself.
//!
//! - The object is read as the first complete one, with or without a fence (`dream_proposal::split_answer`); text after it is
//!   kept as the model's note and used for nothing. Text before it, an unclosed object and a second object are refused.
//! - More entries than `MAX_ENTRIES` refuse the whole answer. Otherwise each entry is kept or dropped with a named reason.
//! - An entry is kept when its kind is one of the four, its text is one or two sentences, its topic is one the agent already
//!   has or one the answer names, its link holds (`history_links::verify` against the lines the prompt carried: a session that
//!   ended, a range with trusted text in it, a quote found word for word), and it is not a repeat of one already known.
//!
//! Pure: it reads nothing and writes nothing. What it returns is what the runner records.

use serde::Deserialize;

use super::dream_proposal::split_answer;
use super::dream_record::{RecordLine, SessionSpan};
use super::history_links::{verify, Claim};
use super::history_prompt::{MAX_ENTRIES, MAX_TEXT_CHARS};
use crate::backend::storage::history_layer::{kind, Topic};

/// The longest a topic's name may be, and a description, in characters.
const MAX_NAME_CHARS: usize = 80;
const MAX_DESCRIPTION_CHARS: usize = 200;
/// The most new topics an answer may name; later ones are ignored.
const MAX_NEW_TOPICS: usize = 12;

#[derive(Deserialize)]
struct Answer {
    #[serde(default)]
    topics: Vec<WantedTopic>,
    #[serde(default)]
    entries: Vec<WantedEntry>,
}

#[derive(Deserialize)]
struct WantedTopic {
    name: String,
    #[serde(default)]
    description: String,
}

#[derive(Deserialize)]
struct WantedEntry {
    topic: String,
    kind: String,
    text: String,
    first_pos: u32,
    last_pos: u32,
    quote: String,
}

/// What the answer is checked against.
pub struct Context<'a> {
    /// The session the chunk is of.
    pub session_id: &'a str,
    /// The record's sessions of the agent (the link check needs the session to have ended).
    pub sessions: &'a [SessionSpan],
    /// The lines the prompt carried.
    pub carried: &'a [RecordLine],
    /// The agent's topics so far.
    pub known_topics: &'a [Topic],
    /// The texts of entries the agent already has: an entry that says the same is a repeat.
    pub known_texts: &'a [String],
}

/// A topic the answer names that the agent does not have yet.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTopic {
    pub name: String,
    pub description: String,
}

/// An entry that passed, ready to be recorded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeptEntry {
    /// The topic's name: an existing topic's own spelling, or a new topic's.
    pub topic: String,
    pub kind: String,
    pub text: String,
    pub first_pos: u32,
    pub last_pos: u32,
    pub quote: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    pub index: usize,
    /// A fixed name, counted in the pass's record.
    pub why: &'static str,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    /// New topics some kept entry is filed under.
    pub topics: Vec<NewTopic>,
    pub entries: Vec<KeptEntry>,
    pub dropped: Vec<Dropped>,
    /// What followed the object, for the record.
    pub note: String,
}

/// Lower case with runs of white space made one, so a repeat is found whatever its spacing or case.
pub(super) fn folded(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

fn clip(s: &str, max: usize) -> String {
    s.trim().chars().take(max).collect()
}

/// The answer, checked. `Err` when it is not the schema at all or carries more entries than allowed: the whole answer is
/// discarded. Otherwise each entry is kept or dropped with why.
pub fn validate(raw: &str, ctx: &Context) -> Result<Outcome, String> {
    let (object, note) = split_answer(raw).map_err(|e| format!("not the schema: {e}"))?;
    let answer: Answer = serde_json::from_str(object).map_err(|e| format!("not the schema: {e}"))?;
    if answer.entries.len() > MAX_ENTRIES {
        return Err(format!("{} entries, at most {MAX_ENTRIES} allowed", answer.entries.len()));
    }
    let mut out = Outcome { note, ..Outcome::default() };

    // The topics an entry may use: the agent's own, then the answer's new ones.
    let mut named: Vec<NewTopic> = Vec::new();
    for t in answer.topics.iter().take(MAX_NEW_TOPICS) {
        let name = clip(&t.name, MAX_NAME_CHARS);
        let known = ctx.known_topics.iter().any(|k| folded(&k.name) == folded(&name)) || named.iter().any(|n| folded(&n.name) == folded(&name));
        if !name.is_empty() && !known {
            named.push(NewTopic { name, description: clip(&t.description, MAX_DESCRIPTION_CHARS) });
        }
    }
    let mut seen: Vec<String> = ctx.known_texts.iter().map(|t| folded(t)).collect();
    let mut used: Vec<String> = Vec::new();
    for (index, w) in answer.entries.iter().enumerate() {
        let mut reject = |why: &'static str| out.dropped.push(Dropped { index, why });
        if !kind::ALL.contains(&w.kind.as_str()) {
            reject("unknown_kind");
            continue;
        }
        let text = w.text.trim();
        if text.is_empty() {
            reject("empty_text");
            continue;
        }
        if text.chars().count() > MAX_TEXT_CHARS {
            reject("text_too_long");
            continue;
        }
        let wanted = folded(&w.topic);
        let topic = ctx
            .known_topics
            .iter()
            .map(|k| k.name.as_str())
            .chain(named.iter().map(|n| n.name.as_str()))
            .find(|n| !wanted.is_empty() && folded(n) == wanted);
        let Some(topic) = topic else {
            reject("unknown_topic");
            continue;
        };
        let claim = Claim { session_id: ctx.session_id, first_pos: w.first_pos, last_pos: w.last_pos, quote: &w.quote };
        if let Err(e) = verify(&claim, ctx.sessions, ctx.carried) {
            reject(e.name());
            continue;
        }
        let key = folded(text);
        if seen.contains(&key) {
            reject("duplicate");
            continue;
        }
        seen.push(key);
        used.push(folded(topic));
        let entry = KeptEntry { topic: topic.to_string(), kind: w.kind.clone(), text: text.to_string(), first_pos: w.first_pos, last_pos: w.last_pos, quote: w.quote.trim().to_string() };
        out.entries.push(entry);
    }
    out.topics = named.into_iter().filter(|n| used.contains(&folded(&n.name))).collect();
    Ok(out)
}

#[cfg(test)]
#[path = "history_answer_tests.rs"]
mod tests;
