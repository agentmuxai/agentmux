//! The parser against sessions recorded from tmux 3.3a (fixtures/), and against the damaged and
//! oversized input a server or a transport can produce.

use super::escape::{escape_output, unescape_output};
use super::event::{Event, Notification, Reply, ReplyStatus};
use super::ids::{PaneId, SessionId, WindowId};
use super::parser::Parser;

const BASIC: &[u8] = include_bytes!("fixtures/basic-C.raw");
const BASIC_CC: &[u8] = include_bytes!("fixtures/basic-CC.raw");
const OUTPUT: &[u8] = include_bytes!("fixtures/output-C.raw");
const NOTIFICATIONS: &[u8] = include_bytes!("fixtures/notifications-C.raw");
const LOOKALIKE: &[u8] = include_bytes!("fixtures/lookalike-body-C.raw");
const PAUSE_SUBSCRIBE: &[u8] = include_bytes!("fixtures/pause-subscribe-C.raw");
const TWO_CLIENTS: &[u8] = include_bytes!("fixtures/two-clients-C.raw");
const EXIT_KILL_SERVER: &[u8] = include_bytes!("fixtures/exit-kill-server.raw");
const EXIT_KILL_SESSION: &[u8] = include_bytes!("fixtures/exit-kill-session.raw");
const CONFIG_ERROR: &[u8] = include_bytes!("fixtures/config-error-C.raw");
const BUILDERS: &[u8] = include_bytes!("fixtures/builders-C.raw");
const LEADING_DASH: &[u8] = include_bytes!("fixtures/leading-dash-C.raw");

const ALL: &[(&str, &[u8])] = &[
    ("basic-C", BASIC),
    ("basic-CC", BASIC_CC),
    ("output-C", OUTPUT),
    ("notifications-C", NOTIFICATIONS),
    ("lookalike-body-C", LOOKALIKE),
    ("pause-subscribe-C", PAUSE_SUBSCRIBE),
    ("two-clients-C", TWO_CLIENTS),
    ("exit-kill-server", EXIT_KILL_SERVER),
    ("exit-kill-session", EXIT_KILL_SESSION),
    ("config-error-C", CONFIG_ERROR),
    ("builders-C", BUILDERS),
    ("leading-dash-C", LEADING_DASH),
];

/// Everything in `bytes`, fed in pieces of `piece` bytes, then the end of the stream.
fn parse_in_pieces(bytes: &[u8], piece: usize) -> Vec<Event> {
    let mut parser = Parser::new();
    let mut out = Vec::new();
    for chunk in bytes.chunks(piece) {
        parser.feed(chunk, &mut out);
    }
    parser.finish(&mut out);
    out
}

fn parse(bytes: &[u8]) -> Vec<Event> {
    parse_in_pieces(bytes, bytes.len().max(1))
}

fn notifications(events: &[Event]) -> Vec<&Notification> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Notification(n) => Some(n),
            _ => None,
        })
        .collect()
}

fn replies(events: &[Event]) -> Vec<&Reply> {
    events
        .iter()
        .filter_map(|e| match e {
            Event::Reply(r) => Some(r),
            _ => None,
        })
        .collect()
}

fn output_of(events: &[Event], pane: u32) -> Vec<u8> {
    let mut out = Vec::new();
    for n in notifications(events) {
        if let Notification::Output { pane: p, data } = n {
            if p.0 == pane {
                out.extend_from_slice(data);
            }
        }
    }
    out
}

#[test]
fn every_fixture_reads_the_same_whatever_the_pieces() {
    for (name, bytes) in ALL {
        let whole = parse(bytes);
        for piece in [1, 2, 3, 7, 64, 1000] {
            assert_eq!(
                parse_in_pieces(bytes, piece),
                whole,
                "{name} in pieces of {piece}"
            );
        }
    }
}

