// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! B0 against a real tmux, on the harness of the tmux work (crates/tmux-testkit, §12.1).
//!
//! Each test gets its own server on its own socket and its own `TMUX_TMPDIR`, and reaches it by
//! the socket's path (`tmux -S`), so the test process's own `TMUX*` environment never matters.
//! `scripts/tmux-tests.sh` runs these with `AGENTMUX_TMUX_TEST_PACKAGES=agentmux-srv-core` and
//! `AGENTMUX_TMUX_TEST_FILTER='test(/^backend::tmux/) | package(agentmux-tmux-testkit)'`; a
//! missing tmux fails them in CI and skips them visibly elsewhere ([`agentmux_tmux_testkit::require_tmux!`]).

use std::path::PathBuf;
use std::time::Duration;

use agentmux_tmux_testkit::{require_tmux, TmuxServer};

use crate::backend::remote::conn::SshDest;
use crate::backend::remote::ssh;

use super::probe::{cached, forget_all, forget_connection, probe, probe_cached, Probe, ProbeError};
use super::run::{RunError, MAX_OUTPUT};
use super::socket::Socket;
use super::transport;

fn tmux_bin() -> PathBuf {
    let bin = agentmux_tmux_testkit::tmux_bin();
    which::which(&bin).unwrap_or(bin)
}

fn bin_text() -> String {
    tmux_bin()
        .to_str()
        .expect("the test's tmux path is UTF-8")
        .to_string()
}

async fn test_probe() -> Probe {
    let bin = bin_text();
    probe("local", Some(&bin)).await.expect("the test's tmux")
}

/// The socket path of a testkit server: `$TMUX_TMPDIR/tmux-<uid>/<name>` (§3.5).
fn socket_path(server: &TmuxServer) -> String {
    let uid = unsafe { libc::getuid() };
    server
        .tmpdir()
        .join(format!("tmux-{uid}"))
        .join(server.socket())
        .to_string_lossy()
        .into_owned()
}

fn test_socket(server: &TmuxServer) -> Socket {
    Socket::at_path(&socket_path(server)).expect("the testkit socket path is absolute")
}

/// A window name's format-expanded text, read back between markers so a newline or `]` in the
/// name cannot be mistaken for the end of the reply.
async fn window_name(probe: &Probe, socket: &Socket, window: &str) -> String {
    let output = probe
        .run(
            socket,
            &[
                "display-message",
                "-p",
                "-t",
                window,
                "--",
                "[#{window_name}]",
            ],
        )
        .await
        .expect("display-message runs");
    assert!(output.success(), "{}", output.stderr_lossy());
    let text = output.stdout_lossy();
    assert!(
        text.starts_with('[') && text.ends_with("]\n"),
        "unexpected reply {text:?}"
    );
    text[1..text.len() - 2].to_string()
}

#[tokio::test]
async fn the_probe_reads_a_real_tmux_and_its_version() {
    let version = require_tmux!();
    let bin = bin_text();
    let found = probe("local", Some(&bin)).await.expect("tmux is there");
    assert_eq!(found.path(), bin.as_str());
    assert_eq!(
        (found.version().major, found.version().minor),
        (version.major, version.minor)
    );
    assert!(found.version().supports_fallback());
    assert_eq!(found.connection(), "local");

    // The search itself: the login shell, then the directories of §3.1. Only where tmux is on
    // this machine's PATH, so a nightly matrix build outside it does not fail here.
    if which::which("tmux").is_ok() {
        let searched = probe("local", None).await.expect("the search finds tmux");
        assert!(searched.path().starts_with('/'), "{}", searched.path());
    }
}

#[tokio::test]
async fn a_missing_or_unrunnable_tmux_is_reported_not_guessed() {
    let _version = require_tmux!();
    let missing = probe("local", Some("/nonexistent/amx-tmux-for-the-test"))
        .await
        .unwrap_err();
    assert!(
        matches!(missing, ProbeError::CannotRun { .. }),
        "{missing:?}"
    );
    assert!(
        missing.to_string().contains("could not be run"),
        "{missing}"
    );
}

