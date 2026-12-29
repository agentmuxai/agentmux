// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A tmux client that ends by itself while its pty stays open: Windows' ConPTY gives no end of
//! output when a program exits, and elsewhere a program left holding the pty does the same.

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use tokio::sync::{mpsc, watch};

use crate::backend::remote::conn::SshDest;
use crate::backend::remote::host::HostSsh;

use super::{client_was_detached, has_words, Client, Ended, Leave, TmuxClient};

fn run_for(block: &str) -> TmuxClient {
    let state = crate::test_support::core_parts();
    TmuxClient {
        block_id: block.to_string(),
        conn: format!("{block}.invalid"),
        host: HostSsh {
            dest: SshDest {
                destination: "local".to_string(),
                port: None,
            },
            ssh_path: PathBuf::from("ssh"),
            control_dir: None,
            env: Vec::new(),
        },
        session: "amx-exit".to_string(),
        size: (80, 24),
        broker: Some(state.broker.clone()),
        filestore: Some(state.filestore.clone()),
        plain: Arc::new(AtomicBool::new(false)),
        allowed: false,
        path_override: None,
        mstore: None,
        event_bus: None,
        tmux: None,
    }
}

/// Ends what a stand-in client left holding its pty (unix), also when the test fails.
struct Holder(PathBuf);

impl Drop for Holder {
    fn drop(&mut self) {
        let pid = std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|text| text.trim().parse::<i32>().ok());
        #[cfg(unix)]
        if let Some(pid) = pid {
            // SAFETY: the pid of the `sleep` this test's own shell started.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
        #[cfg(not(unix))]
        let _ = pid;
    }
}

/// A stand-in client on a pty that says `amx-last-words` and exits with `code`. On unix it leaves a
/// program holding the pty; ConPTY needs none to keep the output open.
fn ended_client(dir: &Path, code: u8) -> (Client, Holder) {
    let pid_file = dir.join("holder.pid");
    let (program, args) = if cfg!(windows) {
        (
            "cmd.exe",
            vec![
                "/c".to_string(),
                format!("echo amx-last-words& exit {code}"),
            ],
        )
    } else {
        let script = format!(
            "printf 'amx-last-words\\n'; (trap '' HUP; exec sleep 60) & echo $! > '{}'; exit {code}",
            pid_file.display()
        );
        ("sh", vec!["-c".to_string(), script])
    };
    (client_on_a_pty(program, &args), Holder(pid_file))
}

fn client_on_a_pty(program: &str, args: &[String]) -> Client {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("a pty");
    let mut command = CommandBuilder::new(program);
    command.args(args);
    let child = pair
        .slave
        .spawn_command(command)
        .expect("start the stand-in client");
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().expect("read the pty");
    let mut writer = pair.master.take_writer().expect("write to the pty");
    if cfg!(windows) {
        // ConPTY asks where the cursor is and waits for the answer before it starts the program.
        writer.write_all(b"\x1b[1;1R").expect("answer the pty");
    }
    let (tx, rx) = mpsc::channel::<Vec<u8>>(64);
    let read_task = tokio::task::spawn_blocking(move || {
        let mut buf = vec![0u8; 8 * 1024];
        loop {
            match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => {
                    if tx.blocking_send(buf[..n].to_vec()).is_err() {
                        break;
                    }
                }
            }
        }
    });
    Client {
        child,
        master: pair.master,
        writer,
        rx,
        read_task,
        drew_screen: false,
    }
}

