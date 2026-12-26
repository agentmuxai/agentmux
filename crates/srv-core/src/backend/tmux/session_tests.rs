// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `session`: the name and the attach/kill commands of a tmux-backed durable pane (§4.2, §4.3).

use super::session::*;
use super::version::Version;

fn v(major: u32, minor: u32) -> Version {
    Version::parse(&format!("tmux {major}.{minor}")).expect("a version")
}

fn name() -> SessionName {
    SessionName::from_id("amx-0b7c1f").expect("a name")
}

/// The words of one option command, so a test says what it expects without the separators.
fn command(args: &[String], from: usize, len: usize) -> Vec<String> {
    args[from..from + len].to_vec()
}

#[test]
fn a_session_name_is_the_helper_id_grammar_and_nothing_else() {
    assert_eq!(SessionName::from_id("amx-0b7c1f").unwrap().as_str(), "amx-0b7c1f");
    assert!(SessionName::from_id("amx_a-B9").is_ok());
    let too_long = "x".repeat(65);
    for bad in ["", "amx one", "amx;1", "amx/1", "amx\n1", too_long.as_str()] {
        assert!(SessionName::from_id(bad).is_err(), "{bad:?}");
    }
    assert_eq!(SessionName::from_id(&"x".repeat(64)).unwrap().as_str().len(), 64);
}

#[test]
fn the_attach_command_sets_what_the_first_window_needs_then_creates_or_attaches() {
    let args = attach_argv(&name(), PANE_TERM, v(3, 4));
    // -u: UTF-8 whatever the client's locale; -f /dev/null: no person's config. The server
    // options come first: tmux applies default-terminal only to windows made afterwards.
    assert_eq!(
        command(&args, 0, 7),
        ["-u", "-f", "/dev/null", "set-option", "-s", "escape-time", "0"]
    );
    let joined = args.join(" ");
    for wanted in [
        "set-option -s escape-time 0",
        "set-option -s default-terminal xterm-256color",
        "set-option -s focus-events on",
        "set-option -g history-limit 50000",
        "new-session -A -D -s amx-0b7c1f",
        "set-option -t amx-0b7c1f status off",
        "set-option -t amx-0b7c1f prefix None",
        "set-option -t amx-0b7c1f mouse off",
        "set-option -t amx-0b7c1f set-titles on",
        "set-option -t amx-0b7c1f prefix2 None",
    ] {
        assert!(joined.contains(wanted), "missing {wanted:?} in {joined}");
    }
    // Before the first window exists: the terminal and the history limit.
    let at = |needle: &str| args.iter().position(|a| a.contains(needle)).expect(needle);
    assert!(at("default-terminal") < at("new-session"), "{args:?}");
    assert!(at("history-limit") < at("new-session"), "{args:?}");
    // Every command after the first is preceded by one separator word, and nothing else is `;`.
    let separators = args.iter().filter(|a| *a == ";").count();
    assert_eq!(separators, 10, "{args:?}");
}

#[test]
fn the_client_names_agentmuxs_own_socket_before_the_command() {
    let words = attach_words(&name(), PANE_TERM, v(3, 4));
    assert_eq!(
        command(&words, 0, 5),
        ["-L", "agentmux", "-u", "-f", "/dev/null"]
    );
    assert_eq!(&words[2..], &attach_argv(&name(), PANE_TERM, v(3, 4))[..]);
}

#[test]
fn an_old_tmux_does_not_get_the_option_it_does_not_know() {
    // prefix2 arrived with 3.1; a 2.1 server must not be sent it.
    for old in [v(2, 1), v(3, 0)] {
        let args = attach_argv(&name(), PANE_TERM, old);
        assert!(!args.join(" ").contains("prefix2"), "{old:?}");
    }
    assert!(attach_argv(&name(), PANE_TERM, v(3, 1)).join(" ").contains("prefix2 None"));
}

#[test]
fn the_kill_command_names_the_session_and_nothing_else() {
    let args = kill_session_argv(&name());
    assert_eq!(args, ["kill-session", "-t", "amx-0b7c1f"]);
}

#[test]
fn a_terminal_name_is_a_name_not_a_command() {
    assert!(valid_term("xterm-256color"));
    assert!(valid_term("screen.xterm-256color"));
    for bad in ["", "xterm;rm -rf /", "xterm 256", "xterm\n256", &"t".repeat(65)] {
        assert!(!valid_term(bad), "{bad:?}");
    }
}

/// The separator is a word of its own: `quote_argv` leaves it as `;` so tmux reads it as the
/// command separator (§3.4).
#[test]
fn the_separator_word_is_never_quoted_into_a_literal() {
    let args = attach_argv(&name(), PANE_TERM, v(3, 4));
    assert!(args.iter().filter(|a| *a == ";").count() > 0);
    assert!(!args.iter().any(|a| a.contains("\\;")));
}

/// Windows' ssh can give the console tmux's opening output twice, so `ESC [ c` is answered twice.
/// tmux takes the first answer; the second must be a key that does nothing, not text for the shell.
#[test]
fn a_second_console_answer_is_named_as_a_key_before_the_client_attaches() {
    let args = attach_argv(&name(), PANE_TERM, v(3, 0));
    let at = args
        .iter()
        .position(|a| a == "user-keys[0]")
        .expect("the user key is set");
    assert_eq!(
        command(&args, at - 2, 4),
        ["set-option", "-s", "user-keys[0]", "\x1b[?1;0c"]
    );
    assert!(
        at < args.iter().position(|a| a == "new-session").unwrap(),
        "{args:?}"
    );
    // An older server keeps its options: one it cannot set would fail the whole command.
    let older = attach_argv(&name(), PANE_TERM, v(2, 9));
    assert!(
        !older.iter().any(|a| a.starts_with("user-keys")),
        "{older:?}"
    );
}
