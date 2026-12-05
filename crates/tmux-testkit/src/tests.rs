// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The harness's own tests: the version reader everywhere, and scripted sessions and control-mode
//! clients on a real tmux on Unix. A missing tmux fails these in CI and skips them locally
//! ([`crate::require_tmux!`]); `scripts/tmux-tests.sh` runs them.

use crate::TmuxVersion;

#[test]
fn parses_the_versions_tmux_prints() {
    let version = TmuxVersion::parse("tmux 3.4\n").expect("3.4");
    assert_eq!(
        (version.major, version.minor, version.patch, version.suffix),
        (3, 4, 0, None)
    );
    assert_eq!(version.to_string(), "3.4");
    assert!(version.at_least(3, 2));

    let version = TmuxVersion::parse("tmux 3.2a\n").expect("3.2a");
    assert_eq!(version.to_string(), "3.2a");
    assert!(version.supports_control_mode());
    assert!(!version.at_least(3, 3));

    let version = TmuxVersion::parse("tmux 2.1").expect("2.1");
    assert_eq!(version.to_string(), "2.1");
    assert!(!version.supports_control_mode());
    assert!(version.at_least(2, 1));

    // A release candidate of a tmux that is not out yet prints `next-`.
    let version = TmuxVersion::parse("tmux next-3.5").expect("next-3.5");
    assert_eq!(version.to_string(), "3.5");

    let version = TmuxVersion::parse("tmux 3.5a.1").expect("3.5a.1");
    assert_eq!(version.to_string(), "3.5a.1");
}

#[test]
fn rejects_text_that_is_not_a_tmux_version() {
    for text in [
        "3.4",
        "tmux",
        "tmux x.1",
        "tmux 3",
        "tmux 3.4 extra",
        "tmux 3..4",
    ] {
        assert!(
            TmuxVersion::parse(text).is_none(),
            "{text:?} should not parse"
        );
    }
}

#[test]
fn orders_versions_by_major_and_minor() {
    let older = TmuxVersion::parse("tmux 3.2a").unwrap();
    let newer = TmuxVersion::parse("tmux 3.3").unwrap();
    let next = TmuxVersion::parse("tmux 4.0").unwrap();
    assert!(older < newer);
    assert!(newer < next);
    assert!(older.at_least(3, 2));
    assert!(!older.at_least(3, 3));
}

#[cfg(unix)]
mod on_a_real_tmux {
    use std::time::Duration;

    use crate::server::TmuxServer;
    use crate::{require_tmux, require_tmux_version, ControlClient, ControlError, ControlMode};

    /// A test fails in CI and skips locally when tmux is missing, so the first line names it.
    #[test]
    fn a_session_takes_keys_and_shows_the_output() {
        let _tmux = require_tmux!();
        let server = TmuxServer::start();
        server.new_session_running("work", "exec /bin/cat");
        server.send_text("work", "hello harness\n");
        let screen = server.wait_for_text("work", "hello harness", Duration::from_secs(5));
        assert!(screen.contains("hello harness"), "{screen}");
        assert_eq!(server.list_sessions(), vec!["work".to_string()]);
    }

    #[test]
    fn text_reaches_the_program_without_the_tmux_command_parser_seeing_it() {
        let _tmux = require_tmux!();
        let server = TmuxServer::start();
        server.new_session_running("work", "exec cat -v");
        let text = "a;b 'c' \"d\" \\e $(f) `g`\n";
        server.send_text("work", text);
        let screen = server.wait_for_text("work", "$(f)", Duration::from_secs(5));
        assert!(screen.contains("a;b 'c' \"d\" \\e $(f) `g`"), "{screen}");

        // A `;` typed into a pane must be a keystroke, never a second tmux command: if it were, this
        // would kill the server under the test.
        server.send_text("work", "; kill-server\n");
        server.wait_for_text("work", "kill-server", Duration::from_secs(5));
        assert!(server.is_alive(), "typed text ran a tmux command");
    }

    #[test]
    fn a_resize_reaches_the_window_and_its_pane() {
        let _tmux = require_tmux!();
        let server = TmuxServer::start();
        server.new_session_running("work", "exec /bin/cat");
        let (cols, rows) = server.window_size("work");
        assert_eq!(server.pane_size("work"), (cols, rows));

        server.resize_window("work", 100, 30);

        assert_eq!(server.window_size("work"), (100, 30));
        assert_eq!(server.pane_size("work"), (100, 30));
    }

    #[test]
    fn panes_and_sessions_are_killed_independently() {
        let _tmux = require_tmux!();
        let server = TmuxServer::start();
        server.new_session_running("work", "exec /bin/cat");

        let first = server.list_panes()[0].id.clone();
        let second = server.split_window("work");
        assert_ne!(first, second);
        assert_eq!(server.list_panes().len(), 2);

        server.kill_pane(&second);
        assert_eq!(server.list_panes().len(), 1);
        assert!(server.has_session("work"));

        server.kill_session("work");
        assert!(!server.has_session("work"));
    }

