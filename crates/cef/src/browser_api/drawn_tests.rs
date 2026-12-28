// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! [`super::Drawn`] on made-up layouts. That the browser tells them this way is checked in the real one (`look_check`).

use serde_json::{json, Value};

use super::*;

const WORD: &str = "made_up_plain_silver_river";
const BOX: [f64; 4] = [8.0, 20.0, 400.0, 27.0];

/// A node: its parent, its tag (or `#text` and the text), and its layout: a box and styles that differ from the usual.
type Node<'a> = (i64, &'a str, Option<([f64; 4], &'a [(&'a str, &'a str)])>);

fn page(nodes: &[Node]) -> Value {
    documents(&[nodes], &[], &[])
}

/// `shadow`: nodes of the first document that are shadow roots. `frames`: which of its nodes shows which document.
fn documents(docs: &[&[Node]], shadow: &[usize], frames: &[(usize, usize)]) -> Value {
    let mut strings: Vec<String> = Vec::new();
    let mut id = |s: &str| -> usize {
        strings.iter().position(|x| x == s).unwrap_or_else(|| {
            strings.push(s.to_string());
            strings.len() - 1
        })
    };
    let documents: Vec<Value> = docs
        .iter()
        .enumerate()
        .map(|(d, nodes)| {
            let text = |n: &Node| n.1.strip_prefix("#text ").map(str::to_string);
            let (mut at, mut styles, mut bounds) = (Vec::new(), Vec::new(), Vec::new());
            let (mut own_size, mut scroll) = (Vec::new(), Vec::new());
            for (i, (_, _, layout)) in nodes.iter().enumerate() {
                let Some((b, own)) = layout else { continue };
                at.push(i);
                bounds.push(b.to_vec());
                // `points`: how many of the screen's one of the page has.
                let points = own.iter().chain(nodes[0].2.iter().flat_map(|(_, s)| s.iter())).find(|(n, _)| *n == "points").map_or(1.0, |(_, v)| v.parse::<f64>().unwrap());
                own_size.push(vec![0.0, 0.0, b[2] / points, b[3] / points]);
                // `scroll`: how far it is scrolled and how much there is, not a style.
                let far = own.iter().find(|(n, _)| *n == "scroll").map_or("0,0,900,900", |(_, v)| v);
                scroll.push(far.split(',').map(|n| n.parse::<f64>().unwrap()).collect::<Vec<_>>());
                let usual = |name: &str| match name {
                    "opacity" => "1",
                    "position" => "static",
                    "overflow-x" | "overflow-y" | "visibility" | "content-visibility" => "visible",
                    "color" | "-webkit-text-fill-color" => "rgb(0, 0, 0)",
                    "background-color" => "rgba(0, 0, 0, 0)",
                    "clip" => "auto",
                    _ => "none",
                };
                if nodes[i].1 == "#document" {
                    styles.push(Vec::new());
                    continue;
                }
                styles.push(STYLES.iter().map(|s| id(own.iter().find(|(n, _)| n == s).map_or(usual(s), |(_, v)| v))).collect::<Vec<_>>());
            }
            let first = d == 0;
            json!({
                "nodes": {
                    "parentIndex": nodes.iter().map(|n| n.0).collect::<Vec<_>>(),
                    "nodeType": nodes.iter().map(|n| if text(n).is_some() { 3 } else if n.1 == "!doctype" { 10 } else { 1 }).collect::<Vec<_>>(),
                    "nodeName": nodes.iter().map(|n| id(if text(n).is_some() { "#text" } else if n.1 == "!doctype" { "html" } else { n.1.split(' ').next().unwrap() })).collect::<Vec<_>>(),
                    "nodeValue": nodes.iter().map(|n| text(n).map_or(-1, |t| id(&t) as i64)).collect::<Vec<_>>(),
                    "attributes": nodes.iter().map(|n| if n.1.ends_with(" open") { vec![id("open"), id("")] } else { Vec::new() }).collect::<Vec<_>>(),
                    "shadowRootType": { "index": if first { shadow.to_vec() } else { Vec::new() }, "value": [] },
                    "contentDocumentIndex": {
                        "index": if first { frames.iter().map(|f| f.0).collect() } else { Vec::new() },
                        "value": if first { frames.iter().map(|f| f.1).collect() } else { Vec::new() },
                    },
                },
                "layout": { "nodeIndex": at, "styles": styles, "bounds": bounds, "offsetRects": own_size, "clientRects": own_size, "scrollRects": scroll },
                "scrollOffsetX": 0, "scrollOffsetY": 0, "contentWidth": 1000, "contentHeight": 5000,
            })
        })
        .collect();
    json!({ "strings": strings, "documents": documents })
}

const TEXT: &str = "#text made_up_plain_silver_river";

fn drawn(page: &Value) -> bool {
    Drawn::from_snapshot(page).is_drawn(WORD)
}

#[test]
fn a_word_in_text_that_is_shown_is_drawn_and_goes_by_the_new_rule() {
    let real: &[Node] = &[(-1, "#document", Some((BOX, &[]))), (0, "HTML", Some((BOX, &[]))), (1, "BODY", Some((BOX, &[]))), (2, "CODE", Some((BOX, &[]))), (3, TEXT, Some((BOX, &[])))];
    assert!(drawn(&page(real)), "the document has a box and no styles");
    let d = Drawn::from_snapshot(&page(&[(-1, "BODY", Some((BOX, &[]))), (0, "CODE", Some((BOX, &[]))), (1, TEXT, Some((BOX, &[])))]));
    assert!(d.is_drawn(WORD) && !d.is_secret(WORD));
    assert!(d.is_secret("mAde-Up_0nce-4f8Zq2Lr7Vx"), "a random one counts drawn or not");
    assert!(!d.is_drawn("made_up_other_silver_river") && d.is_secret("made_up_other_silver_river"), "one that isn't in the page's text isn't drawn");
    assert!(!d.is_secret("ordinary"));
}

#[test]
fn a_word_isnt_drawn_when_its_text_or_a_box_around_it_isnt_shown() {
    let small = [8.0, 20.0, 1.0, 1.0];
    let own: &[(&str, &str)] = &[("visibility", "hidden"), ("color", "rgba(0, 0, 0, 0)"), ("-webkit-text-fill-color", "rgba(1, 2, 3, 0)"), ("-webkit-text-security", "disc"), ("color", "rgb(255, 255, 255)")];
    for style in own {
        assert!(!drawn(&page(&[(-1, "BODY", Some((BOX, &[]))), (0, TEXT, Some((BOX, std::slice::from_ref(style))))])), "{style:?}");
    }
    let around: &[(&str, &str)] = &[("opacity", "0"), ("opacity", "0.05"), ("content-visibility", "hidden"), ("filter", "blur(6px)"), ("clip-path", "inset(100%)"), ("clip", "rect(0px, 0px, 0px, 0px)"), ("mask-image", "url(x)")];
    for style in around {
        assert!(!drawn(&page(&[(-1, "DIV", Some((BOX, std::slice::from_ref(style)))), (0, "P", Some((BOX, &[]))), (1, TEXT, Some((BOX, &[])))])), "{style:?}");
    }
    let hidden: &[(&str, &str)] = &[("overflow-x", "hidden"), ("overflow-y", "hidden")];
    let scrolls: &[(&str, &str)] = &[("overflow-x", "auto"), ("overflow-y", "auto")];
    let in_box = |b, style| drawn(&page(&[(-1, "DIV", Some((b, style))), (0, TEXT, Some((BOX, &[])))]));
    assert!(in_box(BOX, hidden) && !in_box(small, hidden) && !in_box([8.0, 20.0, 200.0, 27.0], hidden));
    assert!(in_box([8.0, 20.0, 200.0, 27.0], scrolls) && !in_box(small, scrolls), "a person can scroll to the rest");
    assert!(!drawn(&page(&[(-1, TEXT, Some(([-9999.0, 20.0, 400.0, 27.0], &[])))])) && !drawn(&page(&[(-1, TEXT, Some(([8.0, 20.0, 0.0, 27.0], &[])))])));
    assert!(!drawn(&page(&[(-1, TEXT, None)])), "no layout");
}

#[test]
fn text_is_drawn_where_a_person_can_scroll_to_each_way_on_its_own() {
    const LOW: [f64; 4] = [8.0, 300.0, 400.0, 27.0];
    let auto = [("overflow-x", "auto"), ("overflow-y", "auto")];
    let cut = [("overflow-x", "hidden"), ("overflow-y", "hidden")];
    let two = |outer: [f64; 4], inner: [f64; 4], style: &[(&str, &str)]| drawn(&page(&[(-1, "DIV", Some((outer, &cut))), (0, "PRE", Some((inner, style))), (1, TEXT, Some((LOW, &[])))]));
    assert!(!two([0.0, 0.0, 500.0, 90.0], [0.0, 0.0, 500.0, 400.0], &auto), "the box that scrolls is itself cut off, and has nothing to scroll");
    assert!(two([0.0, 0.0, 500.0, 90.0], [0.0, 0.0, 500.0, 60.0], &auto) && two([0.0, 0.0, 500.0, 500.0], [0.0, 0.0, 500.0, 400.0], &auto));
    let one = |b: [f64; 4], style: &[(&str, &str)]| drawn(&page(&[(-1, "PRE", Some((b, style))), (0, TEXT, Some((LOW, &[])))]));
    assert!(!one([0.0, 280.0, 100.0, 27.0], &[("overflow-x", "auto"), ("overflow-y", "hidden")]), "cut below");
    assert!(one([0.0, 280.0, 100.0, 60.0], &[("overflow-x", "auto"), ("overflow-y", "hidden")]));
    assert!(!one([0.0, 280.0, 100.0, 60.0], &[("overflow-x", "clip"), ("overflow-y", "auto")]), "cut sideways");
    assert!(!one([500.0, 280.0, 100.0, 60.0], &auto), "before its start");
    assert!(one([100.0, 280.0, 100.0, 60.0], &[("overflow-x", "auto"), ("overflow-y", "auto"), ("scroll", "95,0,900,900")]), "scrolled past it");
    assert!(!one([100.0, 280.0, 100.0, 60.0], &[("overflow-x", "auto"), ("overflow-y", "auto"), ("scroll", "95,0,300,900")]), "more than there is to scroll");
}

#[test]
fn an_absolute_box_is_held_by_the_nearest_one_with_a_position() {
    const LOW: [f64; 4] = [8.0, 300.0, 400.0, 27.0];
    let on = |scroller: &'static str, own: &'static str, around: &'static str| {
        let outer = [("overflow-x", "hidden"), ("overflow-y", "hidden"), ("position", around)];
        let inner = [("overflow-x", "auto"), ("overflow-y", "auto"), ("position", scroller)];
        drawn(&page(&[(-1, "DIV", Some(([0.0, 0.0, 500.0, 40.0], &outer))), (0, "DIV", Some(([0.0, 0.0, 500.0, 30.0], &inner))), (1, "CODE", Some((LOW, &[("position", own)]))), (2, TEXT, Some((LOW, &[])))]))
    };
    assert!(!on("static", "absolute", "relative"), "the scroller doesn't move it");
    assert!(on("static", "static", "relative") && on("static", "relative", "relative"));
    for scroller in ["relative", "sticky", "absolute"] {
        assert!(on(scroller, "absolute", "relative"), "{scroller}");
    }
}

