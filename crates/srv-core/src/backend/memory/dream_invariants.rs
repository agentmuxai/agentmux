// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The rules a Dreams proposal is held to whatever the model says (SPEC_DREAMS_V2 §3.1 rules 1 and 5).
//!
//! `dream_proposal` checks each operation by itself; these rules look at what the memory would be after the operations
//! run. They run without a model, read no file and write nothing:
//! - **An index never loses an entry.** Every note an index file named before, and that still exists afterwards, must be
//!   named by some index file afterwards. This is checked on the final state, so it holds for a rewrite of the index,
//!   for a merge into it and for the removal of an index file alike. (The first real test: a model removed an older index
//!   of 55 notes, 54 of which the current index did not name, without merging it.)
//! - **A rewrite does not shrink silently.** A rewrite or merge whose text is under 60% of what it replaces is refused.
//!   (The same test: a rewritten index came back with 22 current entries gone.) What a merge replaces is measured with a line
//!   that several of its sources say counted once, so copies of a note can become one.

use std::collections::{BTreeMap, HashSet};

use super::dream_index::{is_index, named};
use super::dream_proposal::{Dropped, MemoryFile, Outcome};
use crate::backend::storage::dreams::{op, DreamOp};

/// A rewrite or merge may write at least this share of the bytes it replaces, in percent.
pub const MIN_KEPT_PERCENT: usize = 60;

/// The most lost entries a message names.
const NAMED_AT_MOST: usize = 3;

/// An operation the rules refused: its id and what to show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub op_id: String,
    pub why: String,
}

type Notes = BTreeMap<String, String>;

fn notes_of(files: &[MemoryFile]) -> Notes {
    files.iter().map(|f| (f.name.clone(), f.text.clone())).collect()
}

fn merged_from(o: &DreamOp) -> Vec<String> {
    serde_json::from_str(&o.merged_from).unwrap_or_default()
}

/// The memory's files once the operations have run, in the order they are given.
pub fn after(files: &[MemoryFile], ops: &[DreamOp]) -> BTreeMap<String, String> {
    let mut notes = notes_of(files);
    for o in ops {
        match o.op.as_str() {
            op::ADD | op::REWRITE => {
                notes.insert(o.filename.clone(), o.new_text.clone());
            }
            op::MERGE => {
                for m in merged_from(o) {
                    notes.remove(&m);
                }
                notes.insert(o.filename.clone(), o.new_text.clone());
            }
            op::REMOVE => {
                notes.remove(&o.filename);
            }
            _ => {}
        }
    }
    notes
}

fn index_names(notes: &Notes) -> HashSet<String> {
    notes.iter().filter(|(n, _)| is_index(n)).flat_map(|(_, t)| named(t)).collect()
}

/// Notes an index named before that exist after and that no index names after. `omitted` are files that exist but were
/// not read: they count as existing both times.
pub fn lost_entries(files: &[MemoryFile], omitted: &[String], ops: &[DreamOp]) -> Vec<String> {
    let before = notes_of(files);
    let later = after(files, ops);
    let exists_after = |n: &str| later.contains_key(n) || omitted.iter().any(|o| o == n);
    let named_after = index_names(&later);
    let mut lost: Vec<String> = index_names(&before)
        .into_iter()
        .filter(|n| !is_index(n) && exists_after(n) && !named_after.contains(n))
        .collect();
    lost.sort();
    lost
}

/// What a note says when it is itself finished with. Each phrase names the note, so that a line about something else being
/// done, or about another file, is no such statement.
const SAYS_DONE: [&str; 6] = [
    "this note can be deleted",
    "this note can be removed",
    "this memory can be deleted",
    "this memory can be removed",
    " safe to delete this note",
    " safe to remove this note",
];

/// A passage that denies the end, puts it off, limits who decides it or asks about it says no such thing.
const NOT_YET: [&str; 17] = [
    " not ", "cannot", "n't", "never", "no need", "once ", "when ", "after ", "before ", " if ", "until ", "unless ", "?",
    "nobody", "no one", " only ", "whether",
];

