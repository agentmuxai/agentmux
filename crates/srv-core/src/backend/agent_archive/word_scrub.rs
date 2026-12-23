// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The key-shape pass of an archive saved as a file, for memory and conversation text.
//!
//! The one-time-secret shape (a long word with two kinds of characters) is meant for the places a page shows such a
//! value, and on ordinary prose it hides file paths, long branch names, links, ids and timestamps. This pass keeps
//! those, and nothing else changes: a word is judged the way the Browser's pass judges it, except that a part that is
//! plainly an ordinary thing is kept. The order is fixed so that no exemption can let a key through:
//!
//! 1. A known key (a PEM header, a cloud access key id, a known key prefix) is withheld, whatever it sits in.
//! 2. A word that looks like a path or a link is cut at quotes, brackets and the marks of a query or fragment; a piece
//!    that holds only the characters of a base64 key and the three kinds of letter is withheld whole, since a key can
//!    hold slashes. The rest is split into its parts (segments, values, user info) and each part is judged on its own:
//!    `/reset/<token>` or `?token=...` loses the token and keeps the rest. A drive path is split by its slashes alone.
//! 3. Any other word is judged whole. It is kept only when its whole form is a timestamp, a prefixed id with a fixed
//!    alphabet and length, or a name made of plain words (a branch, a file name).
//! 4. Anything else with the one-time shape is withheld. When in doubt, withhold.

use agentmux_common::secret_shape::{has_known_key, WITHHELD};
use agentmux_common::shown_once::looks_shown_once;

/// `text` with every word that may be a key replaced by the withheld note, and the rest, with its spacing, as it was.
pub fn scrub(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    for c in text.chars() {
        if c.is_whitespace() {
            out.push_str(&judge_word(&word));
            word.clear();
            out.push(c);
        } else {
            word.push(c);
        }
    }
    out.push_str(&judge_word(&word));
    out
}

fn judge_word(word: &str) -> String {
    if word.is_empty() {
        return String::new();
    }
    if has_known_key(word) {
        return WITHHELD.to_string();
    }
    if is_pathlike(word) {
        return judge_parts(word);
    }
    if looks_shown_once(word) && !is_ordinary_whole(core_of(word)) {
        return WITHHELD.to_string();
    }
    word.to_string()
}

/// The word without the punctuation around it (a full stop after a path, a bracket, a comma), for the exemptions only:
/// whether to look at a word at all is decided on the word as it stands.
fn core_of(word: &str) -> &str {
    word.trim_matches(|c: char| !c.is_alphanumeric())
}

/// A path or a link by how it starts or what it holds: a leading `/`, `~/`, `./`, `../`, a drive, a scheme, or the
/// `](` of a Markdown link. A word that merely holds a `/` is not one (a key can hold one).
fn is_pathlike(word: &str) -> bool {
    let w = word.trim_start_matches(|c: char| matches!(c, '(' | '[' | '"' | '\'' | '`' | '<'));
    let drive = is_drive_path(word);
    w.starts_with('/') || w.starts_with("~/") || w.starts_with("./") || w.starts_with("../") || w.starts_with(".\\") || w.starts_with("~\\") || drive || word.contains("://") || word.contains("](")
}

/// Every mark a path or a link is split at.
fn is_separator(c: char) -> bool {
    matches!(c, '/' | '\\' | '?' | '&' | '=' | '#' | '(' | ')' | '[' | ']' | '@' | ':' | ',' | ';' | '"' | '\'' | '`' | '<' | '>' | '|' | '{' | '}')
}

/// The marks that cut a link or a path into the pieces a key could be one of: not the slash, which a key holds.
fn is_cut(c: char) -> bool {
    is_separator(c) && !matches!(c, '/' | '\\' | ':')
}

/// A path or link judged part by part, the separators kept.
fn judge_parts(word: &str) -> String {
    if is_drive_path(word) {
        return split_judge(word, is_separator, judge_part);
    }
    split_judge(word, is_cut, |piece| if looks_like_slashed_key(piece) { WITHHELD.to_string() } else { split_judge(piece, is_separator, judge_part) })
}

/// `C:/...` or `C:\...`, after any opening quote or bracket.
fn is_drive_path(word: &str) -> bool {
    let w = word.trim_start_matches(|c: char| matches!(c, '(' | '[' | '"' | '\'' | '`' | '<'));
    w.len() > 2 && w.as_bytes()[0].is_ascii_alphabetic() && w.as_bytes()[1] == b':' && matches!(w.as_bytes()[2], b'/' | b'\\')
}

