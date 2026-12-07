use std::collections::VecDeque;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{
    duplex, split, AsyncBufReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf, WriteHalf,
};
use tokio::sync::mpsc::UnboundedReceiver;

use super::channel::ChannelConfig;
use super::commands::{continue_pane, pause_pane, set_pause_after, Command};
use super::event::Notification;
use super::ids::{PaneId, WindowId};
use super::manager::{
    Connect, ConnectError, EndReason, Manager, RequestError, SessionConfig, SessionEvent,
    SessionHandle, SessionKey, Stream,
};

const P: PaneId = PaneId(0);

/// The server's end of one connection.
struct Server {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    out: WriteHalf<DuplexStream>,
    count: u64,
}

impl Server {
    async fn line(&mut self) -> Option<String> {
        tokio::time::timeout(Duration::from_secs(5), self.lines.next_line())
            .await
            .expect("a line in time")
            .expect("server read")
    }

    async fn say(&mut self, text: &str) {
        self.out
            .write_all(text.as_bytes())
            .await
            .expect("server write");
    }

    /// Answers the next command with `body`, as an `%end` block.
    async fn answer(&mut self, body: &str) {
        self.count += 1;
        let n = self.count;
        let block = if body.is_empty() {
            format!("%begin 1 {n} 1\n%end 1 {n} 1\n")
        } else {
            format!("%begin 1 {n} 1\n{body}\n%end 1 {n} 1\n")
        };
        self.say(&block).await;
    }

    async fn answer_error(&mut self, body: &str) {
        self.count += 1;
        let n = self.count;
        self.say(&format!("%begin 1 {n} 1\n{body}\n%error 1 {n} 1\n"))
            .await;
    }

    /// Reads the pause-after the manager sets at attach and answers it.
    async fn take_handshake(&mut self, accept: bool) {
        assert_eq!(
            self.line().await.as_deref(),
            Some(set_pause_after(2).as_str())
        );
        if accept {
            self.answer("").await;
        } else {
            self.answer_error("unknown flag -f").await;
        }
    }

    /// Reads the next command and says it is `command`.
    async fn expect(&mut self, command: &Command) {
        assert_eq!(self.line().await.as_deref(), Some(command.as_str()));
    }
}

fn quick(_: u32) -> Duration {
    Duration::from_millis(15)
}

fn by_attempt(attempt: u32) -> Duration {
    Duration::from_millis(10 + u64::from(attempt))
}

fn for_ever(_: u32) -> Duration {
    Duration::from_secs(3600)
}

fn config() -> SessionConfig {
    SessionConfig {
        channel: ChannelConfig::default(),
        high_mark: 100,
        low_mark: 25,
        pause_after_secs: 2,
        backoff: quick,
        stable_after: Duration::from_secs(3600),
    }
}

struct Rig {
    connect: Connect,
    servers: UnboundedReceiver<Server>,
    connects: Arc<AtomicUsize>,
}

/// A connection that first fails with each of `plan`, then works, handing the server end of each
/// working connection to `servers`.
fn rig(plan: Vec<ConnectError>) -> Rig {
    let (tx, servers) = tokio::sync::mpsc::unbounded_channel();
    let plan = Arc::new(Mutex::new(VecDeque::from(plan)));
    let connects = Arc::new(AtomicUsize::new(0));
    let counted = connects.clone();
    let connect: Connect = Arc::new(move || {
        counted.fetch_add(1, Ordering::SeqCst);
        let next = plan.lock().unwrap().pop_front();
        let tx = tx.clone();
        Box::pin(async move {
            if let Some(error) = next {
                return Err(error);
            }
            let (ours, theirs) = duplex(1 << 20);
            let (reader, writer) = split(ours);
            let (server_read, out) = split(theirs);
            let server = Server {
                lines: BufReader::new(server_read).lines(),
                out,
                count: 0,
            };
            let _ = tx.send(server);
            Ok(Stream::new(reader, writer))
        })
    });
    Rig {
        connect,
        servers,
        connects,
    }
}

