//! The connector and the session manager against a real tmux, on the harness of the tmux work
//! (`crates/tmux-testkit`): each test has its own server, reached by its socket's path.

use std::time::Duration;

use agentmux_tmux_testkit::{require_tmux, TmuxServer};
use tokio::sync::mpsc::UnboundedReceiver;

use super::commands::list_windows;
use super::connect::connector;
use super::manager::{EndReason, Manager, SessionConfig, SessionEvent, SessionKey};
use crate::backend::tmux::Socket;

fn socket_path(server: &TmuxServer) -> String {
    let uid = unsafe { libc::getuid() };
    server
        .tmpdir()
        .join(format!("tmux-{uid}"))
        .join(server.socket())
        .to_string_lossy()
        .into_owned()
}

fn tmux_path() -> String {
    let bin = agentmux_tmux_testkit::tmux_bin();
    which::which(&bin)
        .unwrap_or(bin)
        .to_str()
        .expect("the test's tmux path is UTF-8")
        .to_string()
}

async fn next(events: &mut UnboundedReceiver<SessionEvent>) -> SessionEvent {
    tokio::time::timeout(Duration::from_secs(20), events.recv())
        .await
        .expect("an event in time")
        .expect("the session has not ended")
}

fn attach(
    server: &TmuxServer,
    session: &str,
) -> (
    super::manager::SessionHandle,
    UnboundedReceiver<SessionEvent>,
) {
    let socket = Socket::at_path(&socket_path(server)).expect("an absolute socket path");
    let connect = connector(
        "local".to_string(),
        Some(socket),
        session.to_string(),
        Some(tmux_path()),
    );
    Manager::new()
        .attach(
            SessionKey::new("local", session),
            connect,
            SessionConfig::default(),
        )
        .expect("not attached yet")
}

#[tokio::test]
async fn a_real_session_comes_up_answers_commands_and_prints_what_a_pane_prints() {
    let version = require_tmux!();
    if !version.supports_control_mode() {
        eprintln!("SKIP: tmux {version} is older than control mode");
        return;
    }
    let server = TmuxServer::start();
    server.new_session_running("work", "exec /bin/cat");
    let (handle, mut events) = attach(&server, "work");

    match next(&mut events).await {
        SessionEvent::Up { reconnected, .. } => assert!(!reconnected),
        other => panic!("{other:?}"),
    }
    let reply = handle
        .request(list_windows(false, Some("#{window_name}")))
        .await
        .expect("a reply");
    assert!(!reply.body_text().is_empty(), "the session has a window");

    server.send_bytes("work", b"hello\n");
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains("hello") {
        match next(&mut events).await {
            SessionEvent::Output { data, .. } => seen.extend(data),
            SessionEvent::Notification(_) => {}
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn detaching_leaves_the_session_running() {
    let version = require_tmux!();
    if !version.supports_control_mode() {
        return;
    }
    let server = TmuxServer::start();
    server.new_session_running("work", "exec /bin/cat");
    let (handle, mut events) = attach(&server, "work");
    assert!(matches!(next(&mut events).await, SessionEvent::Up { .. }));
    handle.detach();
    loop {
        match next(&mut events).await {
            SessionEvent::Ended(reason) => {
                assert_eq!(reason, EndReason::Detached);
                break;
            }
            // What tmux said before the detach was taken.
            SessionEvent::Notification(_) | SessionEvent::Output { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    assert!(server.succeeded(&["has-session", "-t", "=work"]));
}

#[tokio::test]
async fn a_session_that_is_killed_ends_the_mirror_and_is_not_retried() {
    let version = require_tmux!();
    if !version.supports_control_mode() {
        return;
    }
    let server = TmuxServer::start();
    server.new_session_running("work", "exec /bin/cat");
    server.new_session_running("other", "exec /bin/cat");
    let (_handle, mut events) = attach(&server, "work");
    assert!(matches!(next(&mut events).await, SessionEvent::Up { .. }));
    server.run_ok(&["kill-session", "-t", "=work"]);
    loop {
        match next(&mut events).await {
            SessionEvent::Ended(EndReason::Exit(_)) => break,
            SessionEvent::Notification(_) | SessionEvent::Output { .. } => {}
            other => panic!("{other:?}"),
        }
    }
}

#[tokio::test]
async fn a_session_that_does_not_exist_fails_at_once_and_says_so() {
    let version = require_tmux!();
    if !version.supports_control_mode() {
        return;
    }
    let server = TmuxServer::start();
    server.new_session_running("work", "exec /bin/cat");
    let (_handle, mut events) = attach(&server, "nope");
    match next(&mut events).await {
        SessionEvent::Ended(EndReason::Failed(why)) => {
            assert!(why.contains("nope"), "{why}");
        }
        other => panic!("{other:?}"),
    }
}
