// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `probe`: the search the spec asks for, the check on the `tmux:path` override, and the words a
//! person or an agent is shown when tmux is not usable. The real search and its cache run in
//! `real_tests.rs`, against a real tmux; these run everywhere.

use super::probe::{
    forget_connection, known_missing, last_nonempty_line, normalize_override, note_missing, probe,
    probe_timeout, version_from_output, ProbeError, EXTRA_PATHS, FIND_SCRIPT,
};

#[test]
fn the_search_is_the_login_shell_then_the_usual_directories() {
    assert!(FIND_SCRIPT.contains("command -v tmux"), "{FIND_SCRIPT}");
    for directory in EXTRA_PATHS {
        assert!(
            FIND_SCRIPT.contains(&format!("{directory}/tmux")),
            "{directory} missing from {FIND_SCRIPT}"
        );
    }
    // The three the spec names, and in its order.
    assert_eq!(
        EXTRA_PATHS,
        ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"]
    );
}

/// tmux has to be a program, not a name a shell answers with: an alias (`alias tmux='tmux -u'`)
/// or a function is not an executable, and its text must never be taken for tmux's path. `type -P`
/// asks `PATH` only, with `command -v` for the shells that have no `-P`; and "no tmux" has its own
/// exit code (90) so the wrapper does not load a second login profile to ask again.
#[test]
fn the_search_asks_for_the_program_not_a_shell_name() {
    assert!(FIND_SCRIPT.contains("type -P tmux"), "{FIND_SCRIPT}");
    assert!(FIND_SCRIPT.contains("command -v tmux"), "{FIND_SCRIPT}");
    assert!(
        FIND_SCRIPT.contains("/*) if [ -x \"$p\" ]"),
        "an answer that is not an absolute executable file is not tmux: {FIND_SCRIPT}"
    );
    assert!(FIND_SCRIPT.trim_end().ends_with("exit 90"), "{FIND_SCRIPT}");
}

#[test]
fn a_path_override_is_one_line_or_refused() {
    assert_eq!(normalize_override("tmux"), Ok("tmux".to_string()));
    assert_eq!(
        normalize_override("  /opt/homebrew/bin/tmux  "),
        Ok("/opt/homebrew/bin/tmux".to_string())
    );
    for bad in ["", "   ", "a\nb", "a\rb", "a\0b"] {
        assert_eq!(
            normalize_override(bad),
            Err(ProbeError::BadPathOverride),
            "{bad:?}"
        );
    }
}

#[test]
fn the_errors_say_what_is_wrong_in_words_a_person_can_act_on() {
    assert_eq!(
        ProbeError::UnsupportedOnWindows.to_string(),
        "tmux runs in WSL or on another computer"
    );
    let missing = ProbeError::NotFound {
        connection: "me@host".to_string(),
    };
    assert!(missing.to_string().contains("me@host"), "{missing}");
    assert!(
        missing.to_string().contains("install tmux 2.1"),
        "{missing}"
    );
    let old = ProbeError::TooOld {
        path: "/usr/bin/tmux".to_string(),
        found: super::version::Version::parse("tmux 2.0").unwrap(),
        need: super::version::FALLBACK_MIN,
    };
    assert_eq!(
        old.to_string(),
        "/usr/bin/tmux is tmux 2.0; tmux 2.1 or newer is needed"
    );
    let bad = ProbeError::UnparseableVersion {
        path: "/x/tmux".to_string(),
        output: "what".to_string(),
    };
    assert!(bad.to_string().contains("not a tmux version"), "{bad}");
    assert_eq!(
        ProbeError::BadPathOverride.to_string(),
        "the tmux:path setting is not a program name or path"
    );
}

#[test]
fn the_search_takes_the_path_that_is_printed_last() {
    // The script prints the path last; a login profile that writes a banner first must not be
    // taken for tmux.
    assert_eq!(
        last_nonempty_line("Welcome to this host\n/opt/homebrew/bin/tmux\n\n"),
        Some("/opt/homebrew/bin/tmux".to_string())
    );
    assert_eq!(
        last_nonempty_line("/usr/bin/tmux\n"),
        Some("/usr/bin/tmux".to_string())
    );
    assert_eq!(last_nonempty_line("\n  \n"), None);
    assert_eq!(last_nonempty_line(""), None);
}

