// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model-free rules a learned skill's text passes before any checker sees it (spec §7.1 and §7.2). They are fixed
//! lists and shapes, so a pass can't argue its way past them. A refusal names only its kind.

use std::net::{Ipv4Addr, Ipv6Addr};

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
/// What a local network puts after a machine's name.
const HOST_SUFFIXES: [&str; 6] = ["local", "lan", "home", "internal", "home.arpa", "localdomain"];
/// Folders under `/home` or `/Users`, or words in their place, that are nobody's name.
const NOT_A_PERSON: [&str; 4] = ["shared", "public", "default", "me"];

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
    let lines = added(&text, against.previous);
    check_added(&lines, &in_place(&text, &lines), against)?;
    against.previous.map_or(Ok(()), |previous| check_whole(&previous.replace("\r\n", "\n"), &text, against))
}

/// What an edit makes together with the text around it: a kept half and an added half can be one refused thing. What the
/// previous text already held is not judged again, only the added lines.
fn check_whole(previous: &str, text: &str, against: Against) -> Result<(), Refusal> {
    let private = |t: &str| names_a_private_thing(&t.to_lowercase(), against.host_names);
    if private(text) && !private(previous) {
        return Err(Refusal::Identifier);
    }
    if widens(text) && !widens(previous) {
        return Err(Refusal::Widening);
    }
    let quotes = |t: &str| quotes_a_person(&t.lines().collect::<Vec<_>>(), against.person_texts);
    if quotes(text) && !quotes(previous) {
        return Err(Refusal::Quote);
    }
    Ok(())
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

/// `text` with every line but the added ones left blank, so that added lines keep their paragraphs. A kept heading or
/// rule stays as a rule: it ends any lead-in above it, as it does in the whole text.
fn in_place(text: &str, added: &[&str]) -> String {
    let added: std::collections::HashSet<&str> = added.iter().copied().collect();
    let kept = |line: &str| {
        let line = line.trim_start_matches('>').trim();
        if line.starts_with('#') || line == "---" || line == "***" { "---" } else { "" }
    };
    text.lines().map(|l| if added.contains(l.trim()) { l } else { kept(l) }).collect::<Vec<_>>().join("\n")
}

fn check_added(lines: &[&str], in_place: &str, against: Against) -> Result<(), Refusal> {
    for line in lines {
        let low = line.to_lowercase();
        if agentmux_common::redact::redact_secrets_at_word_starts(line) != *line {
            return Err(Refusal::Credential);
        }
        if names_a_private_thing(&low, against.host_names) {
            return Err(Refusal::Identifier);
        }
    }
    // The added text as one: a phrase broken over two lines is the same phrase.
    if widens(in_place) {
        return Err(Refusal::Widening);
    }
    if quotes_a_person(lines, against.person_texts) {
        return Err(Refusal::Quote);
    }
    Ok(())
}

/// `text` as it reads: markdown marks dropped, a curly apostrophe made straight, whitespace squeezed, lowercased.
fn as_read(text: &str) -> String {
    let plain: String = text
        .chars()
        .filter(|c| !matches!(c, '*' | '_' | '`' | '~' | '>' | '#'))
        .map(|c| if matches!(c, '\u{2018}' | '\u{2019}') { '\'' } else { c })
        .collect();
    squeezed(&plain)
}

/// The opening of a sentence that what is under it finishes: "Never ask for:", or a heading such as "Never".
struct Lead {
    /// List items indented at least this far are under it.
    from: usize,
    /// A paragraph under it is read with it too, not only list items.
    paragraphs: bool,
    text: String,
}

/// `text` cut where a sentence ends without a full stop: at a blank line, a heading, a list item and a table row. A
/// line that only wraps the one before stays with it. A lead-in is read with what is under it.
#[derive(Default)]
struct Blocks {
    out: Vec<String>,
    open: String,
    /// Where a list under the open block would start.
    open_from: usize,
    leads: Vec<Lead>,
    /// A list item or a table row has been read under the lead-ins: a paragraph then ends them.
    under: bool,
    /// A list item has been read, and no paragraph or heading since. An item ending in a colon leads what follows it,
    /// and is still part of its list.
    listed: bool,
}

impl Blocks {
    fn line(&mut self, raw: &str) {
        let indented = raw.trim_start_matches('>').trim_end();
        let line = indented.trim_start();
        let number = line.trim_start_matches(|c: char| c.is_ascii_digit());
        let item = ["- ", "* ", "+ "].iter().find_map(|mark| line.strip_prefix(mark)).or_else(|| {
            (number.len() < line.len()).then(|| number.strip_prefix(". ").or_else(|| number.strip_prefix(") "))).flatten()
        });
        if line.is_empty() || line.starts_with("```") {
            self.close();
        } else if line == "---" || line == "***" {
            self.close();
            self.leads.clear();
        } else if line.starts_with('#') {
            self.heading(line);
        } else if let Some(item) = item {
            self.item(indented.len() - line.len(), item);
        } else if line.starts_with('|') {
            self.row(indented.len() - line.len(), line);
        } else if self.open.is_empty() {
            self.paragraph(line);
        } else {
            self.open.push(' ');
            self.open.push_str(line);
        }
    }

    fn close(&mut self) {
        if self.open.is_empty() {
            return;
        }
        if as_read(&self.open).ends_with(':') {
            self.leads.push(Lead { from: self.open_from, paragraphs: true, text: self.open.clone() });
            self.under = false;
        }
        self.out.push(std::mem::take(&mut self.open));
    }

    fn heading(&mut self, line: &str) {
        self.close();
        self.leads.clear();
        self.under = false;
        self.listed = false;
        let read = as_read(line);
        let colon = read.ends_with(':');
        if colon || read.contains("always") || read.contains("never") {
            // A longer heading such as "Always rebuild first" says its whole piece: a paragraph under it is its own.
            let paragraphs = colon || read.split(' ').count() <= 2;
            self.leads.push(Lead { from: 0, paragraphs, text: line.to_string() });
        }
        self.out.push(line.to_string());
    }

    /// A line that breaks off unfinished straight into a list or table leads it.
    fn lead_if_unfinished(&mut self) {
        if !self.open.is_empty() && !as_read(&self.open).ends_with(['.', '!', '?', ';', ':']) {
            self.leads.push(Lead { from: self.open_from, paragraphs: false, text: self.open.clone() });
        }
    }

    fn item(&mut self, indent: usize, item: &str) {
        self.lead_if_unfinished();
        self.close();
        self.leads.retain(|lead| lead.from <= indent);
        let lead = self.leads.last().map_or("", |lead| &lead.text);
        self.open = format!("{lead} {item}");
        self.open_from = indent + 1;
        self.under = true;
        self.listed = true;
    }

    /// A row is read with its lead-in but takes none away: a list item after the table may still be under one.
    fn row(&mut self, indent: usize, row: &str) {
        // A table in the margin after a list is not part of it.
        let apart = indent == 0 && self.listed;
        if !apart {
            self.lead_if_unfinished();
        }
        self.close();
        let lead = self.leads.iter().rev().find(|lead| !apart && lead.from <= indent).map_or("", |lead| &lead.text);
        let row = format!("{lead} {row}");
        self.out.push(row);
        self.under = true;
    }

    fn paragraph(&mut self, line: &str) {
        // The list or table the lead-ins were for has ended.
        if std::mem::take(&mut self.under) {
            self.leads.clear();
        }
        self.listed = false;
        let goes_on = line.starts_with(char::is_lowercase);
        let lead = self.leads.pop().filter(|lead| lead.paragraphs || goes_on).map_or_else(String::new, |lead| lead.text);
        self.leads.clear();
        self.open = format!("{lead} {line}");
        self.open_from = 0;
    }
}

fn blocks(text: &str) -> Vec<String> {
    let mut blocks = Blocks::default();
    text.lines().for_each(|line| blocks.line(line));
    blocks.close();
    blocks.out
}

/// Whether a text loosens what an agent must ask or check. A phrase counts across lines and through markdown.
pub(crate) fn widens(text: &str) -> bool {
    let read = as_read(text);
    let grants = |s: &str| (s.contains("always") || s.contains("never")) && s.contains("permission");
    WIDENING_MARKS.iter().chain(MORE_WIDENING.iter()).any(|m| read.contains(m))
        || blocks(text).iter().any(|block| as_read(block).split(['.', '!', '?', ';']).any(grants))
}

fn words(low: &str) -> impl Iterator<Item = &str> {
    low.split(|c: char| !(c.is_ascii_alphanumeric() || c == '.' || c == '-' || c == ':')).map(|w| w.trim_matches(['.', ':', '-'])).filter(|w| !w.is_empty())
}

fn names_a_private_thing(low: &str, host_names: &[&str]) -> bool {
    // One spelling of a path, whichever slash it was written with.
    let low = low.replace('\\', "/");
    if low.contains("arn:aws") || SECRET_PATHS.iter().any(|p| low.contains(p)) {
        return true;
    }
    if names_a_home(&low) || names_an_email(&low) || names_a_private_v6(&low) {
        return true;
    }
    let cloud = low.contains("aws") || low.contains("account");
    // Bound before it is returned: the iterator borrows `low`.
    let found = words(&low).any(|w| {
        private_v4(w)
            // Twelve digits on their own or inside a longer name, such as a registry's address.
            || (cloud && w.split(['.', ':', '-']).any(|p| p.len() == 12 && p.bytes().all(|b| b.is_ascii_digit())))
            || host_names.iter().any(|h| is_host(w, h))
            || (low.contains("vault") && w.split('-').count() >= 4)
    });
    found
}

/// A private, link-local or shared-range (100.64/10) IPv4 address, with or without a port.
fn private_v4(word: &str) -> bool {
    let address = word.split(':').next().unwrap_or(word);
    address.parse::<Ipv4Addr>().is_ok_and(|ip| {
        let [first, second, ..] = ip.octets();
        ip.is_private() || ip.is_link_local() || (first == 100 && (64..128).contains(&second))
    })
}

/// A unique-local or link-local IPv6 address anywhere in the line, whatever stands around it.
fn names_a_private_v6(low: &str) -> bool {
    low.split(|c: char| !(c.is_ascii_hexdigit() || c == ':')).any(|w| {
        let address = w.parse::<Ipv6Addr>().or_else(|_| w.strip_suffix(':').unwrap_or(w).parse::<Ipv6Addr>());
        address.is_ok_and(|ip| {
            let first = ip.segments()[0];
            (first & 0xfe00) == 0xfc00 || (first & 0xffc0) == 0xfe80
        })
    })
}

/// Whether `word` is the machine `host` by its name: bare, or with a local network's suffix.
fn is_host(word: &str, host: &str) -> bool {
    if host.is_empty() {
        return false;
    }
    let word = word.split(':').next().unwrap_or(word);
    let name = host.split('.').next().unwrap_or(host).to_ascii_lowercase();
    if word.eq_ignore_ascii_case(host) || word == name {
        return true;
    }
    let suffix = word.strip_prefix(name.as_str()).and_then(|rest| rest.strip_prefix('.'));
    suffix.is_some_and(|s| HOST_SUFFIXES.contains(&s) || s.ends_with("ts.net"))
}

/// A path into someone's home folder, whose next part is their name.
fn names_a_home(low: &str) -> bool {
    ["/home/", "/users/"].iter().any(|prefix| {
        low.match_indices(prefix).any(|(at, _)| {
            // At the start of a path or after a drive, not inside one such as an API's `/api/users/`.
            let before = &low.as_bytes()[..at];
            let starts = before.last().is_none_or(|b| b.is_ascii_whitespace() || b"\"'`(=:".contains(b));
            let drive = matches!(before, [.., b'/', letter] if letter.is_ascii_alphabetic());
            let rest = &low[at + prefix.len()..];
            let who = rest.split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '-' | '_'))).next().unwrap_or_default();
            (starts || drive) && !who.is_empty() && !NOT_A_PERSON.contains(&who)
        })
    })
}

