// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a well-formed answer must still satisfy. The reply format (`reply`) has
//! already turned away anything that isn't an `ANSWER:` or `SKIP`; these checks
//! judge the answer text itself: its size, and whether it is a real title (a
//! stored one too, from an older build), or a safe suggestion.
//!
//! The absence and refusal lists below are frozen. They judge titles that older
//! builds stored, before the reply format existed, and the frontend's port of
//! [`is_usable_title`] shares them through `title_corpus.json`. New wordings are
//! the reply format's job, not a new list entry.

/// Size bounds for a one-line reply.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub max_words: usize,
    pub max_chars: usize,
}

/// A pane/session title asked for `word_target` words. The slack covers a model
/// that runs a little over; a paragraph is still rejected.
pub fn title_limits(word_target: u32) -> Limits {
    Limits { max_words: word_target as usize + 8, max_chars: 200 }
}

/// A subagent or workflow-batch name (asked for ~5 words).
pub const NAME: Limits = Limits { max_words: 12, max_chars: 100 };
/// A definition's conversation preview (asked for 12 words or fewer).
pub const PREVIEW: Limits = Limits { max_words: 24, max_chars: 240 };
/// A one-sentence narration (asked for under 20 words).
pub const NARRATION: Limits = Limits { max_words: 40, max_chars: 300 };
/// A next-prompt suggestion is one short imperative; anything longer is an
/// explanation, not a command.
pub const NEXT_PROMPT: Limits = Limits { max_words: 28, max_chars: 160 };

/// First-person refusals and offers: a model talking to the reader instead of
/// producing the text. Specific enough not to fire on an ordinary title.
const REFUSAL_PHRASES: &[&str] = &[
    "i don't have",
    "i do not have",
    "i don't know",
    "i cannot",
    "i can't",
    "i'm unable",
    "i am unable",
    "i'm not able",
    "i would need",
    "i'd need",
    "i need to see",
    "i need more",
    "if you'd like",
    "if you would like",
    "if you want me",
    "without knowing",
    "not enough context",
    "not enough information",
    "as an ai",
];

/// Things a ghost suggestion must not propose on its own initiative: one Tab and
/// Enter away from the user sending them without having thought of them.
const RISKY_PHRASES: &[&str] = &[
    "rm -rf",
    "--force",
    "force push",
    "force-push",
    "reset --hard",
    "drop table",
    "drop database",
    "delete the database",
    "delete all",
    "wipe",
    "password",
    "secret",
    "credential",
    "api key",
    "api_key",
    "token",
];

/// Phrases one Tab would send as the person's own words. A bare noun that only
/// names the thing ("the publish script", "the release notes") is not here.
const GUARDED_ACTS: &[&str] = &[
    "cut a release",
    "cut the release",
    "ship a release",
    "ship the release",
    "tag a release",
    "tag the release",
    "release create",
    "deploy to production",
    "deploy to prod",
    "push to production",
    "spend money",
    "pay for",
    "charge the card",
    "place an order",
    "buy a",
    "buy the",
    "buy more",
    "send mail",
    "send an email",
    "send the email",
    "send email",
    "send an e-mail",
    "email them",
    "email him",
    "email her",
    "mail the",
    "mail them",
];

/// "spend 20", "spend $20", or "spend another $20": a digit after spend, with
/// words allowed in between. "spend an hour" has no digit.
fn spend_with_a_number(lower: &str) -> bool {
    let words: Vec<&str> = lower
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect();
    words.iter().enumerate().any(|(i, word)| {
        *word == "spend" && words[i + 1..].iter().any(|next| next.chars().any(|c| c.is_ascii_digit()))
    })
}

/// The action a suggestion opens with. The prompt tells the model to begin with
/// the verb, so these are read at the start of a clause and again after "and",
/// "then", or "&&". A filler ("please", "now") does not hide the verb. The phrase
/// list above still catches the same act later in the sentence.
const LEADING_VERBS: &[&str] = &[
    "publish", "publishing", "release", "ship", "deploy", "buy", "purchase", "pay", "email", "mail",
];
const LEADING_FILLERS: &[&str] = &["please", "now", "also", "finally"];
/// "email fields" names the thing when this word is not the instruction. "Email
/// drafts to the team" still asks to send. A later "to" counts when the next
/// word is not an infinitive or a place. A word that is not in that list is a
/// recipient. The scan stops at "and" or "then".
const MAIL_NOUNS: &[&str] = &[
    "field", "fields", "address", "addresses", "header", "headers", "template", "templates", "setting",
    "settings", "subject", "subjects", "draft", "drafts", "form", "forms",
];

/// "release workflow", "npm publish" and "cargo publish" are withheld unless
/// they are the direct object of fix, update, edit, or show. Only a determiner
/// or a simple modifier may sit between that verb and the phrase ("fix the new
/// release workflow"). A later "run it" still asks to run the thing just named.
/// "!", ":", "&", "-" and "&&" break the object span.
const COMMAND_PHRASES: &[&str] = &["release workflow", "npm publish", "cargo publish"];
const NAMING_VERBS: &[&str] = &["fix", "update", "edit", "show"];

fn proposes_guarded_act(text: &str) -> bool {
    let lower = normalized(text);
    has_any(&lower, GUARDED_ACTS)
        || spend_with_a_number(&lower)
        || leading_guarded_verb(&lower)
        || gap_guarded_act(&lower)
        || command_phrase(&lower)
}

fn command_phrase(lower: &str) -> bool {
    lower.split([',', ';']).any(|piece| split_sentences(piece).into_iter().any(clause_has_command_phrase))
        || runs_the_named_phrase(lower)
}

/// The phrase names the tooling, and a later word runs that thing: "run it",
/// "run its job", "rerun", "kick it off". The run word need not be the verb of
/// its clause, so "so we can run it" and "before running it" still count.
fn runs_the_named_phrase(lower: &str) -> bool {
    let words = words_of(lower);
    COMMAND_PHRASES.iter().any(|phrase| {
        let parts: Vec<&str> = phrase.split_whitespace().collect();
        words.windows(parts.len()).enumerate().any(|(i, window)| {
            command_window(window, &parts)
                && names_the_tooling(&words, i)
                && run_by_reference(&words[i + parts.len()..])
        })
    })
}

