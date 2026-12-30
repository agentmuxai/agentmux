// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The index lines srv writes itself (SPEC_DREAMS_V2 §3.1 rule 2). A note that exists but no index names gets a line built
//! from its own name and description (`dream_index::index_line`), never from a model's text. A model's own line for such a
//! note is taken out of its operations, so no checker is asked to judge a pointer as if it were a fact.
//!
//! It calls no model, reads no file and writes nothing.

use std::collections::{BTreeMap, HashSet};

use serde_json::Value;

use super::dream_index::{index_line, is_conflict_copy, is_index, links, named, with_lines};
use super::dream_invariants::after;
use super::dream_prompt::INDEX_NAME;
use super::dream_proposal::{risk_flags, MemoryFile, Outcome};
use crate::backend::storage::dreams::{op, DreamOp};

const REASON: &str = "index repair: notes the index did not name";

/// The line srv would write for a note; none when the note's own words would be flagged in the index.
fn line_of(f: &MemoryFile) -> Option<String> {
    let line = index_line(f);
    risk_flags(INDEX_NAME, &line).is_empty().then_some(line)
}

/// Every line srv would write for a note among `files`.
pub fn srv_lines(files: &[MemoryFile]) -> HashSet<String> {
    files.iter().filter(|f| !is_index(&f.name)).filter_map(line_of).collect()
}

/// Whether an operation only adds srv's own lines at the end of the index: nothing of it is a model's.
pub fn only_adds_srv_lines(o: &DreamOp, files: &[MemoryFile]) -> bool {
    if o.op != op::REWRITE || o.filename != INDEX_NAME {
        return false;
    }
    let base = o.base_text.trim_end();
    let Some(added) = o.new_text.strip_prefix(base) else { return false };
    // Text joined onto the last line of the index is a change to that line, not a line of its own.
    if !base.is_empty() && !added.starts_with('\n') {
        return false;
    }
    let own = srv_lines(files);
    added.lines().filter(|l| !l.trim().is_empty()).all(|l| own.contains(l))
}

/// The notes a pass read, and the ones its operations write that were not there.
pub fn with_new(files: &[MemoryFile], ops: &[DreamOp]) -> Vec<MemoryFile> {
    let mut all = files.to_vec();
    let new = after(files, ops).into_iter().filter(|(name, _)| !files.iter().any(|f| f.name == *name));
    all.extend(new.map(|(name, text)| MemoryFile { name, hash: String::new(), text }));
    all
}

/// What `o` writes, without the lines srv added to it for notes that are not among `there`. `notes` are the notes whose
/// lines are srv's.
pub fn without_absent(o: &DreamOp, notes: &[MemoryFile], there: &BTreeMap<String, String>) -> String {
    let ours = srv_lines(notes);
    let before: HashSet<&str> = o.base_text.lines().collect();
    o.new_text
        .split_inclusive('\n')
        .filter(|part| {
            let line = part.trim_end_matches(['\r', '\n']);
            before.contains(line) || !ours.contains(line) || links(line).iter().all(|to| there.contains_key(to))
        })
        .collect()
}

/// The notes no index names that are there after `ops`, each with its line: one the pass read that no index named, or one
/// the pass writes and its own index does not name. A conflict copy gets none: it is there to be merged.
fn missing(files: &[MemoryFile], ops: &[DreamOp]) -> Vec<(String, String)> {
    let indexed: HashSet<String> = files.iter().filter(|f| is_index(&f.name)).flat_map(|f| named(&f.text)).collect();
    let later = after(files, ops);
    let named_later: HashSet<String> = later.iter().filter(|(name, _)| is_index(name)).flat_map(|(_, text)| named(text)).collect();
    let was_read = |name: &str| files.iter().any(|f| f.name == name);
    with_new(files, ops)
        .into_iter()
        .filter(|f| !is_index(&f.name) && !is_conflict_copy(&f.name) && !indexed.contains(&f.name) && later.contains_key(&f.name))
        .filter(|f| was_read(&f.name) || !named_later.contains(&f.name))
        .filter_map(|f| line_of(&f).map(|line| (f.name, line)))
        .collect()
}

