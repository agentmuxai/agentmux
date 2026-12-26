// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tests for `durable_tmux.rs`: the tmux client's cleanup, which must never wait on a reader the
//! pane's own output has blocked, and the controller's reconnect loop and End end to end against a
//! real tmux (tmux support spec §4.4).

use std::io::Read as _;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use tokio::sync::mpsc;

use crate::backend::remote::conn::SshDest;
use crate::backend::remote::host::HostSsh;

use super::{Client, Ended, Leave, TmuxClient};

/// A run for a pane on this machine: `finish` only needs its connection and session.
fn test_client() -> TmuxClient {
    TmuxClient {
        block_id: "tmux-backlog-test".to_string(),
        conn: "local".to_string(),
        host: HostSsh {
            dest: SshDest {
                destination: "local".to_string(),
                port: None,
            },
            ssh_path: PathBuf::from("ssh"),
            control_dir: None,
            env: Vec::new(),
        },
        session: "amx-backlog".to_string(),
        size: (80, 24),
        broker: None,
        filestore: None,
        plain: Arc::new(AtomicBool::new(false)),
        allowed: false,
        path_override: None,
        mstore: None,
        event_bus: None,
        tmux: None,
    }
}

/// A tmux client whose pty program writes for ever, so the reader task never runs out of output:
/// after 64 chunks it is blocked in `blocking_send`, with `rx` the only thing that can free it.
fn backlogged_client() -> Client {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("a pty");
    let mut command = CommandBuilder::new("sh");
    command.args(["-c", "yes backlog"]);
    let child = pair.slave.spawn_command(command).expect("start the writer");
    drop(pair.slave);
    let mut reader = pair.master.try_clone_reader().expect("read the pty");
    let writer = pair.master.take_writer().expect("write to the pty");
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
        drew_screen: true,
    }
}

/// The pane closes while its output is backlogged: `finish` must return (and so reach
/// `kill_session`) instead of waiting on a reader blocked in `blocking_send`.
#[tokio::test]
async fn closing_a_backlogged_client_returns_and_ends_it_here() {
    let client = backlogged_client();
    // Long enough for the writer to fill the channel and the reader to block on the 65th chunk.
    tokio::time::sleep(Duration::from_millis(300)).await;
    let ended = tokio::time::timeout(
        Duration::from_secs(10),
        test_client().finish(client, Some(Leave::End), Vec::new(), true, false),
    )
    .await
    .expect("finish must not wait on a reader blocked in `blocking_send`");
    assert!(
        matches!(ended, Ended::EndedHere),
        "a pane's close ends the session on the host"
    );
}
/// A host that cannot be asked right now (no usable ssh, a dropped link) must not turn the pane
/// into a plain terminal and lose a session that may still be on the host: `begin` says so once,
/// waits and asks again, and only the pane's leave ends the wait.
#[tokio::test]
async fn a_transient_probe_failure_keeps_the_pane_on_tmux() {
    let state = crate::test_support::core_parts();
    let mut client = test_client();
    client.block_id = "tmux-wait-note".to_string();
    client.conn = "amx-retry-probe.invalid".to_string();
    client.session = "amx-retry".to_string();
    client.allowed = true;
    client.broker = Some(state.broker.clone());
    client.filestore = Some(state.filestore.clone());
    let block = client.block_id.clone();
    let waiting = format!(
        "Waiting for {} to answer before reattaching the tmux session…",
        client.conn
    );
    let plain = client.plain.clone();
    let (leave_tx, mut leave_rx) = tokio::sync::watch::channel(Leave::Stay);
    let began = tokio::spawn(async move { client.begin(&mut leave_rx, Box::new(|_| {})).await });
    let started = std::time::Instant::now();
    let noted = tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            if term_of(&state, &block).contains(&waiting) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(noted.is_ok(), "the pane says it is waiting for the host");
    let first = started.elapsed();
    // The first wait is 1 s, then the probe runs again. Stay past that second failure so a
    // repeated note would already be in the pane.
    tokio::time::sleep(Duration::from_secs(1) + first + Duration::from_secs(1)).await;
    let text = term_of(&state, &block);
    assert_eq!(
        text.matches(waiting.as_str()).count(),
        1,
        "a second failed probe adds no second note: {text:?}"
    );
    let _ = leave_tx.send(Leave::Detach);
    let ended = tokio::time::timeout(Duration::from_secs(25), began)
        .await
        .expect("a pane that closes stops the waiting")
        .expect("the task ends");
    assert!(ended.is_none(), "the pane left before tmux was asked");
    assert!(
        !plain.load(Ordering::SeqCst),
        "a host that could not answer must not become a plain terminal"
    );
}

