// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A pass must not lose facts (SPEC_MEMORY_SCORE_2026_12_28.md §5): each exact string of the text an operation removes or
//! rewrites is still in the memory afterwards, or a person decides. No model judges this.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use regex::Regex;

use super::dream_index::is_index;
use super::dream_invariants::{after, says_done};
use super::dream_proposal::MemoryFile;
use crate::backend::storage::dreams::{op, DreamOp};

/// Names in code marks, quoted words, links, paths, dates, and numbers of three or more digits. One group each.
static EXACT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"`([^`\n]{2,80})`",
        r#"|"([^"\n]{2,80})""#,
        r"|“([^”\n]{2,80})”",
        r#"|(https?://[^\s<>"'`)\]]+)"#,
        r"|\]\(([^)\s]+)\)",
        // A path: from a drive, `~` or `.`; from `/` or of three parts; or ending in a file name. "and/or" is none.
        r"|((?:[A-Za-z]:|~|\.{1,2})[\\/][\w.\-\\/]*\w|/[\w.\-]+(?:/[\w.\-]+)+|[\w.\-]+(?:[\\/][\w.\-]+){2,}|(?:[\w\-]+[\\/])+[\w\-]+\.[A-Za-z]\w*)",
        r"|(\d{4}-\d{2}-\d{2})",
        r"|(\d+(?:[.,]\d+)+|\d{3,})",
    ))
    .expect("the pattern is fixed")
});

/// The most lost strings a flag names, and the most characters of each.
const SHOWN: usize = 5;
const SHOWN_CHARS: usize = 40;

/// Where retired notes go: a folder beside the memory folder, not in it, so nothing in it is loaded at start or scored.
pub const ARCHIVE_DIR: &str = "memory-archive";

/// A retired note's file name there: one per pass and note, so no pass writes over another's.
pub fn archive_name(dream_id: &str, file: &str) -> String {
    format!("{dream_id}-{file}")
}

/// Whether the operation retires a whole note that says it is finished with. Its text is archived, so nothing is lost;
/// the archive counts for no other change.
pub fn retires_finished(o: &DreamOp) -> bool {
    o.op == op::REMOVE && !is_index(&o.filename) && !says_done(&o.base_text).is_empty()
}

/// A note without its frontmatter, which describes it and is rewritten with it.
fn body(text: &str) -> &str {
    let opened = text.strip_prefix("---\n").or_else(|| text.strip_prefix("---\r\n"));
    opened.and_then(|rest| rest.split_once("\n---")).map_or(text, |(_, body)| body)
}

fn exact(text: &str) -> impl Iterator<Item = &str> {
    EXACT.captures_iter(body(text)).filter_map(|c| {
        let found = c.iter().skip(1).flatten().next()?.as_str().trim_end_matches(['.', ',', ';', ':']);
        // "1,2" is a list, not a number.
        let short = found.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',')) && found.chars().filter(char::is_ascii_digit).count() < 3;
        (!short && !found.is_empty()).then_some(found)
    })
}

/// Whether `text` has `s`, not as part of a longer number.
fn holds(text: &str, s: &str) -> bool {
    let digit = |c: Option<char>| c.is_some_and(|c| c.is_ascii_digit());
    text.match_indices(s).any(|(at, _)| {
        !(s.starts_with(|c: char| c.is_ascii_digit()) && digit(text[..at].chars().next_back()))
            && !(s.ends_with(|c: char| c.is_ascii_digit()) && digit(text[at + s.len()..].chars().next()))
    })
}

/// The texts an operation takes out of the memory: what it rewrites or removes, and what it merges.
fn taken(o: &DreamOp) -> Vec<String> {
    if o.op != op::REWRITE && o.op != op::REMOVE && o.op != op::MERGE {
        return Vec::new();
    }
    let merged: Vec<serde_json::Value> = serde_json::from_str(&o.merged_bases).unwrap_or_default();
    let merged = merged.iter().filter_map(|m| m["text"].as_str()).map(str::to_string);
    std::iter::once(o.base_text.clone()).chain(merged).collect()
}

/// The operations that would lose a string, each with what it loses. One that counted on an operation held here is held
/// too. `excused` ones run whatever they take. A file in `omitted` was not read, so nothing counts as being in it.
pub fn losing(files: &[MemoryFile], omitted: &[String], ops: &[DreamOp], excused: impl Fn(&DreamOp) -> bool) -> Vec<(String, Vec<String>)> {
    // A note of this memory, named, is no fact: the index rule looks after those.
    let names: HashSet<&str> = files.iter().map(|f| f.name.as_str()).chain(omitted.iter().map(String::as_str)).chain(ops.iter().map(|o| o.filename.as_str())).collect();
    let mut going = ops.to_vec();
    let mut held = Vec::new();
    loop {
        let later = after(files, &going);
        let round: Vec<(String, Vec<String>)> = going
            .iter()
            .filter(|o| !excused(o))
            .filter_map(|o| {
                let texts = taken(o);
                let lost: BTreeSet<&str> = texts
                    .iter()
                    .flat_map(|t| exact(t))
                    .filter(|s| !names.contains(s.trim_start_matches("./")) && !later.values().any(|t| holds(t, s)))
                    .collect();
                (!lost.is_empty()).then(|| (o.id.clone(), lost.into_iter().map(str::to_string).collect()))
            })
            .collect();
        if round.is_empty() {
            return held;
        }
        going.retain(|o| !round.iter().any(|(id, _)| *id == o.id));
        held.extend(round);
    }
}

/// What the change is marked with, naming what it would lose.
pub fn flag_of(lost: &[String]) -> String {
    let shown: Vec<String> = lost.iter().take(SHOWN).map(|s| s.chars().take(SHOWN_CHARS).collect()).collect();
    match lost.len().saturating_sub(SHOWN) {
        0 => format!("loses: {}", shown.join(", ")),
        more => format!("loses: {} and {more} more", shown.join(", ")),
    }
}

/// Flag each operation that would lose a string: a flagged operation is one only a person applies. With `archives` (a
/// personal memory) a finished note goes to the archive instead, and its reason says where.
pub fn flag_losses(files: &[MemoryFile], omitted: &[String], ops: &mut [DreamOp], archives: bool) {
    let lost = losing(files, omitted, ops, |o| archives && retires_finished(o));
    for o in ops.iter_mut() {
        if let Some((_, lost)) = lost.iter().find(|(id, _)| *id == o.id) {
            let mut flags: Vec<String> = serde_json::from_str(&o.flags).unwrap_or_default();
            flags.push(flag_of(lost));
            o.flags = serde_json::json!(flags).to_string();
        }
        if archives && retires_finished(o) {
            let (name, chars) = (archive_name(&o.dream_id, &o.filename), o.base_text.chars().count());
            let kept = format!("{} Its text is kept in {ARCHIVE_DIR}/{name}, beside the memory folder ({chars} characters).", o.reason);
            o.reason = kept.trim_start().to_string();
        }
    }
}

#[cfg(test)]
#[path = "dream_guard_tests.rs"]
mod tests;