#[test]
fn how_far_a_box_scrolls_is_told_in_the_pages_points() {
    const PAGE: [f64; 4] = [0.0, 0.0, 1000.0, 700.0];
    let sharp = |far: &str, own: &[(&str, &str)]| {
        let mut style = vec![("overflow-x", "auto"), ("overflow-y", "auto"), ("scroll", far)];
        style.extend(own);
        drawn(&page(&[(-1, "#document", Some((PAGE, &[("points", "2")]))), (0, "!doctype", None), (0, "HTML", Some((PAGE, &[]))), (2, "PRE", Some(([0.0, 0.0, 500.0, 60.0], &style))), (3, TEXT, Some(([8.0, 300.0, 400.0, 27.0], &[])))]))
    };
    assert!(sharp("0,0,250,170", &[]) && !sharp("0,0,250,150", &[]) && !sharp("0,160,250,170", &[]));
    assert!(!sharp("0,0,250,170", &[("points", "3")]), "one that is scaled on its own");
}

#[test]
fn text_outside_of_what_the_page_shows_isnt_drawn() {
    let on = |at: [f64; 4], html: &[(&str, &str)], body: &[(&str, &str)], own: &[(&str, &str)]| {
        const SCREEN: [f64; 4] = [0.0, 0.0, 1000.0, 700.0];
        const LONG: [f64; 4] = [0.0, 0.0, 1000.0, 5000.0];
        drawn(&page(&[(-1, "#document", Some((SCREEN, &[]))), (0, "!doctype", None), (0, "HTML", Some((LONG, html))), (2, "BODY", Some((if body.len() > 2 { SCREEN } else { LONG }, body))), (3, "DIV", Some((at, own))), (4, TEXT, Some((at, &[])))]))
    };
    let (below, beside) = ([8.0, 2000.0, 400.0, 27.0], [1200.0, 20.0, 400.0, 27.0]);
    assert!(on(below, &[], &[], &[]) && !on(beside, &[], &[], &[]) && !on([8.0, 6000.0, 400.0, 27.0], &[], &[], &[]));
    for cut in ["hidden", "clip"] {
        assert!(!on(below, &[("overflow-y", cut)], &[], &[]) && !on(below, &[], &[("overflow-y", cut)], &[]) && on(BOX, &[("overflow-y", cut)], &[], &[]));
    }
    assert!(on(below, &[], &[("overflow-x", "hidden"), ("overflow-y", "auto")], &[]), "only the other way");
    assert!(!on(below, &[], &[], &[("position", "fixed")]) && on(BOX, &[], &[], &[("position", "fixed")]), "it doesn't move with the page");
    // With a page that cuts, the body scrolls on its own.
    let own = [("overflow-x", "auto"), ("overflow-y", "auto"), ("scroll", "0,0,1000,3000")];
    assert!(on(below, &[("overflow-x", "hidden"), ("overflow-y", "hidden")], &own, &[]));
}