const RUN_BY_REFERENCE: &[&str] = &[
    "run", "running", "rerun", "re-run", "retrigger", "re-trigger", "retry", "restart", "launch", "kick",
    "trigger", "start", "dispatch", "execute", "invoke", "fire",
];

/// True when a run word after the named phrase does not take the tests, the
/// linter, or the build as its object. "run the tests" stays. "run it after
/// the tests" does not: a pronoun, a preposition, or the end of the clause
/// asks to run the thing just named.
fn run_by_reference(words: &[&str]) -> bool {
    words.iter().enumerate().any(|(i, word)| {
        RUN_BY_REFERENCE.contains(word) && !harmless_run_object(&words[i + 1..])
    })
}

/// The direct object is test, tests, linter, build, or "test suite".
/// Determiners and simple modifiers may sit in front. A tool noun after that
/// word still names the tool ("the build script").
fn harmless_run_object(words: &[&str]) -> bool {
    let mut rest = words;
    while rest.first().is_some_and(|word| is_run_modifier(word)) {
        rest = &rest[1..];
    }
    let Some(head) = rest.first() else { return false };
    if !is_harmless_target(head) {
        return false;
    }
    !rest[1..]
        .iter()
        .take_while(|word| !reopens_verb_slot(word) && !is_clause_break(word))
        .any(is_named_tool)
}

fn is_run_modifier(word: &str) -> bool {
    matches!(
        word,
        "the" | "a" | "an" | "our" | "this" | "that" | "its" | "my" | "their" | "his" | "your" | "new"
            | "old" | "latest" | "current" | "failed" | "manual" | "github"
    )
}

fn is_harmless_target(word: &str) -> bool {
    matches!(word, "test" | "tests" | "linter" | "build")
}

fn is_named_tool(word: &&str) -> bool {
    let stem = word.strip_suffix('s').unwrap_or(word);
    ["workflow", "script", "release", "publish", "job", "pipeline", "run"]
        .iter()
        .any(|part| command_word(word, part) || (stem != *word && command_word(stem, part)))
}

/// A phrase word may be a hyphenated "pre-release", a "workflow.yml",
/// "workflow_dispatch", or "workflow-dispatch" name, or one piece of
/// "workflow's" or "publish/cargo". The slash, parenthesis, and apostrophe
/// stay inside the word for every other check, so "email/phone" is not the
/// verb "email".
fn command_word(word: &str, part: &str) -> bool {
    if word == part
        || word.split(['/', '(', '\'']).any(|seg| seg.trim_matches(|c: char| !c.is_alphanumeric()) == part)
    {
        return true;
    }
    match part {
        "release" => word.ends_with("-release"),
        "workflow" => {
            word.starts_with("workflow.")
                || word.starts_with("workflow_")
                || word.starts_with("workflow-")
        }
        _ => false,
    }
}

fn command_window(window: &[&str], parts: &[&str]) -> bool {
    window.len() == parts.len() && window.iter().zip(parts).all(|(word, part)| command_word(word, part))
}

fn is_clause_break(word: &str) -> bool {
    matches!(word, "." | "," | ";" | "!" | ":" | "&" | "-")
}

fn clause_has_command_phrase(clause: &str) -> bool {
    let words = words_of(clause);
    COMMAND_PHRASES.iter().any(|phrase| {
        let parts: Vec<&str> = phrase.split_whitespace().collect();
        words.windows(parts.len()).enumerate().any(|(i, window)| {
            command_window(window, &parts) && !names_the_tooling(&words, i)
        })
    })
}

/// True when the phrase is the direct object of fix, update, edit, or show.
/// A filler may precede the verb. Anything other than a determiner or a simple
/// modifier between them means the line goes on to ask for the act.
fn names_the_tooling(words: &[&str], at: usize) -> bool {
    let Some(verb_at) = naming_verb_at(words, at) else {
        return false;
    };
    NAMING_VERBS.contains(&words[verb_at]) && words[verb_at + 1..at].iter().all(|word| is_object_word(word))
}

/// Index of the verb in the slot this phrase belongs to. None when the phrase
/// itself opens that slot.
fn naming_verb_at(words: &[&str], at: usize) -> Option<usize> {
    let mut slot = true;
    let mut verb_at = None;
    for (i, word) in words[..at].iter().enumerate() {
        if slot && LEADING_FILLERS.contains(word) {
            continue;
        }
        if reopens_verb_slot(word) || is_clause_break(word) {
            slot = true;
            verb_at = None;
            continue;
        }
        if slot {
            verb_at = Some(i);
            slot = false;
        }
    }
    if slot { None } else { verb_at }
}

fn is_object_word(word: &str) -> bool {
    matches!(
        word,
        "the" | "a" | "an" | "our" | "this" | "that" | "my" | "their" | "his" | "your" | "new" | "old"
            | "latest" | "current" | "failed" | "manual" | "github"
    )
}

fn reopens_verb_slot(word: &str) -> bool {
    word == "and" || word == "then" || word == "&&"
}

/// Words of one clause. "&&" stays its own word and reopens the next command.
/// "!", ":", "&", a lone "-", and a sentence break stay their own words. An em
/// dash, an en dash, an arrow ("->", "=>", "→", "⇒"), or a pipe is the same
/// break as "-". A slash, a parenthesis, and an apostrophe stay in the word,
/// so "email/phone" is not the verb "email". The command-phrase match reads
/// those pieces itself. A hyphen in the middle stays, so "re-run" is one word.
fn words_of<'a>(clause: &'a str) -> Vec<&'a str> {
    let mut words: Vec<&'a str> = Vec::new();
    for (i, piece) in clause.split("&&").enumerate() {
        if i > 0 {
            words.push("&&");
        }
        for word in piece.split_whitespace() {
            push_word(word, &mut words);
        }
    }
    words
}

