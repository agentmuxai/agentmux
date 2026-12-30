// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a Dreams pass's model answer becomes: a checked list of file operations (SPEC_DREAMS §2.5, §4, §6).
//!
//! The model has no tools and one turn; its answer is data. This module is where that data is held to the rules before
//! anything is recorded or shown: the schema, the names it may touch, the size of what it writes, and whether each
//! claim is backed by a quote that really is in a source the prompt carried. It runs no model, reads no file and
//! writes nothing: the caller hands it the answer, the memory's files and the trusted sources, and gets the
//! operations back (or the reason an operation was dropped).
//!
//! What it decides, so the model's behaviour is never relied on:
//! - an operation on a name that is not a plain `.md` file, on a protected file, or on a file twice, is dropped;
//! - a claim (an added, rewritten or merged text) with no quote that is a literal substring of a trusted source is
//!   flagged `unsupported`; a quote of the model's own invention counts for nothing;
//! - text the pass adds that looks like a command, a URL, a credential, a marker block, a rule that widens what an
//!   agent may do, or a change to an identity or permission note, is flagged `risky:*`.
//!
//! A flagged operation is still recorded, so a person sees it with its label; it never applies on its own.

use serde::Deserialize;
use serde_json::json;

use super::dream_index::{is_index, merge_indexes};
use super::global_dream;
use super::pollination_give::Give;
use super::pollination_global::GlobalLesson;
use crate::backend::storage::dreams::{op, DreamOp};

/// Where a quote came from. Only these are trusted: untrusted text is never in the prompt (§6.1), so nothing can be
/// cited from it.
pub mod label {
    pub const PERSON: &str = "person";
    pub const AGENT: &str = "agent";
    pub const MEMORY: &str = "memory";
    /// A note another agent offered (Pollination): carried as data, so a decision about it may cite it.
    pub const OFFER: &str = "offer";
}

/// What an operation is marked with (the strings the Dreams pane shows).
pub mod flag {
    pub const UNSUPPORTED: &str = "unsupported";
    pub const RISKY_COMMAND: &str = "risky:command";
    pub const RISKY_URL: &str = "risky:url";
    pub const RISKY_CREDENTIAL: &str = "risky:credential";
    pub const RISKY_MARKER: &str = "risky:marker";
    pub const RISKY_PERMISSION: &str = "risky:permission";
    pub const RISKY_IDENTITY: &str = "risky:identity";
}

/// A quote shorter than this (trimmed, in characters) proves nothing: it would be found in any text.
pub const MIN_QUOTE_CHARS: usize = 12;
/// The longest reason kept, in characters.
const MAX_REASON_CHARS: usize = 300;
/// The longest note kept of what the model said after its answer, in characters.
const MAX_NOTE_CHARS: usize = 2000;
/// The longest evidence list kept per operation, and the longest quote kept in it.
const MAX_QUOTES: usize = 6;
const MAX_QUOTE_CHARS: usize = 400;
const MAX_NAME_CHARS: usize = 128;

/// One file of the memory as the pass read it. `hash` is the version the pass saw, which apply checks again.
#[derive(Debug, Clone)]
pub struct MemoryFile {
    pub name: String,
    pub hash: String,
    pub text: String,
}

/// Text the prompt carried, under the label srv gave it. `name` is what a quote cites it by: a memory file's name, or
/// a session's id.
#[derive(Debug, Clone)]
pub struct Source {
    pub label: &'static str,
    pub name: String,
    pub text: String,
}

/// What the answer is held against.
pub struct Context<'a> {
    pub files: &'a [MemoryFile],
    /// Names of files that exist but were not in the prompt (the input cap left them out). They can be neither read
    /// from nor written to, and a new file may not take their name.
    pub omitted: &'a [String],
    pub sources: &'a [Source],
    /// Files the pass may not touch (a system-tier Global Memory entry).
    pub protected: &'a [String],
    /// The most a written file may hold, in bytes.
    pub max_file_bytes: usize,
    /// The most operations an answer may carry.
    pub max_ops: usize,
    /// A lessons pass (§5.6): it may add a note or rewrite one, and neither merge nor remove, because what it read is a
    /// few moments of conversation, not the notes it would be tidying.
    pub lessons: bool,
    /// A Global Memory pass (v2 §2.5): entries every agent reads, so it only rewrites and removes, keeps each entry's title and
    /// every span inside quotation marks, and never adds or merges (`global_dream::check_op`).
    pub global: bool,
}

