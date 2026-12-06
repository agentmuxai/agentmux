// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `quote_argv`: every value reaches tmux as exactly one word, and a value ending in `;` never
//! ends the command (§3.4, §12.2). The decoder below is tmux's own rule for an argument vector
//! (`cmd_parse_from_arguments` in tmux 3.3a): a word ending in `;` ends the command, unless the
//! `;` is preceded by a backslash, which is removed and the `;` kept literal.

use super::quote::quote_argv;

/// What tmux makes of one argument-vector word: `None` when it is a command separator, otherwise
/// the word it passes to the command and whether the command ends after it.
fn tmux_word(encoded: &str) -> (Option<String>, bool) {
    let mut word = encoded.to_string();
    let mut ends = false;
    if word.ends_with(';') {
        word.pop();
        if word.ends_with('\\') {
            word.pop();
            word.push(';');
        } else {
            ends = true;
        }
    }
    (
        if word.is_empty() && ends {
            None
        } else {
            Some(word)
        },
        ends,
    )
}

/// Values that have caused trouble in a command line, as plain text.
const HOSTILE: &[&str] = &[
    ";",
    "a;b",
    "a;",
    ";a",
    "\\;",
    "a\\;",
    "\\\\;",
    "a; kill-server ;b",
    "a b",
    "a\tb",
    "a\nb",
    "a\rb",
    "'",
    "\"",
    "a'b\"c",
    "a\\b",
    "$(id)",
    "`id`",
    "#(id)",
    "--",
    "-t%9 -la --help",
    "",
    "é 日本 🙂",
];

#[test]
fn every_hostile_value_arrives_unchanged_and_never_ends_the_command() {
    for value in HOSTILE {
        let encoded = quote_argv(value);
        let (word, ends) = tmux_word(&encoded);
        assert_eq!(word.as_deref(), Some(*value), "{value:?} via {encoded:?}");
        assert!(!ends, "{value:?} must not end the command: {encoded:?}");
    }
}

#[test]
fn a_bare_semicolon_is_an_escaped_one() {
    // tmux treats a bare `;` word as an empty separator, which is how a second command could
    // start; the escape makes it the value it is.
    assert_eq!(quote_argv(";"), "\\;");
    assert_eq!(tmux_word("\\;"), (Some(";".to_string()), false));
    // Unescaped, it is tmux's separator: the decoder shows exactly what this prevents.
    assert_eq!(tmux_word(";"), (None, true));
}

#[test]
fn values_that_do_not_end_in_a_semicolon_are_untouched() {
    for value in ["", "a", "a b", "a\\b", "-x", "a#b", "$HOME", "日本"] {
        assert_eq!(quote_argv(value), value, "{value:?}");
    }
    let long = "x".repeat(10 * 1024);
    assert_eq!(quote_argv(&long), long);
    assert_eq!(quote_argv(&format!("{long};")), format!("{long}\\;"));
}

proptest::proptest! {
    /// Any value (including quotes, backslashes, newlines, `#`, the shell's `$()` and backticks,
    /// a leading `-`, and long text) comes back exactly, and nothing but a separator can follow.
    #[test]
    fn arbitrary_values_round_trip(value in ".{0,128}") {
        let encoded = quote_argv(&value);
        let (word, ends) = tmux_word(&encoded);
        proptest::prop_assert_eq!(word.as_deref(), Some(value.as_str()));
        proptest::prop_assert!(!ends);
    }
}
