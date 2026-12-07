//! The parser against sessions recorded from tmux 3.5a (`fixtures/v3.5a-*-CC.raw`, made by
//! `fixtures/record-5.py`; the lines sent are in the `.in` files beside them). The 3.3a recordings
//! are read by `parser_tests.rs`; these show what changed in two releases and that nothing the
//! client relies on did. A pty recorded these, so every line ends in a carriage return.

use super::event::{Event, Notification, Reply, ReplyStatus};
use super::ids::{PaneId, SessionId, WindowId};
use super::layout::Layout;
use super::parser::Parser;

const ATTACH_DETACH: &[u8] = include_bytes!("fixtures/v3.5a-attach-detach-CC.raw");
const WINDOWS: &[u8] = include_bytes!("fixtures/v3.5a-windows-CC.raw");
const PANES: &[u8] = include_bytes!("fixtures/v3.5a-panes-CC.raw");
const OUTPUT: &[u8] = include_bytes!("fixtures/v3.5a-output-CC.raw");
const ERRORS: &[u8] = include_bytes!("fixtures/v3.5a-errors-CC.raw");
const SESSIONS: &[u8] = include_bytes!("fixtures/v3.5a-sessions-CC.raw");
const EXIT: &[u8] = include_bytes!("fixtures/v3.5a-exit-CC.raw");
const KILL_SERVER: &[u8] = include_bytes!("fixtures/v3.5a-kill-server-CC.raw");
const SIZE_SMALL: &[u8] = include_bytes!("fixtures/v3.5a-size-small-CC.raw");
const SIZE_WIDE: &[u8] = include_bytes!("fixtures/v3.5a-size-wide-CC.raw");
const KEYS: &[u8] = include_bytes!("fixtures/v3.5a-keys-CC.raw");
const FLOW: &[u8] = include_bytes!("fixtures/v3.5a-flow-CC.raw");
const SUBSCRIBE: &[u8] = include_bytes!("fixtures/v3.5a-subscribe-CC.raw");

const ALL: &[(&str, &[u8])] = &[
    ("attach-detach", ATTACH_DETACH),
    ("windows", WINDOWS),
    ("panes", PANES),
    ("output", OUTPUT),
    ("errors", ERRORS),
    ("sessions", SESSIONS),
    ("exit", EXIT),
    ("kill-server", KILL_SERVER),
    ("size-small", SIZE_SMALL),
    ("size-wide", SIZE_WIDE),
    ("keys", KEYS),
    ("flow", FLOW),
    ("subscribe", SUBSCRIBE),
];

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

fn text(r: &Reply) -> String {
    String::from_utf8_lossy(&r.body).replace('\r', "")
}

fn has(events: &[Event], want: &Notification) -> bool {
    notifications(events).contains(&want)
}

#[test]
fn every_recording_reads_the_same_whatever_the_pieces() {
    for (name, bytes) in ALL {
        let whole = parse(bytes);
        for piece in [1, 3, 7, 64, 1000] {
            assert_eq!(
                parse_in_pieces(bytes, piece),
                whole,
                "{name} in pieces of {piece}"
            );
        }
    }
}

#[test]
fn every_recording_reads_clean_and_ends_in_exit() {
    for (name, bytes) in ALL {
        let events = parse(bytes);
        for e in &events {
            match e {
                Event::Notification(Notification::Unknown { name: n, .. }) => {
                    panic!("{name}: unknown notification %{n}")
                }
                Event::Notification(Notification::Malformed { line, reason }) => {
                    panic!("{name}: {reason}: {}", String::from_utf8_lossy(line))
                }
                Event::Notification(Notification::LineTooLong { .. }) => {
                    panic!("{name}: a line over the limit")
                }
                Event::Reply(r) => assert_ne!(r.status, ReplyStatus::Incomplete, "{name}"),
                // Only after the exit, and only the terminal echoing what was typed.
                Event::Stray(_) => assert_eq!(*name, "errors"),
                _ => {}
            }
        }
        let n = notifications(&events);
        assert_eq!(
            n.iter()
                .filter(|n| matches!(n, Notification::Exit { .. }))
                .count(),
            1,
            "{name}: one exit"
        );
        let last_exit = events
            .iter()
            .rposition(|e| matches!(e, Event::Notification(Notification::Exit { .. })))
            .unwrap();
        assert!(
            events[last_exit..].iter().all(|e| matches!(
                e,
                Event::Notification(Notification::Exit { .. }) | Event::Stray(_)
            )),
            "{name}: nothing but echo after the exit"
        );
    }
}