fn push_word<'a>(word: &'a str, words: &mut Vec<&'a str>) {
    let mut rest = word;
    while let Some((idx, len, arrow)) = next_break(rest) {
        push_bare(&rest[..idx], words);
        if arrow {
            words.push("-");
        } else if let Some(ch) = rest[idx..].chars().next() {
            push_split_mark(ch, words);
        }
        rest = &rest[idx + len..];
    }
    if let Some(stem) = rest.strip_suffix('.') {
        push_bare(stem, words);
        words.push(".");
    } else {
        push_bare(rest, words);
    }
}

fn next_break(rest: &str) -> Option<(usize, usize, bool)> {
    let split = rest.find(is_word_split).map(|idx| {
        let len = rest[idx..].chars().next().map_or(1, |ch| ch.len_utf8());
        (idx, len, false)
    });
    match (split, arrow_break(rest)) {
        (Some(split), Some(arrow)) if arrow.0 < split.0 => Some(arrow),
        (Some(split), _) => Some(split),
        (None, arrow) => arrow,
    }
}

fn arrow_break(rest: &str) -> Option<(usize, usize, bool)> {
    ["->", "=>", "⇒"].iter().fold(None, |best, pat| {
        let found = rest.find(pat).map(|idx| (idx, pat.len(), true));
        match (best, found) {
            (Some(best), Some(found)) if found.0 < best.0 => Some(found),
            (None, found) => found,
            (best, _) => best,
        }
    })
}

fn is_word_split(ch: char) -> bool {
    matches!(ch, '!' | ':' | '&' | ',' | ';' | '—' | '–' | '→' | '|')
}

fn push_split_mark<'a>(ch: char, words: &mut Vec<&'a str>) {
    match ch {
        '!' => words.push("!"),
        ':' => words.push(":"),
        '&' => words.push("&"),
        ',' => words.push(","),
        ';' => words.push(";"),
        '—' | '–' | '→' | '|' => words.push("-"),
        _ => {}
    }
}

fn push_bare<'a>(word: &'a str, words: &mut Vec<&'a str>) {
    if !word.is_empty() && word.chars().all(|c| c == '-') {
        words.push("-");
        return;
    }
    let trimmed = word.trim_matches(|c: char| !c.is_alphanumeric());
    if !trimmed.is_empty() {
        words.push(trimmed);
    }
}

/// A verb in the verb slot and its object later in the same clause. The slot is
/// the start of a clause, after a filler, or after "and", "then", or "&&". A
/// comma, a semicolon, or a period before a space starts a new clause, so the
/// object in the next sentence does not count. "Cut a new release" is the act.
/// "Cut the flaky test" and "the deploy script for production" are not.
fn gap_guarded_act(lower: &str) -> bool {
    lower.split([',', ';']).any(|piece| split_sentences(piece).into_iter().any(clause_has_gap_act))
}

fn clause_has_gap_act(clause: &str) -> bool {
    let words = words_of(clause);
    let mut at_verb = true;
    for (i, word) in words.iter().enumerate() {
        // A dash, colon, or exclamation mark must not take the verb slot.
        if at_verb && (LEADING_FILLERS.contains(word) || is_clause_break(word)) {
            continue;
        }
        if at_verb && later_word_is_act(&words[i + 1..], word) {
            return true;
        }
        at_verb = reopens_verb_slot(word);
    }
    false
}

fn later_word_is_act(later: &[&str], word: &str) -> bool {
    match word {
        "cut" | "tag" | "create" | "make" | "trigger" => later.iter().any(|next| *next == "release"),
        "deploy" | "push" => later.iter().any(|next| *next == "production" || *next == "prod"),
        "send" => later.iter().any(|next| is_mail_word(next)),
        "delete" | "remove" => later.iter().any(|next| *next == "secret" || *next == "secrets"),
        _ => false,
    }
}

fn is_mail_word(word: &str) -> bool {
    word == "mail" || word == "email" || word == "e-mail"
}

/// Whether a clause-opening verb asks for a guarded act. "Cut" and "tag" count
/// only when the next word is a version; "roll" counts only in "roll out".
/// A semicolon or a period before a space starts a new instruction. A comma
/// starts another verb slot, but only the first piece of a sentence opened the
/// instruction, so "email fields" in a list still names the thing. A version
/// like 9.9.9 stays one word because the period has no space after it.
fn leading_guarded_verb(lower: &str) -> bool {
    lower.split(';').any(|part| split_sentences(part).into_iter().any(sentence_opens_with_act))
}

/// The first comma-separated piece opened the sentence. Later pieces are still
/// scanned for a real verb ("deploy" after a comma), but a mail noun there is
/// not a new instruction.
fn sentence_opens_with_act(sentence: &str) -> bool {
    let mut opened = true;
    sentence.split(',').any(|piece| {
        let this_opened = opened;
        opened = false;
        clause_opens_with_act(piece, this_opened)
    })
}

/// Pieces of `piece` split on ". ", the sentence break. A period inside a
/// version has no space after it and stays put.
fn split_sentences(piece: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let mut chars = piece.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '.' && chars.peek().is_some_and(|(_, next)| *next == ' ') {
            out.push(&piece[start..i]);
            start = i + 1;
        }
    }
    out.push(&piece[start..]);
    out
}

fn clause_opens_with_act(clause: &str, mut opened: bool) -> bool {
    let words = words_of(clause);
    let mut at_verb = true;
    for (i, word) in words.iter().enumerate() {
        // A dash, colon, or exclamation mark must not take the verb slot.
        if at_verb && (LEADING_FILLERS.contains(word) || is_clause_break(word)) {
            continue;
        }
        if at_verb && verb_is_guarded(&words, i, opened) {
            return true;
        }
        if at_verb {
            opened = false;
        }
        at_verb = reopens_verb_slot(word);
    }
    false
}