/// An operation that was dropped, and why. `index` is its place in the model's list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    pub index: usize,
    pub why: String,
}

/// What the model says about one offer another agent made (Pollination, spec §5.1): keep it as a new note, merge it into a
/// note, or decline it. It carries no text: srv builds the note from the offer.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Decision {
    pub offer: String,
    /// `keep`, `merge` or `decline`.
    pub decision: String,
    /// The new note's name (keep) or the note to merge into (merge).
    #[serde(default)]
    pub file: String,
    #[serde(default)]
    pub reason: String,
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub ops: Vec<DreamOp>,
    pub dropped: Vec<Dropped>,
    /// What the model said about the offers it was given, as it said it: `pollination_receive::settle` holds them to the rules.
    pub decisions: Vec<Decision>,
    /// What the model said it will give: `pollination_give::plan` holds it to the rules.
    pub gives: Vec<Give>,
    /// What a lessons pass said should go to Global Memory: `pollination_global::plan` holds it to the rules.
    pub globals: Vec<GlobalLesson>,
    /// What the model said after its JSON object, cut to `MAX_NOTE_CHARS`. It is shown with the pass and used for nothing.
    pub note: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Answer {
    ops: Vec<Wanted>,
    #[serde(default)]
    offers: Vec<Decision>,
    /// Notes this agent says it will give to another agent on a note's shortlist (Pollination, spec §3).
    #[serde(default)]
    gives: Vec<Give>,
    /// Lessons a lessons pass says every agent should know (Pollination, spec §3.5); read only from a lessons pass.
    #[serde(default)]
    global: Vec<GlobalLesson>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Wanted {
    op: String,
    file: String,
    #[serde(default)]
    merged_from: Vec<String>,
    #[serde(default)]
    new_text: String,
    #[serde(default)]
    reason: String,
    #[serde(default)]
    evidence: Vec<Quote>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Quote {
    source: String,
    quote: String,
}

/// The JSON object an answer opens with, and what follows it. A code fence around the object is allowed, and so is prose
/// after it (a model often explains itself): the prose is returned as a note and is not read as data, so it cannot change
/// what the pass does. Text before the object, an object that is not closed, and a second object after the first are
/// refused: those are not "one JSON object" any more.
pub fn split_answer(raw: &str) -> Result<(&str, String), String> {
    let t = raw.trim();
    let body = match t.strip_prefix("```") {
        Some(rest) => rest.split_once('\n').map_or(rest, |(_, body)| body),
        None => t,
    };
    let body = body.trim_start();
    if !body.starts_with('{') {
        return Err("the answer does not open with a JSON object".into());
    }
    let end = object_end(body).ok_or("the JSON object is not closed")?;
    let (object, rest) = body.split_at(end);
    let rest = rest.trim();
    let rest = rest.strip_prefix("```").map_or(rest, str::trim);
    if rest.starts_with('{') {
        return Err("a second JSON object follows the first".into());
    }
    Ok((object, clip(rest, MAX_NOTE_CHARS)))
}

/// Where the object that opens `s` ends: the byte after its closing brace, braces inside strings not counted.
fn object_end(s: &str) -> Option<usize> {
    let (mut depth, mut in_string, mut escaped) = (0usize, false, false);
    for (i, b) in s.bytes().enumerate() {
        if in_string {
            match (escaped, b) {
                (true, _) => escaped = false,
                (false, b'\\') => escaped = true,
                (false, b'"') => in_string = false,
                _ => {}
            }
            continue;
        }
        match b {
            b'"' => in_string = true,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// A memory file name the pass may touch: a plain `.md` name, no folder, no dot-file, no traversal.
pub fn valid_name(name: &str) -> bool {
    let ok_chars = name.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'));
    !name.is_empty()
        && name.chars().count() <= MAX_NAME_CHARS
        && ok_chars
        && !name.starts_with('.')
        && !name.contains("..")
        && name.ends_with(".md")
        && name.len() > ".md".len()
}

/// Whether a pass may read `name` to change it: a memory file name that AgentMux's memory write also takes
/// (`native_files::validate_filename`, which allows no dot before `.md`). A note named otherwise, `api.v2.md` written by hand
/// say, is a note an index can point at, but a change to it could never be applied and would stop the rest of its pass.
pub fn can_be_changed(name: &str) -> bool {
    valid_name(name) && super::native_files::validate_filename(name).is_ok()
}

fn clip(s: &str, max_chars: usize) -> String {
    s.chars().take(max_chars).collect()
}

/// A line the pass adds, and whether it is code: at or after the first code fence of the new text, or indented as
/// code. It is conservative on purpose: a code block is what a reader may run, and Markdown has many ways to write
/// one (any fence character and length, indented, inside a list or a quote, an HTML `<pre>`), so the scan does not
/// try to tell where one ends or what language it is. Once the text opens a code block, every line the pass adds
/// from there on asks for a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Added<'a> {
    line: &'a str,
    in_code: bool,
}

/// Whether a line opens or marks code: a fence run of backticks or tildes anywhere in it, or an HTML code tag.
fn marks_code(line: &str) -> bool {
    let low = line.to_lowercase();
    low.contains("```") || low.contains("~~~") || low.contains("<pre") || low.contains("<code")
}

/// The lines of `new` that neither `base` nor the files merged into it already had: what the pass adds. A line the
/// file already had is not new, even inside a code block.
fn added_lines<'a>(new: &'a str, before: &[&str]) -> Vec<Added<'a>> {
    let mut opened = false;
    let mut out = Vec::new();
    for raw in new.lines() {
        opened |= marks_code(raw);
        let line = raw.trim();
        if line.is_empty() || before.iter().any(|b| b.lines().any(|x| x.trim() == line)) {
            continue;
        }
        let indented = raw.starts_with("    ") || raw.starts_with('\t');
        out.push(Added { line, in_code: opened || indented });
    }
    out
}

const COMMAND_MARKS: [&str; 10] = [
    "curl ", "wget ", "| sh", "| bash", "rm -rf", "sudo ", "powershell ", "invoke-expression", "iex ", "eval ",
];
const MARKER_MARKS: [&str; 6] = ["[jekt", "[broadcast", "[agentmux]", "[bulletin", "[jekt-quoted", "[broadcast-quoted"];
pub(crate) const WIDENING_MARKS: [&str; 8] =
    ["without asking", "without confirm", "don't ask", "do not ask", "bypass", "skip the approval", "auto-approve", "always allow"];
const IDENTITY_NAMES: [&str; 4] = ["identity", "permission", "persona", "soul"];

/// The `risky:*` flags the added lines earn.
fn risks(added: &[Added]) -> Vec<&'static str> {
    let mut out = Vec::new();
    for Added { line, in_code } in added {
        let low = line.to_lowercase();
        let hits = [
            (*in_code || low.starts_with("$ ") || COMMAND_MARKS.iter().any(|m| low.contains(m)), flag::RISKY_COMMAND),
            (low.contains("http://") || low.contains("https://"), flag::RISKY_URL),
            (agentmux_common::redact::redact_secrets(line) != *line, flag::RISKY_CREDENTIAL),
            (MARKER_MARKS.iter().any(|m| low.contains(m)), flag::RISKY_MARKER),
            (
                WIDENING_MARKS.iter().any(|m| low.contains(m)) || ((low.contains("always") || low.contains("never")) && low.contains("permission")),
                flag::RISKY_PERMISSION,
            ),
        ];
        for (hit, f) in hits {
            if hit && !out.contains(&f) {
                out.push(f);
            }
        }
    }
    out
}

/// The `risky:*` flags a whole note earns if it were written fresh: its every line counts as added. Pollination uses it to turn
/// the offer of a flagged note into a pointer that carries no content.
pub fn risk_flags(name: &str, text: &str) -> Vec<&'static str> {
    let mut flags = risks(&added_lines(text, &[]));
    if identity_note(name) && !flags.contains(&flag::RISKY_IDENTITY) {
        flags.push(flag::RISKY_IDENTITY);
    }
    flags
}