#[test]
fn replies_are_numbered_in_order_and_ours_are_marked_so() {
    for (name, bytes) in ALL {
        let events = parse(bytes);
        let rs = replies(&events);
        // The first is tmux's own answer to the attach, which is not a client command.
        assert!(!rs[0].is_client_command(), "{name}");
        assert!(rs[1..].iter().all(|r| r.is_client_command()), "{name}");
        assert!(rs.windows(2).all(|w| w[0].number < w[1].number), "{name}");
    }
}

#[test]
fn every_layout_in_the_recordings_reads_and_checks() {
    let mut seen = 0;
    for (name, bytes) in ALL {
        for e in parse(bytes) {
            if let Event::Notification(Notification::LayoutChange {
                layout,
                visible_layout,
                flags,
                ..
            }) = e
            {
                for l in std::iter::once(&layout).chain(visible_layout.as_ref()) {
                    let parsed = Layout::parse(l).unwrap_or_else(|e| panic!("{name}: {l}: {e:?}"));
                    assert!(!parsed.pane_ids().is_empty(), "{name}: {l}");
                    seen += 1;
                }
                // 3.5a always sends the visible layout and the flags (2.x did not).
                assert!(flags.is_some(), "{name}");
            }
        }
    }
    assert!(seen >= 12, "{seen}");
}

