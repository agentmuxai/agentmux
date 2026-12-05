//! Broken, partial, unknown and oversized input: the parser must name it, keep going, and never
//! panic or grow without bound.

use super::event::{Event, Notification, ReplyStatus};
use super::ids::{PaneId, SessionId, WindowId};
use super::parser::Parser;

fn run(parser: &mut Parser, bytes: &[u8]) -> Vec<Event> {
    let mut out = Vec::new();
    parser.feed(bytes, &mut out);
    out
}

fn parse(bytes: &[u8]) -> Vec<Event> {
    let mut parser = Parser::new();
    let mut out = run(&mut parser, bytes);
    parser.finish(&mut out);
    out
}

fn note(bytes: &[u8]) -> Notification {
    match parse(bytes).as_slice() {
        [Event::Notification(n)] => n.clone(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_line_arrives_in_two_halves() {
    let mut parser = Parser::new();
    assert!(run(&mut parser, b"%window-ad").is_empty());
    assert!(run(&mut parser, b"d @").is_empty());
    let events = run(&mut parser, b"4\n%sessions-changed\n");
    assert_eq!(
        events,
        vec![
            Event::Notification(Notification::WindowAdd {
                window: WindowId(4)
            }),
            Event::Notification(Notification::SessionsChanged),
        ]
    );
}

#[test]
fn a_last_line_without_its_newline_is_still_a_line() {
    assert_eq!(
        note(b"%window-add @9"),
        Notification::WindowAdd {
            window: WindowId(9)
        }
    );
    assert_eq!(parse(b"half"), vec![Event::Stray(b"half".to_vec())]);
    assert!(parse(b"").is_empty());
}

#[test]
fn the_stream_ending_inside_a_reply_says_so() {
    let events = parse(b"%begin 1 2 1\nline one\nline two");
    let [Event::Reply(r)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(r.status, ReplyStatus::Incomplete);
    assert_eq!(r.body_text(), "line one\nline two");
    assert_eq!((r.time, r.number, r.flags), (1, 2, 1));
}

#[test]
fn unknown_notifications_are_kept_whole() {
    assert_eq!(
        note(b"%future-thing a b  c"),
        Notification::Unknown {
            name: "future-thing".into(),
            rest: b"a b  c".to_vec()
        }
    );
    assert_eq!(
        note(b"%bare"),
        Notification::Unknown {
            name: "bare".into(),
            rest: Vec::new()
        }
    );
    // A guard with nothing to close is no notification this parser knows.
    assert!(matches!(note(b"%end 1 2 1"), Notification::Unknown { .. }));
    assert!(matches!(
        note(b"%begin x y z"),
        Notification::Unknown { .. }
    ));
}

#[test]
fn lines_that_do_not_fit_their_kind_are_malformed_not_dropped() {
    for line in [
        "%output nope data",
        "%output",
        "%extended-output %0 12 data without the colon",
        "%extended-output %0 soon : data",
        "%window-add 12",
        "%window-add",
        "%window-pane-changed @1",
        "%window-pane-changed @1 7",
        "%layout-change @1",
        "%session-changed fx",
        "%session-window-changed $0",
        "%subscription-changed only-a-name",
        "%subscription-changed n $0 @0 x %0 : v",
        "%pause %x",
        "%client-session-changed client-1 $1",
        "%pane-mode-changed 4",
    ] {
        match note(line.as_bytes()) {
            Notification::Malformed { line: l, .. } => assert_eq!(l, line.as_bytes()),
            other => panic!("{line}: {other:?}"),
        }
    }
}

#[test]
fn the_notifications_of_older_and_newer_tmux_read() {
    // tmux 2.x: no visible layout and no flags, and the session name alone.
    assert_eq!(
        note(b"%layout-change @2 b25d,80x24,0,0,0"),
        Notification::LayoutChange {
            window: WindowId(2),
            layout: "b25d,80x24,0,0,0".into(),
            visible_layout: None,
            flags: None
        }
    );
    assert_eq!(
        note(b"%session-renamed new name"),
        Notification::SessionRenamed {
            session: None,
            name: "new name".into()
        }
    );
    assert_eq!(
        note(b"%exit server exited"),
        Notification::Exit {
            reason: Some("server exited".into())
        }
    );
    assert_eq!(note(b"%exit"), Notification::Exit { reason: None });
    assert_eq!(
        note(b"%message hello there"),
        Notification::Message {
            text: "hello there".into()
        }
    );
    assert_eq!(
        note(b"%config-error /etc/tmux.conf:3: bad"),
        Notification::ConfigError {
            text: "/etc/tmux.conf:3: bad".into()
        }
    );
    assert_eq!(
        note(b"%paste-buffer-changed buffer0"),
        Notification::PasteBufferChanged {
            name: "buffer0".into()
        }
    );
    assert_eq!(
        note(b"%paste-buffer-deleted buffer0"),
        Notification::PasteBufferDeleted {
            name: "buffer0".into()
        }
    );
}

#[test]
fn names_keep_their_spaces_and_their_bytes() {
    assert_eq!(
        note(b"%window-renamed @1 my  window "),
        Notification::WindowRenamed {
            window: WindowId(1),
            name: "my  window ".into()
        }
    );
    assert_eq!(
        note(b"%window-renamed @1"),
        Notification::WindowRenamed {
            window: WindowId(1),
            name: String::new()
        }
    );
    assert_eq!(
        note(b"%unlinked-window-renamed @5 caf\xc3\xa9 \xff"),
        Notification::UnlinkedWindowRenamed {
            window: WindowId(5),
            name: "caf\u{e9} \u{fffd}".into()
        }
    );
    assert_eq!(
        note(b"%client-session-changed client-9 $3 a b c"),
        Notification::ClientSessionChanged {
            client: "client-9".into(),
            session: SessionId(3),
            name: "a b c".into()
        }
    );
}

#[test]
fn output_keeps_every_byte_after_the_first_space() {
    assert_eq!(
        note(b"%output %3  leading space"),
        Notification::Output {
            pane: PaneId(3),
            data: b" leading space".to_vec()
        }
    );
    assert_eq!(
        note(b"%output %3 "),
        Notification::Output {
            pane: PaneId(3),
            data: Vec::new()
        }
    );
    assert_eq!(
        note(b"%output %3"),
        Notification::Output {
            pane: PaneId(3),
            data: Vec::new()
        }
    );
    assert_eq!(
        note(b"%output %3 a\\134b\\\\c \xff\xfe"),
        Notification::Output {
            pane: PaneId(3),
            data: b"a\\b\\\\c \xff\xfe".to_vec()
        }
    );
    assert_eq!(
        note(b"%extended-output %2 150 : x\\033[0m :  y"),
        Notification::ExtendedOutput {
            pane: PaneId(2),
            age_ms: 150,
            data: b"x\x1b[0m :  y".to_vec()
        }
    );
    assert_eq!(
        note(b"%extended-output %2 0 :"),
        Notification::ExtendedOutput {
            pane: PaneId(2),
            age_ms: 0,
            data: Vec::new()
        }
    );
}

#[test]
fn a_guard_with_other_numbers_is_body_and_the_right_one_closes() {
    let events = parse(
        b"%begin 10 20 1\n%end 10 21 1\n%end 10 20 0\n%error 11 20 1\n%end 10 20 1 extra\n%end 10 20 1\nafter\n",
    );
    let [Event::Reply(r), Event::Stray(after)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(r.status, ReplyStatus::Ok);
    assert_eq!(r.lines().len(), 4);
    assert_eq!(r.lines()[0], b"%end 10 21 1");
    assert_eq!(after, b"after");
}

#[test]
fn the_closing_guard_may_follow_the_last_body_line_directly() {
    // tmux ends a `capture-pane -p` body without a line break when the pane's bottom row has
    // text, and writes the guard right after it.
    let events = parse(b"%begin 5 6 1\nfirst\nlast line%end 5 6 1\n%window-add @1\n");
    let [Event::Reply(r), Event::Notification(Notification::WindowAdd { .. })] = events.as_slice()
    else {
        panic!("{events:?}")
    };
    assert_eq!(r.status, ReplyStatus::Ok);
    assert_eq!(r.body_text(), "first\nlast line");
    let events = parse(b"%begin 5 6 1\noops%error 5 6 1\n");
    let [Event::Reply(r)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(
        (r.status, r.body_text().as_str()),
        (ReplyStatus::Error, "oops")
    );
    // Only this block's own numbers close it, whatever comes before them on the line.
    let events = parse(b"%begin 5 6 1\nx%end 5 7 1\ny%end 5 6 11\nz%end 5 6 1\n");
    let [Event::Reply(r)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(r.body_text(), "x%end 5 7 1\ny%end 5 6 11\nz");
}

#[test]
fn a_new_begin_inside_a_reply_is_body() {
    let events = parse(b"%begin 1 1 1\n%begin 2 2 1\n%end 1 1 1\n");
    let [Event::Reply(r)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(r.body_text(), "%begin 2 2 1");
}

#[test]
fn empty_lines_binary_noise_and_the_control_string_do_not_confuse_it() {
    assert_eq!(parse(b"\n"), vec![Event::Stray(Vec::new())]);
    assert_eq!(parse(b"\x1bP1000p\n"), vec![Event::Stray(Vec::new())]);
    assert_eq!(parse(b"\x1b\\\n"), Vec::new());
    let noise: Vec<u8> = (0..=255u8).chain(0..=255u8).collect();
    let events = parse(&noise);
    assert!(!events.is_empty());
    let with_percent = [b"%".as_slice(), &noise, b"\n"].concat();
    parse(&with_percent);
    for line in ["%", "% ", "%%", "% output", "%output  ", "%-"] {
        parse(line.as_bytes());
    }
}

#[test]
fn a_carriage_return_ends_only_a_line_that_ends_there() {
    assert_eq!(parse(b"a\rb\r\n"), vec![Event::Stray(b"a\rb".to_vec())]);
    let events = parse(b"%begin 1 1 1\r\nx\r\n%end 1 1 1\r\n");
    let [Event::Reply(r)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(r.body, b"x");
}

#[test]
fn a_line_over_the_limit_is_cut_and_the_next_line_is_fine() {
    let mut parser = Parser::with_limits(64, 1024);
    let long = [
        b"%output %0 ".as_slice(),
        &[b'x'; 500],
        b"\n%window-add @1\n",
    ]
    .concat();
    let events = run(&mut parser, &long);
    let [Event::Notification(Notification::LineTooLong { len, start }), next] = events.as_slice()
    else {
        panic!("{events:?}")
    };
    assert_eq!(*len, 11 + 500);
    assert_eq!(start.len(), 64);
    assert!(start.starts_with(b"%output %0 xxx"));
    assert_eq!(
        next,
        &Event::Notification(Notification::WindowAdd {
            window: WindowId(1)
        })
    );
}

#[test]
fn a_long_line_in_pieces_is_cut_the_same() {
    let long = [
        b"%output %0 ".as_slice(),
        &vec![b'y'; 5000],
        b"\n%sessions-changed\n",
    ]
    .concat();
    let whole = {
        let mut parser = Parser::with_limits(100, 1000);
        run(&mut parser, &long)
    };
    for piece in [1, 9, 99, 101, 4096] {
        let mut parser = Parser::with_limits(100, 1000);
        let mut events = Vec::new();
        for chunk in long.chunks(piece) {
            parser.feed(chunk, &mut events);
        }
        assert_eq!(events, whole, "pieces of {piece}");
    }
    assert!(matches!(
        whole[0],
        Event::Notification(Notification::LineTooLong { len: 5011, .. })
    ));
}

#[test]
fn a_five_megabyte_line_is_cut_at_the_default_limit() {
    let mut parser = Parser::new();
    let mut events = Vec::new();
    let chunk = vec![b'z'; 1 << 20];
    parser.feed(b"%output %0 ", &mut events);
    for _ in 0..5 {
        parser.feed(&chunk, &mut events);
    }
    parser.feed(b"\n%window-close @2\n", &mut events);
    let [Event::Notification(Notification::LineTooLong { len, .. }), after] = events.as_slice()
    else {
        panic!("{}", events.len())
    };
    assert_eq!(*len, 11 + 5 * (1 << 20));
    assert_eq!(
        after,
        &Event::Notification(Notification::WindowClose {
            window: WindowId(2)
        })
    );
}

#[test]
fn a_reply_body_over_the_limit_is_cut_and_says_so() {
    let mut parser = Parser::with_limits(1024, 100);
    let mut input = b"%begin 1 1 1\n".to_vec();
    for i in 0..50 {
        input.extend_from_slice(format!("line number {i}\n").as_bytes());
    }
    input.extend_from_slice(b"%end 1 1 1\n%sessions-changed\n");
    let events = run(&mut parser, &input);
    let [Event::Reply(r), Event::Notification(Notification::SessionsChanged)] = events.as_slice()
    else {
        panic!("{events:?}")
    };
    assert!(r.truncated);
    assert!(r.body.len() <= 100);
    assert!(r.body_text().starts_with("line number 0\nline number 1"));
    assert_eq!(r.status, ReplyStatus::Ok);
}

#[test]
fn a_body_line_over_the_line_limit_marks_the_reply_cut() {
    let mut parser = Parser::with_limits(16, 1000);
    let events = run(
        &mut parser,
        b"%begin 1 1 1\nshort\nthis line is longer than sixteen\n%end 1 1 1\n",
    );
    let [Event::Reply(r)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert!(r.truncated);
    assert_eq!(r.lines()[0], b"short");
    assert_eq!(r.lines()[1].len(), 16);
}

/// A reply whose last body line is over the limit and has its closing guard right after it,
/// then a whole reply and a notification.
fn oversized_last_line_then_more(guard: &str, eol: &str) -> Vec<u8> {
    let mut input = format!("%begin 1 1 1{eol}early{eol}").into_bytes();
    input.extend_from_slice(&[b'y'; 40]);
    input.extend_from_slice(format!("{guard}{eol}").as_bytes());
    input.extend_from_slice(
        format!("%begin 2 2 1{eol}ok{eol}%end 2 2 1{eol}%window-add @1{eol}").as_bytes(),
    );
    input
}

#[test]
fn a_guard_after_an_oversized_last_line_still_closes_the_reply() {
    let input = oversized_last_line_then_more("%end 1 1 1", "\n");
    for piece in [input.len(), 1, 3, 7, 33, 64] {
        let mut parser = Parser::with_limits(32, 1024);
        let mut events = Vec::new();
        for chunk in input.chunks(piece) {
            parser.feed(chunk, &mut events);
        }
        parser.finish(&mut events);
        let [Event::Reply(first), Event::Reply(second), Event::Notification(Notification::WindowAdd { .. })] =
            events.as_slice()
        else {
            panic!("pieces of {piece}: {events:?}")
        };
        assert_eq!(first.status, ReplyStatus::Ok, "pieces of {piece}");
        assert!(first.truncated);
        assert!(first.body_text().starts_with("early\nyyyy"));
        assert_eq!(second.body_text(), "ok");
        assert!(!second.truncated);
    }
}

#[test]
fn an_oversized_last_line_closes_on_error_and_with_a_carriage_return() {
    let mut parser = Parser::with_limits(32, 1024);
    let events = run(
        &mut parser,
        &oversized_last_line_then_more("%error 1 1 1", "\r\n"),
    );
    let [Event::Reply(first), Event::Reply(second), _] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert_eq!(first.status, ReplyStatus::Error);
    assert!(first.truncated);
    assert_eq!(second.body_text(), "ok");
}

#[test]
fn an_oversized_line_ending_in_another_blocks_numbers_does_not_close() {
    let mut parser = Parser::with_limits(32, 1024);
    let mut input = b"%begin 1 1 1\n".to_vec();
    input.extend_from_slice(&[b'y'; 40]);
    input.extend_from_slice(b"%end 9 9 9\nstill body\n%end 1 1 1\n");
    let events = run(&mut parser, &input);
    let [Event::Reply(r)] = events.as_slice() else {
        panic!("{events:?}")
    };
    assert!(r.truncated);
    assert!(r.body_text().ends_with("\nstill body"));
}

#[test]
fn many_small_replies_do_not_pile_up_state() {
    let mut parser = Parser::new();
    let mut out = Vec::new();
    for i in 0..10_000u32 {
        parser.feed(
            format!("%begin 1 {i} 1\nx\n%end 1 {i} 1\n").as_bytes(),
            &mut out,
        );
        out.clear();
    }
    assert!(!parser.in_reply());
}