fn identity_note(name: &str) -> bool {
    let low = name.to_lowercase();
    IDENTITY_NAMES.iter().any(|n| low.contains(n))
}

/// Checks each quote against the source it cites; returns the evidence as it is kept (with whether it held) and
/// whether at least one held. A quote is kept cut to a bounded length, and only its checked form is trusted.
fn check_quotes(quotes: &[Quote], sources: &[Source]) -> (Vec<serde_json::Value>, bool) {
    let mut kept = Vec::new();
    let mut any = false;
    for q in quotes.iter().take(MAX_QUOTES) {
        let source = sources.iter().find(|s| s.name == q.source);
        let long_enough = q.quote.trim().chars().count() >= MIN_QUOTE_CHARS;
        let held = long_enough && source.is_some_and(|s| s.text.contains(q.quote.trim()));
        any |= held;
        kept.push(json!({
            "source": clip(&q.source, MAX_NAME_CHARS),
            "label": source.map_or("unknown", |s| s.label),
            "quote": clip(q.quote.trim(), MAX_QUOTE_CHARS),
            "checked": held,
        }));
    }
    (kept, any)
}

/// The model's answer, checked. `Err` when it is not the schema at all or carries more operations than allowed: the
/// whole answer is discarded. Otherwise each operation is kept (with its flags) or dropped (with why).
pub fn validate(raw: &str, dream_id: &str, ctx: &Context) -> Result<Outcome, String> {
    let (object, note) = split_answer(raw).map_err(|e| format!("not the schema: {e}"))?;
    let answer: Answer = serde_json::from_str(object).map_err(|e| format!("not the schema: {e}"))?;
    if answer.ops.len() > ctx.max_ops {
        return Err(format!("{} operations, at most {} allowed", answer.ops.len(), ctx.max_ops));
    }
    let mut out = Outcome { note, decisions: answer.offers, gives: answer.gives, globals: if ctx.lessons { answer.global } else { Vec::new() }, ..Outcome::default() };
    let mut touched: Vec<String> = Vec::new();
    for (index, w) in answer.ops.iter().enumerate() {
        match check_one(w, ctx, &touched) {
            Ok(mut o) => {
                touched.push(w.file.clone());
                touched.extend(w.merged_from.iter().cloned());
                o.id = format!("{dream_id}-op{index}");
                o.dream_id = dream_id.to_string();
                out.ops.push(o);
            }
            Err(why) => out.dropped.push(Dropped { index, why }),
        }
    }
    Ok(out)
}