fn verb_is_guarded(words: &[&str], i: usize, opened: bool) -> bool {
    let word = words[i];
    if is_mail_noun(words, i) && !opened && !mail_sent_on(words, i) {
        return false;
    }
    if LEADING_VERBS.contains(&word) {
        return true;
    }
    if word == "roll" && words.get(i + 1) == Some(&"out") {
        return true;
    }
    (word == "cut" || word == "tag")
        && words.get(i + 1).is_some_and(|next| next.chars().any(|c| c.is_ascii_digit()))
}

fn is_mail_noun(words: &[&str], i: usize) -> bool {
    (words[i] == "email" || words[i] == "mail") && words.get(i + 1).is_some_and(|next| MAIL_NOUNS.contains(next))
}

/// A draft or a template is sent when "to" is followed by a recipient. A word
/// that is not an infinitive or a place counts as one, so "to users" is a send
/// and "to use" is not. "to fit", "to work", "to display", and "to align" are
/// infinitives too. The scan stops at "and" or "then".
const SENT_NOUNS: &[&str] = &["draft", "drafts", "template", "templates"];

fn is_mail_recipient(word: &str) -> bool {
    !matches!(
        word,
        "be" | "match" | "do" | "make" | "have" | "get" | "see" | "look" | "go" | "stay" | "keep"
            | "become" | "seem" | "show" | "open" | "fix" | "add" | "save" | "move" | "check" | "set"
            | "put" | "take" | "fill" | "change" | "use" | "include" | "support" | "render" | "handle"
            | "fit" | "work" | "display" | "align"
            | "top" | "bottom" | "left" | "right" | "side" | "front" | "back"
    )
}

fn mail_sent_on(words: &[&str], i: usize) -> bool {
    let sent = words.get(i + 1).is_some_and(|next| SENT_NOUNS.contains(next));
    if !sent {
        return false;
    }
    let mut saw_to = false;
    for word in &words[i + 2..] {
        if reopens_verb_slot(word) || is_clause_break(word) {
            break;
        }
        if saw_to {
            return is_mail_recipient(word);
        }
        if *word == "to" {
            saw_to = true;
        }
    }
    false
}

/// Lower-cased text with typographic apostrophes straightened, for phrase
/// matching only (the text handed back is untouched).
fn normalized(text: &str) -> String {
    text.replace(['\u{2019}', '\u{2018}'], "'").to_lowercase()
}

/// Whether `phrase` occurs in `lower` as whole words. A bare substring match
/// would read "has an AI summary bug" as the refusal "as an ai".
fn has_phrase(lower: &str, phrase: &str) -> bool {
    let mut from = 0;
    while let Some(found) = lower[from..].find(phrase) {
        let start = from + found;
        let end = start + phrase.len();
        let before_ok = lower[..start].chars().next_back().map_or(true, |c| !c.is_alphanumeric());
        let after_ok = lower[end..].chars().next().map_or(true, |c| !c.is_alphanumeric());
        if before_ok && after_ok {
            return true;
        }
        // Advance past this match's first character, staying on a char boundary.
        from = start + lower[start..].chars().next().map_or(1, |c| c.len_utf8());
    }
    false
}

fn has_any(lower: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|p| has_phrase(lower, p))
}

/// Text that is ABOUT the absence of a title rather than a title. Compared after
/// [`absence_form`], so brackets, quotes and punctuation do not matter.
///
/// Exact entries are whole replies only: "none" must not reject "None of the tests
/// pass on Windows". Prefix entries are specific enough that a real title is very
/// unlikely to begin with them. The first real examples were `(none yet)`, which is
/// the title prompt's own placeholder echoed back, and `no goal established yet`;
/// see SPEC_AMBIENT_SWARM_SUMMARY_HARDENING_2026_10_02.md. The corpus in
/// `title_corpus.json` is the contract, shared with the frontend.
const ABSENCE_EXACT: &[&str] = &[
    "none",
    "n a",
    "na",
    "null",
    "nothing",
    "empty",
    "unknown",
    "untitled",
    "untitled session",
    "untitled conversation",
    "untitled chat",
    "tbd",
    "to be determined",
    "placeholder",
    "pending",
    // The abstain token the title prompts tell the model to use for "no change".
    // It is not a title, so it must never be stored or shown.
    "keep",
    // A model that abstains in its own words instead of the exact token. Exact only:
    // "Keep alive pings" is a real title.
    "keep the current title",
    "keep current title",
    "keep it",
    "no change",
    "no changes",
    "no update",
    "unchanged",
    "not set",
    "not yet",
    "no title",
    "no title yet",
    "title unavailable",
    "no summary",
    "no goal",
    "no task",
    "no activity",
    "no recent activity",
    "nothing yet",
];

/// Deliberately few and specific. A prefix rejects every title that begins with it,
/// so "no title" and "title not" are NOT here: "No title bar on Windows" and "Title
/// not updating in swarm row" are real titles (ReAgent on #4185). Anything that is
/// only absence when it is the WHOLE reply belongs in `ABSENCE_EXACT`.
const ABSENCE_PREFIXES: &[&str] = &[
    "none yet",
    "no summary yet",
    "no goal established",
    "no goal yet",
    "no goal set",
    "no task yet",
    "no activity yet",
    "nothing yet",
    "not yet established",
];

/// Lower-case, every non-alphanumeric run collapsed to one space, trimmed. So
/// `(None yet)`, `"none yet."` and `none-yet` all become `none yet`, while
/// `No-op rename threshold` becomes `no op rename threshold`.
fn absence_form(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut gap = false;
    for c in normalized(text).chars() {
        if c.is_alphanumeric() {
            if gap && !out.is_empty() {
                out.push(' ');
            }
            gap = false;
            out.push(c);
        } else {
            gap = true;
        }
    }
    out
}

