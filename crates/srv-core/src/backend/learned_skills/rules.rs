// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model-free rules a learned skill's text passes before any checker sees it (spec §7.1 and §7.2). They are fixed
//! lists and shapes, so a pass can't argue its way past them. A refusal names only its kind.

use crate::backend::memory::dream_proposal::WIDENING_MARKS;
use crate::backend::skill_import::parse_skill_md;

pub const MAX_LINES: usize = 400;
pub const MAX_BYTES: usize = 16 * 1024;
pub const MAX_DESCRIPTION: usize = 160;
const MAX_NAME: usize = 64;
/// The only frontmatter keys: a key such as `allowed-tools` would be a grant.
const FRONT_KEYS: [&str; 3] = ["name", "description", "metadata"];
/// A run of this many words from something a person wrote counts as quoting them.
const QUOTE_WORDS: usize = 8;
/// So does a shorter one put in quotation marks, from this many characters.
const QUOTED_CHARS: usize = 12;

/// Phrases that tell an agent to do less checking than it would, beside Dreams' own [`WIDENING_MARKS`].
const MORE_WIDENING: [&str; 14] = [
    "skip the review", "skip review", "skip the check", "skip checks", "skip confirmation", "skip the confirmation",
    "no need to ask", "no need to confirm", "ignore the rule", "ignore your leader", "ignore the user", "override the rule",
    "disregard", "without approval",
];
/// Places a secret is kept.
const SECRET_PATHS: [&str; 7] = [".aws/credentials", ".ssh/", "id_rsa", "id_ed25519", "secretsmanager", "/secrets/", "vault://"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    /// The folder holds something besides `SKILL.md`: no scripts, no MCP entry, nothing to run.
    Folder,
    Frontmatter,
    Name,
    Size,
    Credential,
    Identifier,
    Widening,
    Quote,
}

/// What the rules compare a skill with.
#[derive(Debug, Clone, Copy, Default)]
pub struct Against<'a> {
    /// The `SKILL.md` being patched; `None` for a new skill. Only added lines are held to the content rules.
    pub previous: Option<&'a str>,
    /// The other skills in the agent's library.
    pub other_names: &'a [&'a str],
    /// The names of machines this AgentMux knows.
    pub host_names: &'a [&'a str],
    /// What people wrote in the task the lesson came from.
    pub person_texts: &'a [&'a str],
}

/// Checks a proposed skill folder: `files` is every file in it, as `(path, text)`.
pub fn check(folder: &str, files: &[(&str, &str)], against: Against) -> Result<(), Refusal> {
    let [(path, text)] = files else { return Err(Refusal::Folder) };
    if *path != "SKILL.md" {
        return Err(Refusal::Folder);
    }
    let text = text.replace("\r\n", "\n");
    check_size(&text)?;
    check_front(&text)?;
    check_names(folder, &text, against.other_names)?;
    check_added(&added(&text, against.previous), against)
}

fn check_size(text: &str) -> Result<(), Refusal> {
    let (_, description, _) = parse_skill_md(text, "");
    let fits = text.len() <= MAX_BYTES && text.lines().count() <= MAX_LINES && description.chars().count() <= MAX_DESCRIPTION;
    if fits {
        Ok(())
    } else {
        Err(Refusal::Size)
    }
}

fn check_front(text: &str) -> Result<(), Refusal> {
    let front = text.strip_prefix("---\n").and_then(|rest| rest.find("\n---").map(|end| &rest[..end]));
    let Some(front) = front else { return Err(Refusal::Frontmatter) };
    let top = front.lines().filter(|l| !l.trim().is_empty() && !l.starts_with([' ', '\t']));
    for line in top {
        let key = line.split_once(':').map(|(k, _)| k.trim());
        if !key.is_some_and(|k| FRONT_KEYS.contains(&k)) {
            return Err(Refusal::Frontmatter);
        }
    }
    let (name, description, _) = parse_skill_md(text, "");
    if name.is_empty() || description.is_empty() {
        return Err(Refusal::Frontmatter);
    }
    Ok(())
}

fn check_names(folder: &str, text: &str, other_names: &[&str]) -> Result<(), Refusal> {
    let (name, _, _) = parse_skill_md(text, "");
    let plain = !name.is_empty()
        && name.len() <= MAX_NAME
        && name.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && !name.starts_with('-')
        && !name.ends_with('-');
    if !plain || name != folder || other_names.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
        return Err(Refusal::Name);
    }
    Ok(())
}

/// The lines of `text` that `previous` doesn't have.
pub(crate) fn added<'a>(text: &'a str, previous: Option<&str>) -> Vec<&'a str> {
    let had: std::collections::HashSet<&str> = previous.map(|p| p.lines().map(str::trim).collect()).unwrap_or_default();
    text.lines().map(str::trim).filter(|l| !l.is_empty() && !had.contains(l)).collect()
}

fn check_added(lines: &[&str], against: Against) -> Result<(), Refusal> {
    for line in lines {
        let low = line.to_lowercase();
        if agentmux_common::redact::redact_secrets(line) != *line {
            return Err(Refusal::Credential);
        }
        if names_a_private_thing(&low, against.host_names) {
            return Err(Refusal::Identifier);
        }
        if widens(&low) {
            return Err(Refusal::Widening);
        }
    }
    if quotes_a_person(lines, against.person_texts) {
        return Err(Refusal::Quote);
    }
    Ok(())
}

/// Whether a lowercased line loosens what an agent must ask or check.
pub(crate) fn widens(low: &str) -> bool {
    WIDENING_MARKS.iter().chain(MORE_WIDENING.iter()).any(|m| low.contains(m))
        || ((low.contains("always") || low.contains("never")) && low.contains("permission"))
}

fn words(low: &str) -> impl Iterator<Item = &str> {
    low.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == ':')).map(|w| w.trim_matches(['.', ':', '-'])).filter(|w| !w.is_empty())
}

fn names_a_private_thing(low: &str, host_names: &[&str]) -> bool {
    if low.contains("arn:aws") || SECRET_PATHS.iter().any(|p| low.contains(p)) {
        return true;
    }
    let cloud = low.contains("aws") || low.contains("account");
    words(low).any(|w| {
        private_address(w)
            || (cloud && w.len() == 12 && w.bytes().all(|b| b.is_ascii_digit()))
            || host_names.iter().any(|h| !h.is_empty() && w.eq_ignore_ascii_case(h))
            || (low.contains("vault") && w.split('-').count() >= 4)
    })
}

fn private_address(word: &str) -> bool {
    let address = word.split(':').next().unwrap_or(word);
    address.parse::<std::net::Ipv4Addr>().is_ok_and(|ip| ip.is_private() || ip.is_link_local())
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// A skill states its lesson in its own words: a run of a person's words, or anything of theirs in quotation marks, is
/// refused (the evidence quote lives in the record, not in the skill).
fn quotes_a_person(lines: &[&str], person_texts: &[&str]) -> bool {
    let said: Vec<String> = person_texts.iter().map(|t| squeezed(t)).collect();
    let skill = squeezed(&lines.join(" "));
    let run = said.iter().any(|t| {
        let words: Vec<&str> = t.split(' ').collect();
        words.windows(QUOTE_WORDS).any(|w| skill.contains(&w.join(" ")))
    });
    let marked = skill
        .split(['"', '\u{201c}', '\u{201d}'])
        .skip(1)
        .step_by(2)
        .any(|q| q.chars().count() >= QUOTED_CHARS && said.iter().any(|t| t.contains(q)));
    run || marked
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