    #[test]
    fn servers_are_isolated_and_clean_up_after_themselves() {
        let _tmux = require_tmux!();
        let first = TmuxServer::start();
        let second = TmuxServer::start();
        assert_ne!(first.socket(), second.socket());
        assert_ne!(first.tmpdir(), second.tmpdir());
        assert!(first
            .socket()
            .starts_with(&format!("amx-test-{}", std::process::id())));

        first.new_session("work");
        second.new_session("work");
        let dir = first.tmpdir().to_path_buf();
        let socket = first.socket().to_string();

        first.kill_server();
        assert!(
            !first.is_alive(),
            "kill-server left socket {socket} running"
        );
        assert!(
            second.has_session("work"),
            "killing one server ended another"
        );

        drop(first);
        assert!(
            !dir.exists(),
            "the server's temporary TMUX_TMPDIR was left behind"
        );
    }

    #[test]
    fn control_mode_over_pipes_reads_replies_and_output() {
        let _tmux = require_tmux_version!(3, 2);
        let server = TmuxServer::start();
        server.new_session_running("work", "exec /bin/cat");
        let mut client = ControlClient::attach(&server, "work");
        assert_eq!(client.mode(), ControlMode::Pipes);

        let sessions = client
            .command("list-sessions -F '#{session_name}'")
            .expect("list-sessions");
        assert!(sessions.contains("work"), "{sessions}");

        server.send_text("work", "through control\n");
        client
            .wait_for("through control", Duration::from_secs(5))
            .expect("the pane's %output");

        let version = client
            .command("display-message -p '#{version}'")
            .expect("display-message");
        assert_eq!(
            version.trim(),
            server.version().to_string(),
            "the client and the harness read the same tmux"
        );
    }

    #[test]
    fn reply_frames_ignore_output_that_looks_like_a_terminator() {
        let _tmux = require_tmux_version!(3, 2);
        let server = TmuxServer::start();
        server.new_session_running("work", "exec /bin/cat");
        let mut client = ControlClient::attach(&server, "work");

        // A command's own output may begin with `%end ` or `%error `. Only the frame's matching
        // terminator ends it; anything else is payload. (`%%` is a literal percent in a tmux format,
        // so the command prints the marker instead of letting tmux expand `%e` as a date.)
        let end = client
            .command("display-message -p '%%end not-a-frame'")
            .expect("a reply that starts with %end");
        assert_eq!(end, "%end not-a-frame");

        let error = client
            .command("display-message -p '%%error not-a-frame'")
            .expect("a reply that starts with %error");
        assert_eq!(error, "%error not-a-frame");

        // The real terminator was not left unread: the channel is in step for the next command.
        let after = client
            .command("display-message -p 'after'")
            .expect("the next reply");
        assert_eq!(after, "after");
    }

    #[test]
    fn control_mode_over_a_pty_carries_the_dcs_wrapper() {
        let _tmux = require_tmux_version!(3, 2);
        let server = TmuxServer::start();
        server.new_session_running("work", "exec /bin/cat");
        let dir = tempfile::tempdir().expect("a fixture directory");
        let path = dir.path().join("attach-cc.log");

        let mut client =
            ControlClient::attach_recorded(&server, "work", ControlMode::ClientTerminal, &path)
                .expect("-CC client");
        assert_eq!(client.mode(), ControlMode::ClientTerminal);
        let reply = client
            .command("list-sessions -F '#{session_name}'")
            .expect("list-sessions");
        assert!(reply.contains("work"), "{reply}");
        client.detach();

        let raw = std::fs::read(&path).expect("the recorded fixture");
        let text = String::from_utf8_lossy(&raw);
        // `-CC` wraps the control stream in a DCS, so a replay needs the parser to unwrap it; the
        // recording carries the wrapper exactly as tmux wrote it.
        assert!(
            text.contains("\u{1b}P"),
            "-CC's stream carries a DCS introducer: {text:?}"
        );
        assert!(
            text.contains("\u{1b}\\"),
            "-CC's stream carries a DCS terminator: {text:?}"
        );
        assert!(text.contains("%begin"), "{text:?}");
        assert!(text.contains("%end"), "{text:?}");
    }

    #[test]
    fn a_killed_server_ends_the_control_client() {
        let _tmux = require_tmux_version!(3, 2);
        let server = TmuxServer::start();
        server.new_session_running("work", "exec /bin/cat");
        let mut client = ControlClient::attach(&server, "work");
        client
            .command("display-message -p '#{version}'")
            .expect("the handshake");

        server.kill_server();

        // `%exit` is what tmux sends first; a client that is already gone is the same result.
        match client.wait_for("%exit", Duration::from_secs(5)) {
            Ok(()) | Err(ControlError::ClientExited { .. }) => {}
            Err(other) => panic!("the client did not see the server end: {other}"),
        }
    }
}