#[test]
fn the_version_is_the_line_printed_last() {
    // A banner before `tmux -V` is not part of the version. Stdout wins over stderr.
    let version = version_from_output("Welcome to this host\ntmux 3.3a\n\n", "tmux 9.9\n")
        .expect("version line");
    assert_eq!(version.major, 3);
    assert_eq!(version.minor, 3);
    assert_eq!(version.suffix, Some('a'));
    assert_eq!(
        version_from_output(" \n", "Welcome to this host\ntmux 3.3a\n"),
        Some(version)
    );
    assert_eq!(version_from_output("Welcome to this host\n", ""), None);
}

#[tokio::test]
async fn a_connection_name_that_is_not_parseable_is_refused_before_anything_runs() {
    let error = probe("not a connection name", None).await.unwrap_err();
    assert!(matches!(error, ProbeError::BadConnection(_)), "{error:?}");
    let error = super::probe_cached("bad\nname", None).await.unwrap_err();
    assert!(matches!(error, ProbeError::BadConnection(_)), "{error:?}");
}

#[cfg(windows)]
#[tokio::test]
async fn a_local_windows_connection_is_told_where_tmux_runs_instead() {
    let error = probe("local", None).await.unwrap_err();
    assert_eq!(error, ProbeError::UnsupportedOnWindows);
    assert_eq!(error.to_string(), "tmux runs in WSL or on another computer");
}

/// A host whose probe found no tmux is remembered, so a pane's restart becomes a plain terminal
/// instead of coming back to the same failed probe (the fallback loop of #9194's review).
#[test]
fn a_host_found_without_tmux_is_remembered_until_it_is_forgotten() {
    let host = "me@remember-missing-tmux-test";
    assert!(!known_missing(host));
    note_missing(host);
    assert!(known_missing(host));
    forget_connection(host);
    assert!(!known_missing(host));
}

/// Only a definite answer is remembered as "no tmux here": a timeout or a dropped connection
/// must let the next pane ask again (they can pass).
#[test]
fn only_a_definite_answer_is_remembered_as_missing() {
    use super::version::Version;
    use std::time::Duration;

    assert!(ProbeError::NotFound {
        connection: "h".into()
    }
    .is_definite_missing());
    assert!(ProbeError::TooOld {
        path: "tmux".into(),
        found: Version::parse("tmux 1.8").expect("a version"),
        need: (2, 1),
    }
    .is_definite_missing());
    assert!(!ProbeError::Connection {
        connection: "h".into(),
        detail: "timed out".into(),
    }
    .is_definite_missing());
    assert!(!ProbeError::Timeout {
        after: Duration::from_secs(15)
    }
    .is_definite_missing());
}

/// A probe ssh that can ask for a password waits long enough for the answer. The short limit
/// kills that ssh while the person is still typing, and the next probe asks again.
#[test]
fn a_probe_that_can_ask_waits_for_the_password() {
    use std::path::PathBuf;

    use super::run::{PROBE_ASKPASS_TIMEOUT, PROBE_TIMEOUT};
    use super::transport::Launch;

    let quiet = Launch {
        program: PathBuf::from("ssh"),
        args: Vec::new(),
        env: Vec::new(),
    };
    assert_eq!(probe_timeout(&quiet), PROBE_TIMEOUT);
    let asking = Launch {
        program: PathBuf::from("ssh"),
        args: Vec::new(),
        env: vec![(
            "SSH_ASKPASS".to_string(),
            "/opt/agentmux-bashwrap".to_string(),
        )],
    };
    assert_eq!(probe_timeout(&asking), PROBE_ASKPASS_TIMEOUT);
}

/// ssh prints a disconnect after it gives up on authentication. The refusal line is the reason,
/// not that trailing disconnect, so the pane stops instead of asking for the password again.
#[test]
fn a_disconnect_after_exhausted_auth_is_still_a_refusal() {
    use super::probe::{refused_login, refused_login_line};

    let stderr = "\
Received disconnect from 10.0.0.1 port 22:2: Too many authentication failures
Disconnected from 10.0.0.1 port 22
";
    assert_eq!(
        refused_login_line(stderr),
        Some("Received disconnect from 10.0.0.1 port 22:2: Too many authentication failures")
    );
    assert!(refused_login(
        "user@h: Permission denied (publickey,password)."
    ));
    assert!(!refused_login("Disconnected from 10.0.0.1 port 22"));
    assert!(!refused_login("Connection timed out"));
}
