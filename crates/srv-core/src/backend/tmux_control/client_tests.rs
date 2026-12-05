//! The client: replies find their commands, a closed session loses what was waiting.

use super::client::{Client, ClientEvent, CommandId, SendError, MAX_PENDING};
use super::commands::{display_message, list_windows, Command};
use super::event::{Event, Notification, ReplyStatus};
use super::ids::PaneId;
use super::parser::Parser;

const BASIC: &[u8] = include_bytes!("fixtures/basic-C.raw");
const LOOKALIKE: &[u8] = include_bytes!("fixtures/lookalike-body-C.raw");

fn client_replies_in(bytes: &[u8]) -> usize {
    let mut events = Vec::new();
    let mut parser = Parser::new();
    parser.feed(bytes, &mut events);
    events
        .iter()
        .filter(|e| matches!(e, Event::Reply(r) if r.is_client_command()))
        .count()
}

fn cmd(n: usize) -> Command {
    Command::raw(format!("display-message -p \"command {n}\"")).unwrap()
}

#[test]
fn replies_are_given_to_the_commands_in_the_order_sent() {
    let wanted = client_replies_in(BASIC);
    assert!(wanted > 10);
    let mut client = Client::new();
    for n in 0..wanted {
        let (id, wire) = client.send(cmd(n)).unwrap();
        assert_eq!(id, CommandId(n as u64 + 1));
        assert_eq!(
            wire,
            format!("display-message -p \"command {n}\"\n").into_bytes()
        );
    }
    assert_eq!(client.pending(), wanted);
    // The server's answers arrive in any pieces.
    let mut events = Vec::new();
    for chunk in BASIC.chunks(37) {
        events.extend(client.feed(chunk));
    }
    let answered: Vec<(CommandId, String)> = events
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Reply {
                id: Some(id),
                command: Some(c),
                ..
            } => Some((*id, c.to_string())),
            _ => None,
        })
        .collect();
    assert_eq!(answered.len(), wanted);
    for (n, (id, text)) in answered.iter().enumerate() {
        assert_eq!(*id, CommandId(n as u64 + 1));
        assert_eq!(text, &format!("display-message -p \"command {n}\""));
    }
    assert_eq!(client.pending(), 0);
    // The attach reply was nobody's.
    assert!(matches!(
        &events[0],
        ClientEvent::Reply {
            id: None,
            command: None,
            ..
        }
    ));
}

#[test]
fn the_error_reply_belongs_to_its_command_too() {
    let mut client = Client::new();
    let (first, _) = client.send(list_windows(false, None)).unwrap();
    let events =
        client.feed(b"%begin 5 7 1\nparse error: nope\n%error 5 7 1\n%begin 5 8 1\n%end 5 8 1\n");
    match &events[0] {
        ClientEvent::Reply { id, reply, .. } => {
            assert_eq!(*id, Some(first));
            assert_eq!(reply.status, ReplyStatus::Error);
            assert_eq!(reply.body_text(), "parse error: nope");
        }
        other => panic!("{other:?}"),
    }
    // A second reply with no command waiting is reported, with no id.
    assert!(matches!(&events[1], ClientEvent::Reply { id: None, .. }));
}

#[test]
fn notifications_pass_through_between_replies() {
    let mut client = Client::new();
    client.send(display_message(Some(PaneId(0)), "x")).unwrap();
    let events =
        client.feed(b"%output %0 hi\\015\\012\n%begin 1 1 1\nx\n%end 1 1 1\n%window-add @3\n");
    assert_eq!(events.len(), 3);
    assert_eq!(
        events[0],
        ClientEvent::Notification(Notification::Output {
            pane: PaneId(0),
            data: b"hi\r\n".to_vec()
        })
    );
    assert!(matches!(&events[1], ClientEvent::Reply { id: Some(_), .. }));
}

#[test]
fn a_body_that_looks_like_an_exit_does_not_close_the_client() {
    let mut client = Client::new();
    for n in 0..client_replies_in(LOOKALIKE) {
        client.send(cmd(n)).unwrap();
    }
    let events = client.feed(LOOKALIKE);
    let exits = events
        .iter()
        .filter(|e| matches!(e, ClientEvent::Notification(Notification::Exit { .. })))
        .count();
    assert_eq!(exits, 1);
    // The only exit is the last event, and nothing was waiting then.
    assert!(matches!(
        events.last(),
        Some(ClientEvent::Notification(Notification::Exit { .. }))
    ));
    assert!(client.is_closed());
}

#[test]
fn exit_loses_the_commands_still_waiting_and_refuses_new_ones() {
    let mut client = Client::new();
    let ids: Vec<CommandId> = (0..3).map(|n| client.send(cmd(n)).unwrap().0).collect();
    let events = client.feed(b"%exit server exited\n");
    assert_eq!(
        events[0],
        ClientEvent::Notification(Notification::Exit {
            reason: Some("server exited".into())
        })
    );
    let lost: Vec<CommandId> = events
        .iter()
        .filter_map(|e| match e {
            ClientEvent::Lost { id, .. } => Some(*id),
            _ => None,
        })
        .collect();
    assert_eq!(lost, ids);
    assert_eq!(client.send(cmd(9)), Err(SendError::Closed));
    assert_eq!(client.pending(), 0);
}

#[test]
fn the_end_of_the_stream_gives_back_what_was_half_read() {
    let mut client = Client::new();
    let (a, _) = client.send(cmd(1)).unwrap();
    let (b, _) = client.send(cmd(2)).unwrap();
    assert!(client.feed(b"%begin 9 9 1\nhalf an answ").is_empty());
    let events = client.finish();
    match &events[0] {
        ClientEvent::Reply { id, reply, .. } => {
            assert_eq!(*id, Some(a));
            assert_eq!(reply.status, ReplyStatus::Incomplete);
            assert_eq!(reply.body_text(), "half an answ");
        }
        other => panic!("{other:?}"),
    }
    assert!(matches!(&events[1], ClientEvent::Lost { id, .. } if *id == b));
    assert!(client.is_closed());
}

#[test]
fn the_queue_of_waiting_commands_is_bounded() {
    let mut client = Client::new();
    for n in 0..MAX_PENDING {
        client.send(cmd(n)).unwrap();
    }
    assert_eq!(client.send(cmd(0)), Err(SendError::TooManyPending));
    // An answer makes room again.
    client.feed(b"%begin 1 1 1\n%end 1 1 1\n");
    assert!(client.send(cmd(0)).is_ok());
}

#[test]
fn stray_lines_are_passed_on() {
    let mut client = Client::new();
    let events = client.feed(b"echoed input\r\n");
    assert_eq!(events, vec![ClientEvent::Stray(b"echoed input".to_vec())]);
}