#[test]
fn every_fixture_reads_clean() {
    for (name, bytes) in ALL {
        for event in parse(bytes) {
            match event {
                Event::Notification(Notification::Unknown { name: n, .. }) => {
                    panic!("{name}: unknown notification %{n}")
                }
                Event::Notification(Notification::Malformed { line, reason }) => {
                    panic!("{name}: {reason}: {}", String::from_utf8_lossy(&line))
                }
                Event::Notification(Notification::LineTooLong { .. }) => {
                    panic!("{name}: a line over the limit")
                }
                Event::Reply(r) => assert_ne!(r.status, ReplyStatus::Incomplete, "{name}"),
                _ => {}
            }
        }
    }
}

#[test]
fn basic_session_attach_and_list_windows() {
    let events = parse(BASIC);
    let replies = replies(&events);
    // The reply tmux gives itself on attach: not a client command, empty.
    assert_eq!(replies[0].flags, 0);
    assert!(!replies[0].is_client_command());
    assert_eq!(replies[0].status, ReplyStatus::Ok);
    assert!(replies[0].body.is_empty() && replies[0].lines().is_empty());
    let n = notifications(&events);
    assert_eq!(
        n[0],
        &Notification::WindowAdd {
            window: WindowId(0)
        }
    );
    assert_eq!(n[1], &Notification::SessionsChanged);
    assert_eq!(
        n[2],
        &Notification::SessionChanged {
            session: SessionId(0),
            name: "fx".into()
        }
    );
    // The answer to `list-windows`, flags 1, time and number as the guard said.
    let list = replies[1];
    assert!(list.is_client_command());
    assert_eq!((list.time, list.number, list.flags), (1796491962, 265, 1));
    assert_eq!(
        list.body_text(),
        "0: bash* (1 panes) [80x24] [layout b25d,80x24,0,0,0] @0 (active)"
    );
}

#[test]
fn basic_session_unescapes_pane_output_to_bytes() {
    let events = parse(BASIC);
    let out = output_of(&events, 0);
    let text = String::from_utf8_lossy(&out).into_owned();
    assert!(
        text.contains("echo hello\r\n\u{1b}[?2004l\rhello\r\n"),
        "{text:?}"
    );
    // The shell printed `café \001 \ end`: the é is two raw bytes, the ^A one escaped byte, the
    // backslash an escaped one too.
    let wanted = "caf\u{e9} \u{1} \\ end\r\n";
    assert!(text.contains(wanted), "{text:?}");
    assert!(out.windows(2).any(|w| w == [0xc3, 0xa9]));
}

#[test]
fn basic_session_error_reply_and_exit() {
    let events = parse(BASIC);
    let all = replies(&events);
    let errors: Vec<&&Reply> = all
        .iter()
        .filter(|r| r.status == ReplyStatus::Error)
        .collect();
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0].body_text(),
        "parse error: unknown command: no-such-command"
    );
    assert_eq!(
        notifications(&events).last(),
        Some(&&Notification::Exit { reason: None })
    );
}