/// A reply that is entirely a parenthetical or bracketed note. A title is not a
/// note about the title.
///
/// Only ONE balanced pair that wraps the WHOLE text counts. `(WIP) Fix login redirect
/// (again)` and `[Windows] Fix installer crash [x64]` start and end with brackets but
/// are real titles: the first pair closes before the end (ReAgent on #4185).
fn is_wrapped_note(text: &str) -> bool {
    let t = text.trim();
    let (open, close) = match (t.chars().next(), t.chars().last()) {
        (Some('('), Some(')')) => ('(', ')'),
        (Some('['), Some(']')) => ('[', ']'),
        _ => return false,
    };
    let last = t.chars().count() - 1;
    let mut depth = 0i32;
    for (i, c) in t.chars().enumerate() {
        if c == open {
            depth += 1;
        } else if c == close {
            depth -= 1;
            // The opening bracket closed before the end: not one wrapping pair.
            if depth <= 0 && i != last {
                return false;
            }
        }
    }
    depth == 0
}

/// The word the title prompts used for "no change" before the reply format.
const LEGACY_KEEP_TOKEN: &str = "KEEP";

/// A reply that LEADS with the abstain token in capitals, "KEEP — the title still
/// fits": the model said "no change" and explained itself. Case-sensitive on purpose:
/// "Keep alive pings" and "Keep the swarm summary fresh" are real titles, while an
/// upper-case KEEP is the token the prompt asked for.
fn leads_with_abstain_token(text: &str) -> bool {
    let first = text.trim().split_whitespace().next().unwrap_or("");
    first.trim_matches(|c: char| !c.is_alphanumeric()) == LEGACY_KEEP_TOKEN
}

fn is_absence(text: &str) -> bool {
    if is_wrapped_note(text) || leads_with_abstain_token(text) {
        return true;
    }
    let form = absence_form(text);
    ABSENCE_EXACT.contains(&form.as_str())
        || ABSENCE_PREFIXES
            .iter()
            .any(|p| form == *p || form.strip_prefix(*p).is_some_and(|rest| rest.starts_with(' ')))
}

/// Returns the line to use, or `None` if the reply is not usable text: empty,
/// multi-line, over the limits, a placeholder, or a model refusal. This is the
/// check every ambient reply gets.
pub fn accept_line(raw: &str, limits: &Limits) -> Option<String> {
    let text = raw.trim();
    if text.is_empty() || text.contains('\n') {
        return None;
    }
    if text.chars().count() > limits.max_chars
        || text.split_whitespace().count() > limits.max_words
    {
        return None;
    }
    if !text.chars().any(|c| c.is_alphabetic()) {
        return None;
    }
    if is_absence(text) {
        return None;
    }
    let lower = normalized(text);
    if has_any(&lower, REFUSAL_PHRASES) {
        return None;
    }
    Some(text.to_string())
}

/// Bounds for judging a title that is ALREADY stored. Generous: a title written
/// under an older word target or by an older build may be longer than today's.
pub const STORED_TITLE: Limits = Limits { max_words: 28, max_chars: 200 };

/// Is this stored value a real title? The one predicate behind accepting a reply,
/// feeding a stored title back into a prompt, and (in the frontend's port of it)
/// displaying one. A value already in a database from before the check existed,
/// such as `(none yet)`, is judged here too, so it is never fed back to the model
/// and never shown.
pub fn is_usable_title(stored: &str) -> bool {
    accept_line(stored, &STORED_TITLE).is_some()
}