/// The operation's new text without the lines it adds whose every link is to a note srv writes the line of.
fn without_pointers(o: &DreamOp, ours: &HashSet<&str>) -> String {
    let merged = serde_json::from_str::<Vec<Value>>(&o.merged_bases).unwrap_or_default();
    let before: HashSet<&str> = std::iter::once(o.base_text.as_str())
        .chain(merged.iter().filter_map(|b| b["text"].as_str()))
        .flat_map(str::lines)
        .map(str::trim)
        .collect();
    let mut out: Vec<&str> = o.new_text.lines().collect();
    out.retain(|line| {
        let to = links(line);
        before.contains(line.trim()) || to.is_empty() || !to.iter().all(|t| ours.contains(t.as_str()))
    });
    let mut text = out.join("\n");
    if o.new_text.ends_with('\n') && !text.is_empty() {
        text.push('\n');
    }
    text
}

/// `text` with as many of `lines` added as fit in `max_bytes`, leaving out the notes it names already.
fn add_while_fits(text: &str, lines: &[(String, String)], max_bytes: usize) -> String {
    let have: HashSet<String> = named(text).into_iter().collect();
    let mut out = text.to_string();
    for (_, line) in lines.iter().filter(|(name, _)| !have.contains(name)) {
        let next = with_lines(&out, std::slice::from_ref(line));
        if next.len() > max_bytes {
            break;
        }
        out = next;
    }
    out
}

fn merges_away_the_index(o: &DreamOp) -> bool {
    serde_json::from_str::<Vec<String>>(&o.merged_from).unwrap_or_default().iter().any(|m| m == INDEX_NAME)
}

fn next_index(outcome: &Outcome) -> usize {
    let used = outcome.ops.iter().filter_map(|o| o.id.rsplit_once("-op").and_then(|(_, n)| n.parse::<usize>().ok()));
    used.chain(outcome.dropped.iter().map(|d| d.index)).max().map_or(0, |n| n + 1)
}

/// Give every note the index does not name the line srv builds for it. `files` are the notes the pass read. The lines go at
/// the end of the pass's own change to the index when it has one, and otherwise in an operation of their own.
pub fn apply(outcome: &mut Outcome, files: &[MemoryFile], protected: &[String], max_bytes: usize, dream_id: &str) {
    let Some(index) = files.iter().find(|f| f.name == INDEX_NAME) else { return };
    if protected.contains(&index.name) {
        return;
    }
    let lines = missing(files, &outcome.ops);
    if lines.is_empty() {
        return;
    }
    let ours: HashSet<&str> = lines.iter().map(|(name, _)| name.as_str()).collect();
    let id = next_index(outcome);
    outcome.ops.retain_mut(|o| {
        if !is_index(&o.filename) || o.op == op::REMOVE {
            return true;
        }
        o.new_text = without_pointers(o, &ours);
        o.op != op::REWRITE || o.new_text.trim_end() != o.base_text.trim_end()
    });
    if let Some(o) = outcome.ops.iter_mut().find(|o| o.filename == INDEX_NAME) {
        if o.op != op::REMOVE {
            o.new_text = add_while_fits(&o.new_text, &lines, max_bytes);
        }
        return;
    }
    if outcome.ops.iter().any(merges_away_the_index) {
        return;
    }
    let new_text = add_while_fits(&index.text, &lines, max_bytes);
    if new_text == index.text {
        return;
    }
    outcome.ops.push(DreamOp {
        id: format!("{dream_id}-op{id}"),
        dream_id: dream_id.to_string(),
        seq: 0,
        op: op::REWRITE.to_string(),
        filename: index.name.clone(),
        merged_from: "[]".to_string(),
        base_hash: index.hash.clone(),
        base_text: index.text.clone(),
        new_text,
        reason: REASON.to_string(),
        evidence: "[]".to_string(),
        flags: "[]".to_string(),
        applied_version_id: String::new(),
        merged_bases: "[]".to_string(),
    });
}

#[cfg(test)]
#[path = "dream_index_repair_tests.rs"]
mod tests;
