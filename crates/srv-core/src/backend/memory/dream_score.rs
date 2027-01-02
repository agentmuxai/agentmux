// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The memory score (docs/specs/SPEC_MEMORY_SCORE_2026_12_28.md §2, §3): the share of the text an agent has written down
//! that it can find and use, 0 to 100, counted with no model. Every character is lost for at most one reason, so the score
//! and the reasons' points add up to 100. Reads no file and writes nothing.

use std::collections::{HashMap, HashSet};

use serde::Serialize;

use super::dream_index::{is_conflict_copy, is_index, named};
use super::dream_metrics::{shingles_of, Note};
use super::dream_prompt::INDEX_NAME;
use super::fit::FILE_CAP_CHARS;

/// Under this many characters one unlisted note swings the score by half, so the score is marked small.
pub const SMALL_CHARS: u64 = 2_000;
/// The most notes a reason names in a report.
const MAX_NOTES_NAMED: usize = 20;

/// Characters that can't be used, by reason, in the order the reasons are applied.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Lost {
    /// A conflict copy of a note.
    pub replaced: u64,
    /// A passage an older note of the same memory already has.
    pub repeated: u64,
    /// Beyond the size at which AgentMux asks for a note to be split (`fit.rs`). A delivery lists a note by one line
    /// whatever its size, so this is what a long note costs to use, not text that is cut off.
    pub too_long: u64,
    /// Half of what is left of a note the index doesn't name.
    pub unlisted: u64,
}

impl Lost {
    fn by_reason(&self) -> [u64; 4] {
        [self.replaced, self.repeated, self.too_long, self.unlisted]
    }

    pub fn total(&self) -> u64 {
        self.by_reason().iter().sum()
    }
}

/// The names of the reasons, in the order of `Lost`.
const REASONS: [&str; 4] = ["replaced", "repeated", "too_long", "unlisted"];

/// One note's characters and what of them is lost.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NoteScore {
    pub name: String,
    pub chars: u64,
    pub lost: Lost,
}

/// The characters of a memory, or of many, and what of them is lost.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tally {
    pub chars: u64,
    pub lost: Lost,
}

impl Tally {
    /// Add another memory's text: a fleet's score follows the text, not the average of the agents' scores.
    pub fn add(&mut self, other: &Tally) {
        self.chars += other.chars;
        self.lost.replaced += other.lost.replaced;
        self.lost.repeated += other.lost.repeated;
        self.lost.too_long += other.lost.too_long;
        self.lost.unlisted += other.lost.unlisted;
    }
}

/// The score and the points each reason takes from 100.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Points {
    pub score: u8,
    pub replaced: u8,
    pub repeated: u8,
    pub too_long: u8,
    pub unlisted: u8,
}

/// The score of a tally, rounded down, or `None` for an empty memory. The reasons share `100 - score` by largest
/// remainder, so the five numbers always add up to 100.
pub fn points(t: &Tally) -> Option<Points> {
    if t.chars == 0 {
        return None;
    }
    let lost = t.lost.total().min(t.chars);
    let score = (u128::from(t.chars - lost) * 100 / u128::from(t.chars)) as u8;
    let short = u128::from(100 - score);
    let mut share = [0u8; 4];
    if lost > 0 {
        let total = u128::from(lost);
        let parts = t.lost.by_reason().map(u128::from);
        share = parts.map(|c| (short * c / total) as u8);
        let mut order = [0usize, 1, 2, 3];
        order.sort_by_key(|&i| std::cmp::Reverse(short * parts[i] % total));
        let given: u128 = share.iter().map(|&p| u128::from(p)).sum();
        for &i in order.iter().take((short - given) as usize) {
            share[i] += 1;
        }
    }
    let [replaced, repeated, too_long, unlisted] = share;
    Some(Points { score, replaced, repeated, too_long, unlisted })
}

