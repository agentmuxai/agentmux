// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A secret a web page shows once: a new OAuth client secret, an app registration's
//! client secret, a key next to a Copy button
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §15.1).
//!
//! The shape alone would hide too much (a long identifier, a path), so callers use it
//! only where a page shows such a value: a read-only field, a `code`, `pre`, `kbd` or
//! `samp` element, or the row or container of a button named like "Copy". There, a
//! value with the shape is hidden from the agent, which saves it with `Browser`
//! `capture` instead of reading it.

/// What the agent sees in place of the value.
pub const SHOWN_ONCE: &str = "[secret: shown once; use Browser capture to save it]";

const MIN: usize = 20;
const MAX: usize = 512;

/// `8-4-4-4-12` hex, with or without braces: an Azure client or tenant id, which
/// isn't secret.
fn is_guid(s: &str) -> bool {
    let s = s.strip_prefix('{').and_then(|s| s.strip_suffix('}')).unwrap_or(s);
    let groups: Vec<&str> = s.split('-').collect();
    groups.len() == 5 && groups.iter().zip([8, 4, 4, 4, 12]).all(|(g, n)| g.len() == n && g.bytes().all(|b| b.is_ascii_hexdigit()))
}

fn is_url(s: &str) -> bool {
    let lower = s.to_ascii_lowercase();
    lower.contains("://") || lower.starts_with("www.") || lower.starts_with("mailto:")
}

/// Whether one whitespace-free piece of text could be a one-time secret at all:
/// 20 to 512 characters, at least two of lowercase, uppercase, digits and symbols,
/// and not a GUID, pure hex (a commit SHA, which agents need) or a URL. Much
/// ordinary code is that too; [`looks_shown_once`] tells the two apart.
pub fn may_be_shown_once(token: &str) -> bool {
    let n = token.chars().count();
    if !(MIN..=MAX).contains(&n) || token.chars().any(char::is_whitespace) {
        return false;
    }
    if is_guid(token) || token.bytes().all(|b| b.is_ascii_hexdigit()) || is_url(token) {
        return false;
    }
    let classes = [
        token.chars().any(|c| c.is_lowercase()),
        token.chars().any(|c| c.is_uppercase()),
        token.chars().any(|c| c.is_ascii_digit()),
        token.chars().any(|c| !c.is_alphanumeric()),
    ];
    classes.iter().filter(|c| **c).count() >= 2
}

/// How the keys of well-known services start.
const KEY_STARTS: &[&str] = &[
    "sk_", "rk_", "pk_", "whsec_", "ghp_", "gho_", "ghu_", "ghs_", "ghr_", "github_pat_", "glpat-", "xoxb-", "xoxp-", "xoxa-", "xapp-", "eyJ", "AIza", "GOCSPX-",
    "AKIA", "ASIA", "sk-", "SG.", "npm_", "pypi-", "hf_", "dckr_pat_", "hvs.",
];

/// How many characters are looked at together, and how many pieces in them are what words and code don't have:
/// among the letters and digits alone, and with every other character as a piece of its own.
const WINDOW: usize = 16;
const PIECES: usize = 3;
const PIECES_WITH_SYMBOLS: usize = 7;

/// Whether a run of letters reads like a word: four or longer, with a vowel, and no five consonants in a row.
fn is_word(piece: &[char]) -> bool {
    let vowel = |c: &char| "aeiouyAEIOUY".contains(*c);
    piece.len() >= 4 && piece.iter().all(char::is_ascii_alphabetic) && piece.iter().any(vowel) && !piece.windows(5).any(|w| !w.iter().any(vowel))
}

/// The pieces of `chars`, as (start, end): small letters with the capital before them, capitals, digits, and any other
/// character alone.
fn pieces(chars: &[char]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut at = 0;
    while at < chars.len() {
        let run = |from: usize, is: fn(&char) -> bool| from + chars[from..].iter().take_while(|c| is(c)).count();
        let c = chars[at];
        let end = if c.is_ascii_uppercase() {
            // A capital with small letters after it is one piece with them, else it goes with the capitals after it.
            let small = run(at + 1, char::is_ascii_lowercase);
            if small > at + 1 { small } else { run(at, char::is_ascii_uppercase) }
        } else if c.is_ascii_lowercase() {
            run(at, char::is_ascii_lowercase)
        } else if c.is_ascii_digit() {
            run(at, char::is_ascii_digit)
        } else {
            at + 1
        };
        out.push((at, end));
        at = end;
    }
    out
}

