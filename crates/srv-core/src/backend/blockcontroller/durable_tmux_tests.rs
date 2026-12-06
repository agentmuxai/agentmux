// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tests for `durable_tmux.rs`: the tmux client's cleanup, which must never wait on a reader the
//! pane's own output has blocked (#49345).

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
    let began = tokio::spawn(async move { client.begin(&mut leave_rx).await });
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

fn term_of(state: &crate::test_support::CoreParts, block: &str) -> String {
    state
        .filestore
        .read_file(block, "term")
        .ok()
        .flatten()
        .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
        .unwrap_or_default()
}