async fn until_exited(client: &mut Client) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    while client.child.try_wait().expect("ask the client").is_none() {
        assert!(
            tokio::time::Instant::now() < deadline,
            "the stand-in client never ended"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn a_client_that_ends_with_its_pty_still_open_is_noticed_and_its_last_words_kept() {
    let dir = tempfile::tempdir().unwrap();
    let mut run = run_for("tmux-exit-noticed");
    let (mut client, _holder) = ended_client(dir.path(), 0);
    let (_input_tx, mut input_rx) = mpsc::unbounded_channel();
    let (_leave_tx, mut leave_rx) = watch::channel(Leave::Stay);
    let (left, tail, saw_output, store_failed) = tokio::time::timeout(
        Duration::from_secs(20),
        run.pump(&mut client, &mut input_rx, &mut leave_rx, false),
    )
    .await
    .expect("the pane notices that its client has ended");
    assert!(left.is_none(), "nothing asked the pane to leave");
    assert!(!store_failed);
    assert!(
        String::from_utf8_lossy(&tail).contains("amx-last-words"),
        "what the client said last is kept: {:?}",
        String::from_utf8_lossy(&tail)
    );
    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        run.finish(client, left, tail, saw_output, store_failed),
    )
    .await
    .expect("finish does not wait for a pty that stays open");
    assert!(matches!(ended, Ended::Exited(0)));
}

/// The session may be open somewhere else by now, so this close must not end it.
#[tokio::test]
async fn closing_after_the_client_ended_by_itself_ends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let run = run_for("tmux-exit-then-close");
    let (mut client, _holder) = ended_client(dir.path(), 0);
    until_exited(&mut client).await;
    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        run.finish(client, Some(Leave::End), Vec::new(), false, false),
    )
    .await
    .expect("closing does not wait for a pty that stays open");
    assert!(
        matches!(ended, Ended::Exited(0)),
        "the client's own end decides, not the close"
    );
}

#[tokio::test]
async fn closing_after_the_link_dropped_still_ends_the_session() {
    let dir = tempfile::tempdir().unwrap();
    let run = run_for("tmux-drop-then-close");
    let (mut client, _holder) = ended_client(dir.path(), 255);
    until_exited(&mut client).await;
    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        run.finish(client, Some(Leave::End), Vec::new(), false, false),
    )
    .await
    .expect("closing does not wait for a pty that stays open");
    assert!(matches!(ended, Ended::ClosedAfterDrop));
}

/// What a pane on Windows got when its session was opened somewhere else, recorded at three widths. The names, the address
/// and the session id are made up, and a run of cleared rows (`ESC [K`, line end) is given as a number.
const TAKEOVER_20_COLUMNS: &str = "\
     9 20\x1b[K\r\nPID=333410\x1b[K\x1b[1m\x1b[92m\r\nsomebody@far-box\x1b[m:\x1b[1m\x1b[94m~\x1b[m$ \r\n\x1b[K\x1b[?25h\
     \x1b[25l\x1b[H\x1b[?25h\x1b[?2004l\x1b[?7727l\x1b[?1004l\x1b[23;0;0t\x1b[?2031l<6 blank rows>[detached (from sess\r\n\
     ion amx-0a1b2c3d4e5f\r\n60718293a4b5c6d7e8f9\x08\r\n)]\r\nConnection to 198.51\x08\r\n.100.25 closed.     \r\n";
const TAKEOVER_34_COLUMNS: &str = "\
     \x1b[25l\x1b[1m\x1b[92m\x1b[Hsomebody@far-box\x1b[m:\x1b[1m\x1b[94m~\x1b[m$ export MARK=ro\r\nw2; ec\
     ho SHELL=$$\x1b[K\r\nSHELL=3268931\x1b[K\x1b[1m\x1b[92m\r\nsomebody@far-box\x1b[m:\x1b[1m\x1b[94m~\x1b[m\
     $<49 blank rows>\x1b[K\x1b[H\x1b[?25h\x1b[25l\x1b[?2004l\x1b[?7727l\x1b[?1004l\x1b[23;0;0t\x1b[?2031l\
     <4 blank rows>[detached (from session amx-0a1b2c\r\n3d4e5f60718293a4b5c6d7e8f9)]      \r\n<46 blank rows>\
     \x1b[K\x1b[7;1H\x1b[?25h\x1b[25l\x1b[1m\x1b[92m\x1b[Hsomebody@far-box\x1b[m:\x1b[1m\x1b[94m~\x1b[m$ \
     export MARK=ro\r\nw2; echo SHELL=$$\x1b[K\r\nSHELL=3268931\x1b[K\x1b[1m\x1b[92m\r\nsomebody@far-box\x1b[m\
     :\x1b[1m\x1b[94m~\x1b[m$<49 blank rows>\x1b[K\x1b[H\x1b[?25h\x1b[25l\x1b[?2004l\x1b[?7727l\x1b[?1004l\
     \x1b[23;0;0t\x1b[?2031l[detached (from session amx-0a1b2c\r\n3d4e5f60718293a4b5c6d7e8f9)]      \r\n<50 blank rows>\
     \x1b[K\x1b[3;1H\x1b[?25hConnection to 198.51.100.25 closed\r\n.\x1b[K\r\n";