async fn next(events: &mut UnboundedReceiver<SessionEvent>) -> SessionEvent {
    tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("an event in time")
        .expect("the session has not ended")
}

async fn server(rig: &mut Rig) -> Server {
    tokio::time::timeout(Duration::from_secs(5), rig.servers.recv())
        .await
        .expect("a connection in time")
        .expect("the rig is alive")
}

struct Up {
    handle: SessionHandle,
    events: UnboundedReceiver<SessionEvent>,
    server: Server,
    rig: Rig,
}

/// Attaches, answers the handshake and waits for the session to say it is up.
async fn up_with(config: SessionConfig, accept: bool) -> Up {
    let mut rig = rig(Vec::new());
    let (handle, mut events) = Manager::new()
        .attach(
            SessionKey::new("local", "work"),
            rig.connect.clone(),
            config,
        )
        .expect("not attached yet");
    let mut server = server(&mut rig).await;
    server.take_handshake(accept).await;
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Up {
            reconnected: false,
            flow_control: accept
        }
    );
    Up {
        handle,
        events,
        server,
        rig,
    }
}

async fn up() -> Up {
    up_with(config(), true).await
}

#[tokio::test]
async fn an_attached_session_sets_pause_after_and_says_it_is_up() {
    let up = up().await;
    assert!(up.handle.is_up());
    assert_eq!(up.handle.key(), &SessionKey::new("local", "work"));
}

#[tokio::test]
async fn output_of_both_kinds_is_one_event_and_the_flow_lines_are_not_passed_on() {
    let Up {
        mut events,
        mut server,
        ..
    } = up().await;
    server
        .say("%output %0 hi\\015\\012\n%extended-output %0 3 : there\n%pause %1\n%continue %1\n%window-add @2\n")
        .await;
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Output {
            pane: P,
            data: b"hi\r\n".to_vec()
        }
    );
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Output {
            pane: P,
            data: b"there".to_vec()
        }
    );
    // `%pause %1` with nothing waiting is answered with a continue, which is not an event.
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Notification(Notification::WindowAdd {
            window: WindowId(2)
        })
    );
}

#[tokio::test]
async fn a_request_through_the_handle_gets_its_reply() {
    let Up {
        events: _events,
        handle,
        mut server,
        ..
    } = up().await;
    let asked =
        tokio::spawn(async move { handle.request(Command::raw("list-windows").unwrap()).await });
    assert_eq!(server.line().await.as_deref(), Some("list-windows"));
    server.answer("0: bash*").await;
    let reply = asked.await.unwrap().expect("a reply");
    assert_eq!(reply.body_text(), "0: bash*");
}

#[tokio::test]
async fn a_pane_the_consumer_cannot_keep_up_with_is_paused_and_then_continued() {
    let Up {
        handle,
        mut events,
        mut server,
        ..
    } = up().await;
    server
        .say(&format!("%extended-output %0 0 : {}\n", "a".repeat(150)))
        .await;
    assert!(matches!(
        next(&mut events).await,
        SessionEvent::Output { .. }
    ));
    server.expect(&pause_pane(P)).await;
    // tmux 3.5a answers it with the %pause line in the reply's body.
    server.answer("%pause %0").await;

    handle.taken(P, 100);
    // 50 left waiting: above the low mark, so still held. A request is the proof nothing came
    // before it.
    let asked = tokio::spawn({
        let handle = handle.clone();
        async move { handle.request(Command::raw("ping").unwrap()).await }
    });
    assert_eq!(server.line().await.as_deref(), Some("ping"));
    server.answer("").await;
    asked.await.unwrap().unwrap();

    handle.taken(P, 30);
    server.expect(&continue_pane(P)).await;
    server.answer("%continue %0").await;
}

