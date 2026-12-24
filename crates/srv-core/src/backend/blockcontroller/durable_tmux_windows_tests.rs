// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows twin of the fake tmux client in `durable_tmux_tests.rs`: the console host outlives
//! the client, so the pane learns of its end from the child, not from the pty.

use std::io::Read as _;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use agentmux_remote::frame::Frame;
use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use tokio::sync::{mpsc, watch};

use crate::backend::remote::conn::SshDest;
use crate::backend::remote::host::HostSsh;
use crate::test_support::{core_parts, CoreParts};

use super::{Client, Ended, Leave, TmuxClient};

fn pane(state: &CoreParts, block: &str) -> TmuxClient {
    TmuxClient {
        block_id: block.to_string(),
        conn: "amx-windows-exit.invalid".to_string(),
        host: HostSsh {
            dest: SshDest {
                destination: "local".to_string(),
                port: None,
            },
            ssh_path: PathBuf::from("ssh"),
            control_dir: None,
            env: Vec::new(),
        },
        session: "amx-windows-exit".to_string(),
        had_helper_session: false,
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

/// A client that prints a line and exits with `code`.
fn client_that_exits(code: i32) -> Client {
    let pair = native_pty_system()
        .openpty(PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .expect("a pty");
    let mut command = CommandBuilder::new("cmd.exe");
    command.args(["/d", "/c", &format!("echo amx-bye& exit {code}")]);
    let child = pair.slave.spawn_command(command).expect("start the client");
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

/// Pump and finish one client that exits with `code`: what the pane was told, and what it drew.
fn run_to_the_end(block: &str, code: i32) -> (Ended, String) {
    let runtime = tokio::runtime::Runtime::new().expect("a runtime");
    let out = runtime.block_on(async {
        let state = core_parts();
        let mut tmux = pane(&state, block);
        let mut client = client_that_exits(code);
        let (input_tx, mut input_rx) = mpsc::unbounded_channel();
        // The console host asks where the cursor is before it runs anything; the window answers.
        input_tx
            .send(Frame::Input(b"\x1b[1;1R".to_vec()))
            .expect("queued");
        let (_leave_tx, mut leave_rx) = watch::channel(Leave::Stay);
        let ended = tokio::time::timeout(Duration::from_secs(20), async move {
            let (left, tail, saw_output, store_failed) = tmux
                .pump(&mut client, &mut input_rx, &mut leave_rx, false)
                .await;
            tmux.finish(client, left, tail, saw_output, store_failed)
                .await
        })
        .await;
        let drawn = state
            .filestore
            .read_file(block, "term")
            .ok()
            .flatten()
            .map(|bytes| String::from_utf8_lossy(&bytes).into_owned())
            .unwrap_or_default();
        (ended, drawn)
    });
    runtime.shutdown_timeout(Duration::from_secs(5));
    (
        out.0.expect("the pane notices that its client ended"),
        out.1,
    )
}

#[test]
fn a_client_that_exits_shows_the_pane_done() {
    let (ended, drawn) = run_to_the_end("tmux-windows-done", 0);
    assert!(matches!(ended, Ended::Exited(0)), "the session's shell ended");
    assert!(drawn.contains("amx-bye"), "its last output is kept: {drawn:?}");
}

/// The console host's own start codes and a message are not tmux: such a client never attached, so it is not
/// reported as reconnected and counts toward the tries.
#[test]
fn a_client_that_only_printed_and_failed_never_attached() {
    let (ended, drawn) = run_to_the_end("tmux-windows-failed", 1);
    assert!(
        matches!(ended, Ended::Dropped { code: Some(1), attached: false, .. }),
        "it drew {drawn:?}"
    );
}

#[test]
fn a_client_whose_link_failed_is_reconnected() {
    let (ended, _) = run_to_the_end("tmux-windows-dropped", 255);
    assert!(
        matches!(ended, Ended::Dropped { code: Some(255), .. }),
        "ssh's own failure is a dropped link"
    );
}