/// What the pane's `term` file holds so far.
fn term_of(state: &crate::test_support::CoreParts, block: &str) -> String {
    state
        .filestore
        .read_file(block, "term")
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}

/// Cancelling the password, or exhausting authentication, is one probe and then a wait. The next
/// backoff must not open the dialog again. Closing the pane during the wait leaves at once.
#[tokio::test]
async fn a_cancelled_password_is_not_asked_again() {
    let conn = "amx-cancelled-password.invalid";
    struct Clear(&'static str);
    impl Drop for Clear {
        fn drop(&mut self) {
            crate::backend::tmux::clear_scripted_probe(self.0);
        }
    }
    let _clear = Clear(conn);
    let calls = crate::backend::tmux::script_probe_failure(
        conn,
        crate::backend::tmux::ProbeError::Connection {
            connection: conn.to_string(),
            detail: "user@amx-cancelled-password.invalid: Permission denied (publickey,password)."
                .to_string(),
        },
    );
    let state = crate::test_support::core_parts();
    let mut client = test_client();
    client.block_id = "tmux-cancelled-password".to_string();
    client.conn = conn.to_string();
    client.session = "amx-cancelled".to_string();
    client.allowed = true;
    client.broker = Some(state.broker.clone());
    client.filestore = Some(state.filestore.clone());
    let plain = client.plain.clone();
    let block = client.block_id.clone();
    let (leave_tx, leave_rx) = tokio::sync::watch::channel(Leave::Stay);
    let (stopped_tx, stopped_rx) = tokio::sync::oneshot::channel();
    let (_input_tx, input_rx) = tokio::sync::mpsc::unbounded_channel();
    let task = tokio::spawn(async move {
        client
            .run(input_rx, leave_rx, Box::new(move |done| {
                let _ = stopped_tx.send(done);
            }))
            .await
    });
    let stopped = tokio::time::timeout(Duration::from_secs(10), stopped_rx)
        .await
        .expect("the pane is shown done")
        .expect("the callback ran");
    assert_eq!(
        stopped,
        super::Done {
            code: super::EXIT_SSH_FAILED,
            session_over: false
        }
    );
    let line = format!("Could not log in to {conn} (user@amx-cancelled-password.invalid: Permission denied (publickey,password).). Press Enter to try again.");
    let noted = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if term_of(&state, &block).contains(&line) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    })
    .await;
    assert!(noted.is_ok(), "the pane says why, once: {:?}", term_of(&state, &block));
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
    // The first retry wait is 1s. Stay past it. A second probe would ask for the password again.
    tokio::time::sleep(Duration::from_secs(2)).await;
    assert_eq!(
        calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "a cancelled login is not probed again"
    );
    assert_eq!(
        term_of(&state, &block).matches(line.as_str()).count(),
        1,
        "the reason is said once"
    );
    assert!(!plain.load(Ordering::SeqCst), "a refused login is not a plain terminal");
    leave_tx.send(Leave::End).unwrap();
    let ended = tokio::time::timeout(Duration::from_secs(5), task)
        .await
        .expect("closing the pane leaves at once")
        .expect("the task ends");
    assert!(ended.is_none(), "the pane left");
    assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

/// The tmux transport end to end (§4.4): the controller's own reconnect loop and End, against a
/// real tmux on this machine, reached by a fake `ssh` that runs each remote command locally.
mod controller_e2e {
    use std::path::{Path, PathBuf};
    use std::sync::atomic::AtomicBool;
    use std::sync::Arc;
    use std::time::Duration;