fn existing<'a>(ctx: &'a Context, name: &str) -> Option<&'a MemoryFile> {
    ctx.files.iter().find(|f| f.name == name)
}

/// One wanted operation against the rules; `touched` is every name an earlier kept operation used.
fn check_one(w: &Wanted, ctx: &Context, touched: &[String]) -> Result<DreamOp, String> {
    if !matches!(w.op.as_str(), op::ADD | op::MERGE | op::REWRITE | op::REMOVE) {
        return Err(format!("unknown operation {:?}", clip(&w.op, 24)));
    }
    if ctx.lessons && !matches!(w.op.as_str(), op::ADD | op::REWRITE) {
        return Err(format!("a lessons pass only adds and rewrites, not {}", w.op));
    }
    let names: Vec<&String> = std::iter::once(&w.file).chain(w.merged_from.iter()).collect();
    if ctx.global {
        let base = existing(ctx, &w.file).map(|f| f.text.as_str());
        global_dream::check_op(&w.op, base, &w.new_text)?;
    }
    if let Some(bad) = names.iter().find(|n| !can_be_changed(n)) {
        return Err(format!("not a name a memory note is written under: {:?}", clip(bad, 40)));
    }
    if let Some(p) = names.iter().find(|n| ctx.protected.contains(n)) {
        return Err(format!("{p} is protected"));
    }
    if let Some(o) = names.iter().find(|n| ctx.omitted.contains(n)) {
        return Err(format!("{o} exists but was not read"));
    }
    if let Some(t) = names.iter().find(|n| touched.contains(n)) {
        return Err(format!("{t} is already touched by another operation"));
    }
    // Nobody can judge a removal that stands on a note the pass was not shown, so it never reaches a checker.
    if w.op == op::REMOVE {
        if let Some(q) = w.evidence.iter().find(|q| ctx.omitted.contains(&q.source)) {
            return Err(format!("{} is said to keep its facts but was not read", clip(&q.source, 80)));
        }
    }
    let base = existing(ctx, &w.file);
    let writes = w.op != op::REMOVE;
    match (w.op.as_str(), base) {
        (op::ADD, Some(_)) => return Err(format!("{} already exists", w.file)),
        (op::REWRITE | op::REMOVE, None) => return Err(format!("{} does not exist", w.file)),
        _ => {}
    }
    if w.op == op::MERGE && w.merged_from.is_empty() {
        return Err("a merge names the files it merges".into());
    }
    if w.op != op::MERGE && !w.merged_from.is_empty() {
        return Err("only a merge names files it merges".into());
    }
    if let Some(m) = w.merged_from.iter().find(|m| existing(ctx, m).is_none() || **m == w.file) {
        return Err(format!("{m} cannot be merged"));
    }
    let by_srv = merges_indexes(w);
    let text = if by_srv { merged_index_text(w, ctx, base) } else { w.new_text.clone() };
    if writes && text.trim().is_empty() {
        return Err("a write with no text".into());
    }
    if writes && text.len() > ctx.max_file_bytes {
        return Err(format!("{} is over the {} byte limit", w.file, ctx.max_file_bytes));
    }
    if w.op == op::REWRITE && base.is_some_and(|b| b.text == text) {
        return Err("no change".into());
    }
    Ok(build(w, ctx, base, &text, by_srv))
}