#[tokio::test]
async fn a_pane_continues_when_the_consumer_catches_up_even_if_tmux_paused_it_first() {
    let Up {
        handle,
        mut events,
        mut server,
        ..
    } = up().await;
    server
        .say(&format!(
            "%extended-output %0 0 : {}\n%pause %0\n",
            "a".repeat(60)
        ))
        .await;
    assert!(matches!(
        next(&mut events).await,
        SessionEvent::Output { .. }
    ));
    // 60 are waiting, above the low mark: tmux's own pause stands until they are taken.
    let asked = tokio::spawn({
        let handle = handle.clone();
        async move { handle.request(Command::raw("ping").unwrap()).await }
    });
    assert_eq!(server.line().await.as_deref(), Some("ping"));
    server.answer("").await;
    asked.await.unwrap().unwrap();
    handle.taken(P, 40);
    server.expect(&continue_pane(P)).await;
}

#[tokio::test]
async fn a_pause_from_tmux_with_little_waiting_is_continued_at_once() {
    let Up {
        events: _events,
        mut server,
        ..
    } = up().await;
    server.say("%pause %0\n").await;
    server.expect(&continue_pane(P)).await;
}

#[tokio::test]
async fn a_pane_tmux_does_not_know_is_forgotten_so_a_new_one_with_that_id_is_paused_afresh() {
    let Up {
        mut events,
        mut server,
        ..
    } = up().await;
    server
        .say(&format!("%extended-output %0 0 : {}\n", "a".repeat(150)))
        .await;
    assert!(matches!(
        next(&mut events).await,
        SessionEvent::Output { .. }
    ));
    server.expect(&pause_pane(P)).await;
    server.answer_error("can't find pane: %0").await;
    // The answer is read in the background; give it time to be taken before the next output.
    tokio::time::sleep(Duration::from_millis(150)).await;

    server
        .say(&format!("%extended-output %0 0 : {}\n", "b".repeat(150)))
        .await;
    assert!(matches!(
        next(&mut events).await,
        SessionEvent::Output { .. }
    ));
    server.expect(&pause_pane(P)).await;
}

#[tokio::test]
async fn a_tmux_that_refuses_pause_after_runs_without_flow_control() {
    let Up {
        handle,
        mut events,
        mut server,
        ..
    } = up_with(config(), false).await;
    server
        .say(&format!("%output %0 {}\n", "a".repeat(500)))
        .await;
    assert!(matches!(
        next(&mut events).await,
        SessionEvent::Output { .. }
    ));
    let asked = tokio::spawn({
        let handle = handle.clone();
        async move { handle.request(Command::raw("ping").unwrap()).await }
    });
    assert_eq!(
        server.line().await.as_deref(),
        Some("ping"),
        "no pause was sent"
    );
    server.answer("").await;
    asked.await.unwrap().unwrap();
}