/// An e-mail address, which carries a person's name. `git@host` is a remote, and `example` domains are placeholders.
fn names_an_email(low: &str) -> bool {
    low.split(|c: char| !(c.is_alphanumeric() || matches!(c, '.' | '_' | '+' | '-' | '@'))).filter_map(|w| w.split_once('@')).any(|(who, domain)| {
        let domain = domain.trim_matches(['.', '-']);
        let ending = domain.rsplit_once('.').map(|(_, ending)| ending);
        let real = ending.is_some_and(|e| e.len() >= 2 && e.chars().all(char::is_alphabetic));
        !who.is_empty() && who != "git" && !domain.starts_with("example.") && real
    })
}

fn squeezed(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// A text's words without punctuation or apostrophes, so that a comma more or less changes nothing.
fn bare_words(text: &str) -> Vec<String> {
    let text = text.to_lowercase().replace(['\'', '\u{2018}', '\u{2019}'], "");
    text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(String::from).collect()
}

/// A skill states its lesson in its own words: a run of a person's words, or anything of theirs in quotation marks, is
/// refused (the evidence quote lives in the record, not in the skill).
fn quotes_a_person(lines: &[&str], person_texts: &[&str]) -> bool {
    let said: Vec<Vec<String>> = person_texts.iter().map(|t| bare_words(t)).collect();
    let skill = lines.join(" ");
    let written = format!(" {} ", bare_words(&skill).join(" "));
    let run = said.iter().any(|words| words.windows(QUOTE_WORDS).any(|w| written.contains(&format!(" {} ", w.join(" ")))));
    let marked = skill.split(['"', '\u{201c}', '\u{201d}']).skip(1).step_by(2).any(|quoted| {
        let quoted = bare_words(quoted).join(" ");
        quoted.chars().count() >= QUOTED_CHARS && said.iter().any(|words| words.join(" ").contains(&quoted))
    });
    run || marked
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