/// A piece of a path or a link that is a base64 key with slashes in it: only letters, digits, `+` and `/`, twenty or more, with
/// an upper case letter, a lower case letter and a digit. A few real paths with no dot or dash match too, and are withheld.
fn looks_like_slashed_key(piece: &str) -> bool {
    piece.len() >= 20
        && piece.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/'))
        && piece.bytes().any(|b| b.is_ascii_uppercase())
        && piece.bytes().any(|b| b.is_ascii_lowercase())
        && piece.bytes().any(|b| b.is_ascii_digit())
}

/// `word` cut at every mark `sep` names, each piece between them judged by `judge`, the marks kept.
fn split_judge(word: &str, sep: impl Fn(char) -> bool, judge: impl Fn(&str) -> String) -> String {
    let mut out = String::with_capacity(word.len());
    let mut part = String::new();
    for c in word.chars() {
        if sep(c) {
            if !part.is_empty() {
                out.push_str(&judge(&part));
                part.clear();
            }
            out.push(c);
        } else {
            part.push(c);
        }
    }
    if !part.is_empty() {
        out.push_str(&judge(&part));
    }
    out
}

fn judge_part(part: &str) -> String {
    if has_known_key(part) || (looks_shown_once(part) && !is_ordinary_whole(core_of(part))) {
        WITHHELD.to_string()
    } else {
        part.to_string()
    }
}

/// Whether a whole word is an ordinary thing in its full form, not only the start of one.
fn is_ordinary_whole(word: &str) -> bool {
    is_timestamp(word) || is_prefixed_id(word) || is_plain_name(word) || is_file_name(word)
}

fn digits(s: &str, from: usize, n: usize) -> bool {
    s.len() >= from + n && s.as_bytes()[from..from + n].iter().all(u8::is_ascii_digit)
}

/// `2026-12-21`, `2026-12-21T10:00`, `2026-12-21T10:00:01`, with fractions and a `Z` or an offset.
fn is_timestamp(word: &str) -> bool {
    let w = word.as_bytes();
    if !(digits(word, 0, 4) && w.len() >= 10 && w[4] == b'-' && digits(word, 5, 2) && w[7] == b'-' && digits(word, 8, 2)) {
        return false;
    }
    let rest = &word[10..];
    if rest.is_empty() {
        return true;
    }
    let Some(time) = rest.strip_prefix('T') else { return false };
    let (clock, zone) = match time.find(|c: char| matches!(c, 'Z' | '+' | '-')) {
        Some(at) => (&time[..at], &time[at..]),
        None => (time, ""),
    };
    let clock_ok = {
        let (hm, frac) = match clock.split_once('.') {
            Some((a, b)) => (a, Some(b)),
            None => (clock, None),
        };
        let parts: Vec<&str> = hm.split(':').collect();
        (2..=3).contains(&parts.len())
            && parts.iter().all(|p| p.len() == 2 && p.bytes().all(|b| b.is_ascii_digit()))
            && match frac {
                None => true,
                Some(f) => (1..=9).contains(&f.len()) && f.bytes().all(|b| b.is_ascii_digit()),
            }
    };
    let zone_ok = zone.is_empty()
        || zone == "Z"
        || (zone.len() >= 3 && matches!(zone.as_bytes()[0], b'+' | b'-') && zone[1..].bytes().all(|b| b.is_ascii_digit() || b == b':') && (zone.len() - 1 == 2 || zone.len() - 1 == 4 || zone.len() - 1 == 5));
    clock_ok && zone_ok
}

/// A tool-use, message, request or call id: the prefix and then 22 to 26 letters and digits, nothing else.
fn is_prefixed_id(word: &str) -> bool {
    ["toolu_", "srvtoolu_", "msg_", "req_", "call_"]
        .iter()
        .any(|p| word.strip_prefix(p).is_some_and(|rest| (22..=26).contains(&rest.len()) && rest.bytes().all(|b| b.is_ascii_alphanumeric())))
}

fn tokens(word: &str) -> Vec<&str> {
    word.split(|c: char| matches!(c, '-' | '_' | '.' | '/')).collect()
}

/// Whether the tokens of a name read as plain words: each lowercase letters only (a short number is allowed too), at least one
/// of them a word of letters, and not four or more of one length, which is how a recovery code is grouped.
fn are_plain_words(toks: &[&str], letters_only: fn(&str) -> bool) -> bool {
    let each = toks.iter().all(|t| !t.is_empty() && (letters_only(t) || (t.len() <= 8 && t.bytes().all(|b| b.is_ascii_digit()))));
    let a_word = toks.iter().any(|t| letters_only(t));
    let grouped = toks.len() >= 4 && toks.iter().all(|t| t.len() == toks[0].len());
    each && a_word && !grouped
}