    use agentmux_remote::frame::Frame;
    use super::super::super::durable_ssh::tests::{marked_let_go, stored_pane};
    use agentmux_tmux_testkit::{require_tmux, tmux_bin};
    use tokio::sync::{mpsc, watch};

    use crate::backend::remote::conn::SshDest;
    use crate::backend::remote::host::HostSsh;
    use crate::backend::tmux::{self, Version};
    use crate::test_support::{core_parts, CoreParts};

    use super::super::super::durable_ssh::Done;
    use super::{Leave, TmuxClient};

    /// A stand-in for `ssh` on this machine: it drops ssh's own options and destination and runs
    /// the remote command locally. The last argument is the quoted command `ssh` would hand the
    /// login shell; Python splits it the way the shell would and the process becomes it, so killing
    /// it kills the tmux client with its pty instead of leaving an orphan holding the pane's
    /// terminal open. The first attach drops its client after `FAKE_TMUX_DROP_AFTER` seconds and
    /// exits 255, as a lost link does.
    const FAKE_SSH: &str = r#"
import os, shlex, subprocess, sys, time
argv = shlex.split(sys.argv[-1])
# ssh does not carry this machine's locale to the other one.
for key in ('LC_ALL', 'LC_CTYPE', 'LANG'):
    os.environ.pop(key, None)
with open(os.environ['FAKE_TMUX_LOG'], 'a') as log:
    log.write(' '.join(argv) + '\n')
if 'new-session' not in argv:
    os.execvp(argv[0], argv)
path = os.path.join(os.environ['FAKE_TMUX_STATE'], 'attaches')
n = int(open(path).read()) if os.path.exists(path) else 0
open(path, 'w').write(str(n + 1))
drop_after = os.environ.get('FAKE_TMUX_DROP_AFTER')
if n == 0 and drop_after:
    client = subprocess.Popen(argv)
    time.sleep(float(drop_after))
    client.kill()
    sys.exit(255)
os.execvp(argv[0], argv)
"#;

