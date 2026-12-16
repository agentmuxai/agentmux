// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a Global Memory dream may read and change (docs/specs/SPEC_DREAMS_V2_AUTONOMOUS_PASSES_AND_HISTORY_2026_12_09.md §2.5,
//! step 5c). Global Memory is not a folder of files but entries (a name and instructions) that every agent reads, so a pass over
//! it sees each entry as a file named after the entry's id, whose text is the entry's title and its instructions, and writes
//! an entry back only through the ordinary versioned write. Pure, so the rules are tested without a server.
//!
//! Three rules decide what a pass may touch, all of them stricter than a personal memory's:
//! - **Which entries it sees** (`eligible`): not the AgentMux-owned tier, not a seeded workspace default (it is re-seeded at
//!   start), and not an entry about security or one that is written for people outside the machine (`protected`). Without the
//!   disclosure scan of step 5d, a rewrite of an entry meant for an outside assistant could carry private text out.
//! - **What a rewrite may keep of the words inside quotation marks** (`check_quotes`): many entries carry a person's exact
//!   words in quotes. A rewrite that changes or drops any quoted span the old text had is refused before it reaches a review,
//!   because a changed quote puts words in someone's mouth. Removing an entry drops its quotes, so it is refused too.
//! - **How much a pass may do** (`MAX_OPS`).

use crate::backend::storage::bundles::Bundle;

/// The most operations a Global pass may propose (a personal pass: 24).
pub const MAX_OPS: usize = 12;

/// Words that mark an entry a pass leaves alone, matched in its name without regard to case: security rules and what is written
/// to be read outside the machine. A floor, not a list of everything sensitive: the entries a person marks as protected are a
/// later addition, and until the disclosure scan (step 5d) a Global pass never applies on its own.
const PROTECTED_WORDS: [&str; 7] = ["security", "jekt", "outside assistant", "credential", "vault", "public vs private", "never publish"];

/// Whether an entry is one a pass must leave alone.
pub fn protected(name: &str) -> bool {
    let name = name.to_lowercase();
    PROTECTED_WORDS.iter().any(|w| name.contains(w))
}

/// Whether a Global pass sees an entry at all.
pub fn eligible(entry: &Bundle) -> bool {
    entry.is_global && !entry.is_system && !entry.id.starts_with("seed-") && !protected(&entry.name)
}

/// The file name an entry has in a pass: its id, which is stable when the entry is renamed. An id with anything outside
/// letters, digits, `-` and `_` is not offered (it could not be told apart from a path).
pub fn file_name(entry_id: &str) -> Option<String> {
    let safe = !entry_id.is_empty() && entry_id.len() <= 80 && entry_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    safe.then(|| format!("{entry_id}.md"))
}

/// The entry's id a file name stands for.
pub fn entry_id(file: &str) -> Option<&str> {
    let id = file.strip_suffix(".md")?;
    file_name(id).map(|_| id)
}

/// An entry as the text of its file: its title on the first line and its instructions after a blank line.
pub fn render(name: &str, instructions: &str) -> String {
    if instructions.is_empty() {
        format!("# {name}")
    } else {
        format!("# {name}\n\n{instructions}")
    }
}

/// The instructions a file text holds for an entry named `name`. The title is the entry's name and a pass never changes it, so
/// a text whose first line is not that title is refused.
pub fn instructions_of(text: &str, name: &str) -> Result<String, String> {
    let title = format!("# {name}");
    if text == title {
        return Ok(String::new());
    }
    text.strip_prefix(&format!("{title}\n\n")).map(str::to_string).ok_or_else(|| "a Global entry keeps its title: the first line must stay as it was".to_string())
}

/// The spans inside quotation marks, straight (`"…"`) or curly (`“…”`), in the order they appear. A span does not cross a
/// blank line, so one stray quotation mark cannot pair with another paragraph's.
pub fn quoted_spans(text: &str) -> Vec<String> {
    let mut spans = Vec::new();
    for paragraph in text.split("\n\n") {
        let mut open: Option<usize> = None;
        for (i, c) in paragraph.char_indices() {
            match (open, c) {
                (None, '"' | '“') => open = Some(i + c.len_utf8()),
                (Some(start), '"' | '”') => {
                    if i > start {
                        spans.push(paragraph[start..i].to_string());
                    }
                    open = None;
                }
                _ => {}
            }
        }
    }
    spans
}

/// Whether `new` still has, in quotation marks, every quoted span `old` had, word for word (`None`: the entry is removed, which keeps none). `Err` names
/// how many spans were changed or dropped and shows the first.
pub fn check_quotes(old: &str, new: Option<&str>) -> Result<(), String> {
    // Each span the old text had is matched against one span of the new text, so a quote kept once of two does not cover both.
    let mut kept = new.map(quoted_spans).unwrap_or_default();
    let lost: Vec<String> = quoted_spans(old)
        .into_iter()
        .filter(|span| match kept.iter().position(|k| k == span) {
            Some(at) => {
                kept.swap_remove(at);
                false
            }
            None => true,
        })
        .collect();
    let Some(first) = lost.first() else { return Ok(()) };
    let shown: String = first.chars().take(60).collect();
    let more = if first.chars().count() > 60 { "…" } else { "" };
    Err(format!("it changes or drops {} quoted span(s) the entry had, such as \"{shown}{more}\": words inside quotation marks are kept exactly", lost.len()))
}

#[cfg(test)]
#[path = "global_dream_tests.rs"]
mod tests;