/// Whether some [`WINDOW`] of `chars` starts `least` pieces or more and at most `share` of it, in hundredths, is words.
fn changes_too_often(chars: &[char], least: usize, share: usize) -> bool {
    let pieces = pieces(chars);
    let mut starts = vec![false; chars.len()];
    let mut in_word = vec![false; chars.len()];
    for &(from, to) in &pieces {
        starts[from] = true;
        in_word[from..to].fill(is_word(&chars[from..to]));
    }
    let count = |of: &[bool]| of.iter().filter(|b| **b).count();
    (0..=chars.len().saturating_sub(WINDOW)).any(|i| {
        let to = chars.len().min(i + WINDOW);
        count(&starts[i..to]) >= least && count(&in_word[i..to]) * 100 <= share * WINDOW
    })
}

/// Letters and digits in one run of 16 or longer, both in it, with `-` and `_` left out.
fn has_mixed_run(token: &str) -> bool {
    let joined: String = token.chars().filter(|c| !matches!(c, '-' | '_')).collect();
    joined
        .split(|c: char| !c.is_ascii_alphanumeric())
        .any(|run| run.len() >= WINDOW && run.bytes().any(|b| b.is_ascii_digit()) && run.bytes().any(|b| b.is_ascii_alphabetic()))
}

/// Whether a key of a well-known service starts in `token`: at its start or after a mark, not within a word (`task-list`).
fn has_known_start(token: &str) -> bool {
    KEY_STARTS.iter().any(|start| token.match_indices(start).any(|(at, _)| !token[..at].ends_with(|c: char| c.is_alphanumeric())))
}

/// Four plain words or more joined by `-`: a passphrase a page made up, also with its name before it (`key=`, `"key":`).
fn is_passphrase(token: &str) -> bool {
    let mark = |c: char| "\"'`.,;:!?()[]{}<>".contains(c);
    let token = token.trim_matches(mark);
    let token = token.rsplit(['=', ':']).next().unwrap_or(token).trim_matches(mark);
    token.split('-').count() >= 4 && token.split('-').all(|w| w.len() >= 2 && w.bytes().all(|b| b.is_ascii_lowercase()))
}

/// The symbols that passwords have most. In words and code two different ones seldom stand between letters, or three close together.
const PASSWORD_MARKS: &str = "!@#$%^&*";

/// Whether some [`WINDOW`] of `chars` has two different ones of [`PASSWORD_MARKS`] that each stand between letters or digits, or
/// three different ones anywhere.
fn has_password_marks(chars: &[char]) -> bool {
    let plain = |at: Option<usize>| at.and_then(|at| chars.get(at)).is_some_and(|c| c.is_alphanumeric());
    let marks: Vec<(usize, usize, bool)> = chars
        .iter()
        .enumerate()
        .filter_map(|(at, c)| PASSWORD_MARKS.find(*c).map(|which| (at, which, plain(at.checked_sub(1)) && plain(Some(at + 1)))))
        .collect();
    marks.iter().enumerate().any(|(first, (from, ..))| {
        let (mut any, mut between) = (0u32, 0u32);
        for (_, which, inside) in marks[first..].iter().take_while(|(at, ..)| *at < from + WINDOW) {
            any |= 1 << which;
            between |= u32::from(*inside) << which;
        }
        between.count_ones() >= 2 || any.count_ones() >= 3
    })
}

/// `2026-12-27T08:00:00Z`, also with parts of a second or an offset.
fn is_timestamp(token: &str) -> bool {
    let b = token.trim_matches(|c: char| matches!(c, '"' | '\'' | ',' | ';')).as_bytes();
    let form = b"dddd-dd-ddTdd:dd";
    b.len() >= form.len()
        && b.iter().zip(form).all(|(c, f)| if *f == b'd' { c.is_ascii_digit() } else { c == f })
        && b[form.len()..].iter().all(|c| c.is_ascii_digit() || b":.+-Z".contains(c))
        && b.len() <= "2026-12-27T08:00:00.000000000+00:00".len()
}