#[test]
fn a_word_that_is_also_somewhere_undrawn_or_drawn_in_part_isnt_drawn() {
    assert!(!drawn(&page(&[(-1, "BODY", Some((BOX, &[]))), (0, TEXT, Some((BOX, &[]))), (0, "P", None), (2, TEXT, None)])));
    let parts = |second| drawn(&page(&[(-1, "CODE", Some((BOX, &[]))), (0, "#text made_up_plain", Some((BOX, &[]))), (0, "#text _silver_river", second)]));
    assert!(parts(Some((BOX, &[]))) && !parts(None));
    // An inline script is no text of the page.
    assert!(drawn(&page(&[(-1, "BODY", Some((BOX, &[]))), (0, TEXT, Some((BOX, &[]))), (0, "SCRIPT", None), (2, TEXT, None)])));
}

#[test]
fn what_an_element_is_given_is_drawn_where_its_slots_are() {
    let with = |slot: bool, faded: bool| {
        let style: &[(&str, &str)] = if faded { &[("opacity", "0")] } else { &[] };
        let nodes: Vec<Node> = vec![(-1, "MADE-TEXT", Some((BOX, &[]))), (0, "#document-fragment", None), (1, "P", Some((BOX, style))), (2, if slot { "SLOT" } else { "B" }, None), (0, "CODE", slot.then_some((BOX, &[] as &[_]))), (4, TEXT, slot.then_some((BOX, &[] as &[_])))];
        drawn(&documents(&[&nodes], &[1], &[]))
    };
    assert!(with(true, false) && !with(true, true) && !with(false, false));
    // A slot that is itself given to another component is still the outer one's.
    let faded: &[(&str, &str)] = &[("opacity", "0")];
    let nested: Vec<Node> = vec![(-1, "MADE-OUTER", Some((BOX, &[]))), (0, "#document-fragment", None), (1, "MADE-INNER", Some((BOX, &[]))), (2, "#document-fragment", None), (3, "P", Some((BOX, faded))), (4, "SLOT", None), (2, "SLOT", None), (0, TEXT, Some((BOX, &[])))];
    assert!(!drawn(&documents(&[&nested], &[1, 3], &[])));
}

