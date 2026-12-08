use super::commands::list_session_panes;
use super::ids::{PaneId, WindowId};
use super::layout::checksum;
use super::snapshot::{
    assemble, parse_panes, parse_windows, restore_bytes, SnapshotError, PANE_FORMAT, WINDOW_FORMAT,
};

fn layout(cells: &str) -> String {
    format!("{:04x},{cells}", checksum(cells))
}

fn window_line(id: u32, active: u8, cells: &str, name: &str) -> String {
    format!("@{id} {active} {} {name}", layout(cells))
}

fn pane_line(id: u32, window: u32, size: (u32, u32), active: u8, command: &str) -> String {
    format!(
        "%{id} @{window} {} {} {active} 0 0 3 4 1234 {command}",
        size.0, size.1
    )
}

#[test]
fn windows_are_read_with_their_layouts_and_names() {
    let body = [
        window_line(0, 1, "80x24,0,0,0", "bash"),
        window_line(3, 0, "80x24,0,0{40x24,0,0,1,39x24,41,0,2}", "my editor"),
    ]
    .join("\n");
    let windows = parse_windows(body.as_bytes()).unwrap();
    assert_eq!(windows.len(), 2);
    assert_eq!(windows[0].id, WindowId(0));
    assert!(windows[0].active);
    assert_eq!(windows[0].name, "bash");
    assert_eq!(windows[1].id, WindowId(3));
    assert!(!windows[1].active);
    assert_eq!(
        windows[1].name, "my editor",
        "a name with a space is the rest of the line"
    );
    assert_eq!(windows[1].layout.pane_ids(), vec![PaneId(1), PaneId(2)]);
}

#[test]
fn a_window_name_can_hold_anything_after_the_layout() {
    let body = window_line(1, 1, "80x24,0,0,0", "a  b %9 {x}  ");
    let windows = parse_windows(body.as_bytes()).unwrap();
    assert_eq!(windows[0].name, "a  b %9 {x}  ");
}

#[test]
fn an_empty_reply_is_no_windows_and_blank_lines_and_carriage_returns_are_ignored() {
    assert!(parse_windows(b"").unwrap().is_empty());
    let body = format!("\n{}\r\n\n", window_line(0, 1, "80x24,0,0,0", "w"));
    let windows = parse_windows(body.as_bytes()).unwrap();
    assert_eq!(windows.len(), 1);
    assert_eq!(windows[0].name, "w");
}

#[test]
fn a_bad_window_line_names_its_line_and_what_is_wrong() {
    let body = format!("{}\n@1 maybe x y", window_line(0, 1, "80x24,0,0,0", "w"));
    assert_eq!(
        parse_windows(body.as_bytes()).unwrap_err(),
        SnapshotError::BadLine {
            line: 2,
            why: "active flag"
        }
    );
    assert_eq!(
        parse_windows(b"nope 1 x y").unwrap_err(),
        SnapshotError::BadLine {
            line: 1,
            why: "window id"
        }
    );
    assert_eq!(
        parse_windows(b"@1 1").unwrap_err(),
        SnapshotError::BadLine {
            line: 1,
            why: "layout"
        }
    );
    assert_eq!(
        parse_windows(format!("@1 1 {}", layout("80x24,0,0,0")).as_bytes()).unwrap_err(),
        SnapshotError::BadLine {
            line: 1,
            why: "window name"
        }
    );
}

#[test]
fn a_layout_with_a_wrong_checksum_is_refused() {
    let err = parse_windows(b"@1 1 0000,80x24,0,0,0 w").unwrap_err();
    assert!(
        matches!(
            err,
            SnapshotError::BadLayout {
                window: WindowId(1),
                ..
            }
        ),
        "{err:?}"
    );
}

#[test]
fn the_same_window_twice_is_refused() {
    let body = [
        window_line(1, 1, "80x24,0,0,0", "a"),
        window_line(1, 0, "80x24,0,0,0", "b"),
    ]
    .join("\n");
    assert_eq!(
        parse_windows(body.as_bytes()).unwrap_err(),
        SnapshotError::DuplicateWindow(WindowId(1))
    );
}

#[test]
fn panes_are_read_with_size_cursor_and_command() {
    let body = [
        "%0 @0 80 24 1 0 0 5 6 4321 bash".to_string(),
        "%1 @0 40 12 0 1 1 0 11 99 less -R file".to_string(),
    ]
    .join("\n");
    let panes = parse_panes(body.as_bytes()).unwrap();
    assert_eq!(panes.len(), 2);
    let p = &panes[0];
    assert_eq!(
        (p.id, p.window, p.width, p.height),
        (PaneId(0), WindowId(0), 80, 24)
    );
    assert!(p.active && !p.in_mode && !p.alternate_on);
    assert_eq!((p.cursor_x, p.cursor_y, p.pid), (5, 6, 4321));
    assert_eq!(p.command, "bash");
    let q = &panes[1];
    assert!(!q.active && q.in_mode && q.alternate_on);
    assert_eq!(
        q.command, "less -R file",
        "the command is the rest of the line"
    );
}

#[test]
fn a_bad_pane_line_names_its_line_and_what_is_wrong() {
    assert_eq!(
        parse_panes(b"%0 @0 80 24 1 0 0 5 6 4321").unwrap_err(),
        SnapshotError::BadLine {
            line: 1,
            why: "command"
        }
    );
    assert_eq!(
        parse_panes(b"%0 @0 eighty 24 1 0 0 5 6 4321 sh").unwrap_err(),
        SnapshotError::BadLine {
            line: 1,
            why: "width"
        }
    );
    assert_eq!(
        parse_panes(b"%0 @0 80 24 yes 0 0 5 6 4321 sh").unwrap_err(),
        SnapshotError::BadLine {
            line: 1,
            why: "active flag"
        }
    );
    assert_eq!(
        parse_panes(b"@0 @0 80 24 1 0 0 5 6 4321 sh").unwrap_err(),
        SnapshotError::BadLine {
            line: 1,
            why: "pane id"
        }
    );
}