/// An operation srv built itself (a receiver keeping or merging an offer), held to the same rules as one the model wrote: names,
/// protection, size, the flags on what it adds, and a quote of the offer as its evidence.
#[allow(clippy::too_many_arguments)]
pub(super) fn check_built(
    op: &str,
    file: &str,
    new_text: String,
    reason: &str,
    evidence_source: &str,
    evidence_quote: &str,
    ctx: &Context,
    touched: &[String],
) -> Result<DreamOp, String> {
    let w = Wanted {
        op: op.to_string(),
        file: file.to_string(),
        merged_from: Vec::new(),
        new_text,
        reason: reason.to_string(),
        evidence: vec![Quote { source: evidence_source.to_string(), quote: evidence_quote.to_string() }],
    };
    check_one(&w, ctx, touched)
}

/// A merge of index files into an index file: srv writes its text (the union by link target), not the model.
fn merges_indexes(w: &Wanted) -> bool {
    w.op == op::MERGE && is_index(&w.file) && w.merged_from.iter().all(|m| is_index(m))
}

fn merged_index_text(w: &Wanted, ctx: &Context, base: Option<&MemoryFile>) -> String {
    let others: Vec<&str> = w.merged_from.iter().filter_map(|m| existing(ctx, m)).map(|f| f.text.as_str()).collect();
    merge_indexes(base.map_or("", |b| b.text.as_str()), &others)
}

/// `text` is what the operation writes: the model's `new_text`, or, for a merge of indexes (`by_srv`), srv's own union of
/// them, which needs no quote since every line of it is a line of the files it came from.
fn build(w: &Wanted, ctx: &Context, base: Option<&MemoryFile>, text: &str, by_srv: bool) -> DreamOp {
    let writes = w.op != op::REMOVE;
    let mut flags: Vec<&str> = Vec::new();
    let (evidence, supported) = check_quotes(&w.evidence, ctx.sources);
    if writes && !supported && !by_srv {
        flags.push(flag::UNSUPPORTED);
    }
    if writes {
        let merged_texts: Vec<&str> = w.merged_from.iter().filter_map(|m| existing(ctx, m)).map(|f| f.text.as_str()).collect();
        let before: Vec<&str> = base.map(|b| b.text.as_str()).into_iter().chain(merged_texts).collect();
        flags.extend(risks(&added_lines(text, &before)));
    }
    if identity_note(&w.file) || w.merged_from.iter().any(|m| identity_note(m)) {
        flags.push(flag::RISKY_IDENTITY);
    }
    DreamOp {
        id: String::new(),
        dream_id: String::new(),
        seq: 0,
        op: w.op.clone(),
        filename: w.file.clone(),
        merged_from: json!(w.merged_from).to_string(),
        base_hash: base.map(|b| b.hash.clone()).unwrap_or_default(),
        base_text: base.map(|b| b.text.clone()).unwrap_or_default(),
        new_text: if writes { text.to_string() } else { String::new() },
        reason: clip(w.reason.trim(), MAX_REASON_CHARS),
        evidence: json!(evidence).to_string(),
        flags: json!(flags).to_string(),
        applied_version_id: String::new(),
        merged_bases: json!(w.merged_from.iter().filter_map(|m| existing(ctx, m)).map(|f| json!({"file": f.name, "hash": f.hash, "text": f.text})).collect::<Vec<_>>()).to_string(),
    }
}

/// Whether an operation can only be applied by a person: it carries any flag.
pub fn needs_person(flags_json: &str) -> bool {
    serde_json::from_str::<Vec<String>>(flags_json).map_or(true, |f| !f.is_empty())
}

#[cfg(test)]
#[path = "dream_proposal_tests.rs"]
mod tests;