#[tokio::test]
async fn the_cache_answers_for_the_connection_and_the_reconnect_forgets_it() {
    let _version = require_tmux!();
    forget_all();
    let bin = bin_text();
    let first = probe_cached("local", Some(&bin))
        .await
        .expect("cached probe");
    let second = probe_cached("local", Some(&bin))
        .await
        .expect("cached probe");
    assert_eq!(first, second);
    // Reading the cache answers what is known without probing (§3.1): the version the last
    // answer found, and no answer at all once the connection is forgotten.
    let known = cached("local").expect("the connection was just probed");
    assert_eq!(known.version(), first.version());
    assert_eq!(known.path(), first.path());
    // A different override is a different answer, not the cached one.
    let other = probe_cached("local", Some("/nonexistent/amx-tmux-for-the-test"))
        .await
        .unwrap_err();
    assert!(matches!(other, ProbeError::CannotRun { .. }), "{other:?}");
    forget_connection("local");
    assert_eq!(cached("local"), None, "a reconnect forgets it");
    let after = probe_cached("local", Some("/nonexistent/amx-tmux-for-the-test"))
        .await
        .unwrap_err();
    assert!(matches!(after, ProbeError::CannotRun { .. }), "{after:?}");
    forget_all();
}

#[tokio::test]
async fn run_reaches_a_real_server_by_its_socket() {
    let _version = require_tmux!();
    let server = TmuxServer::start();
    server.new_session("work");
    let probe = test_probe().await;
    let socket = test_socket(&server);
    let output = probe
        .run(&socket, &["list-sessions", "-F", "#{session_name}"])
        .await
        .expect("list-sessions runs");
    assert!(output.success(), "{}", output.stderr_lossy());
    assert!(
        output.stdout_lossy().contains("work"),
        "{:?}",
        output.stdout_lossy()
    );
    assert!(!output.truncated);
}

/// tmux reads `-S` with getopt before it parses a command, so a socket path that ends in `;` must
/// reach it literally (#9178). A Unix socket can be renamed under its server, which is how
/// this gets a `;` path without a second server.
#[tokio::test]
async fn a_socket_path_ending_in_a_semicolon_reaches_its_server() {
    let _version = require_tmux!();
    let server = TmuxServer::start();
    server.new_session("work");
    let original = socket_path(&server);
    let semicolon = format!("{original}-;");
    std::fs::rename(&original, &semicolon).expect("the socket can be renamed");
    let probe = test_probe().await;
    let socket = Socket::at_path(&semicolon).expect("the renamed socket path is absolute");
    let result = probe
        .run(&socket, &["list-sessions", "-F", "#{session_name}"])
        .await;
    // Back before the asserts: the testkit's Drop kills the server by its `-L` name.
    std::fs::rename(&semicolon, &original).expect("the socket can be renamed back");
    let output = result.expect("list-sessions runs");
    assert!(output.success(), "{}", output.stderr_lossy());
    assert!(
        output.stdout_lossy().contains("work"),
        "{:?}",
        output.stdout_lossy()
    );
}

/// The texts of §3.4/§12.2: `;`, quotes, backslashes, newlines, `$()`, backticks, a leading `-`,
/// and long text.
fn hostile_texts() -> Vec<String> {
    let mut texts: Vec<String> = [
        ";",
        "a;b",
        "a;",
        "a; kill-server ;b",
        "a b",
        "a\tb",
        "a\nb",
        "a\rb",
        "x\ny\n",
        "'",
        "\"",
        "a'b\"c",
        "a\\b",
        "a\\;",
        "$(id)",
        "`id`",
        "#(id)",
        "#{window_name}",
        "--",
        "-t%9 -la --help",
        "é 日本 🙂",
        "",
    ]
    .iter()
    .map(|text| text.to_string())
    .collect();
    texts.push("x".repeat(10 * 1024));
    texts
}

/// The same, without the bytes tmux's own `window_set_name` escapes (`\t`, `\n`, `\`, as
/// `utf8_stravis`): a window name is not the vehicle for them; the user option below is.
fn window_names() -> Vec<String> {
    hostile_texts()
        .into_iter()
        .filter(|name| !name.chars().any(char::is_control) && !name.contains('\\'))
        .collect()
}

/// A user option stores and prints text exactly as it was given (no format expansion), which is
/// what a quote test needs; tmux's window names escape control characters on the way in.
const FUZZ_OPTION: &str = "@amx-b0-fuzz";