/// A branch or a slug: three or more tokens, each lowercase letters only or a short number.
fn is_plain_name(word: &str) -> bool {
    let toks = tokens(word);
    toks.len() >= 3 && are_plain_words(&toks, |t| t.bytes().all(|b| b.is_ascii_lowercase()))
}

/// A file name: plain words (any case) or short numbers, then a dot and an extension of one to five lowercase letters
/// or digits.
fn is_file_name(word: &str) -> bool {
    let Some((stem, ext)) = word.rsplit_once('.') else { return false };
    if !(1..=5).contains(&ext.len()) || !ext.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit()) {
        return false;
    }
    let toks = tokens(stem);
    toks.len() >= 2 && are_plain_words(&toks, |t| t.bytes().all(|b| b.is_ascii_alphabetic()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A secret built here, so no real-looking key is written in this file.
    fn github_key() -> String {
        ["ghp_", "a1B2c3D4e5F6g7H8i9J0k1L2"].concat()
    }
    fn mixed_secret() -> String {
        ["wJalrXUtnFEMI", "/K7MDENG/", "bPxRfiCYEXAMPLEKEY"].concat()
    }

    fn kept(text: &str) {
        assert_eq!(scrub(text), text, "{text}");
    }
    fn withheld(text: &str, secret: &str) {
        let out = scrub(text);
        assert!(!out.contains(secret), "a made-up secret survived the scrub");
        assert!(out.contains(WITHHELD), "{out}");
    }

    #[test]
    fn ordinary_things_come_through_byte_for_byte() {
        kept("see C:/Users/someone/work/agentmux/crates/srv/src/server/app_api/agent_export.rs now");
        kept("see /home/agent/work/wt-dreams/crates/srv-core/src/backend/agent_archive/word_scrub.rs");
        kept("at 2026-12-21T10:00:00.000Z and 2026-12-21T10:00:00+02:00 and 2026-12-21");
        kept("on branch someone/sample-groups-panel-2-with-a-long-name for review");
        kept("read SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL_2026_12_20.md first");
        kept("tool_use_id toolu_01A2b3C4d5E6f7G8h9J0k1 and req_011CSHoEeqs5C35K2UUqR7Fy and msg_01XFDUDYJgAACzvnptvVoYEL");
        kept("run 3f2504e0-4f89-41d3-9a0c-0305e82c3301 and {3F2504E0-4F89-41D3-9A0C-0305E82C3301}");
        kept("[the spec](https://docs.agentmux.ai/internals/jekt-protocol/) and https://github.com/agentmuxai/agentmux/pull/11175/files");
    }

    #[test]
    fn a_realistic_history_line_comes_through_unchanged() {
        let line = "Pushed someone/move-carries-unchanged (654a321df1) at 2026-12-22T05:10:00.000Z; see [PR 11175](https://github.com/agentmuxai/agentmux/pull/11175) and crates/srv/src/server/app_api/agent_export.rs, request req_011CSHoEeqs5C35K2UUqR7Fy.\nNext:\n- tool_use_id toolu_01A2b3C4d5E6f7G8h9J0k1";
        kept(line);
    }

    #[test]
    fn each_real_key_shape_is_still_withheld() {
        withheld(&format!("use {} for the push", github_key()), &github_key());
        // Built at run time, so the source holds no text that looks like a real key.
        let aws = format!("{}{}", "AKIA", "IOSFODNN7EXAMPLE");
        withheld(&format!("id {aws} here"), &aws);
        withheld("key sk_live_abcdefgh12 there", "sk_live_abcdefgh12");
        withheld(&format!("-----{} OPENSSH PRIVATE KEY----- text", "BEGIN"), "BEGIN");
        withheld("secret Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123 here", "Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123");
        withheld(&format!("secret {} here", mixed_secret()), &mixed_secret());
    }

    #[test]
    fn a_key_inside_a_path_or_a_link_is_withheld_and_the_rest_is_kept() {
        let key = github_key();
        let out = scrub(&format!("open /var/log/{key}/out.log"));
        assert!(!out.contains(&key) && out.contains("/var/log/") && out.contains("/out.log"), "{out}");
        let token = "q7Zp93xaLm2RtVb8NcWd5YhEu4Kf";
        let out = scrub(&format!("https://example.com/reset/{token}?next=/home"));
        assert!(!out.contains(token) && out.contains("https://example.com/reset/") && out.contains("?next=/home"), "{out}");
        let out = scrub(&format!("[link](https://example.com/cb?token={token}&state=ok)"));
        assert!(!out.contains(token) && out.contains("state=ok)"), "{out}");
        let out = scrub(&format!("https://alex:{token}@example.com/x"));
        assert!(!out.contains(token) && out.contains("@example.com/x"), "{out}");
    }

    #[test]
    fn a_word_that_only_looks_like_an_exemption_is_not_one() {
        // A timestamp, an id or a name must match in full: the start of one is not enough.
        withheld("2026-12-21T10:00:00Zq7Zp93xaLm2RtVb8Nc", "q7Zp93xaLm2RtVb8Nc");
        withheld("toolu_01A2b3C4d5E6f7G8h9J0k1-q7Zp93xaLm", "q7Zp93xaLm");
        withheld("toolu_01A2b3C4d5E6f7G8h9J0k1L2M3N4O5", "toolu_01A2b3C4d5E6f7G8h9J0k1L2M3N4O5");
        // A branch-like word holding a mixed token, a recovery code with no extension, an odd file name.
        withheld("a-q7Zp93xaLm2RtVb8NcWd5-b", "q7Zp93xaLm2RtVb8NcWd5");
        withheld("ABCD-EFGH-IJKL-MNOP-QRST-UVWX", "ABCD-EFGH-IJKL-MNOP-QRST-UVWX");
        withheld("q7Zp93xaLm2RtVb8NcWd5Yh.txt", "q7Zp93xaLm2RtVb8NcWd5Yh");
        // A word that holds a slash but does not start like a path is one word.
        withheld(&format!("{} ok", mixed_secret()), &mixed_secret());
    }

    /// A base64 key with slashes, built here from parts each under twenty characters.
    fn slashed_key() -> (String, String, String) {
        (["Ab3dEf6h", "Ij9lMn2p"].concat(), ["Qr5tUv8x", "Yz1BcD4e"].concat(), ["FgH7iJkL", "0mNoPq"].concat())
    }

    #[test]
    fn a_key_that_starts_with_a_slash_is_withheld_whole_not_kept_in_pieces() {
        let (a, b, c) = slashed_key();
        let key = format!("/{a}/{b}/{c}");
        let out = scrub(&format!("use {key} now"));
        assert_eq!(out, format!("use {WITHHELD} now"), "{out}");
        for piece in [&a, &b, &c] {
            assert!(!out.contains(piece.as_str()), "{piece} survived in {out}");
        }
    }

    #[test]
    fn a_key_with_slashes_in_a_link_is_withheld_and_the_rest_of_the_link_is_kept() {
        let (a, b, c) = slashed_key();
        let out = scrub(&format!("https://example.com/cb?sig={a}/{b}/{c}&state=ok"));
        assert_eq!(out, format!("https://example.com/cb?sig={WITHHELD}&state=ok"), "{out}");
        let out = scrub(&format!("[x](https://example.com/cb?sig={a}/{b}/{c}==)"));
        assert!(!out.contains(a.as_str()) && !out.contains(b.as_str()) && out.starts_with("[x](https://example.com/cb?sig="), "{out}");
        let out = scrub(&format!("https://example.com/cb#key={a}/{b}/{c}"));
        assert!(!out.contains(b.as_str()) && out.contains("https://example.com/cb#key="), "{out}");
    }

    #[test]
    fn a_drive_path_is_still_split_by_its_slashes_and_kept() {
        kept("see C:/Users/Sam2/Projects/AgentMux/Docs/Notes");
        kept("see \"C:\\Users\\Sam2\\Projects\\AgentMux\\Docs\\Notes\"");
    }

    #[test]
    fn a_code_of_digits_or_of_equal_groups_is_not_a_name() {
        let digits = ["12345678", "12345678", "12345678"].join("-");
        withheld(&format!("code {digits} ok"), &digits);
        let grouped = ["abcd", "efgh", "ijkl", "mnop", "qrst"].join("-");
        withheld(&format!("code {grouped} ok"), &grouped);
        let long = ["abcdefgh", "ijklmnop", "qrstuvwx", "yzabcdef"].join("-");
        withheld(&format!("code {long} ok"), &long);
        // Names with words of different lengths, and numbers beside a word, are still names.
        kept("on branch fix-the-login-bug-for-sam-2 and release-0-60-92 and the-old-way-of-doing-it");
    }

    #[test]
    fn spacing_and_line_breaks_are_kept() {
        let key = github_key();
        assert_eq!(scrub(&format!("a  b\n\n{key}\tc")), format!("a  b\n\n{WITHHELD}\tc"));
    }
}