const TAKEOVER_75_COLUMNS: &str = "\
     \x1b[25l\x1b[H^[[?1;0c\x1b[1m\x1b[92msomebody@far-box\x1b[m:\x1b[1m\x1b[94m~\x1b[m$ 1;0cexport MARK=\
     wide2; echo SHELL=$$     \r\n1: command not found\x1b[K\r\n0cexport: command not found\x1b[K\r\nSHEL\
     L=3273251\x1b[K\x1b[1m\x1b[92m\r\nsomebody@far-box\x1b[m:\x1b[1m\x1b[94m~\x1b[m$<49 blank rows>\x1b[K\
     \x1b[5;21H\x1b[?25h\x1b[25l\x1b[H\x1b[?25h\x1b[25l\x1b[?2004l\x1b[?7727l\x1b[?1004l\x1b[23;0;0t\x1b[?2031l\
     <3 blank rows>[detached (from session amx-0a1b2c3d4e5f60718293a4b5c6d7e8f9)]       \r\nConnection to \
     198.51.100.25 closed.<49 blank rows>\x1b[K\x1b[6;1H\x1b[?25h";
const TAKEN: &str = "amx-0a1b2c3d4e5f60718293a4b5c6d7e8f9";

fn recorded(short: &str) -> String {
    let mut parts = short.split('<');
    let mut output = parts.next().unwrap_or_default().to_string();
    for part in parts {
        let (rows, rest) = part.split_once(" blank rows>").expect("a number of rows");
        output += &"\x1b[K\r\n".repeat(rows.parse().expect("a number"));
        output += rest;
    }
    output
}

#[test]
fn a_session_opened_elsewhere_is_seen_in_what_windows_really_sends() {
    for (columns, short) in [(20, TAKEOVER_20_COLUMNS), (34, TAKEOVER_34_COLUMNS), (75, TAKEOVER_75_COLUMNS)] {
        let recorded = recorded(short);
        assert!(client_was_detached(&recorded, TAKEN), "{columns} columns");
        assert!(!client_was_detached(&recorded, "amx-other"), "{columns} columns: another session's line is not this one's");
        // Up to where the narrowest pane wraps it.
        let ended = recorded.replace("[detached (from sess", "[exited] (");
        assert_ne!(ended, recorded, "{columns} columns");
        assert!(!client_was_detached(&ended, TAKEN), "{columns} columns: the session's own end");
    }
}

/// `line` as ConPTY sends it to a pane of `columns`: a line end (`turn`) wherever it wraps.
fn wrapped(line: &str, columns: usize, turn: &str) -> String {
    let rows: Vec<String> = line.chars().collect::<Vec<_>>().chunks(columns).map(|row| row.iter().collect()).collect();
    rows.join(turn) + "\x1b[K\r\n"
}