async fn read_option(probe: &Probe, socket: &Socket) -> String {
    let output = probe
        .run(socket, &["show-options", "-gv", FUZZ_OPTION])
        .await
        .expect("show-options runs");
    assert!(output.success(), "{}", output.stderr_lossy());
    let text = output.stdout_lossy();
    text.strip_suffix('\n').unwrap_or(&text).to_string()
}

/// Asserts that the option holds exactly `text`. tmux 3.4 stores a carriage return as it is but prints it as the two
/// characters `\r`: what it printed is then compared that way, and the length it holds shows it is one byte.
async fn assert_option_holds(probe: &Probe, socket: &Socket, text: &str) {
    let shown = read_option(probe, socket).await;
    if shown == text {
        return;
    }
    assert_eq!(shown, text.replace('\r', "\\r"), "{text:?}");
    let length = format!("#{{n:{FUZZ_OPTION}}}");
    let held = probe
        .run(socket, &["display-message", "-p", length.as_str()])
        .await
        .expect("display-message runs");
    assert_eq!(held.stdout_lossy().trim(), text.len().to_string(), "{text:?}");
}

#[tokio::test]
async fn any_text_arrives_unchanged_and_runs_no_second_command() {
    let _version = require_tmux!();
    let server = TmuxServer::start();
    server.new_session("work");
    let probe = test_probe().await;
    let socket = test_socket(&server);

    for text in hostile_texts() {
        let output = probe
            .run(&socket, &["set-option", "-g", FUZZ_OPTION, text.as_str()])
            .await
            .expect("set-option runs");
        assert!(output.success(), "{text:?}: {}", output.stderr_lossy());
        assert_option_holds(&probe, &socket, &text).await;
        assert!(
            server.is_alive(),
            "a value ended the command and ran another one: {text:?}"
        );
    }
}

#[tokio::test]
async fn a_window_name_with_free_text_arrives_unchanged_and_runs_no_second_command() {
    let _version = require_tmux!();
    let server = TmuxServer::start();
    server.new_session("work");
    let window = server.display("work", "#{window_id}");
    let probe = test_probe().await;
    let socket = test_socket(&server);

    for name in window_names() {
        // `rename-window` expands formats, so `#` is doubled first (the command builders of
        // tmux_control do the same); the value itself is then one quoted word.
        let escaped = crate::backend::tmux_control::escape_format(&name);
        let output = probe
            .run(
                &socket,
                &[
                    "rename-window",
                    "-t",
                    window.as_str(),
                    "--",
                    escaped.as_str(),
                ],
            )
            .await
            .expect("rename-window runs");
        assert!(output.success(), "{name:?}: {}", output.stderr_lossy());
        assert_eq!(
            window_name(&probe, &socket, &window).await,
            name,
            "{name:?}"
        );
        assert!(
            server.is_alive(),
            "a value ended the command and ran another one: {name:?}"
        );
    }
}

/// The SSH transport's words, put through a POSIX shell as sshd would (`ssh::launch`'s last
/// argument is the command line the remote shell receives), reach tmux unchanged: the layers are
/// `quote_argv` for tmux, then `ssh::quote` for the shell.
#[tokio::test]
async fn the_same_words_through_a_remote_shell_reach_tmux_unchanged() {
    let _version = require_tmux!();
    let server = TmuxServer::start();
    server.new_session("work");
    let probe = test_probe().await;
    let socket = test_socket(&server);
    let path = bin_text();
    let dest = SshDest {
        destination: "amx-shell-test.invalid".to_string(),
        port: None,
    };

    for text in hostile_texts() {
        let words = transport::words(
            Some(&socket),
            &["set-option", "-g", FUZZ_OPTION, text.as_str()],
        );
        let mut ssh_argv = ssh::launch(&dest, &path, &words, "", None);
        let remote = ssh_argv.pop().expect("the remote command line");
        let output = std::process::Command::new("sh")
            .arg("-c")
            .arg(&remote)
            .output()
            .expect("the shell runs");
        assert!(
            output.status.success(),
            "{text:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_option_holds(&probe, &socket, &text).await;
        assert!(server.is_alive(), "{text:?}");
    }
}

#[tokio::test]
async fn a_capture_over_the_cap_is_cut_and_the_command_ends() {
    let _version = require_tmux!();
    let server = TmuxServer::start();
    // The server starts with the first session, not with a global option: a client that only
    // sets one has no server to talk to.
    server.new_session("start");
    server.run_ok(&["set-option", "-g", "history-limit", "20000"]);
    // 80 columns of `A` per line, 20 000 lines of history: well over 1 MiB.
    server.new_session_running(
        "big",
        "yes AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
    );
    std::thread::sleep(Duration::from_millis(800));
    let probe = test_probe().await;
    let socket = test_socket(&server);
    let output = probe
        .run(&socket, &["capture-pane", "-p", "-S", "-", "-t", "big"])
        .await
        .expect("capture-pane runs");
    assert!(
        output.truncated,
        "{} bytes were not over the cap",
        output.stdout.len()
    );
    assert_eq!(output.stdout.len(), MAX_OUTPUT);
}

#[tokio::test]
async fn a_command_that_never_answers_is_killed_at_the_timeout() {
    let _version = require_tmux!();
    let server = TmuxServer::start();
    server.new_session("work");
    let probe = test_probe().await;
    let socket = test_socket(&server);
    let error = probe
        .run_with_timeout(
            &socket,
            &["wait-for", "amx-never-signalled"],
            Duration::from_millis(250),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, RunError::Timeout { .. }), "{error:?}");
}