#[test]
fn a_closed_fold_draws_only_its_summary() {
    let fold = |tag, under: &str| {
        let text_of = |tag: &'static str| if tag == under { TEXT } else { "#text made-up" };
        drawn(&page(&[(-1, tag, Some((BOX, &[]))), (0, "SUMMARY", Some((BOX, &[]))), (1, text_of("SUMMARY"), Some((BOX, &[]))), (0, "CODE", Some((BOX, &[]))), (3, text_of("CODE"), Some((BOX, &[])))]))
    };
    assert!(!fold("DETAILS", "CODE") && fold("DETAILS open", "CODE") && fold("DETAILS", "SUMMARY"));
}

#[test]
fn a_frames_text_is_drawn_when_the_frame_is() {
    let inner: &[Node] = &[(-1, "BODY", Some((BOX, &[]))), (0, TEXT, Some((BOX, &[])))];
    let shown = |b: Option<[f64; 4]>, style: &[(&str, &str)], known: bool| {
        let outer: Vec<Node> = vec![(-1, "BODY", Some((BOX, &[]))), (0, "IFRAME", b.map(|b| (b, style)))];
        drawn(&documents(&[&outer, inner], &[], if known { &[(1, 1)] } else { &[] }))
    };
    assert!(shown(Some(BOX), &[], true));
    assert!(!shown(None, &[], true) && !shown(Some([0.0; 4]), &[], true) && !shown(Some(BOX), &[("opacity", "0")], true));
    assert!(!shown(Some(BOX), &[("visibility", "hidden")], true) && !shown(Some(BOX), &[("visibility", "collapse")], true));
    assert!(!shown(Some(BOX), &[], false), "a frame that nothing of the page shows");
}