#[tokio::test]
async fn a_dropped_link_is_reported_and_the_session_comes_back_up() {
    let Up {
        handle,
        mut events,
        server,
        mut rig,
    } = up().await;
    drop(server);
    match next(&mut events).await {
        SessionEvent::Down { retry_in, .. } => assert_eq!(retry_in, Duration::from_millis(15)),
        other => panic!("{other:?}"),
    }
    let mut again = self::server(&mut rig).await;
    again.take_handshake(true).await;
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Up {
            reconnected: true,
            flow_control: true
        }
    );
    assert!(handle.is_up());
    assert_eq!(rig.connects.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn flow_state_does_not_outlive_the_connection() {
    let Up {
        mut events,
        mut server,
        mut rig,
        ..
    } = up().await;
    server
        .say(&format!("%extended-output %0 0 : {}\n", "a".repeat(150)))
        .await;
    assert!(matches!(
        next(&mut events).await,
        SessionEvent::Output { .. }
    ));
    server.expect(&pause_pane(P)).await;
    drop(server);
    assert!(matches!(next(&mut events).await, SessionEvent::Down { .. }));
    let mut again = self::server(&mut rig).await;
    again.take_handshake(true).await;
    next(&mut events).await;
    // A fresh pane count: 150 more is over the mark again, and it is paused again.
    again
        .say(&format!("%extended-output %0 0 : {}\n", "b".repeat(150)))
        .await;
    assert!(matches!(
        next(&mut events).await,
        SessionEvent::Output { .. }
    ));
    again.expect(&pause_pane(P)).await;
}

#[tokio::test]
async fn a_command_cut_off_by_the_link_dropping_fails_and_the_handle_says_not_connected_while_down()
{
    let Up {
        handle,
        mut events,
        mut server,
        ..
    } = up_with(
        SessionConfig {
            backoff: for_ever,
            ..config()
        },
        true,
    )
    .await;
    let asked = tokio::spawn({
        let handle = handle.clone();
        async move { handle.request(Command::raw("list-windows").unwrap()).await }
    });
    assert_eq!(server.line().await.as_deref(), Some("list-windows"));
    drop(server);
    assert_eq!(asked.await.unwrap(), Err(RequestError::NotConnected));
    assert!(matches!(next(&mut events).await, SessionEvent::Down { .. }));
    assert!(!handle.is_up());
    assert_eq!(
        handle.request(Command::raw("list-windows").unwrap()).await,
        Err(RequestError::NotConnected)
    );
    assert_eq!(
        handle.send(Command::raw("x").unwrap()).await,
        Err(RequestError::NotConnected)
    );
}

#[tokio::test]
async fn a_connection_that_cannot_be_made_is_retried_with_a_longer_wait_each_time() {
    let mut rig = rig(vec![
        ConnectError::Retry("no route".into()),
        ConnectError::Retry("no route".into()),
        ConnectError::Retry("no route".into()),
    ]);
    let (_handle, mut events) = Manager::new()
        .attach(
            SessionKey::new("host", "work"),
            rig.connect.clone(),
            SessionConfig {
                backoff: by_attempt,
                ..config()
            },
        )
        .unwrap();
    for attempt in 0..3u32 {
        assert_eq!(
            next(&mut events).await,
            SessionEvent::Down {
                reason: "no route".into(),
                retry_in: Duration::from_millis(10 + u64::from(attempt))
            }
        );
    }
    let mut server = server(&mut rig).await;
    server.take_handshake(true).await;
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Up {
            reconnected: false,
            flow_control: true
        }
    );
}

async fn down_retry(events: &mut UnboundedReceiver<SessionEvent>) -> Duration {
    match next(events).await {
        SessionEvent::Down { retry_in, .. } => retry_in,
        other => panic!("{other:?}"),
    }
}

#[tokio::test]
async fn the_backoff_starts_over_after_a_connection_that_lasted_and_not_after_one_that_did_not() {
    for (stable_after, second) in [(Duration::ZERO, 10), (Duration::from_secs(3600), 11)] {
        let mut rig = rig(Vec::new());
        let (_handle, mut events) = Manager::new()
            .attach(
                SessionKey::new("host", "work"),
                rig.connect.clone(),
                SessionConfig {
                    backoff: by_attempt,
                    stable_after,
                    ..config()
                },
            )
            .unwrap();
        let mut first = server(&mut rig).await;
        first.take_handshake(true).await;
        next(&mut events).await;
        drop(first);
        assert_eq!(down_retry(&mut events).await, Duration::from_millis(10));
        let mut again = server(&mut rig).await;
        again.take_handshake(true).await;
        next(&mut events).await;
        drop(again);
        assert_eq!(
            down_retry(&mut events).await,
            Duration::from_millis(second),
            "{stable_after:?}"
        );
    }
}

#[tokio::test]
async fn a_connection_that_can_never_work_ends_the_session_and_frees_its_key_before_it_says_so() {
    let rig = rig(vec![ConnectError::Fatal("no such session".into())]);
    let manager = Manager::new();
    let key = SessionKey::new("host", "gone");
    let (_handle, mut events) = manager
        .attach(key.clone(), rig.connect.clone(), config())
        .unwrap();
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Ended(EndReason::Failed("no such session".into()))
    );
    assert!(events.recv().await.is_none(), "nothing after the end");
    // Attaching again on seeing `Ended` works at once.
    assert!(manager.get(&key).is_none());
    assert_eq!(rig.connects.load(Ordering::SeqCst), 1, "no second try");
    assert!(
        manager.attach(key, rig.connect.clone(), config()).is_ok(),
        "the key is free again"
    );
}

