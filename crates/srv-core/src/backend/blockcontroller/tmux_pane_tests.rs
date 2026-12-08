//! A mirrored tmux pane's controller: typed keys reach the pane of the attached session, in order.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{duplex, split, AsyncBufReadExt, AsyncWriteExt, BufReader};

use super::tmux_pane::TmuxPaneController;
use super::{BlockInputUnion, Controller, BLOCK_CONTROLLER_TMUX, STATUS_DONE, STATUS_RUNNING};
use crate::backend::obj::{MetaMapType, TermSize};
use crate::backend::tmux_control::{
    global_manager, Connect, SessionConfig, SessionEvent, SessionKey, Stream,
};

fn block_meta(session: &str, pane: &str) -> MetaMapType {
    let value = serde_json::json!({
        "tmux:conn": "local",
        "tmux:session": session,
        "tmux:pane": pane,
    });
    serde_json::from_value(value).expect("a meta map")
}

/// Attaches `session` on the global manager to a scripted tmux that records every command it is
/// sent. Returns the lines seen.
async fn attach(session: &str) -> Arc<Mutex<Vec<String>>> {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen_c = seen.clone();
    let connect: Connect = Arc::new(move || {
        let seen = seen_c.clone();
        Box::pin(async move {
            let (ours, theirs) = duplex(1 << 20);
            let (reader, writer) = split(ours);
            let (server_read, mut out) = split(theirs);
            tokio::spawn(async move {
                let mut lines = BufReader::new(server_read).lines();
                let mut n = 0u64;
                while let Ok(Some(line)) = lines.next_line().await {
                    seen.lock().unwrap().push(line);
                    n += 1;
                    let reply = format!("%begin 1 {n} 1\n%end 1 {n} 1\n");
                    if out.write_all(reply.as_bytes()).await.is_err() {
                        return;
                    }
                }
            });
            Ok(Stream::new(reader, writer))
        })
    });
    let (_handle, mut events) = global_manager()
        .attach(
            SessionKey::new("local", session),
            connect,
            SessionConfig::default(),
        )
        .expect("not attached yet");
    let up = tokio::time::timeout(Duration::from_secs(5), events.recv()).await;
    assert!(matches!(up, Ok(Some(SessionEvent::Up { .. }))), "{up:?}");
    // Keep the receiver alive: dropping it would end the session.
    tokio::spawn(async move { while events.recv().await.is_some() {} });
    seen
}

async fn wait_for(seen: &Arc<Mutex<Vec<String>>>, count: usize) -> Vec<String> {
    for _ in 0..250 {
        {
            let lines = seen.lock().unwrap();
            if lines.len() >= count {
                return lines.clone();
            }
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("never saw {count} commands: {:?}", seen.lock().unwrap());
}

#[tokio::test]
async fn typed_keys_go_to_the_pane_as_hex_in_order() {
    let seen = attach("pane-keys").await;
    let controller = TmuxPaneController::new("blk".into());
    controller
        .start(block_meta("pane-keys", "%7"), None, false)
        .expect("starts");
    assert_eq!(
        controller.get_runtime_status().shellprocstatus,
        STATUS_RUNNING
    );
    controller
        .send_input(BlockInputUnion::data(b"ls\n".to_vec()), None)
        .unwrap();
    controller
        .send_input(BlockInputUnion::data(b"x".to_vec()), None)
        .unwrap();
    // The first command a session sends is its pause-after.
    let lines = wait_for(&seen, 3).await;
    assert_eq!(lines[1], "send-keys -t %7 -H 6c 73 0a");
    assert_eq!(lines[2], "send-keys -t %7 -H 78");
}

#[tokio::test]
async fn an_interrupt_is_the_key_and_a_resize_is_left_to_tmux() {
    let seen = attach("pane-sigint").await;
    let controller = TmuxPaneController::new("blk".into());
    controller
        .start(block_meta("pane-sigint", "%1"), None, false)
        .unwrap();
    controller
        .send_input(
            BlockInputUnion::resize(TermSize { rows: 10, cols: 20 }),
            None,
        )
        .unwrap();
    controller
        .send_input(BlockInputUnion::signal("SIGINT"), None)
        .unwrap();
    let lines = wait_for(&seen, 2).await;
    assert_eq!(lines[1], "send-keys -t %1 -H 03");
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(seen.lock().unwrap().len(), 2, "the resize sent nothing");
}

#[tokio::test]
async fn a_session_that_is_not_attached_is_said_so_and_the_pane_is_done() {
    let controller = TmuxPaneController::new("blk".into());
    let err = controller
        .start(block_meta("never-attached", "%1"), None, false)
        .unwrap_err();
    assert!(
        err.contains("never-attached") && err.contains("not attached"),
        "{err}"
    );
    assert_eq!(controller.get_runtime_status().shellprocstatus, STATUS_DONE);
    assert!(controller
        .send_input(BlockInputUnion::data(b"x".to_vec()), None)
        .is_err());
}

#[tokio::test]
async fn a_pane_without_its_id_cannot_start() {
    let controller = TmuxPaneController::new("blk".into());
    let err = controller
        .start(block_meta("whatever", "not a pane"), None, false)
        .unwrap_err();
    assert!(err.contains("pane id"), "{err}");
}

#[tokio::test]
async fn a_stopped_pane_takes_no_more_keys() {
    let _seen = attach("pane-stop").await;
    let controller = TmuxPaneController::new("blk".into());
    controller
        .start(block_meta("pane-stop", "%2"), None, false)
        .unwrap();
    controller.stop(true, STATUS_DONE).unwrap();
    assert!(controller
        .send_input(BlockInputUnion::data(b"x".to_vec()), None)
        .is_err());
    assert_eq!(controller.controller_type(), BLOCK_CONTROLLER_TMUX);
    assert_eq!(controller.block_id(), "blk");
}