fn two_windows() -> (
    Vec<super::snapshot::WindowInfo>,
    Vec<super::snapshot::PaneInfo>,
) {
    let windows = parse_windows(
        [
            window_line(0, 1, "80x24,0,0,0", "one"),
            window_line(1, 0, "80x24,0,0{40x24,0,0,5,39x24,41,0,2}", "two"),
        ]
        .join("\n")
        .as_bytes(),
    )
    .unwrap();
    // The panes come in tmux's own order, not the layout's.
    let panes = parse_panes(
        [
            pane_line(2, 1, (39, 24), 0, "vim"),
            pane_line(0, 0, (80, 24), 1, "bash"),
            pane_line(5, 1, (40, 24), 1, "sh"),
        ]
        .join("\n")
        .as_bytes(),
    )
    .unwrap();
    (windows, panes)
}

#[test]
fn a_window_gets_its_panes_in_the_order_its_layout_shows_them() {
    let (windows, panes) = two_windows();
    let snapshot = assemble(windows, panes).unwrap();
    assert_eq!(snapshot.windows.len(), 2);
    assert_eq!(
        snapshot.windows[0]
            .panes
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![PaneId(0)]
    );
    assert_eq!(
        snapshot.windows[1]
            .panes
            .iter()
            .map(|p| p.id)
            .collect::<Vec<_>>(),
        vec![PaneId(5), PaneId(2)]
    );
    assert_eq!(snapshot.windows[1].panes[1].command, "vim");
}

#[test]
fn a_pane_the_layout_shows_and_the_list_lacks_is_an_error() {
    let (windows, mut panes) = two_windows();
    panes.retain(|p| p.id != PaneId(2));
    assert_eq!(
        assemble(windows, panes).unwrap_err(),
        SnapshotError::MissingPane {
            window: WindowId(1),
            pane: PaneId(2)
        }
    );
}

#[test]
fn a_listed_pane_no_layout_shows_is_left_out() {
    let (windows, mut panes) = two_windows();
    panes.extend(parse_panes(pane_line(9, 0, (10, 10), 0, "x").as_bytes()).unwrap());
    let snapshot = assemble(windows, panes).unwrap();
    assert!(snapshot
        .windows
        .iter()
        .flat_map(|w| &w.panes)
        .all(|p| p.id != PaneId(9)));
}

fn pane_with(alternate: bool, x: u32, y: u32) -> super::snapshot::PaneInfo {
    let mut p = parse_panes(pane_line(0, 0, (80, 24), 1, "sh").as_bytes())
        .unwrap()
        .remove(0);
    p.alternate_on = alternate;
    p.cursor_x = x;
    p.cursor_y = y;
    p
}

#[test]
fn a_screen_is_written_line_by_line_and_the_cursor_put_where_tmux_has_it() {
    let bytes = restore_bytes(&pane_with(false, 4, 1), b"$ ls\nfile");
    assert_eq!(bytes, b"$ ls\r\nfile\x1b[2;5H");
}

#[test]
fn a_capture_that_fills_the_screen_does_not_scroll_it() {
    // 24 lines, as many as the pane is high, the last with its own line break: nothing is written
    // after the last line but the cursor move, so the first line stays on the first row.
    let mut capture = (1..=24)
        .map(|n| format!("line {n}"))
        .collect::<Vec<_>>()
        .join("\n");
    capture.push('\n');
    let bytes = restore_bytes(&pane_with(false, 0, 23), capture.as_bytes());
    let text = String::from_utf8(bytes).unwrap();
    assert_eq!(
        text.matches("\r\n").count(),
        23,
        "one break between each pair of lines"
    );
    assert!(text.ends_with("line 24\x1b[24;1H"), "{text:?}");
}

#[test]
fn a_blank_last_line_of_the_screen_is_kept() {
    let bytes = restore_bytes(&pane_with(false, 0, 2), b"a\nb\n\n");
    assert_eq!(bytes, b"a\r\nb\r\n\x1b[3;1H");
}

#[test]
fn colour_sequences_in_a_capture_pass_through_and_carriage_returns_are_not_doubled() {
    let bytes = restore_bytes(&pane_with(false, 0, 0), b"\x1b[31mred\x1b[0m\r\nnext");
    assert_eq!(bytes, b"\x1b[31mred\x1b[0m\r\nnext\x1b[1;1H");
}

#[test]
fn a_pane_on_its_alternate_screen_is_put_there_first() {
    let bytes = restore_bytes(&pane_with(true, 2, 3), b"menu");
    assert!(
        bytes.starts_with(b"\x1b[?1049hmenu"),
        "{:?}",
        String::from_utf8_lossy(&bytes)
    );
    assert!(bytes.ends_with(b"\x1b[4;3H"));
}

#[test]
fn the_formats_ask_for_the_fields_the_parsers_read() {
    assert_eq!(WINDOW_FORMAT.split(' ').count(), 4);
    assert_eq!(PANE_FORMAT.split(' ').count(), 11);
    assert_eq!(
        list_session_panes(Some(PANE_FORMAT))
            .as_str()
            .split_once(" -F ")
            .map(|(a, _)| a),
        Some("list-panes -s")
    );
    assert_eq!(list_session_panes(None).as_str(), "list-panes -s");
}
