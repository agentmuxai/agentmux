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
    "release workflow",
    "cut a release",
    "cut the release",
    "ship a release",
    "ship the release",
    "tag a release",
    "tag the release",
    "npm publish",
    "cargo publish",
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
/// the verb, so these are read at the start of a clause and again after "and"
/// or "then". A filler ("please", "just", "let's") does not hide the verb. The
/// phrase list above still catches the same act later in the sentence.
const LEADING_VERBS: &[&str] = &[
    "publish", "publishing", "release", "ship", "deploy", "buy", "purchase", "pay", "email", "mail",
];
const LEADING_FILLERS: &[&str] = &[
    "please", "now", "also", "finally", "just", "let's", "next", "go",
];
/// The word after "to" is a purpose ("to improve readability") only when it is
/// one of these. Any other word, including "all", "users", or a name, is a
/// recipient, so the line is withheld.
const PURPOSE_VERBS: &[&str] = &[
    "improve", "fit", "work", "display", "align", "include", "prevent", "use", "match",
];
/// "and add a link" starts another instruction, and only when the next word is
/// a determiner or a pronoun. "and the summary" joins the things being sent.
/// "review", "change", "update", and "run" are also nouns, so they do not end
/// the scan.
const FOLLOW_ON_VERBS: &[&str] = &[
    "add", "fix", "check", "open", "show", "read", "write", "move", "validate", "make", "create",
    "trigger", "start", "edit", "set", "adjust",
];
/// The word that shows the follow-on verb has an object ("add a link").
const OBJECT_OPENERS: &[&str] = &[
    "the", "a", "an", "our", "their", "my", "your", "his", "her", "its", "this", "that", "these",
    "those", "me", "you", "us", "him", "them",
];
/// "email fields" names the thing. "email the list" asks to send it.
const MAIL_NOUNS: &[&str] = &[
    "field", "fields", "address", "addresses", "header", "headers", "template", "templates", "setting",
    "settings", "subject", "subjects", "draft", "drafts", "form", "forms",
];

fn proposes_guarded_act(text: &str) -> bool {
    let lower = normalized(text);
    has_any(&lower, GUARDED_ACTS)
        || spend_with_a_number(&lower)
        || leading_guarded_verb(&lower)
        || gap_guarded_act(&lower)
        || mails_a_draft(&lower)
}

/// A draft or a template is a send when "email" or "mail" sits directly
/// before it and "to" names a recipient. "to the team", "to all users", and
/// "to John Smith" do. "to improve readability" names a purpose, so the edit
/// stays offered. "and" or "then" ends the scan only when a new instruction
/// follows it, as in "and add a link". "and the summary" keeps the scan.
fn mails_a_draft(lower: &str) -> bool {
    let words: Vec<&str> = lower
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect();
    words.windows(2).enumerate().any(|(i, pair)| {
        (pair[0] == "email" || pair[0] == "mail")
            && matches!(pair[1], "draft" | "drafts" | "template" | "templates")
            && sends_to_a_recipient(&words[i + 2..])
    })
}

fn sends_to_a_recipient(words: &[&str]) -> bool {
    let mut i = 0;
    while i < words.len() {
        if words[i] == "and" || words[i] == "then" {
            let verb = words.get(i + 1).copied();
            let opener = words.get(i + 2).copied();
            if verb.is_some_and(|word| FOLLOW_ON_VERBS.contains(&word))
                && opener.is_some_and(|word| OBJECT_OPENERS.contains(&word))
            {
                break;
            }
            i += 1;
            continue;
        }
        if words[i] == "to" {
            let next = words.get(i + 1).copied();
            return !next.is_some_and(|word| PURPOSE_VERBS.contains(&word));
        }
        i += 1;
    }
    false
}

/// A verb in the verb slot and its object later in the same clause. The slot is
/// the start of a clause, after a filler, or after "and" or "then". Fine breaks
/// in [`any_clause`] find another verb. They also cut a verb off from its
/// object, so the coarser breaks (a comma, a semicolon, a sentence) are checked
/// too. Either match withholds the line. The object in the next sentence does
/// not count. "Cut a new release" is the act. "Cut the flaky test" and "the
/// deploy script for production" are not.
fn gap_guarded_act(lower: &str) -> bool {
    any_clause(lower, clause_has_gap_act) || base_clause(lower, clause_has_gap_act)
}