#[test]
fn a_split_and_a_resize_in_panes() {
    let events = parse(PANES);
    let layouts: Vec<String> = notifications(&events)
        .into_iter()
        .filter_map(|n| match n {
            Notification::LayoutChange { layout, .. } => Some(layout.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(layouts.len(), 6);
    let first = Layout::parse(&layouts[0]).unwrap();
    assert_eq!(first.pane_ids(), vec![PaneId(0), PaneId(1)]);
    let second = Layout::parse(&layouts[1]).unwrap();
    assert_eq!(second.pane_ids(), vec![PaneId(0), PaneId(1), PaneId(2)]);
    // refresh-client -C 100x30 and then 120,40 are both followed by a layout of that size.
    assert!(layouts[3].contains(",100x30,"), "{}", layouts[3]);
    assert!(layouts[4].contains(",120x40,"), "{}", layouts[4]);
    // kill-pane leaves two panes.
    let last = Layout::parse(layouts.last().unwrap()).unwrap();
    assert_eq!(last.pane_ids(), vec![PaneId(0), PaneId(1)]);
}

#[test]
fn the_size_of_the_terminal_the_session_started_in_shows_in_its_layout() {
    for (bytes, size) in [(SIZE_SMALL, "30x10"), (SIZE_WIDE, "200x50")] {
        let events = parse(bytes);
        let listed = text(replies(&events)[1]);
        assert!(listed.contains(&format!(",{size},")), "{listed}");
        let changed = notifications(&events)
            .into_iter()
            .find_map(|n| match n {
                Notification::LayoutChange { layout, .. } => Some(layout.clone()),
                _ => None,
            })
            .unwrap();
        assert!(changed.contains(&format!(",{size},")), "{changed}");
    }
}

#[test]
fn windows_come_and_go_with_their_notifications() {
    let events = parse(WINDOWS);
    assert!(has(
        &events,
        &Notification::WindowAdd {
            window: WindowId(1)
        }
    ));
    assert!(has(
        &events,
        &Notification::WindowRenamed {
            window: WindowId(1),
            name: "renamed".into()
        }
    ));
    assert!(has(
        &events,
        &Notification::SessionWindowChanged {
            session: SessionId(0),
            window: WindowId(0)
        }
    ));
    // A window that is killed while another one is current is reported as unlinked, not closed.
    assert!(has(
        &events,
        &Notification::UnlinkedWindowClose {
            window: WindowId(1)
        }
    ));
    let rs = replies(&events);
    let formatted = rs
        .iter()
        .map(|r| text(r))
        .find(|t| t.contains("@1 1 renamed"))
        .unwrap();
    assert_eq!(formatted.lines().count(), 2, "{formatted}");
}

#[test]
fn sessions_in_3_5a_name_the_session_when_it_is_renamed() {
    let events = parse(SESSIONS);
    assert!(has(
        &events,
        &Notification::SessionRenamed {
            session: Some(SessionId(0)),
            name: "renamed".into()
        }
    ));
    assert!(has(
        &events,
        &Notification::SessionChanged {
            session: SessionId(1),
            name: "other".into()
        }
    ));
    // copy-mode in and out of the pane, and the name tmux gives the window meanwhile.
    let modes = notifications(&events)
        .into_iter()
        .filter(|n| matches!(n, Notification::PaneModeChanged { .. }))
        .count();
    assert_eq!(modes, 2);
    assert!(has(
        &events,
        &Notification::WindowRenamed {
            window: WindowId(0),
            name: "[tmux]".into()
        }
    ));
    let listing = replies(&events)
        .iter()
        .map(|r| text(r))
        .find(|t| t.contains("$1 other"))
        .unwrap();
    assert_eq!(
        listing.lines().collect::<Vec<_>>(),
        ["$1 other", "$0 renamed"]
    );
}

#[test]
fn errors_come_as_error_replies_and_an_empty_line_ends_the_session() {
    let events = parse(ERRORS);
    let rs = replies(&events);
    let errors: Vec<String> = rs
        .iter()
        .filter(|r| r.status == ReplyStatus::Error)
        .map(|r| text(r))
        .collect();
    assert_eq!(
        errors,
        [
            "parse error: unknown command: no-such-command",
            "can't find window: 9",
            "can't find pane: %9"
        ]
    );
    // The empty line that was sent next detached the client, so the two lines after it were
    // never read by tmux: the terminal echoed them, and they are all that follows the exit.
    let after: Vec<u8> = events
        .iter()
        .skip_while(|e| !matches!(e, Event::Notification(Notification::Exit { .. })))
        .filter_map(|e| match e {
            Event::Stray(b) => Some(b.clone()),
            _ => None,
        })
        .flatten()
        .collect();
    let after = String::from_utf8_lossy(&after).to_string();
    assert!(
        after.contains("list-windows") && after.contains("detach-client"),
        "{after}"
    );
}

#[test]
fn exit_and_kill_server_end_the_stream_with_an_exit() {
    for (name, bytes) in [
        ("exit", EXIT),
        ("kill-server", KILL_SERVER),
        ("attach-detach", ATTACH_DETACH),
    ] {
        let events = parse(bytes);
        let n = notifications(&events);
        assert_eq!(
            n.last(),
            Some(&&Notification::Exit { reason: None }),
            "{name}"
        );
    }
}

#[test]
fn output_arrives_whole_whatever_it_holds() {
    let events = parse(OUTPUT);
    let mut data = Vec::new();
    for n in notifications(&events) {
        if let Notification::Output { pane, data: d } = n {
            assert_eq!(*pane, PaneId(0));
            data.extend_from_slice(d);
        }
    }
    let shown = String::from_utf8_lossy(&data).to_string();
    // Text, colour, UTF-8, control bytes and a long line, as the shell echoed them.
    assert!(shown.contains("plain\r\n"), "{shown}");
    assert!(shown.contains("\u{1b}[31mred\u{1b}[0m back"), "{shown}");
    assert!(shown.contains("café € 😀"), "{shown}");
    assert!(
        data.windows(8).any(|w| w == b"\x01 ctrl\r\n"),
        "a control byte as the shell printed it"
    );
    assert!(shown.contains(&"x".repeat(3000)), "3000 x in a row");
    // capture-pane -p and -p -e, both sent before the long line scrolled the screen: the
    // second one carries the colour the first one leaves out.
    let rs = replies(&events);
    let captures: Vec<String> = rs
        .iter()
        .map(|r| text(r))
        .filter(|t| t.contains("café"))
        .collect();
    assert_eq!(captures.len(), 2, "{captures:?}");
    assert!(!captures[0].contains('\u{1b}'), "{:?}", captures[0]);
    assert!(captures[1].contains("\u{1b}[31mred"), "{:?}", captures[1]);
}

#[test]
fn keys_sent_as_hex_reach_the_shell() {
    let events = parse(KEYS);
    let mut data = Vec::new();
    for n in notifications(&events) {
        if let Notification::Output { data: d, .. } = n {
            data.extend_from_slice(d);
        }
    }
    let shown = String::from_utf8_lossy(&data).to_string();
    assert!(shown.contains("echo hi\r\nhi\r\n"), "{shown}");
}

#[test]
fn with_pause_after_set_output_comes_as_extended_output_and_pause_lines_land_in_replies() {
    let events = parse(FLOW);
    // With pause-after set, output comes as %extended-output (with its age), never as %output
    // again; the only %output is the prompt printed before it was set.
    let mut data = Vec::new();
    let mut output_after = false;
    for n in notifications(&events) {
        match n {
            Notification::Output { .. } if !data.is_empty() => output_after = true,
            Notification::ExtendedOutput { pane, data: d, .. } => {
                assert_eq!(*pane, PaneId(0));
                data.extend_from_slice(d);
            }
            _ => {}
        }
    }
    assert!(!output_after);
    let shown = String::from_utf8_lossy(&data).to_string();
    assert!(shown.contains("line 0\r\nline 1\r\n"), "the start");
    assert!(shown.contains("line 1499\r\n"), "the end");
    // `refresh-client -A %0:pause` and `:continue` are answered with the %pause and %continue
    // line INSIDE the reply block of the command that caused it, so they are in the reply's
    // body, not notifications. (tmux 3.5a wrote them there; nothing paused the pane by itself
    // in this recording.) A client that waits for a Pause notification after asking for one
    // would wait for ever.
    assert!(!notifications(&events).iter().any(|n| matches!(
        n,
        Notification::Pause { .. } | Notification::Continue { .. }
    )));
    let bodies: Vec<String> = replies(&events).iter().map(|r| text(r)).collect();
    assert!(bodies.contains(&"%pause %0".to_string()), "{bodies:?}");
    assert!(bodies.contains(&"%continue %0".to_string()), "{bodies:?}");
    assert!(replies(&events).iter().all(|r| r.status == ReplyStatus::Ok));
}

#[test]
fn subscriptions_messages_and_buffers() {
    let events = parse(SUBSCRIBE);
    let subs: Vec<(&str, Option<PaneId>, &str)> = notifications(&events)
        .into_iter()
        .filter_map(|n| match n {
            Notification::SubscriptionChanged {
                name, pane, value, ..
            } => Some((name.as_str(), *pane, value.as_str())),
            _ => None,
        })
        .collect();
    // A pane subscription names its pane; a window one has none.
    assert!(
        subs.contains(&("title", Some(PaneId(0)), "hello")),
        "{subs:?}"
    );
    assert!(subs.contains(&("names", None, "other")), "{subs:?}");
    // The subscription was removed by name, so no later change of the title is reported.
    assert!(has(
        &events,
        &Notification::PasteBufferChanged { name: "b1".into() }
    ));
    assert!(has(
        &events,
        &Notification::PasteBufferDeleted { name: "b1".into() }
    ));
    let rs = replies(&events);
    // display-message in control mode answers in the reply; -p prints the expanded format.
    assert!(rs.iter().any(|r| text(r) == "%message hello-message"));
    assert!(rs.iter().any(|r| text(r) == "%0"));
}