    /// The fake `ssh` as a program, or `None` where there is no Python to write it in.
    fn write_fake_ssh(dir: &Path) -> Option<PathBuf> {
        let python = ["python3", "python"].iter().find_map(|n| which::which(n).ok())?;
        let script = dir.join("fake_tmux_ssh.py");
        std::fs::write(&script, FAKE_SSH).unwrap();
        let sh = dir.join("fake_tmux_ssh");
        std::fs::write(
            &sh,
            format!("#!/bin/sh\nexec \"{}\" \"{}\" \"$@\"\n", python.display(), script.display()),
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        Some(sh)
    }

    /// What the fake `ssh` and the real tmux under it are told: a private socket directory (so the
    /// test never meets a person's own `agentmux` server), where to log, and (when set) when the
    /// first attach drops.
    fn fake_env(dir: &Path, socket_dir: &Path, drop_after: Option<&str>) -> Vec<(String, String)> {
        let mut env = vec![
            ("TMUX_TMPDIR".to_string(), socket_dir.display().to_string()),
            ("FAKE_TMUX_STATE".to_string(), dir.display().to_string()),
            ("FAKE_TMUX_LOG".to_string(), dir.join("fake-ssh.log").display().to_string()),
        ];
        if let Some(seconds) = drop_after {
            env.push(("FAKE_TMUX_DROP_AFTER".to_string(), seconds.to_string()));
        }
        env
    }

    fn e2e_client(
        state: &CoreParts,
        block: &str,
        conn: &str,
        session: &str,
        ssh: PathBuf,
        env: Vec<(String, String)>,
        tmux: (String, Version),
    ) -> TmuxClient {
        TmuxClient {
            block_id: block.to_string(),
            conn: conn.to_string(),
            host: HostSsh {
                dest: SshDest { destination: conn.to_string(), port: None },
                ssh_path: ssh,
                control_dir: None,
                env,
            },
            session: session.to_string(),
            size: (100, 30),
            broker: Some(state.broker.clone()),
            filestore: Some(state.filestore.clone()),
            plain: Arc::new(AtomicBool::new(false)),
            allowed: true,
            path_override: None,
            mstore: Some(state.mstore.clone()),
            event_bus: Some(state.event_bus.clone()),
            tmux: Some(tmux),
        }
    }

    /// What the pane's `term` file holds so far.
    fn term_text(state: &CoreParts, block: &str) -> String {
        state
            .filestore
            .read_file(block, "term")
            .ok()
            .flatten()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default()
    }

    /// Wait (up to 15 s) until the pane's output contains `needle`.
    async fn until_term(state: &CoreParts, block: &str, needle: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while !term_text(state, block).contains(needle) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the pane never said {needle:?}; it says:\n{}",
                term_text(state, block)
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// One tmux command on the test's private socket.
    fn run_tmux(socket_dir: &Path, bin: &Path, args: &[&str]) -> std::process::Output {
        std::process::Command::new(bin)
            .args(["-L", "agentmux", "-f", "/dev/null"])
            .args(args)
            .env("TMUX_TMPDIR", socket_dir)
            .output()
            .expect("run tmux")
    }

    fn sessions(socket_dir: &Path, bin: &Path) -> String {
        String::from_utf8_lossy(&run_tmux(socket_dir, bin, &["list-sessions", "-F", "#{session_name}"]).stdout)
            .into_owned()
    }

    /// Wait (up to 15 s) until tmux lists `session`.
    async fn until_sessions(socket_dir: &Path, bin: &Path, session: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while !sessions(socket_dir, bin).contains(session) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the session never appeared; tmux says {:?}",
                sessions(socket_dir, bin)
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    /// A host whose login sets no locale still gives the session's shell a UTF-8 character set.
    #[tokio::test]
    async fn a_session_on_a_host_without_a_locale_gets_a_utf8_character_set() {
        let _ = require_tmux!();
        let dir = tempfile::tempdir().unwrap();
        let Some(ssh) = write_fake_ssh(dir.path()) else {
            eprintln!("skipped: no python to stand in for ssh");
            return;
        };
        let bin = tmux_bin();
        let bin_text = bin.display().to_string();
        let found = tmux::probe("local", Some(&bin_text)).await.expect("the tmux on this machine");
        let socket_dir = dir.path().join("sockets");
        std::fs::create_dir_all(&socket_dir).unwrap();
        let state = core_parts();
        let block = "tmux-e2e-locale";
        let conn = "amx-e2e-locale-host";
        let env = fake_env(dir.path(), &socket_dir, None);
        let client = e2e_client(&state, block, conn, "amx-e2e", ssh, env, (bin_text, found.version()));
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let (leave_tx, leave_rx) = watch::channel(Leave::Stay);
        let run = tokio::spawn(async move { client.run(input_rx, leave_rx, Box::new(|_| {})).await });

        until_sessions(&socket_dir, &bin, "amx-e2e").await;
        // The typed line reads `%s`, so only the shell's own answer can match. Typed again until it does: keys sent
        // before the client is ready are dropped.
        let expected = if cfg!(target_os = "macos") { "CT=[en_US.UTF-8]" } else { "CT=[C.UTF-8]" };
        let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
        while !term_text(&state, block).contains(expected) {
            assert!(tokio::time::Instant::now() < deadline, "no {expected:?} in:\n{}", term_text(&state, block));
            let typed = b"printf 'CT=[%s]\\n' \"$LC_CTYPE\"\r".to_vec();
            input_tx.send(Frame::Input(typed)).unwrap();
            tokio::time::sleep(Duration::from_millis(500)).await;
        }

        let _ = leave_tx.send(Leave::End);
        let _ = tokio::time::timeout(Duration::from_secs(20), run).await;
        run_tmux(&socket_dir, &bin, &["kill-server"]);
    }

    /// A dropped link reattaches the same shell in the same session, says so once, appends each
    /// chunk once, and closing the pane ends the session on the host.
    #[tokio::test]
    async fn a_dropped_client_reattaches_its_shell_and_closing_ends_the_session() {
        let _ = require_tmux!();
        let dir = tempfile::tempdir().unwrap();
        let Some(ssh) = write_fake_ssh(dir.path()) else {
            eprintln!("skipped: no python to stand in for ssh");
            return;
        };
        let bin = tmux_bin();
        let bin_text = bin.display().to_string();
        let found = tmux::probe("local", Some(&bin_text)).await.expect("the tmux on this machine");
        let socket_dir = dir.path().join("sockets");
        std::fs::create_dir_all(&socket_dir).unwrap();
        let state = core_parts();
        let block = "tmux-e2e-reattach";
        let conn = "amx-e2e-reattach-host";
        let session = "amx-e2e";
        let env = fake_env(dir.path(), &socket_dir, Some("3"));
        let client = e2e_client(&state, block, conn, session, ssh, env, (bin_text, found.version()));
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let (leave_tx, leave_rx) = watch::channel(Leave::Stay);
        let run = tokio::spawn(async move { client.run(input_rx, leave_rx, Box::new(|_| {})).await });

        until_term(&state, block, "Keeping this session in tmux on amx-e2e-reattach-host").await;
        input_tx
            .send(Frame::Input(b"AMX_STATE=42; export AMX_STATE; printf 'MARK-%s\\n' SURVIVED\r".to_vec()))
            .unwrap();
        until_term(&state, block, "MARK-SURVIVED").await;
        until_term(&state, block, "Disconnected from amx-e2e-reattach-host").await;
        until_term(&state, block, "Reconnected to amx-e2e-reattach-host.").await;

        // The same shell, in the same session: the variable set before the drop is still there.
        input_tx.send(Frame::Input(b"echo \"AFTER=$AMX_STATE\"\r".to_vec())).unwrap();
        until_term(&state, block, "AFTER=42").await;

        let text = term_text(&state, block);
        assert_eq!(text.matches("Disconnected from amx-e2e-reattach-host").count(), 1, "{text}");
        assert_eq!(text.matches("Reconnected to amx-e2e-reattach-host.").count(), 1, "{text}");
        assert_eq!(text.matches("AFTER=42").count(), 1, "each chunk is appended once: {text}");
        let repaint = &text[text.find("Reconnected to amx-e2e-reattach-host.").expect("the reconnect note")..];
        assert!(repaint.contains("MARK-SURVIVED"), "the session repainted its last screen: {repaint}");
        assert!(sessions(&socket_dir, &bin).contains(session), "{}", sessions(&socket_dir, &bin));

        let _ = leave_tx.send(Leave::End);
        let ended = tokio::time::timeout(Duration::from_secs(20), run)
            .await
            .expect("the run ends")
            .expect("the task joins");
        assert_eq!(ended, Some(Done { code: -1, session_over: true }), "closing the pane ends the run");
        assert!(!sessions(&socket_dir, &bin).contains(session), "closing the pane kills the session");
        let log = std::fs::read_to_string(dir.path().join("fake-ssh.log")).unwrap();
        assert!(log.contains("kill-session"), "the end went to the host through ssh: {log}");
        run_tmux(&socket_dir, &bin, &["kill-server"]);
    }

    /// A quit (a detach) leaves the session running for the pane's next start.
    #[tokio::test]
    async fn a_detached_pane_leaves_its_session_for_the_next_start() {
        let _ = require_tmux!();
        let dir = tempfile::tempdir().unwrap();
        let Some(ssh) = write_fake_ssh(dir.path()) else {
            eprintln!("skipped: no python to stand in for ssh");
            return;
        };
        let bin = tmux_bin();
        let bin_text = bin.display().to_string();
        let found = tmux::probe("local", Some(&bin_text)).await.expect("the tmux on this machine");
        let socket_dir = dir.path().join("sockets");
        std::fs::create_dir_all(&socket_dir).unwrap();
        let state = core_parts();
        let block = "5b1c0a52-6d0e-4b0b-9a53-0f1c5f7f0004";
        stored_pane(&state, block, true);
        let conn = "amx-e2e-quit-host";
        let session = "amx-e2e-quit";
        let env = fake_env(dir.path(), &socket_dir, None);
        let client = e2e_client(&state, block, conn, session, ssh, env, (bin_text, found.version()));
        let (input_tx, input_rx) = mpsc::unbounded_channel();
        let (leave_tx, leave_rx) = watch::channel(Leave::Stay);
        let run = tokio::spawn(async move { client.run(input_rx, leave_rx, Box::new(|_| {})).await });

        until_term(&state, block, "Keeping this session in tmux on amx-e2e-quit-host").await;
        until_sessions(&socket_dir, &bin, session).await;
        // A person quits a pane whose shell is up: the detach comes after the shell has answered, not while it is still starting
        // (on a loaded macOS runner the shell is slow, and a client that goes at that moment is not the case this test is about).
        input_tx.send(Frame::Input(b"printf 'LIVE-%s\\n' SHELL\r".to_vec())).unwrap();
        until_term(&state, block, "LIVE-SHELL").await;
        let _ = leave_tx.send(Leave::Detach);
        let ended = tokio::time::timeout(Duration::from_secs(20), run)
            .await
            .expect("the run ends")
            .expect("the task joins");
        assert!(ended.is_none(), "a detach leaves without ending the session");
        assert!(sessions(&socket_dir, &bin).contains(session), "the session is still there for the next start");
        assert!(!marked_let_go(&state, block), "a pane that attached holds its session again");
        run_tmux(&socket_dir, &bin, &["kill-server"]);
    }

    /// An `ssh` that logs its remote command, then runs `script` when it is asked to attach.
    fn scripted_ssh(dir: &Path, script: &str) -> PathBuf {
        let sh = dir.join("scripted_ssh");
        std::fs::write(&sh, format!("#!/bin/sh\nfor last; do :; done\necho \"$last\" >> '{}'\ncase \"$last\" in *new-session*) ;; *) exit 0;; esac\n{script}\n", dir.join("log").display())).unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();
        sh
    }

    fn logged(dir: &Path, needle: &str) -> usize {
        std::fs::read_to_string(dir.join("log")).unwrap_or_default().lines().filter(|l| l.contains(needle)).count()
    }

    fn any_version() -> (String, Version) {
        ("tmux".to_string(), Version::parse("tmux 3.4").unwrap())
    }

    /// The session opened from another pane or computer detaches this client, which exits 0 like one whose shell ended. The
    /// pane must keep the session, say so, and neither take it back nor end it when it closes.
    #[tokio::test]
    async fn a_client_detached_from_elsewhere_keeps_the_session_and_waits() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = scripted_ssh(dir.path(), r"printf '\033[?1049hwork\033[?1049l\r\n[detached (from session amx-away)]\r\nConnection to host closed.\r\n'; exit 0");
        let state = core_parts();
        let block = "5b1c0a52-6d0e-4b0b-9a53-0f1c5f7f0003";
        stored_pane(&state, block, false);
        let client = e2e_client(&state, block, "amx-detached-host", "amx-away", ssh, Vec::new(), any_version());
        let (_input_tx, input_rx) = mpsc::unbounded_channel();
        let (leave_tx, leave_rx) = watch::channel(Leave::Stay);
        let (stopped_tx, stopped_rx) = tokio::sync::oneshot::channel();
        let run = tokio::spawn(async move {
            client.run(input_rx, leave_rx, Box::new(move |done| {
                let _ = stopped_tx.send(done);
            })).await
        });
        let stopped = tokio::time::timeout(Duration::from_secs(15), stopped_rx).await.expect("the pane is shown stopped").expect("it waits for the person");
        assert!(!stopped.session_over, "the session id is kept");
        until_term(&state, block, "still runs on amx-detached-host").await;
        assert!(marked_let_go(&state, block), "so deleting it after its window was closed and kept leaves the session too");
        tokio::time::sleep(Duration::from_secs(2)).await;
        assert_eq!(logged(dir.path(), "new-session"), 1, "it does not take the session back");
        leave_tx.send(Leave::End).unwrap();
        assert_eq!(tokio::time::timeout(Duration::from_secs(10), run).await.expect("closing leaves").unwrap(), None);
        assert_eq!(logged(dir.path(), "kill-session"), 0, "someone else has the session now");
    }

    /// The pane lost its link, and the session may be open on another computer by now: closing the pane asks tmux to end it
    /// only when nobody is attached.
    #[tokio::test]
    async fn closing_a_pane_that_is_reconnecting_ends_its_session_only_when_nobody_is_attached() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = scripted_ssh(dir.path(), r"printf 'ssh: connect to host h port 22: Connection refused\r\n'; exit 255");
        let state = core_parts();
        let block = "tmux-closed-while-reconnecting";
        let client = e2e_client(&state, block, "amx-closing-host", "amx-closing", ssh, Vec::new(), any_version());
        let (_input_tx, input_rx) = mpsc::unbounded_channel();
        let (leave_tx, leave_rx) = watch::channel(Leave::Stay);
        let run = tokio::spawn(async move { client.run(input_rx, leave_rx, Box::new(|_| {})).await });
        until_term(&state, block, "Disconnected from amx-closing-host").await;
        leave_tx.send(Leave::End).unwrap();
        tokio::time::timeout(Duration::from_secs(20), run).await.expect("closing leaves").unwrap();
        let log = std::fs::read_to_string(dir.path().join("log")).unwrap();
        let ends: Vec<&str> = log.lines().filter(|l| l.contains("kill-session")).collect();
        assert!(matches!(ends[..], [one] if one.contains("if-shell") && one.contains("session_attached")), "{ends:?}");
    }

    /// The pane is closed while its `ssh` is still on the way (silent, or asking for a password under the host's greeting): it
    /// never had the session, which may be open on another computer. The host is asked again, as the client it still sees may
    /// be this pane's own.
    #[tokio::test]
    async fn closing_a_pane_whose_ssh_is_still_connecting_ends_its_session_only_when_nobody_is_attached() {
        for (name, says, wait) in [("silent", "", 1), ("greeting", "Welcome to host. Password:", 4)] {
            let dir = tempfile::tempdir().unwrap();
            let ssh = dir.path().join("connecting_ssh");
            let script = format!(
                "#!/bin/sh\nfor last; do :; done\necho \"$last\" >> '{}'\ncase \"$last\" in *new-session*) printf '{says}'; exec sleep 60;; *) echo {};; esac\n",
                dir.path().join("log").display(),
                tmux::STILL_ATTACHED,
            );
            std::fs::write(&ssh, script).unwrap();
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&ssh, std::fs::Permissions::from_mode(0o755)).unwrap();
            let state = core_parts();
            let block = format!("tmux-closed-while-connecting-{name}");
            let client = e2e_client(&state, &block, "amx-connecting-host", "amx-connecting", ssh, Vec::new(), any_version());
            let (_input_tx, input_rx) = mpsc::unbounded_channel();
            let (leave_tx, leave_rx) = watch::channel(Leave::Stay);
            let run = tokio::spawn(async move { client.run(input_rx, leave_rx, Box::new(|_| {})).await });
            tokio::time::timeout(Duration::from_secs(10), async {
                while logged(dir.path(), "new-session") == 0 {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .expect("it connects");
            tokio::time::sleep(Duration::from_secs(wait)).await;
            leave_tx.send(Leave::End).unwrap();
            tokio::time::timeout(Duration::from_secs(20), run).await.expect("closing leaves").unwrap();
            let log = std::fs::read_to_string(dir.path().join("log")).unwrap();
            let ends: Vec<&str> = log.lines().filter(|l| l.contains("kill-session")).collect();
            assert_eq!(ends.len(), 2, "{name}: {ends:?}");
            assert!(ends.iter().all(|end| end.contains("if-shell") && end.contains("session_attached")), "{name}: {ends:?}");
        }
    }

    /// The same words against a real tmux: a session with a client stays, and one without ends.
    #[test]
    fn tmux_ends_a_session_only_when_nobody_is_attached() {
        let _ = require_tmux!();
        let dir = tempfile::tempdir().unwrap();
        let bin = tmux_bin();
        let run = |name: &str| {
            let argv = tmux::end_detached_argv(&tmux::SessionName::from_id(name).unwrap());
            let out = run_tmux(dir.path(), &bin, &argv.iter().map(String::as_str).collect::<Vec<_>>());
            (out.status.success(), String::from_utf8_lossy(&out.stdout).trim().to_string())
        };
        for name in ["amx-used", "amx-left"] {
            assert!(run_tmux(dir.path(), &bin, &["new-session", "-d", "-s", name]).status.success());
        }
        // A client in control mode is a client like any other, and needs no terminal.
        let mut client = std::process::Command::new(&bin)
            .args(["-L", "agentmux", "-C", "attach", "-t", "amx-used"])
            .env("TMUX_TMPDIR", dir.path())
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let attached = || run_tmux(dir.path(), &bin, &["display-message", "-p", "-t", "amx-used:", "#{session_attached}"]).stdout.starts_with(b"1");
        for _ in 0..100 {
            if attached() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert_eq!(run("amx-used"), (true, tmux::STILL_ATTACHED.to_string()));
        assert_eq!(run("amx-left"), (true, String::new()));
        assert!(!run("amx-gone").0, "one that isn't there is not called in use");
        assert_eq!(sessions(dir.path(), &bin).trim(), "amx-used");
        client.kill().unwrap();
        client.wait().unwrap();
        run_tmux(dir.path(), &bin, &["kill-server"]);
    }

    #[tokio::test]
    async fn a_client_whose_shell_ended_is_still_the_end_of_the_session() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = scripted_ssh(dir.path(), r"printf '\033[?1049h[detached (from session x)]\r\n$ exit\r\nlogout\033[?1049l\r\n[exited]\r\n'; exit 0");
        let state = core_parts();
        let client = e2e_client(&state, "tmux-exited", "amx-exited-host", "amx-exited", ssh, Vec::new(), any_version());
        let (_input_tx, input_rx) = mpsc::unbounded_channel();
        let (_leave_tx, leave_rx) = watch::channel(Leave::Stay);
        let ended = tokio::time::timeout(Duration::from_secs(15), client.run(input_rx, leave_rx, Box::new(|_| {}))).await.expect("the run ends");
        assert_eq!(ended, Some(Done { code: 0, session_over: true }));
    }

    /// `ssh` runs in the pane's terminal, so its own error is output too. It counted as an attach: the wait never grew, and
    /// each try said "Reconnected" and "Disconnected" again.
    #[tokio::test]
    async fn an_ssh_error_is_not_an_attach() {
        let dir = tempfile::tempdir().unwrap();
        let ssh = scripted_ssh(dir.path(), r"printf 'ssh: connect to host h port 22: Connection refused\r\n'; exit 255");
        let state = core_parts();
        let block = "tmux-refused-connection";
        let client = e2e_client(&state, block, "amx-refused-host", "amx-refused", ssh, Vec::new(), any_version());
        let (_input_tx, input_rx) = mpsc::unbounded_channel();
        let (leave_tx, leave_rx) = watch::channel(Leave::Stay);
        let run = tokio::spawn(async move { client.run(input_rx, leave_rx, Box::new(|_| {})).await });
        tokio::time::sleep(Duration::from_secs(5)).await;
        let _ = leave_tx.send(Leave::Detach);
        let _ = tokio::time::timeout(Duration::from_secs(10), run).await.expect("the run ends");
        let text = term_text(&state, block);
        assert!(!text.contains("Reconnected"), "{text}");
        assert_eq!(text.matches("Disconnected from amx-refused-host").count(), 1, "{text}");
        let tries = logged(dir.path(), "new-session");
        assert!((1..=3).contains(&tries), "{tries} tries in 5 s");
    }
}