#[test]
fn basic_session_layout_changes() {
    let events = parse(BASIC);
    let layouts: Vec<_> = notifications(&events)
        .into_iter()
        .filter_map(|n| match n {
            Notification::LayoutChange {
                window,
                layout,
                visible_layout,
                flags,
            } => Some((
                *window,
                layout.clone(),
                visible_layout.clone(),
                flags.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(layouts.len(), 4);
    let split = "020a,80x24,0,0{40x24,0,0,1,39x24,41,0,2}".to_string();
    assert_eq!(
        layouts[0],
        (WindowId(1), split.clone(), Some(split), Some("*".into()))
    );
    assert_eq!(layouts[2].0, WindowId(0));
    assert_eq!(layouts[2].1, "a87d,100x30,0,0,0");
    assert_eq!(layouts[2].3.as_deref(), Some("-"));
}

#[test]
fn control_control_stream_loses_its_wrapper_and_carriage_returns() {
    let events = parse(BASIC_CC);
    // The terminal echoed the first command before tmux took the terminal over: a stray line.
    assert_eq!(events[0], Event::Stray(b"list-windows".to_vec()));
    // `ESC P 1000 p` was glued to the first `%begin`, which still opened a reply.
    assert_eq!(replies(&events)[0].flags, 0);
    // `ESC \` after `%exit` makes no event and no stray line.
    assert_eq!(
        events.last(),
        Some(&Event::Notification(Notification::Exit { reason: None }))
    );
    assert!(!events
        .iter()
        .any(|e| matches!(e, Event::Stray(l) if l.contains(&0x1b))));
    // No `\r` survived into a body or a name.
    for r in replies(&events) {
        assert!(!r.body.contains(&b'\r'));
    }
    let text = replies(&events)[1].body_text();
    assert_eq!(
        text,
        "0: bash* (1 panes) [80x24] [layout b25d,80x24,0,0,0] @0 (active)"
    );
}

#[test]
fn heavy_output_arrives_whole() {
    let events = parse(OUTPUT);
    let out = output_of(&events, 0);
    let text = String::from_utf8_lossy(&out).into_owned();
    // `seq 1 60` printed through a pane, a line at a time.
    let lines: Vec<&str> = text
        .split("\r\n")
        .map(|l| l.rsplit('\r').next().unwrap_or(l))
        .collect();
    for i in [1, 30, 60] {
        assert!(lines.contains(&i.to_string().as_str()), "{i}");
    }
    // 30000 `x` in a row, which tmux sent as many `%output` lines and so did not cap.
    let longest = out
        .split(|b| *b != b'x')
        .map(<[u8]>::len)
        .max()
        .unwrap_or(0);
    assert_eq!(longest, 30000);
    let output_lines = notifications(&events)
        .iter()
        .filter(|n| matches!(n, Notification::Output { .. }))
        .count();
    assert!(output_lines > 20);
    // NUL, ^A, 0x1f, DEL, and the raw bytes 0x80 and 0xff, which tmux does not escape.
    assert!(out
        .windows(6)
        .any(|w| w == [0x00, 0x01, 0x1f, 0x7f, 0x80, 0xff]));
    assert!(replies(&events).iter().all(|r| r.status == ReplyStatus::Ok));
}

#[test]
fn notifications_fixture_has_each_kind() {
    let events = parse(NOTIFICATIONS);
    let n = notifications(&events);
    let has = |f: &dyn Fn(&Notification) -> bool| n.iter().any(|x| f(x));
    assert!(has(
        &|x| matches!(x, Notification::PaneModeChanged { pane } if pane.0 == 0)
    ));
    assert!(has(
        &|x| matches!(x, Notification::UnlinkedWindowAdd { window } if window.0 == 1)
    ));
    assert!(has(
        &|x| matches!(x, Notification::UnlinkedWindowClose { window } if window.0 == 1)
    ));
    assert!(has(
        &|x| matches!(x, Notification::SessionChanged { name, .. } if name == "other")
    ));
    assert!(has(&|x| matches!(x,
        Notification::SessionRenamed { session: Some(s), name } if s.0 == 0 && name == "fx2")));
    assert!(has(
        &|x| matches!(x, Notification::WindowClose { window } if window.0 == 2)
    ));
    assert!(has(&|x| matches!(
        x,
        Notification::SessionWindowChanged { .. }
    )));
    // Pause mode turns `%output` into `%extended-output`, with the age and the same escaping.
    let extended: Vec<_> = n
        .iter()
        .filter_map(|x| match x {
            Notification::ExtendedOutput { pane, age_ms, data } => Some((*pane, *age_ms, data)),
            _ => None,
        })
        .collect();
    assert!(extended.len() > 10);
    assert!(extended.iter().all(|(p, _, _)| *p == PaneId(0)));
    let mut all = Vec::new();
    extended
        .iter()
        .for_each(|(_, _, d)| all.extend_from_slice(d));
    assert!(String::from_utf8_lossy(&all).contains("2999\r\n3000\r\n"));
    // `refresh-client -A %0:continue`, unquoted, is a syntax error, and said so as one.
    assert!(replies(&events)
        .iter()
        .any(|r| r.status == ReplyStatus::Error && r.body_text() == "parse error: syntax error"));
}

#[test]
fn a_reply_body_that_looks_like_protocol_stays_body() {
    let events = parse(LOOKALIKE);
    let capture = replies(&events)
        .into_iter()
        .find(|r| r.number == 266)
        .expect("capture-pane");
    let lines: Vec<String> = capture
        .lines()
        .iter()
        .map(|l| String::from_utf8_lossy(l).into_owned())
        .collect();
    assert!(lines.contains(&"%output-fake".to_string()), "{lines:?}");
    assert!(lines.contains(&"%end-fake 1 2 3".to_string()));
    assert!(lines.contains(&"%exit".to_string()));
    // Only the real `%exit` at the end of the stream is an exit.
    let exits = notifications(&events)
        .into_iter()
        .filter(|n| matches!(n, Notification::Exit { .. }))
        .count();
    assert_eq!(exits, 1);
}

#[test]
fn subscriptions_and_pause_notices() {
    let events = parse(PAUSE_SUBSCRIBE);
    let subs: Vec<_> = notifications(&events)
        .into_iter()
        .filter_map(|n| match n {
            Notification::SubscriptionChanged {
                name,
                session,
                window,
                window_index,
                pane,
                value,
            } => Some((
                name.clone(),
                *session,
                *window,
                *window_index,
                *pane,
                value.clone(),
            )),
            _ => None,
        })
        .collect();
    assert_eq!(subs.len(), 2);
    let first = (
        "sub1".to_string(),
        Some(SessionId(0)),
        Some(WindowId(0)),
        Some(0),
        Some(PaneId(0)),
        "80".to_string(),
    );
    assert_eq!(subs[0], first);
    // A window subscription has no pane: tmux prints `-`.
    assert_eq!(
        (subs[1].0.as_str(), subs[1].4, subs[1].5.as_str()),
        ("sub2", None, "bash")
    );
    // tmux wrote `%pause %0` and `%continue %0` while the commands' replies were open, so they
    // are the replies' text: inside a block every line is body.
    let bodies: Vec<String> = replies(&events).iter().map(|r| r.body_text()).collect();
    assert!(bodies.contains(&"%pause %0".to_string()));
    assert!(bodies.contains(&"%continue %0".to_string()));
}

#[test]
fn other_clients_and_the_end_of_the_session() {
    let events = parse(TWO_CLIENTS);
    let n = notifications(&events);
    assert!(n.contains(&&Notification::ClientSessionChanged {
        client: "client-198".into(),
        session: SessionId(1),
        name: "second".into(),
    }));
    assert!(n.contains(&&Notification::ClientDetached {
        client: "client-198".into()
    }));
    let list = replies(&events)
        .into_iter()
        .find(|r| r.number == 269)
        .expect("list-clients");
    assert!(list.body_text().contains("control-mode"));
    for bytes in [EXIT_KILL_SERVER, EXIT_KILL_SESSION, CONFIG_ERROR] {
        let events = parse(bytes);
        assert_eq!(
            notifications(&events).last(),
            Some(&&Notification::Exit { reason: None })
        );
    }
}

#[test]
fn every_byte_value_survives_the_escaping() {
    let all: Vec<u8> = (0..=255u8).collect();
    let wire = escape_output(&all);
    assert!(wire.iter().all(|b| *b != b'\n' && *b != b'\r' && *b != 0));
    assert_eq!(unescape_output(&wire), all);
    let line = [b"%output %7 ".as_slice(), &wire, b"\n"].concat();
    let events = parse(&line);
    assert_eq!(
        events,
        vec![Event::Notification(Notification::Output {
            pane: PaneId(7),
            data: all
        })]
    );
}

#[test]
fn damaged_escapes_are_kept_as_text() {
    assert_eq!(unescape_output(b"a\\"), b"a\\");
    assert_eq!(unescape_output(b"\\0"), b"\\0");
    assert_eq!(unescape_output(b"\\09x"), b"\\09x");
    assert_eq!(unescape_output(b"\\400"), b"\\400");
    // A doubled backslash is not tmux's form; the first stays, the second begins `\134`.
    assert_eq!(unescape_output(b"\\\\134"), b"\\\\");
    assert_eq!(unescape_output(b"\\134"), b"\\");
    assert_eq!(unescape_output(b"\\033[0m"), b"\x1b[0m");
}