#[tokio::test]
async fn a_stream_that_ends_before_tmux_answers_is_a_drop_never_an_up() {
    let mut rig = rig(Vec::new());
    let (_handle, mut events) = Manager::new()
        .attach(
            SessionKey::new("host", "work"),
            rig.connect.clone(),
            config(),
        )
        .unwrap();
    let mut first = server(&mut rig).await;
    assert_eq!(
        first.line().await.as_deref(),
        Some(set_pause_after(2).as_str())
    );
    drop(first);
    assert!(matches!(next(&mut events).await, SessionEvent::Down { .. }));
    let mut again = server(&mut rig).await;
    again.take_handshake(true).await;
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Up {
            reconnected: false,
            flow_control: true
        },
        "the connection that was never usable does not count as an earlier one"
    );
}

#[tokio::test]
async fn an_exit_before_tmux_answers_ends_the_session_without_an_up() {
    let mut rig = rig(Vec::new());
    let (_handle, mut events) = Manager::new()
        .attach(
            SessionKey::new("host", "work"),
            rig.connect.clone(),
            config(),
        )
        .unwrap();
    let mut server = server(&mut rig).await;
    server.line().await;
    server.say("%exit session not found\n").await;
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Ended(EndReason::Exit(Some("session not found".into())))
    );
    assert_eq!(rig.connects.load(Ordering::SeqCst), 1);
}

async fn wait_gone(manager: &Manager, key: &SessionKey) {
    for _ in 0..250 {
        if manager.get(key).is_none() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the session is still registered");
}

#[tokio::test]
async fn an_exit_from_the_server_ends_the_session_with_its_reason_and_does_not_reconnect() {
    let Up {
        mut events,
        mut server,
        rig,
        ..
    } = up().await;
    server.say("%exit detached\n").await;
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Ended(EndReason::Exit(Some("detached".into())))
    );
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(rig.connects.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn detaching_drops_the_stream_and_ends_the_session() {
    let Up {
        handle,
        mut events,
        mut server,
        ..
    } = up().await;
    handle.detach();
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Ended(EndReason::Detached)
    );
    assert_eq!(server.line().await, None, "the server sees the client go");
}

#[tokio::test]
async fn detaching_during_a_wait_to_reconnect_ends_it_at_once() {
    let Up {
        handle,
        mut events,
        server,
        rig,
        ..
    } = up_with(
        SessionConfig {
            backoff: for_ever,
            ..config()
        },
        true,
    )
    .await;
    drop(server);
    assert!(matches!(next(&mut events).await, SessionEvent::Down { .. }));
    handle.detach();
    assert_eq!(
        next(&mut events).await,
        SessionEvent::Ended(EndReason::Detached)
    );
    assert_eq!(rig.connects.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_dropped_receiver_ends_the_session() {
    let Up {
        events, mut server, ..
    } = up().await;
    drop(events);
    assert_eq!(server.line().await, None, "the stream was dropped");
}

#[tokio::test]
async fn one_session_per_connection_and_name() {
    let rig = rig(Vec::new());
    let manager = Manager::new();
    let key = SessionKey::new("host", "work");
    let _held = manager
        .attach(key.clone(), rig.connect.clone(), config())
        .unwrap();
    let again = manager.attach(key.clone(), rig.connect.clone(), config());
    assert_eq!(again.err().map(|e| e.0), Some(key.clone()));
    assert!(manager
        .attach(
            SessionKey::new("host", "other"),
            rig.connect.clone(),
            config()
        )
        .is_ok());
    assert!(manager
        .attach(
            SessionKey::new("elsewhere", "work"),
            rig.connect.clone(),
            config()
        )
        .is_ok());
    assert_eq!(manager.keys().len(), 3);
    assert!(manager.get(&key).is_some());
    manager.detach(&key);
    wait_gone(&manager, &key).await;
}
