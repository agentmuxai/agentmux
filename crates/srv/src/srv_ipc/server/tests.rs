// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Pins what `handle_connection` does on a real named pipe, so it can be split into small
// functions without a change in behaviour (#2863): the answers a client sees for a bad line,
// for a command before Register, for a second Register, for the bus events that follow a
// Register, for GetEvents, and the connection closing on Goodbye.

use std::time::Duration;

use agentmux_common::ipc::{ClientKind, Command, ErrorCode, Event};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines, ReadHalf, WriteHalf};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient};
use tokio::sync::Mutex;

use super::*;

const WAIT: Duration = Duration::from_secs(10);
const VERSION: &str = "9.9.9-test";

struct Client {
    lines: Lines<BufReader<ReadHalf<NamedPipeClient>>>,
    write: WriteHalf<NamedPipeClient>,
}

impl Client {
    fn connect(pipe: &str) -> Client {
        let (read, write) = tokio::io::split(ClientOptions::new().open(pipe).expect("open pipe"));
        Client { lines: BufReader::new(read).lines(), write }
    }

    async fn send_raw(&mut self, line: &str) {
        self.write.write_all(format!("{line}\n").as_bytes()).await.unwrap();
        self.write.flush().await.unwrap();
    }

    async fn send(&mut self, cmd: &Command) {
        self.send_raw(&serde_json::to_string(cmd).unwrap()).await;
    }

    /// The next event the server sends, or `None` once it has closed the connection.
    async fn next(&mut self) -> Option<Event> {
        let line = tokio::time::timeout(WAIT, self.lines.next_line())
            .await
            .expect("the server answered in time")
            .expect("read");
        line.map(|l| serde_json::from_str(&l).expect("an event"))
    }

    /// Events up to and including the first one `pred` accepts.
    async fn until(&mut self, pred: impl Fn(&Event) -> bool) -> Vec<Event> {
        let mut seen = Vec::new();
        loop {
            let ev = self.next().await.expect("the connection stayed open");
            let done = pred(&ev);
            seen.push(ev);
            if done {
                return seen;
            }
        }
    }
}

fn pipe_name(tag: &str) -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!(r"\\.\pipe\agentmux-srv-ipc-test-{tag}-{}-{n}", std::process::id())
}

fn start(pipe: &str) {
    let (events_tx, _) = tokio::sync::broadcast::channel::<Event>(64);
    let ctx = ServerCtx {
        srv_pid: 4321,
        srv_version: VERSION.into(),
        state: Arc::new(Mutex::new(State::default())),
        events_tx,
        event_log: Arc::new(agentmux_srv_core::event_log::EventLog::new(None)),
    };
    let first = bind_first_pipe_instance(pipe).expect("bind");
    run_srv_ipc_server(pipe.to_string(), first, ctx);
}

fn register(pid: u32) -> Command {
    Command::Register { kind: ClientKind::Host, pid, version: "1.0.0".into() }
}

fn is_error(ev: &Event, want: ErrorCode, want_fatal: bool) -> bool {
    matches!(ev, Event::Error { code, fatal, version: 0, .. } if *code == want && *fatal == want_fatal)
}

fn is_already_registered(ev: &Event) -> bool {
    matches!(ev, Event::Error { code: ErrorCode::AlreadyRegistered, .. })
}

#[tokio::test]
async fn a_connection_answers_each_kind_of_line_as_it_always_did() {
    let pipe = pipe_name("flow");
    start(&pipe);
    let mut c = Client::connect(&pipe);

    // A line that is not a command: a private InvalidCommand, the connection stays open.
    c.send_raw("this is not json").await;
    let ev = c.next().await.unwrap();
    assert!(is_error(&ev, ErrorCode::InvalidCommand, false), "{ev:?}");

    // A blank line is ignored: the next answer is for the Ping after it.
    c.send_raw("   ").await;
    c.send(&Command::Ping { nonce: 1 }).await;
    let ev = c.next().await.unwrap();
    assert!(is_error(&ev, ErrorCode::NotRegistered, false), "{ev:?}");
    c.send(&Command::GetEvents { since: 0 }).await;
    let ev = c.next().await.unwrap();
    assert!(is_error(&ev, ErrorCode::NotRegistered, false), "{ev:?}");

    // Register: the reply comes over the bus, with srv's own identity filled in.
    c.send(&register(777)).await;
    let seen = c.until(|e| matches!(e, Event::Registered { .. })).await;
    match seen.last().unwrap() {
        Event::Registered { launcher_pid, launcher_version, .. } => {
            assert_eq!(*launcher_pid, 4321);
            assert_eq!(launcher_version, VERSION);
        }
        other => panic!("{other:?}"),
    }

    // A second Register on the same connection is refused, privately.
    c.send(&register(777)).await;
    let ev = c.next().await.unwrap();
    assert!(is_error(&ev, ErrorCode::AlreadyRegistered, false), "{ev:?}");

    // Ping is answered over the bus; GetEvents is answered to this connection only and
    // replays the Registered event with srv's identity, and no Error or EventList.
    c.send(&Command::Ping { nonce: 7 }).await;
    c.until(|e| matches!(e, Event::Pong { nonce: 7, .. })).await;
    c.send(&Command::GetEvents { since: 0 }).await;
    let seen = c.until(|e| matches!(e, Event::EventList { .. })).await;
    match seen.last().unwrap() {
        Event::EventList { events, .. } => {
            assert!(events.iter().any(|e| matches!(e,
                Event::Registered { launcher_pid: 4321, launcher_version, .. } if launcher_version == VERSION)));
            assert!(!events.iter().any(|e| matches!(e, Event::Error { .. } | Event::EventList { .. })));
        }
        other => panic!("{other:?}"),
    }

    // Goodbye ends the connection.
    c.send(&Command::Goodbye).await;
    while c.next().await.is_some() {}
}

#[tokio::test]
async fn goodbye_before_register_is_fatal_and_closes_the_connection() {
    let pipe = pipe_name("early-goodbye");
    start(&pipe);
    let mut c = Client::connect(&pipe);
    c.send(&Command::Goodbye).await;
    let ev = c.next().await.unwrap();
    assert!(is_error(&ev, ErrorCode::NotRegistered, true), "{ev:?}");
    assert!(c.next().await.is_none(), "the server closes after a fatal error");
}

#[tokio::test]
async fn dropping_the_connection_marks_the_client_exited_so_it_can_register_again() {
    let pipe = pipe_name("drop");
    start(&pipe);
    let mut first = Client::connect(&pipe);
    first.send(&register(888)).await;
    first.until(|e| matches!(e, Event::Registered { .. })).await;
    drop(first);

    // Without the synthetic Goodbye the same pid would hit AlreadyRegistered. The server
    // handles the disconnect asynchronously, so try for a few seconds.
    let deadline = tokio::time::Instant::now() + WAIT;
    loop {
        let mut again = Client::connect(&pipe);
        again.send(&register(888)).await;
        let ev = again.next().await.unwrap();
        if !is_already_registered(&ev) {
            break;
        }
        assert!(tokio::time::Instant::now() < deadline, "still AlreadyRegistered: {ev:?}");
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