/// Where `low` says `phrase` as whole words: "this note" is not said by "this notebook", "this note-taking app" or "this
/// note's last line".
fn says<'a>(low: &'a str, phrase: &'a str) -> impl Iterator<Item = usize> + 'a {
    low.match_indices(phrase)
        .filter(|(at, found)| !low[at + found.len()..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '-' | '_' | '\'')))
        .map(|(at, _)| at)
}

/// Whether a passage (lowercased, padded) tells its reader to delete the note: "delete this note" opening the passage or
/// a sentence, not inside one that says who may do it or how.
fn tells_to_delete(low: &str) -> bool {
    says(low, "delete this note").any(|at| {
        let lead = low[..at].trim_end();
        let lead = ["please", "you can"].iter().find_map(|w| lead.strip_suffix(w)).unwrap_or(lead).trim_end();
        lead.trim_start_matches([' ', '-', '*', '>', '#']).is_empty() || lead.ends_with(['.', '!'])
    })
}

/// The `status: done` line of the note's frontmatter. The same words further down are about an item, not the note.
fn done_in_frontmatter(text: &str) -> Option<&str> {
    let mut lines = text.lines().map(str::trim);
    if lines.next() != Some("---") {
        return None;
    }
    lines.take_while(|line| *line != "---").find(|line| line.eq_ignore_ascii_case("status: done"))
}

/// Whether a line opens a list item: `- `, `* `, `+ ` or a number with `.` or `)`.
fn opens_item(line: &str) -> bool {
    let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
    ["- ", "* ", "+ "].iter().any(|m| line.starts_with(m)) || (number.len() < line.len() && (number.starts_with(". ") || number.starts_with(") ")))
}

/// The note's text as the passages a reader takes whole: a paragraph, list item or quote wrapped over several lines is one.
/// A heading, a table row and a line of the frontmatter stand alone.
fn passages(text: &str) -> Vec<String> {
    let mut lines = text.lines().map(str::trim).peekable();
    let mut out: Vec<String> = Vec::new();
    if lines.next_if_eq(&"---").is_some() {
        out.extend(lines.by_ref().take_while(|line| *line != "---").map(str::to_string));
    }
    let mut open = false;
    for line in lines {
        let line = line.trim_start_matches(['>', ' ']);
        if line.is_empty() || line.starts_with("```") || line == "---" {
            open = false;
            continue;
        }
        let alone = line.starts_with('#') || line.starts_with('|');
        match out.last_mut() {
            Some(passage) if open && !alone && !opens_item(line) => {
                passage.push(' ');
                passage.push_str(line);
            }
            _ => out.push(line.to_string()),
        }
        open = !alone;
    }
    out
}

/// The passages in which a note says of itself that it is finished with.
pub fn says_done(text: &str) -> Vec<String> {
    let said = passages(text).into_iter().filter(|passage| {
        let low = format!(" {} ", passage.to_lowercase().replace("**", "").replace('\u{2019}', "'"));
        (SAYS_DONE.iter().any(|p| says(&low, p).next().is_some()) || tells_to_delete(&low)) && !NOT_YET.iter().any(|w| low.contains(w))
    });
    done_in_frontmatter(text).map(str::to_string).into_iter().chain(said).collect()
}

/// Whether a rewrite or merge writes under `MIN_KEPT_PERCENT` of the bytes it replaces. A line of a merged file that an earlier
/// source already has is not counted again.
pub fn shrinks(o: &DreamOp) -> bool {
    if o.op != op::REWRITE && o.op != op::MERGE {
        return false;
    }
    // A note that says it is finished with may be cut down: the checker, or the person, judges what stays. An index is no
    // note: a line in it that sounds done speaks of the note it points to.
    if o.op == op::REWRITE && !is_index(&o.filename) && !says_done(&o.base_text).is_empty() {
        return false;
    }
    // A merge of index files is srv's own union by link target: it keeps every entry by construction and is shorter than
    // its sources whenever they repeat each other, so size says nothing about it.
    if o.op == op::MERGE && is_index(&o.filename) && merged_from(o).iter().all(|m| is_index(m)) {
        return false;
    }
    let merged: Vec<serde_json::Value> = serde_json::from_str(&o.merged_bases).unwrap_or_default();
    let mut seen: HashSet<&str> = o.base_text.lines().map(str::trim).collect();
    let mut replaced = o.base_text.len();
    for text in merged.iter().filter_map(|b| b["text"].as_str()) {
        replaced += text.split_inclusive('\n').filter(|l| !seen.contains(l.trim())).map(str::len).sum::<usize>();
        seen.extend(text.lines().map(str::trim));
    }
    replaced > 0 && o.new_text.len() * 100 < replaced * MIN_KEPT_PERCENT
}

