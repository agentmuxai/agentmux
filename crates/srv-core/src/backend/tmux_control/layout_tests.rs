//! Layout strings: every one tmux 3.3a wrote in the fixtures must read, check, and print back
//! as it was.

use super::event::{Event, Notification};
use super::ids::PaneId;
use super::layout::{checksum, CellContent, Layout, LayoutCell, LayoutError, MAX_CELLS, MAX_DEPTH};
use super::parser::Parser;

const FIXTURES: &[&[u8]] = &[
    include_bytes!("fixtures/basic-C.raw"),
    include_bytes!("fixtures/notifications-C.raw"),
    include_bytes!("fixtures/pause-subscribe-C.raw"),
    include_bytes!("fixtures/builders-C.raw"),
];

fn recorded_layouts() -> Vec<String> {
    let mut out = Vec::new();
    for bytes in FIXTURES {
        let mut events = Vec::new();
        let mut parser = Parser::new();
        parser.feed(bytes, &mut events);
        for e in events {
            if let Event::Notification(Notification::LayoutChange {
                layout,
                visible_layout,
                ..
            }) = e
            {
                out.push(layout);
                out.extend(visible_layout);
            }
        }
    }
    out
}

#[test]
fn every_recorded_layout_reads_checks_and_prints_back() {
    let layouts = recorded_layouts();
    assert!(layouts.len() > 8, "{}", layouts.len());
    for s in layouts {
        let layout = Layout::parse(&s).unwrap_or_else(|e| panic!("{s}: {e}"));
        assert_eq!(layout.to_string(), s);
    }
}

#[test]
fn the_checksum_is_tmuxs() {
    // From `list-windows`: `[layout b25d,80x24,0,0,0]`.
    assert_eq!(checksum("80x24,0,0,0"), 0xb25d);
    assert_eq!(checksum("80x24,0,0{40x24,0,0,1,39x24,41,0,2}"), 0x020a);
    assert_eq!(checksum(""), 0);
}

#[test]
fn a_single_pane() {
    let layout = Layout::parse("b25d,80x24,0,0,0").unwrap();
    assert_eq!(layout.checksum, 0xb25d);
    assert_eq!(
        layout.root,
        LayoutCell {
            width: 80,
            height: 24,
            x: 0,
            y: 0,
            content: CellContent::Pane(PaneId(0))
        }
    );
    assert_eq!(layout.pane_ids(), vec![PaneId(0)]);
    assert_eq!(layout.cells_string(), "80x24,0,0,0");
}

#[test]
fn side_by_side_panes() {
    let layout = Layout::parse("020a,80x24,0,0{40x24,0,0,1,39x24,41,0,2}").unwrap();
    let CellContent::LeftRight(kids) = &layout.root.content else {
        panic!("not a split")
    };
    assert_eq!(kids.len(), 2);
    assert_eq!(
        (kids[1].width, kids[1].x, kids[1].content.clone()),
        (39, 41, CellContent::Pane(PaneId(2)))
    );
    assert_eq!(layout.pane_ids(), vec![PaneId(1), PaneId(2)]);
}

#[test]
fn nested_splits_in_both_directions() {
    let cells = "100x30,0,0{50x30,0,0[50x15,0,0,3,50x14,0,16,4],49x30,51,0,5}";
    let s = format!("{:04x},{cells}", checksum(cells));
    let layout = Layout::parse(&s).unwrap();
    assert_eq!(layout.pane_ids(), vec![PaneId(3), PaneId(4), PaneId(5)]);
    let CellContent::LeftRight(kids) = &layout.root.content else {
        panic!("not a split")
    };
    assert!(matches!(&kids[0].content, CellContent::TopBottom(rows) if rows.len() == 2));
    assert_eq!(layout.to_string(), s);
}

#[test]
fn a_wrong_checksum_is_named() {
    let err = Layout::parse("0000,80x24,0,0,0").unwrap_err();
    assert_eq!(
        err,
        LayoutError::BadChecksum {
            found: 0,
            computed: 0xb25d
        }
    );
    // Unchecked, the same text reads.
    assert!(Layout::parse_unchecked("0000,80x24,0,0,0").is_ok());
}

#[test]
fn damaged_layouts_are_refused_not_guessed() {
    let wrap = |cells: &str| format!("{:04x},{cells}", checksum(cells));
    for (text, want) in [
        ("", LayoutError::NoChecksum),
        ("b25d", LayoutError::NoChecksum),
        ("zzzz,80x24,0,0,0", LayoutError::NoChecksum),
        ("b25d;80x24,0,0,0", LayoutError::NoChecksum),
        (&wrap("80x24,0,0"), LayoutError::BadCell),
        (&wrap("80x,0,0,0"), LayoutError::BadCell),
        (&wrap("x24,0,0,0"), LayoutError::BadCell),
        (&wrap("80x24,0,0,0 junk"), LayoutError::TrailingText),
        (
            &wrap("80x24,0,0{40x24,0,0,1,40x24,40,0,2"),
            LayoutError::Unbalanced,
        ),
        (
            &wrap("80x24,0,0{40x24,0,0,1,40x24,40,0,2]"),
            LayoutError::Unbalanced,
        ),
        (&wrap("99999999999x24,0,0,0"), LayoutError::BadCell),
        (&wrap("80x24,0,0{}"), LayoutError::BadCell),
    ] {
        assert_eq!(Layout::parse(text).unwrap_err(), want, "{text}");
    }
}

#[test]
fn nesting_and_size_are_bounded() {
    let wrap = |cells: &str| format!("{:04x},{cells}", checksum(cells));
    let mut deep = String::from("1x1,0,0,0");
    for _ in 0..=MAX_DEPTH + 1 {
        deep = format!("1x1,0,0{{{deep}}}");
    }
    assert_eq!(
        Layout::parse(&wrap(&deep)).unwrap_err(),
        LayoutError::TooDeep
    );
    let kids = vec!["1x1,0,0,0"; MAX_CELLS + 1].join(",");
    let wide = wrap(&format!("1x1,0,0{{{kids}}}"));
    assert_eq!(Layout::parse(&wide).unwrap_err(), LayoutError::TooManyCells);
}