#[test]
fn nothing_is_drawn_in_a_layout_that_cant_be_read() {
    for broken in [json!({}), json!({ "documents": [{}], "strings": [] }), Value::Null] {
        assert!(!drawn(&broken) && Drawn::from_snapshot(&broken).is_secret(WORD), "{broken}");
    }
    assert!(Drawn::default().is_secret(WORD));
    // Too deep to follow: no text of it is drawn, and it ends.
    let deep: Vec<Node> = (0..30_000).map(|i| (i - 1, "DIV", Some((BOX, &[] as &[_])))).chain([(29_999, TEXT, Some((BOX, &[] as &[_])))]).collect();
    assert!(!drawn(&page(&deep)));
}

#[test]
fn beside_a_show_button_only_the_part_of_a_word_that_isnt_drawn_counts() {
    let word = "Baselinemade_up_plain_silver_riverdivided";
    let secret = |shown: [bool; 4], word: &str| {
        let layout = |on: bool| on.then_some((BOX, &[] as &[_]));
        let nodes: Vec<Node> = vec![(-1, "DIV", layout(true)), (0, "#text Baseline", layout(shown[0])), (0, "#text made_up_plain", layout(shown[1])), (0, "#text _silver_river", layout(shown[2])), (0, "#text divided", layout(shown[3]))];
        Drawn::from_snapshot(&page(&nodes)).is_secret_beside(word)
    };
    assert!(!secret([true; 4], word));
    assert!(!secret([false, true, true, false], word), "only short parts aren't drawn");
    assert!(secret([true, false, false, true], word), "two parts that aren't drawn are one");
    assert!(secret([true, true, true, true], "made_up_other_silver_river"), "one that the page's text doesn't have");
    assert!(Drawn::default().is_secret_beside(word));
}

#[test]
fn a_word_put_together_from_pieces_is_found_without_the_spaces() {
    let d = Drawn::from_snapshot(&page(&[(-1, "CODE", Some((BOX, &[]))), (0, "#text made_up_plain ", Some((BOX, &[]))), (0, "#text _silver_river", Some((BOX, &[])))]));
    assert!(!d.is_drawn(WORD) && d.is_drawn_run(WORD) && !d.is_drawn_run("made_up_other_silver_river"));
}

#[test]
fn how_opaque_a_colour_is() {
    for (colour, a) in [("rgb(1, 2, 3)", Some(1.0)), ("rgba(1, 2, 3, 0.5)", Some(0.5)), ("oklch(0.5 0.1 20 / 0)", Some(0.0)), ("color(srgb 1 0 0)", Some(1.0)), ("", None), ("red", None)] {
        assert_eq!(alpha(colour), a, "{colour}");
    }
}