/// §4.3, §4.4 against a real tmux: the attach command creates the session with AgentMux's own
/// options, and a client with **no locale at all** still draws non-ASCII text (`-u`).
#[tokio::test]
async fn the_attach_command_creates_the_session_and_keeps_utf8_without_a_locale() {
    use std::io::{Read as _, Write as _};

    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    use super::session::{attach_argv, SessionName, PANE_TERM};

    let _version = require_tmux!();
    let server = TmuxServer::start();
    let socket = test_socket(&server);
    // `-S` names a path tmux does not create the directory for (only `-L` makes its own); the
    // testkit's server makes it when it starts, and this test starts from a bare client.
    std::fs::create_dir_all(
        std::path::Path::new(&socket_path(&server)).parent().expect("a socket directory"),
    )
    .expect("the socket directory");
    let probe = test_probe().await;
    let name = SessionName::from_id("amx-p2-attach-test").expect("a session name");

    // The client the pane runs, on a pty: socket words, then §4.3's command. The session is given a
    // program that prints the text itself, so nothing depends on a shell's line editor or on when
    // the client takes input.
    let mut words = socket.options();
    words.extend(attach_argv(&name, PANE_TERM, probe.version()));
    let new_session = words
        .iter()
        .position(|w| w == "new-session")
        .expect("a new-session command");
    let next = words[new_session..]
        .iter()
        .position(|w| w == ";")
        .expect("more commands follow it");
    words.insert(
        new_session + next,
        r"printf '\303\251 \346\227\245\346\234\254\n'; read -r _".to_string(),
    );
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("a pty");
    let client = tmux_bin();
    let mut command = CommandBuilder::new(&client);
    command.args(&words);
    command.env("TERM", PANE_TERM);
    command.env("SHELL", "/bin/sh");
    // A `TMUX` from around the test would make the client speak UTF-8 whatever its flags say.
    for key in ["LC_ALL", "LC_CTYPE", "LANG", "TMUX"] {
        command.env_remove(key);
    }
    let mut child = pair
        .slave
        .spawn_command(command)
        .expect("the tmux client starts");
    drop(pair.slave);
    let reader = pair.master.try_clone_reader().expect("the client's output");
    let mut writer = pair.master.take_writer().expect("the client's input");

    // Read on a thread (a pty read blocks) and poll it from here.
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut reader = reader;
        let mut buf = [0u8; 4096];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    // Kept as bytes: a read can end in the middle of a character.
    let mut output = Vec::new();
    let collect = |output: &mut Vec<u8>| {
        while let Ok(bytes) = rx.try_recv() {
            output.extend(bytes);
        }
    };
    let shown = |output: &[u8]| String::from_utf8_lossy(output).into_owned();

    // The session appears, with the status bar off and no prefix (§4.2).
    let mut created = false;
    for _ in 0..100 {
        collect(&mut output);
        if let Ok(out) = probe
            .run(&socket, &["list-sessions", "-F", "#{session_name}"])
            .await
        {
            if out.success() && out.stdout_lossy().contains(name.as_str()) {
                created = true;
                break;
            }
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    assert!(
        created,
        "the client did not create the session: {:?}",
        shown(&output)
    );
    let options = probe
        .run(&socket, &["show-options", "-t", name.as_str(), "status"])
        .await
        .expect("show-options runs");
    assert!(
        options.stdout_lossy().contains("off"),
        "{}",
        options.stdout_lossy()
    );

    // No locale, non-ASCII text: whole with `-u`, `_` without it.
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while tokio::time::Instant::now() < deadline && !shown(&output).contains("é 日本") {
        collect(&mut output);
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        shown(&output).contains("é 日本"),
        "the client drew {:?}",
        shown(&output)
    );

    // A line on its input ends the program, and with it the session and the client.
    writer.write_all(b"\n").ok();
    writer.flush().ok();
    let _ = tokio::task::spawn_blocking(move || {
        let mut child = child;
        child.wait()
    })
    .await;
    assert!(
        !probe
            .run(&socket, &["has-session", "-t", name.as_str()])
            .await
            .map(|o| o.success())
            .unwrap_or(false),
        "the session outlived its program"
    );
}

/// Windows' ssh can hand the console tmux's opening output twice, so tmux's `ESC [ c` is answered
/// twice. The first answer is tmux's; the second must not reach the program in the pane as typing.
#[tokio::test]
async fn a_second_console_answer_is_not_typed_into_the_pane() {
    use std::io::{Read as _, Write as _};

    use portable_pty::{native_pty_system, CommandBuilder, PtySize};

    use super::session::{attach_argv, SessionName, PANE_TERM};

    let _version = require_tmux!();
    let server = TmuxServer::start();
    let socket = test_socket(&server);
    std::fs::create_dir_all(
        std::path::Path::new(&socket_path(&server))
            .parent()
            .expect("a socket directory"),
    )
    .expect("the socket directory");
    let probe = test_probe().await;
    let name = SessionName::from_id("amx-second-answer").expect("a session name");

    // The pane's client, with a program that shows whatever is typed to it.
    let mut words = socket.options();
    words.extend(attach_argv(&name, PANE_TERM, probe.version()));
    let new_session = words
        .iter()
        .position(|w| w == "new-session")
        .expect("new-session");
    let next = words[new_session..]
        .iter()
        .position(|w| w == ";")
        .expect("more commands");
    words.insert(new_session + next, "cat".to_string());
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("a pty");
    let mut command = CommandBuilder::new(&tmux_bin());
    command.args(&words);
    command.env("TERM", PANE_TERM);
    command.env("SHELL", "/bin/sh");
    command.env_remove("TMUX");
    let mut child = pair
        .slave
        .spawn_command(command)
        .expect("the tmux client starts");
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().expect("the client's output");
    let mut writer = pair.master.take_writer().expect("the client's input");
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    std::thread::spawn(move || {
        let mut buf = [0u8; 4096];
        while let Ok(n) = reader.read(&mut buf) {
            if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                break;
            }
        }
    });

    // Answer once tmux has asked, then once more, as the doubled console does. Not every tmux asks
    // `ESC [ c`, so after a while answer a client that has drawn anyway.
    let mut output = Vec::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
    while !output.windows(3).any(|w| w == b"\x1b[c") && tokio::time::Instant::now() < deadline {
        while let Ok(bytes) = rx.try_recv() {
            output.extend(bytes);
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    assert!(!output.is_empty(), "the client drew nothing");
    for typed in [&b"\x1b[?1;0c"[..], b"\x1b[?1;0c", b"done\r"] {
        writer.write_all(typed).expect("the client takes input");
        writer.flush().expect("flush");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    // Input is handled in order: once the marker shows, whatever came before it shows too.
    let mut pane = String::new();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    while !pane.contains("done") {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the marker never showed: {pane:?}"
        );
        while rx.try_recv().is_ok() {}
        if let Ok(out) = probe
            .run(&socket, &["capture-pane", "-p", "-t", name.as_str()])
            .await
        {
            pane = out.stdout_lossy().into_owned();
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let _ = child.kill();
    assert!(
        !pane.contains("1;0c"),
        "the second answer was typed: {pane:?}"
    );
}