/// Whether one whitespace-free piece of text has the shape of a one-time secret: it [could be one](may_be_shown_once), and
/// it isn't made of words the way code, a path or a name is. A made-up value changes between small letters, capitals, digits
/// and symbols all the time.
pub fn looks_shown_once(token: &str) -> bool {
    if !may_be_shown_once(token) || is_timestamp(token) {
        return false;
    }
    let chars: Vec<char> = token.chars().collect();
    let plain: Vec<char> = chars.iter().copied().filter(char::is_ascii_alphanumeric).collect();
    has_known_start(token)
        || has_mixed_run(token)
        || is_passphrase(token)
        || has_password_marks(&chars)
        || token.split(|c: char| !c.is_ascii_uppercase()).any(|run| run.len() >= WINDOW)
        || (plain.len() >= WINDOW && changes_too_often(&plain, PIECES, 70))
        || changes_too_often(&chars, PIECES_WITH_SYMBOLS, 32)
}

/// Whether `text` holds a value with that shape.
pub fn has_shown_once(text: &str) -> bool {
    text.split_whitespace().any(looks_shown_once)
}

/// `text` with every value of that shape replaced by [`SHOWN_ONCE`]; the rest, and
/// its spacing, as it was.
pub fn mask(text: &str) -> String {
    mask_by(text, looks_shown_once)
}

/// The same with every value that [could be one](may_be_shown_once): for text of which it isn't known whether the page draws it.
pub fn mask_all(text: &str) -> String {
    mask_by(text, may_be_shown_once)
}