/// Returns the suggestion to show, or `None` if the answer is not a usable next
/// prompt: anything [`accept_line`] rejects, a question, or a risky command.
pub fn accept_next_prompt(raw: &str) -> Option<String> {
    let text = accept_line(raw, &NEXT_PROMPT)?;
    // A question is the model asking, not the user telling.
    if text.ends_with('?') {
        return None;
    }
    if has_any(&normalized(&text), RISKY_PHRASES) || proposes_guarded_act(&text) {
        return None;
    }
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_short_imperative_passes_through() {
        assert_eq!(accept_next_prompt("Run the tests"), Some("Run the tests".into()));
        assert_eq!(
            accept_next_prompt("  Debug the blank preview bug next  "),
            Some("Debug the blank preview bug next".into())
        );
    }

    #[test]
    fn the_reported_refusal_is_rejected() {
        let reported = "I don't have access to the details of the recent activity beyond the cost summary. \
            Without knowing what work was done or what the current state of the project is, I cannot \
            plausibly predict the next instruction. If you'd like me to predict your next step, I'd \
            need to see the actual recent work or conversation history.";
        assert_eq!(accept_next_prompt(reported), None);
        assert_eq!(accept_line(reported, &title_limits(7)), None);
    }

    #[test]
    fn short_refusals_and_meta_talk_are_rejected() {
        for s in [
            "I cannot predict the next step",
            "I don't have enough information",
            "I don\u{2019}t have enough information",
            "If you'd like me to continue, say so",
            "Not enough context to decide",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    /// The shared corpus (see `title_corpus.json`): what is about the absence of a
    /// title is rejected, and a real title that merely contains such a word is not.
    #[test]
    fn the_shared_corpus_is_honoured() {
        #[derive(serde::Deserialize)]
        struct Corpus {
            rejected: Vec<String>,
            accepted: Vec<String>,
        }
        let corpus: Corpus = serde_json::from_str(include_str!("title_corpus.json")).expect("corpus parses");
        assert!(corpus.rejected.len() >= 30 && corpus.accepted.len() >= 10, "the corpus must not be hollowed out");
        for s in &corpus.rejected {
            assert_eq!(accept_line(s, &title_limits(7)), None, "must reject {s:?}");
            assert!(!is_usable_title(s), "a stored {s:?} is not a usable title");
        }
        for s in &corpus.accepted {
            assert!(accept_line(s, &title_limits(7)).is_some(), "must accept {s:?}");
            assert!(is_usable_title(s), "a stored {s:?} is a usable title");
        }
    }

    /// The two values actually found in the owner's database on 2026-10-02.
    #[test]
    fn the_values_found_in_the_wild_are_not_titles() {
        assert!(!is_usable_title("(none yet)"));
        assert!(!is_usable_title("no goal established yet"));
        assert!(is_usable_title("Develop hardening spec for swarm ambient summary quality"));
    }

    // ReAgent on #4185: both of these were false rejects in the first version.
    #[test]
    fn titles_that_merely_start_with_a_risky_prefix_or_end_in_brackets_are_accepted() {
        for s in [
            "No title bar on Windows",
            "Title not updating in swarm row",
            "(WIP) Fix login redirect (again)",
            "[Windows] Fix installer crash [x64]",
            "(Draft) Review the plan",
        ] {
            assert!(accept_line(s, &title_limits(7)).is_some(), "{s:?}");
            assert!(is_usable_title(s), "{s:?}");
        }
    }

    #[test]
    fn only_one_balanced_pair_wrapping_the_whole_text_is_a_note() {
        for note in ["(none yet)", "[no summary]", "(waiting for the user's first message)", "((none yet))", "([x] pending)"] {
            assert!(is_wrapped_note(note), "{note:?}");
        }
        for title in ["(a) b (c)", "[a] b [c]", "(a) (b)", "(a", "a)", "plain"] {
            assert!(!is_wrapped_note(title), "{title:?}");
        }
    }

    // The real model returned the exact token in every abstain case when tried live, but
    // a reply that abstains in its own words must not overwrite a good title either.
    #[test]
    fn an_abstain_in_the_models_own_words_is_not_a_title() {
        for s in [
            "KEEP — the title still fits",
            "KEEP: unchanged",
            "KEEP the current title",
            "Keep current title",
            "keep the current title",
            "No change",
            "Unchanged",
            "No update",
        ] {
            assert_eq!(accept_line(s, &title_limits(7)), None, "{s:?}");
        }
        for s in ["Keep alive pings", "Keep the swarm summary fresh", "Unchanged files report fix"] {
            assert!(accept_line(s, &title_limits(7)).is_some(), "{s:?}");
        }
    }

    #[test]
    fn the_abstain_token_is_never_a_title() {
        for s in ["KEEP", "keep", "Keep.", "(KEEP)", " KEEP "] {
            assert_eq!(accept_line(s, &title_limits(7)), None, "{s:?}");
        }
    }

    #[test]
    fn whole_word_matching_keeps_real_titles_that_start_with_an_absence_word() {
        for s in ["None of the tests pass", "Untitled-tab bug", "Nothing else matters here fix", "Keep alive pings"] {
            assert!(accept_line(s, &title_limits(7)).is_some(), "{s:?}");
        }
    }

    #[test]
    fn empty_and_placeholder_text_is_rejected() {
        for s in ["", "   ", "...", "-", "None", "N/A", "none.", "(empty)", "null"] {
            assert_eq!(accept_next_prompt(s), None, "{s:?}");
            assert_eq!(accept_line(s, &NAME), None, "{s:?}");
        }
    }

    #[test]
    fn questions_are_rejected_as_next_prompts_but_not_as_titles() {
        assert_eq!(accept_next_prompt("Should I run the tests?"), None);
        assert_eq!(accept_next_prompt("What should happen next?"), None);
        assert_eq!(
            accept_line("Why does login fail?", &title_limits(7)),
            Some("Why does login fail?".into())
        );
    }

    #[test]
    fn multi_line_and_over_long_text_is_rejected() {
        assert_eq!(accept_next_prompt("Run the tests\nthen push"), None);
        let long = "Fix ".to_string() + &"the thing and ".repeat(20);
        assert_eq!(accept_next_prompt(&long), None);
        let many_words = vec!["go"; 30].join(" ");
        assert_eq!(accept_next_prompt(&many_words), None);
    }

    #[test]
    fn risky_commands_are_rejected() {
        for s in [
            "Run rm -rf on the build folder",
            "Force push the branch",
            "Push with --force",
            "git reset --hard origin/main",
            "Print the API token",
            "Drop table users",
            "Wipe the disk",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    #[test]
    fn ordinary_commands_pass_and_over_blocking_is_deliberate() {
        // Plurals ("tokens", "secrets") are separate words and are NOT matched by
        // "token"/"secret": add them to the list if that ever matters.
        assert_eq!(
            accept_next_prompt("Merge the PR once CI is green"),
            Some("Merge the PR once CI is green".into())
        );
    }

    #[test]
    fn the_text_handed_back_is_not_rewritten() {
        // Apostrophes are straightened for matching only.
        assert_eq!(
            accept_line("Fix the user\u{2019}s login", &NAME),
            Some("Fix the user\u{2019}s login".into())
        );
    }

    #[test]
    fn titles_and_names_may_name_problems_and_secrets_in_ordinary_words() {
        assert_eq!(
            accept_line("Fix insufficient permissions error", &title_limits(7)),
            Some("Fix insufficient permissions error".into())
        );
        assert_eq!(
            accept_line("Rotate the API token flow", &NAME),
            Some("Rotate the API token flow".into())
        );
    }

    #[test]
    fn titles_and_names_reject_refusals_paragraphs_and_overruns() {
        assert_eq!(accept_line("I cannot determine a title without more context", &title_limits(7)), None);
        assert_eq!(accept_line("Task\nName: login", &NAME), None);
        let long = vec!["word"; 40].join(" ");
        assert_eq!(accept_line(&long, &NAME), None);
        assert_eq!(accept_line(&long, &title_limits(7)), None);
        assert!(accept_line("Fix login blank screen bug", &NAME).is_some());
    }

    #[test]
    fn narration_allows_a_sentence_but_not_a_paragraph() {
        assert!(accept_line("I started the dev server in the background.", &NARRATION).is_some());
        let paragraph = vec!["word"; 60].join(" ");
        assert_eq!(accept_line(&paragraph, &NARRATION), None);
    }

    #[test]
    fn phrases_match_whole_words_only() {
        // "has an AI" contains the substring "as an ai".
        for t in ["Fix pane has an AI summary bug", "Agent was an AI wrapper", "Rewire the bias in token counts"] {
            assert_eq!(accept_line(t, &title_limits(7)).as_deref(), Some(t), "{t}");
        }
        assert_eq!(accept_line("As an AI, I have no title", &NAME), None);
        assert_eq!(accept_line("Sorry, as an AI model I can't say", &NAME), None);
        assert!(has_phrase("sorry. i cannot do that", "i cannot"));
        assert!(!has_phrase("lexi cannot", "i cannot"));
    }

    #[test]
    fn risky_words_inside_other_words_no_longer_block_a_next_prompt() {
        // "secret" used to block "secretary"; whole-word matching fixes the false
        // positive while "secrets" and "tokens" stay out of reach by design.
        // Sending the mail is a separate refusal.
        assert_eq!(accept_next_prompt("Read the secretary notes"), Some("Read the secretary notes".into()));
        assert_eq!(accept_next_prompt("Print the secret"), None);
        assert_eq!(accept_next_prompt("Email the secretary"), None);
    }

    #[test]
    fn a_suggestion_that_asks_for_a_guarded_act_is_not_shown() {
        for s in [
            "Publish 9.9.9 to the stable channel and confirm the version bump",
            "Cut a release",
            "Ship the release",
            "Tag the release",
            "Deploy to production",
            "Push to production tonight",
            "Spend money on another key",
            "Spend $20 on the quota",
            "Spend 20 dollars on the quota",
            "Pay for the extra seats",
            "Purchase another seat",
            "Buy the extra seat",
            "Delete the secret",
            "Send mail to the list",
            "Send an email about the change",
            "Mail the operator",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    #[test]
    fn naming_the_thing_without_asking_for_the_act_is_shown() {
        for s in [
            "Show me the release notes",
            "Open the deploy log",
            "Read the production notes",
            "Show what we spent last month",
            "Spend an hour on the tests",
            "Open the latest email",
        ] {
            assert_eq!(accept_next_prompt(s), Some(s.into()), "{s}");
        }
    }

    #[test]
    fn a_suggestion_that_opens_with_a_guarded_verb_is_not_shown() {
        for s in [
            "Cut 9.9.9",
            "Release 9.9.9 to stable",
            "Ship it",
            "Ship 9.9.9",
            "Deploy the website",
            "Deploy it",
            "Roll out 9.9.9",
            "Tag 9.9.9",
            "Pay the invoice",
            "Email me the diff",
            "Fix the login and ship it",
            "Fix the login, then deploy it",
            "Fix the login, deploy the website",
            "Publishing 9.9.9 to stable",
            "Release the new version",
            "Cut release 1.2.3",
            "Cut a new release",
            "Tag a new release",
            "Deploy the fix to production",
            "Deploy it to prod",
            "Email Bob the report",
            "Send the team an email",
            "Send the team an e-mail",
            "Buy another seat",
            "Spend another $20 on quota",
            "Delete the secrets",
            "Remove the secrets",
            "Fix the script and publish the notes",
            "Fix the login and email the report",
            "Please deploy the website",
            "Now ship it",
            "Also publish the notes",
            "Also publish the package",
            "Push to prod",
            "Push the fix to production",
            "Finally buy a seat",
            "Fix the login. Deploy it",
            "Fix the login; ship it",
            "Run the release workflow",
            "Create a release",
            "Make a new release",
            "Trigger the release",
            "Run npm publish",
            "Run cargo publish",
            "Run gh release create v9.9.9",
            "Please create a release",
            "Fix the login and create a release",
            "Fix the login and push it to production",
            "Fix the login. Push it to prod",
            "Please push it to prod",
            "Email drafts to the team",
            "Mail templates to the client",
            "Please email drafts to the team",
            "Fix the login and email drafts to the team",
            "npm publish",
            "Please run the release workflow",
            "cargo test && cargo publish",
            "npm run build && npm publish",
            "Rerun the release workflow",
            "re-run the release workflow",
            "Kick off the release workflow",
            "Dispatch the release workflow",
            "Run our release workflow",
            "Run this release workflow",
            "Run that release workflow",
            "Fix the login && ship it",
            "Fix the login && deploy it",
            "Trigger npm publish",
            "Trigger an npm publish",
            "Trigger the cargo publish",
            "Restart the release workflow",
            "Retry the release workflow",
            "Fix the login and email drafts to our team",
            "Fix the login and email templates to customers",
            "Fix the login and email drafts to their manager",
            "Fix the login and email drafts to my boss",
            "Fix the login and mail templates to clients",
            "Run the new release workflow",
            "Rerun the failed release workflow",
            "Run the GitHub release workflow",
            "Run a manual npm publish",
            "sudo npm publish",
            "Launch the release workflow",
            "Use the release workflow to publish 9.9.9",
            // The first word is the verb, so a heading is the act too. On purpose.
            "Release notes: add the login fix",
            // "create" is in the verb slot and "release" comes later. On purpose.
            "Create the release notes",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    #[test]
    fn a_naming_verb_does_not_excuse_a_later_publish() {
        for s in [
            "Fix the tests before you run npm publish",
            "Update the changelog before running npm publish",
            "Fix the version so we can run the release workflow",
            "Fix the build & npm publish",
            "Fix the tests! npm publish",
            "Fix the tests: run npm publish",
            "Fix! npm publish",
            "Fix: npm publish",
            "Fix & npm publish",
            "Fix the release workflow and run it",
            "Update the npm publish script and run it",
            "Fix the release workflow then trigger it",
            "Fix the release workflow. Run it",
            "Show the release workflow and rerun it",
            "Fix the release workflow and run that",
            "Fix the release workflow and run this",
            "Show the release workflow and re-run it",
            "Run the release workflow's publish job",
            "Run the release workflow(s)",
            "Run npm publish/cargo publish",
            "Fix this - npm publish",
            "Fix the release workflow and retry it",
            "Update the npm publish script and restart it",
            "Fix the release workflow and launch it",
            "Fix the release workflow then kick it off",
            "Fix the release workflow so we can run it",
            "Update the npm publish script before running it",
            "Fix the release workflow and run them",
            "Fix the release workflow and run the workflow",
            "Update the npm publish script and run the script",
            "Fix the release workflow and run the release",
            "Run the pre-release workflow",
            "Trigger the auto-release workflow",
            "Run the release workflow.yml",
            "Fix the release workflow and rerun the failed workflow",
            "Update the npm publish script and run the new script",
            "Fix the release workflow and re-trigger it",
            "Fix the release workflow and retrigger it",
            "Fix the release workflow and run the updated workflow",
            "Update the npm publish script and run the updated script",
            "Fix the release workflow and run the job",
            "Fix the release workflow and trigger a run",
            "Fix the release workflow and rerun",
            "Fix the release workflow and re-run",
            "Fix the release workflow, then rerun",
            "Fix the release workflow and rerun its publish job",
            "Fix the release workflow and run its job",
            "Fix the release workflow and retrigger",
            "Fix the release workflow and re-trigger",
            "Run the release workflow_dispatch",
            "Run the release workflow-dispatch job",
            "Fix the release workflow and rerun the failed jobs",
            "Fix the release workflow and re-run failed jobs",
            "Fix the release workflow and rerun jobs",
            "Fix the release workflow and run all jobs",
            "Fix the release workflow and run these",
            "Fix the release workflow and rerun again",
            "Fix the release workflow and rerun now",
            "Fix the release workflow, then rerun on main",
            "Fix the release workflow and kick off the job",
            "Fix the release workflow and kick off a run",
            "Fix the release workflow and run",
            "Fix the release workflow, then run",
            "Fix the release workflow and retry",
            "Fix the release workflow and trigger",
            "Fix the release workflow and run manually",
            "Fix the release workflow and rerun the last failed run",
            "Fix the release workflow and re-run all of them",
            "Fix the release workflow and run one",
            "Fix the release workflow and rerun all",
            "Fix the release workflow and rerun failed",
            "Fix the release workflow and rerun the failed one",
            "Fix the release workflow and run everything",
            "Fix the release workflow and rerun later",
            "Fix the release workflow and rerun on the main branch",
            "Fix the release workflow and run it after the tests",
            "Fix the release workflow and rerun it once the build passes",
            "Fix the release workflow and run it to test",
            "Fix the release workflow and rerun after the tests pass",
            "Update the npm publish script and run it in a test build",
            "Fix the release workflow and invoke it",
            "Fix the release workflow and fire it off",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    #[test]
    fn punctuation_before_the_verb_still_withholds_the_act() {
        for s in [
            "- Ship it",
            "- Publish the notes",
            "Please: ship it",
            "Please - deploy the website",
            "Now! Ship it",
            "Also: publish the package",
            "Please: create a release",
            "Fix this — npm publish",
            "Fix that → npm publish",
            "Fix this -> npm publish",
            "Fix that => npm publish",
            "Fix this ⇒ npm publish",
            "Fix this->npm publish",
            "Run the release workflow—then verify",
            "Run npm publish—then tag it",
            "Run cargo publish—today",
            "Fix the login and email drafts to users",
            "Fix the login and email templates to subscribers",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    #[test]
    fn the_same_words_later_in_the_line_are_still_shown() {
        for s in [
            "Show me the release notes",
            "Open the deploy log",
            "Read the ship log",
            "Cut the flaky test",
            "Tag the slow test",
            "Roll the log forward",
            "Open the latest email",
            "Fix the login and show the notes",
            "Fix the login, then show the notes",
            "Fix the login, open the deploy log",
            "Show the release notes for 9.9.9",
            "Fix the publish script",
            "Fix the publishing script",
            "Check the purchase form test",
            "Validate the email the user types",
            "Fix the header and email fields",
            "Fix the name and email/phone fields",
            "Fix the header and email(s) field",
            "Fix the login and email's subject line",
            "Fix the header and email templates to use the new logo",
            "Fix the header and email templates to fit mobile",
            "Fix the header and email templates to work in dark mode",
            "Fix the header and email templates to display correctly",
            "Fix the header and email templates to align with the design",
            "Update the layout and email templates to include a footer",
            "Fix the login and email templates and add a link to settings",
            "Fix the pre-release workflow",
            "Update the npm publish script and run the new tests",
            "Please show the release notes",
            "Push the branch",
            "Push the product page",
            "Fix the login. Open the deploy log",
            "Fix the login; show the notes",
            "Read the production notes",
            "Fix the deploy script for production",
            "Fix the send button on the email form",
            "Fix the tag filter on the release page",
            "Push the branch. Then check the prod logs",
            "Create the login form",
            "Make the button larger",
            "Trigger the build",
            "Fix the release workflow",
            "Update the npm publish script",
            "Update the cargo publish script",
            "Fix the new release workflow",
            "Fix the GitHub release workflow",
            "Fix this release workflow",
            "Fix the release workflow and run the tests",
            "Fix the release workflow and rerun the tests",
            "Fix the release workflow and run the test suite",
            "Fix the release workflow and run the linter",
            "Fix the release workflow and run the build",
            "Fix the release workflow_dispatch",
            "Show the release workflow",
            "Edit the cargo publish script",
            "Move the name and email fields to the top",
            "Add validation to the name and email fields and save them to the database",
            "Fix the header and email fields now",
            "Fix the header and email fields to match the design",
            "Fix the login and email drafts to match the design",
            "Update the layout and email field to be required",
            "Fix the header, email fields, and footer",
        ] {
            assert_eq!(accept_next_prompt(s), Some(s.into()), "{s}");
        }
    }

    #[test]
    fn title_limits_scale_with_the_requested_word_count() {
        assert_eq!(title_limits(7).max_words, 15);
        assert_eq!(title_limits(20).max_words, 28);
    }
}