/// What of each note of one memory is lost. The index files are not notes; `MEMORY.md` says which notes are listed.
pub fn score_notes(notes: &[Note]) -> Vec<NoteScore> {
    let listed: HashSet<String> = notes.iter().find(|n| n.name == INDEX_NAME).map(|n| named(&n.text)).unwrap_or_default().into_iter().collect();
    let mut oldest_first: Vec<&Note> = notes.iter().filter(|n| !is_index(&n.name)).collect();
    oldest_first.sort_by(|a, b| (a.changed_ms, &a.name).cmp(&(b.changed_ms, &b.name)));
    let mut older: HashSet<u64> = HashSet::new();
    oldest_first
        .into_iter()
        .map(|n| {
            let chars = n.text.chars().count() as u64;
            let mut lost = Lost::default();
            if is_conflict_copy(&n.name) {
                // Not added to `older`: a copy must not make the note it copies count as repeated.
                lost.replaced = chars;
            } else {
                if let Some(mine) = shingles_of(&n.text) {
                    let had = mine.iter().filter(|s| older.contains(s)).count() as u64;
                    lost.repeated = chars * had / mine.len() as u64;
                    older.extend(mine);
                }
                let rest = chars - lost.repeated;
                lost.too_long = rest.saturating_sub(FILE_CAP_CHARS as u64);
                if !listed.contains(&n.name) {
                    lost.unlisted = (rest - lost.too_long) / 2;
                }
            }
            NoteScore { name: n.name.clone(), chars, lost }
        })
        .collect()
}

/// The tally of a memory's notes.
pub fn tally(notes: &[NoteScore]) -> Tally {
    let mut out = Tally::default();
    for n in notes {
        out.add(&Tally { chars: n.chars, lost: n.lost });
    }
    out
}

/// For each memory, how many of its characters another memory has too, by five-word runs.
pub fn held_twice(memories: &[Vec<Note>]) -> Vec<u64> {
    let prints: Vec<Vec<(u64, HashSet<u64>)>> = memories
        .iter()
        .map(|notes| {
            notes.iter().filter(|n| !is_index(&n.name)).filter_map(|n| Some((n.text.chars().count() as u64, shingles_of(&n.text)?))).collect()
        })
        .collect();
    // The one memory that has a shingle, or `None` once a second one has it.
    let mut holder: HashMap<u64, Option<usize>> = HashMap::new();
    for (owner, notes) in prints.iter().enumerate() {
        for s in notes.iter().flat_map(|(_, shingles)| shingles) {
            let h = holder.entry(*s).or_insert(Some(owner));
            if *h != Some(owner) {
                *h = None;
            }
        }
    }
    prints
        .iter()
        .map(|notes| {
            notes
                .iter()
                .map(|(chars, shingles)| {
                    let shared = shingles.iter().filter(|s| holder.get(s) == Some(&None)).count() as u64;
                    chars * shared / shingles.len() as u64
                })
                .sum()
        })
        .collect()
}

/// A note behind a reason, with the characters that reason takes from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoteCost {
    pub name: String,
    pub lost_chars: u64,
}

/// One reason text is lost: its points and the notes behind it, the costliest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reason {
    pub reason: &'static str,
    pub points: u8,
    pub chars: u64,
    pub notes: Vec<NoteCost>,
    /// Notes behind this reason beyond the ones named.
    pub more_notes: usize,
}

/// What an agent is told about its own memory.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Report {
    /// `None` for an empty memory.
    pub score: Option<u8>,
    pub chars: u64,
    /// Too little text for the score to say much.
    pub small: bool,
    /// The reasons that take anything, the costliest first.
    pub reasons: Vec<Reason>,
}

/// The report of one memory's notes.
pub fn report(notes: &[Note]) -> Report {
    let scores = score_notes(notes);
    let total = tally(&scores);
    let p = points(&total);
    let shares = p.map_or([0; 4], |p| [p.replaced, p.repeated, p.too_long, p.unlisted]);
    let mut reasons: Vec<Reason> = (0..REASONS.len())
        .filter(|&i| total.lost.by_reason()[i] > 0)
        .map(|i| {
            let mut named: Vec<NoteCost> = scores
                .iter()
                .filter(|n| n.lost.by_reason()[i] > 0)
                .map(|n| NoteCost { name: n.name.clone(), lost_chars: n.lost.by_reason()[i] })
                .collect();
            named.sort_by(|a, b| b.lost_chars.cmp(&a.lost_chars).then_with(|| a.name.cmp(&b.name)));
            let more_notes = named.len().saturating_sub(MAX_NOTES_NAMED);
            named.truncate(MAX_NOTES_NAMED);
            Reason { reason: REASONS[i], points: shares[i], chars: total.lost.by_reason()[i], notes: named, more_notes }
        })
        .collect();
    reasons.sort_by(|a, b| b.chars.cmp(&a.chars));
    Report { score: p.map(|p| p.score), chars: total.chars, small: total.chars < SMALL_CHARS, reasons }
}

#[cfg(test)]
#[path = "dream_score_tests.rs"]
mod tests;
