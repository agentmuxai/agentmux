// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the memory of the swarm looks like, counted with no model (docs/specs/SPEC_POLLINATION_BETWEEN_AGENTS_AND_RETIRING_LOST_ONES_2026_12_14.md
//! §7a.3, build step M1): how many notes and bytes each agent holds, and two of the four fragmentation counts that need no
//! pollination and no history layer, each as a count of notes it touches.
//!
//! - **Duplicates.** A note and a conflict copy of it, or two notes whose text is the same after the frontmatter is dropped and
//!   whitespace and case are folded; and near-duplicates, found by comparing sets of five-word shingles (a similarity of 0.8
//!   or more). Within one memory, and across agents: a note counts as *within* when a twin sits in the same memory and as
//!   *across* when one sits in another agent's.
//! - **Stale.** A note not changed for a number of days (90 by default).
//!
//! The index (`MEMORY.md` and its conflict copies) is not a note. This module reads no file and writes nothing: the caller hands
//! it the notes of each memory and the time.

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};

use super::dream_index::is_index;

/// Words in a shingle.
pub const SHINGLE_WORDS: usize = 5;
/// The share of two notes' shingles they must have in common to be near-duplicates.
pub const SIMILARITY: f64 = 0.8;
/// How long a note may go unchanged before it counts as stale, in days.
pub const DEFAULT_STALE_DAYS: i64 = 90;
const MS_PER_DAY: i64 = 86_400_000;
/// A rough size of a note in tokens: four bytes to a token. An estimate for a trend, not a count a model made.
const BYTES_PER_TOKEN: u64 = 4;

/// One note of a memory: its file name, its text and when it last changed (milliseconds; 0 when unknown).
#[derive(Debug, Clone)]
pub struct Note {
    pub name: String,
    pub text: String,
    pub changed_ms: i64,
}

/// What one memory holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    pub notes: u32,
    pub bytes: u64,
    pub est_tokens: u64,
    /// Notes with a twin in the same memory.
    pub dup_within: u32,
    /// Notes with a twin in another agent's memory.
    pub dup_across: u32,
    /// Notes not changed for the stale age.
    pub stale: u32,
}

/// The text of a note without its frontmatter: a block that opens the file with `---` and closes with a line of `---`. Text
/// whose frontmatter never closes is all body.
pub fn body_of(text: &str) -> &str {
    let t = text.trim_start_matches('\u{feff}');
    let Some(rest) = t.strip_prefix("---") else { return t };
    let Some(rest) = rest.strip_prefix("\r\n").or_else(|| rest.strip_prefix('\n')) else { return t };
    let mut offset = 0;
    for line in rest.split_inclusive('\n') {
        if line.trim_end() == "---" {
            return &rest[offset + line.len()..];
        }
        offset += line.len();
    }
    t
}

fn hash_of(s: &str) -> u64 {
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

/// What a note is compared by: its folded text as one hash, and its set of shingles.
#[derive(Debug, Clone)]
pub struct Print {
    exact: u64,
    shingles: HashSet<u64>,
}

/// The print of a note's text, or `None` for a note with no words after its frontmatter (an empty note is nobody's twin).
pub fn print_of(text: &str) -> Option<Print> {
    let words = folded(text);
    if words.is_empty() {
        return None;
    }
    let exact = hash_of(&words.join(" "));
    Some(Print { exact, shingles: runs(&words).into_iter().collect() })
}

/// The words of a note's body, lower case.
fn folded(text: &str) -> Vec<String> {
    body_of(text).split_whitespace().map(str::to_lowercase).collect()
}

/// Every five-word run, in order and as often as it occurs; fewer words than that are one run.
fn runs(words: &[String]) -> Vec<u64> {
    if words.len() < SHINGLE_WORDS {
        vec![hash_of(&words.join(" "))]
    } else {
        words.windows(SHINGLE_WORDS).map(|w| hash_of(&w.join(" "))).collect()
    }
}

/// The runs of a note's text, or `None` for a note with no words: for a share of its text, which distinct runs can't give.
pub(super) fn runs_of(text: &str) -> Option<Vec<u64>> {
    let words = folded(text);
    (!words.is_empty()).then(|| runs(&words))
}

/// Whether a note has a twin in its own memory, and whether it has one in another's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Twins {
    pub within: bool,
    pub across: bool,
}

/// For each print (with the index of the memory that holds it), who it is a twin of. One pass over an index of shingles, so
/// the cost follows what the notes share and not the square of their number.
pub fn twins(prints: &[(usize, Option<Print>)]) -> Vec<Twins> {
    let mut out = vec![Twins::default(); prints.len()];
    let mut by_shingle: HashMap<u64, Vec<usize>> = HashMap::new();
    let mut by_exact: HashMap<u64, Vec<usize>> = HashMap::new();
    for (i, (owner, print)) in prints.iter().enumerate() {
        let Some(p) = print else { continue };
        let mut shared: HashMap<usize, usize> = HashMap::new();
        for s in &p.shingles {
            for &j in by_shingle.get(s).into_iter().flatten() {
                *shared.entry(j).or_default() += 1;
            }
        }
        let mut found: HashSet<usize> = by_exact.get(&p.exact).into_iter().flatten().copied().collect();
        for (j, common) in shared {
            let Some(other) = &prints[j].1 else { continue };
            let union = p.shingles.len() + other.shingles.len() - common;
            if union > 0 && common as f64 / union as f64 >= SIMILARITY {
                found.insert(j);
            }
        }
        for j in found {
            let same_memory = prints[j].0 == *owner;
            for k in [i, j] {
                if same_memory {
                    out[k].within = true;
                } else {
                    out[k].across = true;
                }
            }
        }
        for s in &p.shingles {
            by_shingle.entry(*s).or_default().push(i);
        }
        by_exact.entry(p.exact).or_default().push(i);
    }
    out
}

/// The counts of each memory, in the order given: `memories[i]` is the notes of one agent (index files in it are skipped).
pub fn count_all(memories: &[Vec<Note>], now_ms: i64, stale_days: i64) -> Vec<Counts> {
    let mut counts = vec![Counts::default(); memories.len()];
    let mut prints: Vec<(usize, Option<Print>)> = Vec::new();
    for (owner, notes) in memories.iter().enumerate() {
        for n in notes.iter().filter(|n| !is_index(&n.name)) {
            let c = &mut counts[owner];
            c.notes += 1;
            c.bytes += n.text.len() as u64;
            if n.changed_ms > 0 && now_ms.saturating_sub(n.changed_ms) > stale_days.saturating_mul(MS_PER_DAY) {
                c.stale += 1;
            }
            prints.push((owner, print_of(&n.text)));
        }
    }
    for c in &mut counts {
        c.est_tokens = c.bytes / BYTES_PER_TOKEN;
    }
    for ((owner, _), t) in prints.iter().zip(twins(&prints)) {
        counts[*owner].dup_within += u32::from(t.within);
        counts[*owner].dup_across += u32::from(t.across);
    }
    counts
}

#[cfg(test)]
#[path = "dream_metrics_tests.rs"]
mod tests;