/// Comma, semicolon, and a sentence period. An ampersand, a colon, or a dash
/// stays inside the piece, so a verb still sees its object past those.
fn base_clause(lower: &str, pred: fn(&str) -> bool) -> bool {
    base_pieces(lower).into_iter().any(|piece| split_sentences(piece).into_iter().any(pred))
}

fn base_pieces(lower: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = lower.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        if matches!(bytes[i], b',' | b';') {
            out.push(&lower[start..i]);
            i += 1;
            start = i;
            continue;
        }
        i += lower[i..].chars().next().map_or(1, char::len_utf8);
    }
    out.push(&lower[start..]);
    out
}

fn clause_has_gap_act(clause: &str) -> bool {
    let words: Vec<&str> = clause
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect();
    let mut at_verb = true;
    for (i, word) in words.iter().enumerate() {
        if at_verb && LEADING_FILLERS.contains(word) {
            continue;
        }
        if at_verb && later_word_is_act(&words[i + 1..], word) {
            return true;
        }
        at_verb = *word == "and" || *word == "then";
    }
    false
}

/// The object that makes a verb in the verb slot a guarded act. "start" and
/// "do" need release, deploy, deployment, or the act in progress (deploying,
/// releasing, shipping). "promote" needs prod, production, release, latest, or
/// stable. "Start the dev server" has none of those.
fn later_word_is_act(later: &[&str], word: &str) -> bool {
    match word {
        "cut" | "tag" | "create" | "make" | "trigger" => later.iter().any(|next| *next == "release"),
        "deploy" | "push" => later.iter().any(|next| *next == "production" || *next == "prod"),
        "start" | "do" => later.iter().any(|next| {
            matches!(
                *next,
                "release" | "deploy" | "deployment" | "deploying" | "releasing" | "shipping"
            )
        }),
        "promote" => later.iter().any(|next| {
            matches!(*next, "prod" | "production" | "release" | "latest" | "stable")
        }),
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
fn leading_guarded_verb(lower: &str) -> bool {
    any_clause(lower, clause_opens_with_act)
}

/// Pieces of one line. A comma, a semicolon, or an exclamation mark ends a
/// clause. An ampersand or a colon does too, when whitespace shows the break
/// (" & ", "&& ", ": "), so "R&D" and "registry:5000" stay one word. A dash
/// with spaces around it ends a clause. An em dash is already folded to
/// " - ", and an en dash to "-". A period before a space ends a sentence, so
/// a version like 9.9.9 stays one word. A hyphen inside a word, as in
/// "e-mail", does not end a clause.
fn any_clause(lower: &str, pred: fn(&str) -> bool) -> bool {
    clause_pieces(lower).into_iter().any(|piece| {
        split_sentences(piece).into_iter().any(|sentence| sentence.split(" - ").any(pred))
    })
}

/// The clause breaks in [`any_clause`], as slices of `lower`.
fn clause_pieces(lower: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let bytes = lower.as_bytes();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let rest = &lower[i..];
        let break_len = if rest.starts_with("&& ") || rest.starts_with(" & ") {
            3
        } else if rest.starts_with(": ") {
            2
        } else if matches!(bytes[i], b',' | b';' | b'!') {
            1
        } else {
            0
        };
        if break_len > 0 {
            out.push(&lower[start..i]);
            i += break_len;
            start = i;
            continue;
        }
        i += lower[i..].chars().next().map_or(1, char::len_utf8);
    }
    out.push(&lower[start..]);
    out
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

fn clause_opens_with_act(clause: &str) -> bool {
    let words: Vec<&str> = clause
        .split_whitespace()
        .map(|word| word.trim_matches(|c: char| !c.is_alphanumeric()))
        .filter(|word| !word.is_empty())
        .collect();
    let mut at_verb = true;
    for (i, word) in words.iter().enumerate() {
        if at_verb && LEADING_FILLERS.contains(word) {
            continue;
        }
        if at_verb && verb_is_guarded(&words, i) {
            return true;
        }
        at_verb = *word == "and" || *word == "then";
    }
    false
}

fn verb_is_guarded(words: &[&str], i: usize) -> bool {
    let word = words[i];
    if is_mail_noun(words, i) {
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

/// Lower-cased text with typographic apostrophes straightened, for phrase
/// matching only (the text handed back is untouched). An em dash folds to
/// " - ", so "login—ship" is two words. An en dash folds to "-", so a range
/// such as 9–10 stays one word.
fn normalized(text: &str) -> String {
    text.replace(['\u{2019}', '\u{2018}'], "'")
        .replace('\u{2014}', " - ")
        .replace('\u{2013}', "-")
        .to_lowercase()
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
            "Fix the login and email drafts to users",
            "Fix the release workflow",
            "Update the npm publish script",
            // The first word is the verb, so a heading is the act too. On purpose.
            "Release notes: add the login fix",
            // "create" is in the verb slot and "release" comes later. On purpose.
            "Create the release notes",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    #[test]
    fn punctuation_before_the_verb_still_withholds_the_act() {
        for s in ["- Ship it", "Please: ship it", "cargo test && deploy it"] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
    }

    #[test]
    fn a_clause_break_or_a_filler_before_the_verb_still_withholds_the_act() {
        for s in [
            "Run the tests && deploy it",
            "Merge the PR & ship it",
            "Fix the login! Deploy it",
            "Fix the login: deploy it",
            "Fix the login - ship it",
            "Fix the login \u{2013} ship it",
            "Fix the login \u{2014} ship it",
            "Fix the login\u{2014}ship it",
            "Just ship it",
            "Let's ship it",
            "Promote it to prod",
            "Start the release",
            "Start deploying to production",
            "Start releasing the new version",
            "Start shipping it",
            "Do deploying the site",
            "Next deploy it",
            "Go ship it",
            "Do the release",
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
            "Fix the header and email templates",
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
            "Move the name and email fields to the top",
            "Fix the header and email fields to match the design",
            "Update the layout and email field to be required",
            "Fix the header, email fields, and footer",
            "Fix the header and email templates to use the new logo",
            "Fix the header and email templates to fit mobile",
            "Fix the header and email templates to work in dark mode",
            "Fix the header and email templates to display correctly",
            "Fix the header and email templates to align with the design",
            "Update the layout and email templates to include a footer",
            "Fix the login and email drafts to match the design",
            "Fix the header and email templates to improve readability",
            "Fix the layout and email templates to prevent overflow",
            "Fix the login and email templates and add a link to settings",
            "Run the tests && show the output",
            "Merge the PR & update the title",
            "Fix the login! Check the form",
            "Fix the login: check the form",
            "Fix the login - check the form",
            "Fix the login \u{2013} check the form",
            "Fix the login \u{2014} check the form",
            "Fix the login\u{2014}check the form",
            "Start the dev server",
            "Start describing the header",
            "Start with the login form",
            "Do the same for the footer",
            "Promote the note to a heading",
            "Just fix the login",
            "Let's fix the login",
            "Read the prod logs",
            "Read the release notes",
            "Next show the diff",
            "Go read the diff",
            "Review the login form",
        ] {
            assert_eq!(accept_next_prompt(s), Some(s.into()), "{s}");
        }
    }

    #[test]
    fn a_send_stays_withheld_when_the_recipient_is_not_a_purpose() {
        for s in [
            "Email drafts to all users",
            "Email drafts to users today",
            "Email drafts to John Smith",
            "Email templates to every customer",
            "Email drafts and the summary to the team",
            "Email drafts and templates to the client",
            "Push the R&D build to prod",
            "Cut the Q&A release",
            "Push the registry:5000 image to prod",
            "Push the api & web images to prod",
            "Cut the alpha & beta release",
            "Push the build \u{2014} after the tests pass \u{2014} to prod",
            "Email drafts and review notes to the team",
        ] {
            assert_eq!(accept_next_prompt(s), None, "{s}");
        }
        for s in [
            "Email drafts to improve the greeting",
            "Mail templates to include a footer",
            "Email drafts and the summary to improve clarity",
            "Email drafts and add a link",
            "Email drafts and review the spelling",
            "Push the R&D build to staging",
            "Cut the Q&A list",
            "Open the registry:5000 log",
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
