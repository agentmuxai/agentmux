// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a Dreams pass knows about a memory's index files, without a model (SPEC_DREAMS_V2 §3.1 rules 2 and 3).
//!
//! An index is `MEMORY.md` and any `MEMORY__conflict_*.md` copy of it: a list of lines, each pointing at a note. This
//! module reads the notes an index names, merges indexes by link target (so the union of two indexes is made by srv, never
//! by the model's text), and builds the line an index lacks for a note from that note's own frontmatter. It reads no
//! file and writes nothing.

use std::collections::HashSet;

use super::dream_prompt::INDEX_NAME;
use super::dream_proposal::{valid_name, MemoryFile};

/// The longest description a built index line carries, in characters.
const MAX_LINE_DESCRIPTION: usize = 150;

/// An index file: `MEMORY.md`, or a conflict copy of it.
pub fn is_index(name: &str) -> bool {
    name == INDEX_NAME || (name.starts_with("MEMORY__conflict_") && name.ends_with(".md"))
}

/// A conflict copy of any file (the sync keeps both versions when two writers collide).
pub fn is_conflict_copy(name: &str) -> bool {
    name.contains("__conflict_")
}

/// The memory files a line points at, in order: each `[text](name.md)` whose target is a plain memory file name. An
/// anchor after `#` is not part of the name.
pub fn links(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = line;
    while let Some(i) = rest.find("](") {
        let after = &rest[i + 2..];
        let Some(j) = after.find(')') else { break };
        let target = after[..j].trim().split('#').next().unwrap_or("");
        if valid_name(target) {
            out.push(target.to_string());
        }
        rest = &after[j + 1..];
    }
    out
}

/// Every note the text names, in order, once each.
pub fn named(text: &str) -> Vec<String> {
    let mut seen = HashSet::new();
    text.lines().flat_map(links).filter(|t| seen.insert(t.clone())).collect()
}

/// The union of indexes: `survivor` as it is, then each line of `others` that names a note the result does not name yet,
/// and each line with no link that the result does not already have. Nothing the survivor says is changed or reordered,
/// and nothing an other says is dropped, except a line whose notes are all named already.
pub fn merge_indexes(survivor: &str, others: &[&str]) -> String {
    let mut out = survivor.trim_end().to_string();
    let mut have_names: HashSet<String> = named(survivor).into_iter().collect();
    let mut have_lines: HashSet<String> = survivor.lines().map(|l| l.trim().to_string()).collect();
    for other in others {
        for raw in other.lines() {
            let line = raw.trim_end();
            if line.trim().is_empty() {
                continue;
            }
            let targets = links(line);
            let is_new = if targets.is_empty() { !have_lines.contains(line.trim()) } else { targets.iter().any(|t| !have_names.contains(t)) };
            if !is_new {
                continue;
            }
            if !out.is_empty() {
                out.push('\n');
            }
            out.push_str(line);
            have_names.extend(targets);
            have_lines.insert(line.trim().to_string());
        }
    }
    out.push('\n');
    out
}

/// The `name` and `description` of a note's frontmatter, when it has one.
fn frontmatter(text: &str) -> (Option<String>, Option<String>) {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return (None, None);
    }
    let (mut name, mut description) = (None, None);
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = value.trim().trim_matches(|c: char| c == '"' || c == '\'').trim().to_string();
        match key.trim() {
            "name" if !value.is_empty() => name = Some(value),
            "description" if !value.is_empty() => description = Some(value),
            _ => {}
        }
    }
    (name, description)
}

/// The first line of a note's body, after its frontmatter.
fn first_body_line(text: &str) -> String {
    let body = match text.strip_prefix("---") {
        Some(rest) => rest.split_once("\n---").map_or("", |(_, b)| b),
        None => text,
    };
    body.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or_default().to_string()
}

/// The index line for a note: its own frontmatter name and description, `- [name](file.md) — description`. No model
/// text is in it.
pub fn index_line(file: &MemoryFile) -> String {
    let (name, description) = frontmatter(&file.text);
    let title = name.unwrap_or_else(|| file.name.trim_end_matches(".md").to_string());
    let hook = description.unwrap_or_else(|| first_body_line(&file.text));
    let hook: String = hook.chars().filter(|c| *c != '\n' && *c != '\r').take(MAX_LINE_DESCRIPTION).collect();
    if hook.trim().is_empty() {
        format!("- [{title}]({})", file.name)
    } else {
        format!("- [{title}]({}) — {}", file.name, hook.trim())
    }
}

/// The lines the index lacks: one per note that no index file names, in the order of `files`. `indexed` is every name an
/// index file names.
pub fn missing_lines(files: &[MemoryFile], indexed: &HashSet<String>) -> Vec<String> {
    files.iter().filter(|f| !is_index(&f.name) && !indexed.contains(&f.name)).map(index_line).collect()
}

/// The index text with `lines` added at its end.
pub fn with_lines(index: &str, lines: &[String]) -> String {
    let mut out = index.trim_end().to_string();
    for l in lines {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(l);
    }
    out.push('\n');
    out
}

#[cfg(test)]
#[path = "dream_index_tests.rs"]
mod tests;
