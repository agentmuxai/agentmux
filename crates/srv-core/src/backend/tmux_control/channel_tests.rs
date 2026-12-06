use std::time::Duration;

use tokio::io::{
    duplex, split, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader, DuplexStream, ReadHalf,
    WriteHalf,
};
use tokio::sync::mpsc::UnboundedReceiver;

use super::channel::{start, Channel, ChannelConfig, ChannelError, ChannelEvent, CloseReason};
use super::commands::Command;
use super::event::{Notification, ReplyStatus};
use super::ids::WindowId;

/// The server's end of the stream.
struct Server {
    lines: tokio::io::Lines<BufReader<ReadHalf<DuplexStream>>>,
    out: WriteHalf<DuplexStream>,
}

impl Server {
    async fn line(&mut self) -> Option<String> {
        self.lines.next_line().await.expect("server read")
    }

    async fn say(&mut self, text: &str) {
        self.out
            .write_all(text.as_bytes())
            .await
            .expect("server write");
    }

    /// A reply block with `body` and the closing guard `%end`.
    async fn answer(&mut self, number: u64, body: &str) {
        let block = if body.is_empty() {
            format!("%begin 1 {number} 1\n%end 1 {number} 1\n")
        } else {
            format!("%begin 1 {number} 1\n{body}\n%end 1 {number} 1\n")
        };
        self.say(&block).await;
    }
}

fn open(config: ChannelConfig) -> (Channel, UnboundedReceiver<ChannelEvent>, Server) {
    let (ours, theirs) = duplex(1 << 20);
    let (reader, writer) = split(ours);
    let (channel, events) = start(reader, writer, config);
    let (server_read, out) = split(theirs);
    let server = Server {
        lines: BufReader::new(server_read).lines(),
        out,
    };
    (channel, events, server)
}

fn cmd(line: &str) -> Command {
    Command::raw(line).expect("one line")
}

async fn next(events: &mut UnboundedReceiver<ChannelEvent>) -> ChannelEvent {
    tokio::time::timeout(Duration::from_secs(5), events.recv())
        .await
        .expect("an event in time")
        .expect("the channel is open")
}

#[tokio::test]
async fn a_request_gets_its_reply() {
    let (channel, _events, mut server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("list-windows")).await }
    });
    assert_eq!(server.line().await.as_deref(), Some("list-windows"));
    server.answer(7, "0: bash*").await;
    let reply = asked.await.unwrap().expect("a reply");
    assert_eq!(reply.status, ReplyStatus::Ok);
    assert_eq!(reply.body_text(), "0: bash*");
}

#[tokio::test]
async fn an_error_reply_is_an_answer_not_a_failure() {
    let (channel, _events, mut server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("kill-pane -t %99")).await }
    });
    server.line().await;
    server
        .say("%begin 1 3 1\ncan't find pane: %99\n%error 1 3 1\n")
        .await;
    let reply = asked.await.unwrap().expect("a reply");
    assert_eq!(reply.status, ReplyStatus::Error);
    assert_eq!(reply.body_text(), "can't find pane: %99");
}

#[tokio::test]
async fn replies_go_to_the_commands_in_the_order_they_were_sent() {
    let (channel, _events, mut server) = open(ChannelConfig::default());
    let first = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("one")).await }
    });
    // The second is queued only after the first is on the wire, so the order is fixed.
    assert_eq!(server.line().await.as_deref(), Some("one"));
    let second = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("two")).await }
    });
    assert_eq!(server.line().await.as_deref(), Some("two"));
    server.answer(1, "for one").await;
    server.answer(2, "for two").await;
    assert_eq!(first.await.unwrap().unwrap().body_text(), "for one");
    assert_eq!(second.await.unwrap().unwrap().body_text(), "for two");
}

#[tokio::test]
async fn notifications_arrive_between_replies() {
    let (channel, mut events, mut server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("x")).await }
    });
    server.line().await;
    server
        .say("%window-add @4\n%begin 1 5 1\n%end 1 5 1\n%output %1 hi\\015\\012\n")
        .await;
    assert!(asked.await.unwrap().is_ok());
    assert_eq!(
        next(&mut events).await,
        ChannelEvent::Notification(Notification::WindowAdd {
            window: WindowId::parse(b"@4").unwrap()
        })
    );
    match next(&mut events).await {
        ChannelEvent::Notification(Notification::Output { data, .. }) => {
            assert_eq!(data, b"hi\r\n")
        }
        other => panic!("expected output, got {other:?}"),
    }
}

#[tokio::test]
async fn the_reply_to_the_attach_itself_is_an_event() {
    let (_channel, mut events, mut server) = open(ChannelConfig::default());
    server.say("%begin 1 1 0\n%end 1 1 0\n").await;
    match next(&mut events).await {
        ChannelEvent::Reply(reply) => assert!(!reply.is_client_command()),
        other => panic!("expected a reply, got {other:?}"),
    }
}

