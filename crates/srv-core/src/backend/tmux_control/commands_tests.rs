//! The command builders. Every line asserted here is also a line of `fixtures/record-4.sh`,
//! which sent it to a real tmux 3.3a (answers in `fixtures/builders-C.raw`: no `%error`), so
//! the strings are known to be accepted, not just well formed.

use super::commands::*;
use super::escape::quote_arg;
use super::event::{Event, ReplyStatus};
use super::ids::{PaneId, SessionId, WindowId};
use super::parser::Parser;

const RECORD: &str = include_str!("fixtures/record-4.sh");
const ANSWERS: &[u8] = include_bytes!("fixtures/builders-C.raw");

const P0: PaneId = PaneId(0);
const P1: PaneId = PaneId(1);

/// The builders in the order record-4.sh sends them, each with the line it must make.
fn built() -> Vec<(Command, &'static str)> {
    let mut v = vec![
        (
            send_keys_literal(P0, "echo \"hi\" $HOME\n"),
            r#"send-keys -t %0 -l -- "echo \"hi\" \$HOME\012""#,
        ),
        (
            send_keys_hex(P0, b"echo hex\r").remove(0),
            "send-keys -t %0 -H 65 63 68 6f 20 68 65 78 0d",
        ),
        (
            send_keys_named(P0, &["C-l", "Enter"]),
            r#"send-keys -t %0 -- "C-l" "Enter""#,
        ),
        (
            new_window(Some("a#b"), Some("/tmp")),
            r#"new-window -n "a##b" -c "/tmp""#,
        ),
        (
            split_pane(P1, true, Some("/tmp")),
            r#"split-window -t %1 -h -c "/tmp""#,
        ),
        (
            resize_pane(P1, Some(30), Some(10)),
            "resize-pane -t %1 -x 30 -y 10",
        ),
        (zoom_pane(P1), "resize-pane -t %1 -Z"),
        (refresh_client_size(100, 30), "refresh-client -C 100x30"),
        (
            refresh_client_window_size(WindowId(0), 90, 20),
            "refresh-client -C @0:90x20",
        ),
        (set_pause_after(1), "refresh-client -f pause-after=1"),
        (pause_pane(P0), r#"refresh-client -A "%0:pause""#),
        (continue_pane(P0), r#"refresh-client -A "%0:continue""#),
    ];
    v.extend(more());
    v
}

fn more() -> Vec<(Command, &'static str)> {
    let capture = CaptureOptions {
        escapes: true,
        join_wrapped: true,
        alternate: false,
        start: Some(-50),
        end: Some(-1),
    };
    vec![
        (
            subscribe("sub1", SubscribeTo::Pane(P0), "#{pane_width}").unwrap(),
            r##"refresh-client -B "sub1:%0:#{pane_width}""##,
        ),
        (
            subscribe("sub2", SubscribeTo::Session, "#{session_name}").unwrap(),
            r##"refresh-client -B "sub2::#{session_name}""##,
        ),
        (
            subscribe("sub3", SubscribeTo::AllWindows, "#{window_name}").unwrap(),
            r##"refresh-client -B "sub3:@*:#{window_name}""##,
        ),
        (unsubscribe("sub1").unwrap(), r#"refresh-client -B "sub1""#),
        (
            list_windows(true, Some("#{window_id} #{window_name}")),
            r##"list-windows -a -F "#{window_id} #{window_name}""##,
        ),
        (
            list_panes(true, Some("#{pane_id} #{pane_width}x#{pane_height}")),
            r##"list-panes -a -F "#{pane_id} #{pane_width}x#{pane_height}""##,
        ),
        (
            list_sessions(Some("#{session_id} #{session_name}")),
            r##"list-sessions -F "#{session_id} #{session_name}""##,
        ),
        (
            capture_pane(P0, capture),
            "capture-pane -p -t %0 -e -J -S -50 -E -1",
        ),
        (
            display_message(Some(P0), "#{pane_id} #{pane_width}"),
            r##"display-message -p -t %0 -- "#{pane_id} #{pane_width}""##,
        ),
        (select_pane(P0), "select-pane -t %0"),
        (select_window(WindowId(0)), "select-window -t @0"),
        (
            rename_window(WindowId(1), "x #y \"q\" $z"),
            r#"rename-window -t @1 -- "x ##y \"q\" \$z""#,
        ),
        (kill_pane(PaneId(2)), "kill-pane -t %2"),
        (kill_window(WindowId(1)), "kill-window -t @1"),
        (switch_session(SessionId(0)), "switch-client -t $0"),
    ]
    .into_iter()
    .chain(leading_dash())
    .chain([(detach(), "detach-client")])
    .collect()
}

/// Free text that starts with `-`, which tmux would read as flags without the `--`.
fn leading_dash() -> Vec<(Command, &'static str)> {
    vec![
        (
            send_keys_literal(P0, "-t%9 -la --help"),
            r#"send-keys -t %0 -l -- "-t%9 -la --help""#,
        ),
        (
            send_keys_named(P0, &["-t%9"]),
            r#"send-keys -t %0 -- "-t%9""#,
        ),
        (
            capture_pane(P0, CaptureOptions::default()),
            "capture-pane -p -t %0",
        ),
        (
            rename_window(WindowId(0), "-x"),
            r#"rename-window -t @0 -- "-x""#,
        ),
        (
            display_message(Some(P0), "-la"),
            r#"display-message -p -t %0 -- "-la""#,
        ),
        // The value of a flag is the next argument whatever it starts with.
        (
            new_window(Some("-x"), Some("/tmp")),
            r#"new-window -n "-x" -c "/tmp""#,
        ),
        (
            list_windows(false, Some("-x #{window_id} #{window_name}")),
            r##"list-windows -F "-x #{window_id} #{window_name}""##,
        ),
    ]
}

#[test]
fn builders_make_the_lines_that_were_sent_to_tmux() {
    for (command, want) in built() {
        assert_eq!(command.as_str(), want);
        // The recording script sends the same line, in single quotes.
        assert!(
            RECORD.contains(&format!("'{want}'")),
            "record-4.sh does not send: {want}"
        );
    }
}

#[test]
fn tmux_accepted_every_recorded_line() {
    let mut events = Vec::new();
    let mut parser = Parser::new();
    parser.feed(ANSWERS, &mut events);
    parser.finish(&mut events);
    let replies: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Reply(r) if r.is_client_command() => Some(r),
            _ => None,
        })
        .collect();
    // One reply per command the script sends in its first run (`detach-client` gets an empty
    // one before `%exit`).
    let sent = RECORD
        .lines()
        .take_while(|l| !l.starts_with(") | tmux"))
        .filter(|l| l.trim_start().starts_with('\''))
        .count();
    assert_eq!(replies.len(), sent, "one reply per command sent");
    // Every line of that run is one a builder makes (the script repeats `resize-pane -Z`).
    for line in RECORD
        .lines()
        .take_while(|l| !l.starts_with(") | tmux"))
        .filter(|l| l.trim_start().starts_with('\''))
    {
        let line = line.trim().trim_end_matches('\\').trim();
        let line = line.trim_matches('\'');
        assert!(built().iter().any(|(_, want)| *want == line), "{line}");
    }
    assert!(replies.iter().all(|r| r.status == ReplyStatus::Ok));
    // And they did what they say: the typed text reached the pane, the rename took, the size too.
    let text = String::from_utf8_lossy(ANSWERS).into_owned();
    // Free text that starts with `-` arrived as text, in the pane and in the names.
    assert!(text.contains("-t%9 -la --help-t%9"));
    assert!(text.contains("%window-renamed @0 -x"));
    assert!(text.contains("hi /root"));
    assert!(text.contains("%window-renamed @1 x #y"));
    assert!(text.contains("%layout-change @0 a29d,90x20,0,0,0"));
    assert!(text.contains("%subscription-changed sub1 $0 @0 0 %0 : 90"));
}

#[test]
fn text_from_outside_cannot_end_the_command() {
    let nasty = "a\nkill-server\r\n\"; kill-server; \\\"\u{0}\u{1b}\u{7f} $(x) #{y} ~";
    let commands = [
        send_keys_literal(P0, nasty),
        send_keys_named(P0, &[nasty]),
        new_window(Some(nasty), Some(nasty)),
        split_pane(P0, false, Some(nasty)),
        rename_window(WindowId(0), nasty),
        display_message(None, nasty),
        list_windows(false, Some(nasty)),
        capture_pane(P0, CaptureOptions::default()),
    ];
    for command in commands {
        let wire = command.to_wire();
        assert_eq!(wire.iter().filter(|b| **b == b'\n').count(), 1, "{command}");
        assert_eq!(wire.last(), Some(&b'\n'));
        assert!(!command.as_str().contains(['\n', '\r']));
    }
    // The quoted form has no bare quote, backslash or dollar inside.
    assert_eq!(quote_arg("a\"b\\c$d\ne"), r#""a\"b\\c\$d\012e""#);
}

#[test]
fn free_text_follows_a_double_dash_so_it_is_never_a_flag() {
    for text in ["-t%9", "-la", "--help", "-", "--", "-x", "", "a -b"] {
        let commands = [
            send_keys_literal(P0, text),
            send_keys_named(P0, &[text]),
            display_message(Some(P0), text),
            display_message(None, text),
            rename_window(WindowId(0), text),
        ];
        for command in commands {
            let (flags, free) = command
                .as_str()
                .split_once(" -- ")
                .unwrap_or_else(|| panic!("no `--` in {command}"));
            assert!(free.starts_with(&quote_arg(text)), "{command}");
            assert!(!flags.contains(&quote_arg(text)), "{command}");
        }
    }
}

#[test]
fn without_the_double_dash_tmux_reads_the_text_as_flags() {
    // The recorded proof: the same text, sent bare, retargeted the keys (no pane %9) and
    // failed as unknown flags; after `--` it was typed.
    let mut events = Vec::new();
    let mut parser = Parser::new();
    parser.feed(include_bytes!("fixtures/leading-dash-C.raw"), &mut events);
    let replies: Vec<_> = events
        .iter()
        .filter_map(|e| match e {
            Event::Reply(r) if r.is_client_command() => Some(r),
            _ => None,
        })
        .collect();
    let statuses: Vec<ReplyStatus> = replies.iter().map(|r| r.status).collect();
    let (bad, good) = (ReplyStatus::Error, ReplyStatus::Ok);
    // The last is `detach-client`, answered with an empty reply before `%exit`.
    assert_eq!(statuses, [bad, bad, bad, good, good]);
    assert_eq!(replies[0].body_text(), "can't find pane: %9");
    assert_eq!(
        replies[1].body_text(),
        "parse error: command send-keys: unknown flag -a"
    );
    assert_eq!(
        replies[2].body_text(),
        "parse error: command rename-window: unknown flag -x"
    );
}

#[test]
fn a_hand_written_command_must_be_one_line() {
    assert_eq!(
        Command::raw("list-windows").unwrap().to_wire(),
        b"list-windows\n"
    );
    assert_eq!(Command::raw("a\nb"), Err(NotOneLine));
    assert_eq!(Command::raw("a\rb"), Err(NotOneLine));
}

#[test]
fn raw_bytes_go_in_chunks() {
    let bytes: Vec<u8> = (0..=255u8).cycle().take(HEX_CHUNK * 2 + 5).collect();
    let commands = send_keys_hex(P0, &bytes);
    assert_eq!(commands.len(), 3);
    assert!(commands[0]
        .as_str()
        .starts_with("send-keys -t %0 -H 00 01 02"));
    assert_eq!(commands[2].as_str().split(' ').count(), 4 + 5);
    assert!(send_keys_hex(P0, &[]).is_empty());
}

#[test]
fn subscription_names_are_checked() {
    for bad in ["", "a b", "a:b", "a\nb"] {
        assert_eq!(
            subscribe(bad, SubscribeTo::Session, "#{x}"),
            Err(BadSubscription),
            "{bad:?}"
        );
        assert_eq!(unsubscribe(bad), Err(BadSubscription));
    }
    assert!(subscribe("ok-name_1", SubscribeTo::AllPanes, "#{pane_title}").is_ok());
}