/// The lines of `before` that `after` no longer has, trimmed, in order, without blank lines: what a reviewer is shown
/// of a change that took lines away.
pub fn dropped_lines(before: &str, after: &str) -> Vec<String> {
    let kept: HashSet<&str> = after.lines().map(str::trim).collect();
    before.lines().map(str::trim).filter(|l| !l.is_empty() && !kept.contains(l)).map(str::to_string).collect()
}

fn lost_message(lost: &[String]) -> String {
    let shown: Vec<&str> = lost.iter().take(NAMED_AT_MOST).map(String::as_str).collect();
    let more = lost.len().saturating_sub(NAMED_AT_MOST);
    if more > 0 {
        format!("{} and {more} more", shown.join(", "))
    } else {
        shown.join(", ")
    }
}

/// Hold the operations to the rules. Returns the operations that may go on and the ones refused. `Err` when the operations
/// that remain still lose an entry together, which no one of them is to blame for: the whole answer is refused.
pub fn enforce(files: &[MemoryFile], omitted: &[String], ops: Vec<DreamOp>) -> Result<(Vec<DreamOp>, Vec<Refusal>), String> {
    let mut refused = Vec::new();
    let mut kept = Vec::new();
    for o in ops {
        if shrinks(&o) {
            refused.push(Refusal { op_id: o.id.clone(), why: format!("{} would shrink to under {MIN_KEPT_PERCENT}% of what it replaces", o.filename) });
        } else {
            kept.push(o);
        }
    }
    if lost_entries(files, omitted, &kept).is_empty() {
        return Ok((kept, refused));
    }
    // Together they lose an entry. One that loses an entry on its own is the cause: refuse it. A pair that is fine together
    // (a merge into the index and the removal of the copy it took from) is not touched by this, because it was tested first.
    let (breaking, fine): (Vec<DreamOp>, Vec<DreamOp>) = kept.into_iter().partition(|o| !lost_entries(files, omitted, std::slice::from_ref(o)).is_empty());
    for o in breaking {
        let lost = lost_entries(files, omitted, std::slice::from_ref(&o));
        refused.push(Refusal { op_id: o.id.clone(), why: format!("the index would lose the entries for {}", lost_message(&lost)) });
    }
    let still = lost_entries(files, omitted, &fine);
    if still.is_empty() {
        Ok((fine, refused))
    } else {
        Err(format!("together the operations would leave the index without {}", lost_message(&still)))
    }
}

/// `validate`'s outcome with the rules applied: a refused operation moves to `dropped` with why.
pub fn apply_rules(outcome: Outcome, files: &[MemoryFile], omitted: &[String]) -> Result<Outcome, String> {
    let note = outcome.note;
    let decisions = outcome.decisions;
    let gives = outcome.gives;
    let globals = outcome.globals;
    let mut dropped = outcome.dropped;
    let (ops, refused) = enforce(files, omitted, outcome.ops)?;
    for r in refused {
        let index = r.op_id.rsplit_once("-op").and_then(|(_, n)| n.parse().ok()).unwrap_or(usize::MAX);
        dropped.push(Dropped { index, why: r.why });
    }
    dropped.sort_by_key(|d| d.index);
    Ok(Outcome { ops, dropped, note, decisions, gives, globals })
}

#[cfg(test)]
#[path = "dream_invariants_tests.rs"]
mod tests;