#[tokio::test]
async fn a_stray_line_is_an_event() {
    let (_channel, mut events, mut server) = open(ChannelConfig::default());
    server.say("hello from nowhere\n").await;
    assert_eq!(
        next(&mut events).await,
        ChannelEvent::Stray(b"hello from nowhere".to_vec())
    );
}

#[tokio::test]
async fn exit_closes_the_channel_with_the_reason_and_fails_what_waits() {
    let (channel, mut events, mut server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("never answered")).await }
    });
    server.line().await;
    server.say("%exit server exited unexpectedly\n").await;
    assert_eq!(asked.await.unwrap(), Err(ChannelError::Closed));
    let mut last = None;
    while let Some(event) = events.recv().await {
        last = Some(event);
    }
    assert_eq!(
        last,
        Some(ChannelEvent::Closed(CloseReason::Exit(Some(
            "server exited unexpectedly".into()
        ))))
    );
    assert!(channel.is_closed());
    assert_eq!(channel.send(cmd("late")).await, Err(ChannelError::Closed));
}

#[tokio::test]
async fn the_end_of_the_stream_closes_the_channel() {
    let (channel, mut events, mut server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("x")).await }
    });
    // The command is on the wire before the server goes, so no write is left to fail.
    assert_eq!(server.line().await.as_deref(), Some("x"));
    drop(server);
    assert_eq!(asked.await.unwrap(), Err(ChannelError::Closed));
    assert_eq!(
        next(&mut events).await,
        ChannelEvent::Closed(CloseReason::EndOfStream)
    );
    assert!(events.recv().await.is_none());
}

#[tokio::test(start_paused = true)]
async fn a_reply_that_does_not_come_closes_the_channel() {
    let (channel, mut events, _server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("hangs")).await }
    });
    tokio::time::advance(Duration::from_secs(9)).await;
    tokio::task::yield_now().await;
    assert!(!channel.is_closed(), "still within the timeout");
    tokio::time::advance(Duration::from_secs(2)).await;
    assert_eq!(asked.await.unwrap(), Err(ChannelError::Closed));
    assert_eq!(
        next(&mut events).await,
        ChannelEvent::Closed(CloseReason::ReplyTimeout)
    );
}

#[tokio::test(start_paused = true)]
async fn a_reply_in_time_does_not_trip_the_timeout() {
    let (channel, mut events, mut server) = open(ChannelConfig::default());
    for round in 1..=3u64 {
        let asked = tokio::spawn({
            let channel = channel.clone();
            async move { channel.request(cmd("slow")).await }
        });
        server.line().await;
        tokio::time::advance(Duration::from_secs(8)).await;
        server.answer(round, "ok").await;
        assert!(asked.await.unwrap().is_ok(), "round {round}");
    }
    assert!(!channel.is_closed());
    assert!(
        events.try_recv().is_err(),
        "nothing was said besides the replies"
    );
}

#[tokio::test]
async fn no_more_than_the_cap_wait_for_replies() {
    let config = ChannelConfig {
        max_in_flight: 2,
        ..ChannelConfig::default()
    };
    let (channel, _events, mut server) = open(config);
    for name in ["a", "b", "c"] {
        channel.send(cmd(name)).await.unwrap();
    }
    assert_eq!(server.line().await.as_deref(), Some("a"));
    assert_eq!(server.line().await.as_deref(), Some("b"));
    let third = tokio::time::timeout(Duration::from_millis(200), server.line()).await;
    assert!(third.is_err(), "the third waits for a reply to make room");
    server.answer(1, "").await;
    assert_eq!(server.line().await.as_deref(), Some("c"));
}

#[tokio::test]
async fn closing_drops_the_stream_and_fails_what_waits() {
    let (channel, mut events, mut server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("x")).await }
    });
    server.line().await;
    channel.close().await;
    assert_eq!(asked.await.unwrap(), Err(ChannelError::Closed));
    assert_eq!(
        next(&mut events).await,
        ChannelEvent::Closed(CloseReason::Requested)
    );
    // The server sees the end of its input, which is how a `-C` client detaches.
    let mut rest = Vec::new();
    server.lines.get_mut().read_to_end(&mut rest).await.unwrap();
}

#[tokio::test]
async fn a_large_burst_of_output_is_read_while_a_command_waits() {
    let (channel, mut events, mut server) = open(ChannelConfig::default());
    let asked = tokio::spawn({
        let channel = channel.clone();
        async move { channel.request(cmd("x")).await }
    });
    server.line().await;
    let line = format!("%output %0 {}\n", "a".repeat(1000));
    for _ in 0..2000 {
        server.say(&line).await;
    }
    server.answer(9, "done").await;
    assert_eq!(asked.await.unwrap().unwrap().body_text(), "done");
    let mut seen = 0usize;
    while seen < 2000 {
        match next(&mut events).await {
            ChannelEvent::Notification(Notification::Output { data, .. }) => {
                assert_eq!(data.len(), 1000);
                seen += 1;
            }
            other => panic!("unexpected {other:?}"),
        }
    }
}