/// `text` with every word that `is_one` says yes to replaced by [`SHOWN_ONCE`].
pub fn mask_by(text: &str, is_one: impl Fn(&str) -> bool) -> String {
    if !text.split_whitespace().any(&is_one) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if is_one(word) {
            out.push_str(SHOWN_ONCE);
        } else {
            out.push_str(word);
        }
        word.clear();
    };
    for c in text.chars() {
        if c.is_whitespace() {
            flush(&mut word, &mut out);
            out.push(c);
        } else {
            word.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn real_one_time_secrets_have_the_shape() {
        for s in [
            // A GitHub OAuth app client secret is 40 hex: not masked by shape (see below), but
            // a GitHub App's or an Azure client secret is.
            "Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123",
            "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            "tok_Example_AbCdEfGhIjKlMnOpQr2",
            "AbCdEfGhIjKlMnOpQrStUvWx",
        ] {
            assert!(looks_shown_once(s), "{s}");
        }
    }

    /// Values made up here, the same at each run: `n` characters of `from`.
    struct MadeUp(u64);
    impl MadeUp {
        fn of(&mut self, from: &str, n: usize) -> String {
            let from: Vec<char> = from.chars().collect();
            (0..n)
                .map(|_| {
                    self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
                    from[(self.0 >> 33) as usize % from.len()]
                })
                .collect()
        }
    }

    #[test]
    fn a_made_up_key_of_every_common_form_is_caught() {
        const SMALL: &str = "abcdefghijklmnopqrstuvwxyz";
        const DIGITS: &str = "0123456789";
        let letters = SMALL.to_string() + &SMALL.to_uppercase();
        let all = letters.clone() + DIGITS;
        let (url, base64, hex, capitals) = (all.clone() + "-_", all.clone() + "+/", "0123456789abcdef", SMALL.to_uppercase() + DIGITS);
        // How it starts, what the rest is made of, and how long that is.
        let forms: &[(&str, &str, usize)] = &[
            ("ghp_", &all, 36),
            ("glpat-", &url, 20),
            ("AIza", &url, 35),
            ("GOCSPX-", &url, 28),
            ("sk_live_", &all, 24),
            ("sk-proj-", &url, 120),
            ("hf_", &letters, 34),
            ("npm_", &all, 36),
            ("dckr_pat_", &url, 27),
            ("SG.", &url, 66),
            ("key-", hex, 32),
            ("API_KEY=", &all, 32),
            ("{\"key\":\"", &url, 32),
            ("connect(\"", &url, 32),
            ("", &base64, 40),
            ("", &url, 40),
            ("", &all, 32),
            ("", &capitals, 32),
        ];
        let mut made = MadeUp(159);
        for (start, from, n) in forms {
            for _ in 0..2000 {
                let key = format!("{start}{}", made.of(from, *n));
                assert!(!may_be_shown_once(&key) || looks_shown_once(&key), "{start}: {key}");
            }
        }
        // A password with symbols has no form of its own: nearly all are caught.
        let symbols = all.clone() + "!@#$%^&*()-_=+[]{};:,.?";
        let missed = (0..2000).filter(|_| !looks_shown_once(&made.of(&symbols, 24))).count();
        assert!(missed <= 4, "{missed} of 2000");
        assert!(looks_shown_once("made-up-plain-key-words") && looks_shown_once("\"some-more-made-up-words\","));
        // Also with its name before it.
        for named in ["key=made-up-plain-words", "\"password\":\"made-up-plain-words\",", "API_KEY='made-up-plain-words';", "password:made-up-plain-words"] {
            assert!(looks_shown_once(named), "{named}");
        }
    }

    /// Made-up passwords with symbols, of every kind and three lengths: how many of 2,000 may be left, at most.
    #[test]
    fn made_up_passwords_with_symbols_are_caught() {
        const SMALL: &str = "abcdefghijklmnopqrstuvwxyz";
        const DIGITS: &str = "0123456789";
        let capitals = SMALL.to_uppercase();
        let common = "!@#$%^&*";
        let many = "!@#$%^&*()-_=+[]{};:,.?";
        let kinds = [
            (SMALL.to_string(), common, [215, 125, 36]),
            (SMALL.to_string(), many, [125, 60, 12]),
            (capitals.clone(), common, [150, 80, 15]),
            (capitals.clone(), many, [115, 50, 13]),
            (SMALL.to_string() + &capitals, common, [20, 5, 2]),
            (SMALL.to_string() + &capitals, many, [34, 5, 2]),
            (SMALL.to_string() + DIGITS, common, [18, 3, 2]),
            (SMALL.to_string() + DIGITS, many, [32, 10, 3]),
            (SMALL.to_string() + &capitals + DIGITS, common, [2, 2, 2]),
            (SMALL.to_string() + &capitals + DIGITS, many, [11, 2, 2]),
        ];
        let mut made = MadeUp(160);
        for (from, symbols, most) in kinds {
            for (n, most) in [20, 24, 32].into_iter().zip(most) {
                let left = (0..2000).map(|_| made.of(&format!("{from}{symbols}"), n)).filter(|w| may_be_shown_once(w) && !looks_shown_once(w)).count();
                assert!(left <= most, "{left} of 2000: {from} and {symbols}, {n} long");
            }
        }
    }

    #[test]
    fn code_paths_and_names_are_left_alone() {
        for s in [
            "asyncio.create_task(some_coro(param=i))",
            "asyncio.CancelledError:",
            "/usr/local/bin/kubectl-convert",
            "~/.config/fish/config.fish",
            "application/vnd.github+json",
            "Access-Control-Allow-Credentials",
            "secret_scanning_push_protection",
            "document.querySelector(\"img\");",
            "WorkerGlobalScope.fetch()",
            "DocumentationPlaygroundBlogShowcase",
            "#installation-command",
            "#a-long-name-on-the-page",
            "task-list_item.checkbox",
            "\"2026-12-27T08:00:00Z\",",
            "made_up(&mut some_name,&other_name)",
            "$HOME/made-up/some-name/*",
            "#some-name>*:first-child",
        ] {
            assert!(!looks_shown_once(s), "{s}");
        }
        assert!(may_be_shown_once("/usr/local/bin/kubectl-convert"), "the wide shape still takes it");
    }

    #[test]
    fn ids_shas_urls_and_words_are_left_alone() {
        for s in [
            "0f4c2a1e-9b7d-4e3a-8c6f-1a2b3c4d5e6f",
            "{0F4C2A1E-9B7D-4E3A-8C6F-1A2B3C4D5E6F}",
            "c58ebaa8e2f1b0d9c7a6e5f4d3c2b1a098765432",
            "https://github.com/settings/applications/new",
            "www.example.com/a/very/long/path/here",
            "internationalization",
            "short-Secret-1",
            "this is twenty-plus chars but has spaces",
        ] {
            assert!(!looks_shown_once(s) && !may_be_shown_once(s), "{s}");
        }
        assert!(!looks_shown_once(&"aB3".repeat(200)), "longer than 512");
    }

    #[test]
    fn mask_replaces_only_the_secret_and_keeps_the_rest() {
        let text = "Client secret:  Xy8Q~abcDEF1234ghijKLmnoPQRstu.vwxYZ0123 (copy it now)";
        assert_eq!(mask(text), format!("Client secret:  {SHOWN_ONCE} (copy it now)"));
        assert_eq!(mask("nothing secret here"), "nothing secret here");
        assert_eq!(mask("an undrawn made_up_plain_silver_river word"), "an undrawn made_up_plain_silver_river word");
        assert_eq!(mask_all("an undrawn made_up_plain_silver_river word"), format!("an undrawn {SHOWN_ONCE} word"));
        assert!(has_shown_once(text) && !has_shown_once("app id 0f4c2a1e-9b7d-4e3a-8c6f-1a2b3c4d5e6f"));
    }
}