#[test]
fn a_detach_is_seen_at_every_width() {
    let closed = "Connection to 198.51.100.25 closed.";
    // A full row may be followed by a step back before its line end.
    for (columns, turn) in (1..=120).flat_map(|columns| [(columns, "\r\n"), (columns, "\x08\r\n")]) {
        let wrapped = |line: &str| wrapped(line, columns, turn);
        let last = |words: &str| format!("work\x1b[?1049l\x1b[H{}{}\x1b[?25h", wrapped(words), wrapped(closed));
        let detached = format!("[detached (from session {TAKEN})]");
        assert!(client_was_detached(&last(&detached), TAKEN), "{columns} columns");
        assert!(!client_was_detached(&last("[detached (from session amx-other)]"), TAKEN), "{columns} columns: another session");
        assert!(!client_was_detached(&last("[exited]"), TAKEN), "{columns} columns: the session's own end");
        let shown_before = wrapped(&detached) + &last("[exited]");
        assert!(!client_was_detached(&shown_before, TAKEN), "{columns} columns: an earlier line, then the end");
    }
}

/// Escapes around the words, cursor moves for line ends and blanks, and no words at all.
#[test]
fn a_detach_is_read_through_the_terminal_codes_around_it() {
    for detached in [
        "\x1b[?1049l\r\n[detached (from session amx-a)]\r\nConnection to host closed.\r\n",
        "\x1b[?1049l\x1b[H\x1b[K\x1b[2;1H[detached (from session amx-a)]\x1b[K\x1b[3;1HConnection to host closed.\x1b[K\x1b[4;1H\x1b[K\x1b[?25h",
        "work\x1b[m\x1b[24;1H\x1b[31m[detached\x1b[1C(from session amx-a)]\x1b[m\r\n\x1b]0;ssh.exe\x07\r\n\x1b[K\r\n\x1b[?25h",
    ] {
        assert!(client_was_detached(detached, "amx-a"), "{detached:?}");
    }
    for other in ["\x1b]0;[detached (from session amx-a)]\x07[exited]\r\n", "[detached (from session amx-ab)]\r\n", "", "\x1b"] {
        assert!(!client_was_detached(other, "amx-a"), "{other:?}");
    }
}

/// An `ssh` that takes a while to fail has only the terminal's own codes on its pty until then. That was taken for a session,
/// and each try said "Reconnected".
#[tokio::test]
async fn an_ssh_that_fails_slowly_never_attached() {
    let (program, args) = if cfg!(windows) {
        ("cmd.exe", ["/c", "ping -n 6 127.0.0.1 >nul& echo ssh: connect to host h port 22: Connection timed out& exit 255"])
    } else {
        ("sh", ["-c", r"printf '\033[2J\033[H\033]0;ssh\007'; sleep 5; printf 'ssh: connect to host h port 22: Connection timed out\r\n'; exit 255"])
    };
    let mut run = run_for("tmux-slow-failure");
    let mut client = client_on_a_pty(program, &args.map(String::from));
    let (_input_tx, mut input_rx) = mpsc::unbounded_channel();
    let (_leave_tx, mut leave_rx) = watch::channel(Leave::Stay);
    let (left, tail, attached, store_failed) = tokio::time::timeout(
        Duration::from_secs(30),
        run.pump(&mut client, &mut input_rx, &mut leave_rx, true),
    )
    .await
    .expect("the pane notices that its client has ended");
    assert!(!attached, "nothing but ssh's own error was drawn");
    let ended = run.finish(client, left, tail, attached, store_failed).await;
    assert!(
        matches!(&ended, Ended::Dropped { code: Some(255), attached: false, stderr } if stderr.contains("timed out")),
        "it is a dropped link"
    );
}

#[test]
fn terminal_codes_alone_are_no_words() {
    for codes in ["", "\r\n", "\x08\r\n", "\x1b[?25l\x1b[2J\x1b[m\x1b[H\x1b]0;C:\\ssh.exe\x07\x1b[?25h", "\x1b[2", "\x1b]0;ssh"] {
        assert!(!has_words(codes.as_bytes()), "{codes:?}");
    }
    assert!(has_words(b"\x1b[2J\x1b[Hssh: connect to host h port 22: Connection refused\r\n"));
}
