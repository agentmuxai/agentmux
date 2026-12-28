// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which words of a page are drawn: the one place that decides it, for `eval` and for a snapshot.
//!
//! What a page draws is told from ordinary code by [`agentmux_common::shown_once::looks_shown_once`]. For what it doesn't draw the
//! wide [`agentmux_common::shown_once::may_be_shown_once`] goes. So a word counts as drawn only when that is certain: it is in text
//! that the browser laid out and shows, whole, and in no text of the page that it doesn't show. In doubt it isn't drawn: the layout
//! couldn't be read, the word is in an attribute or a template, or in a frame that isn't known or is another site's.
//!
//! Read from `DOMSnapshot.captureSnapshot`, asked for [`STYLES`].

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use agentmux_common::shown_once::{looks_shown_once, may_be_shown_once};
use serde_json::Value;

/// The styles asked for, in the order `layout.styles` returns them. The first three are `visibility`'s.
pub(super) const STYLES: [&str; 16] = [
    "opacity", "overflow-x", "overflow-y", "visibility", "content-visibility", "color", "-webkit-text-fill-color", "-webkit-text-security", "background-color",
    "filter", "clip-path", "clip", "-webkit-mask-image", "display", "mask-image", "position",
];

/// Less than this of something is as good as nothing: how opaque a text or a box is, and how many points of it there are.
const FAINT: f64 = 0.1;
const TINY: f64 = 4.0;
/// How far text can stick out of where it can be seen and still be whole.
const OVER: f64 = 2.0;

/// The page's text: what is drawn, and what isn't. Between the two, and between documents, is a line break.
#[derive(Default)]
pub(super) struct Drawn {
    /// The words of `drawn`, as most are asked for.
    words: HashSet<String>,
    drawn: String,
    not_drawn: String,
    /// All of it in the order of the page, and where each part of it that is drawn, or isn't, ends.
    all: String,
    parts: Vec<(usize, bool)>,
    /// Both without their spaces: see [`Drawn::is_drawn_run`].
    runs: OnceLock<(String, String)>,
}

impl Drawn {
    /// Whether `word` is drawn wherever the page's text has it. `false` when that isn't certain.
    pub(super) fn is_drawn(&self, word: &str) -> bool {
        (self.words.contains(word) || self.drawn.contains(word)) && !self.not_drawn.contains(word)
    }

    /// The same for a word that was put together from pieces of text, between which the accessibility tree leaves out the spaces.
    pub(super) fn is_drawn_run(&self, word: &str) -> bool {
        let (drawn, not_drawn) = self.runs.get_or_init(|| (squeezed(&self.drawn), squeezed(&self.not_drawn)));
        self.is_drawn(word) || (drawn.contains(word) && !not_drawn.contains(word))
    }

    /// Whether `word` counts as a secret shown once.
    pub(super) fn is_secret(&self, word: &str) -> bool {
        looks_shown_once(word) || (may_be_shown_once(word) && !self.is_drawn(word))
    }

    /// The same beside a Reveal or Show button, where drawn text is just text: only the parts of `word` that aren't drawn count. All
    /// of it does when the page's text doesn't have it.
    pub(super) fn is_secret_beside(&self, word: &str) -> bool {
        let mut found = false;
        for (from, _) in self.all.match_indices(word) {
            found = true;
            let to = from + word.len();
            let mut at = from;
            for (end, drawn) in &self.parts[self.parts.partition_point(|(end, _)| *end <= from)..] {
                let end = to.min(*end);
                if !drawn && may_be_shown_once(&self.all[at..end]) {
                    return true;
                }
                at = end;
                if at == to {
                    break;
                }
            }
        }
        !found && may_be_shown_once(word)
    }

    /// From a `DOMSnapshot.captureSnapshot` result. Nothing is drawn in one that can't be read.
    pub(super) fn from_snapshot(result: &Value) -> Self {
        let mut me = Self::default();
        let documents = result.get("documents").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let strings = result.get("strings").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        // The page is the first; a frame's document is reached from the element that shows it. One that isn't reached isn't drawn.
        let mut left: Vec<Option<Document>> = documents.iter().map(|d| Some(Document::new(strings, d))).collect();
        let mut next = vec![Frame { document: 0, gone: false, still: false }];
        while let Some(frame) = next.pop() {
            if let Some(document) = left.get_mut(frame.document).and_then(Option::take) {
                next.extend(document.read(&frame, &mut me));
            }
        }
        for document in left.into_iter().flatten() {
            document.read(&Frame { document: 0, gone: true, still: true }, &mut me);
        }
        me.words = me.drawn.split_whitespace().map(str::to_string).collect();
        me
    }

    fn add(&mut self, text: &str, drawn: bool) {
        self.all.push_str(text);
        match self.parts.last_mut() {
            Some((end, last)) if *last == drawn => *end = self.all.len(),
            _ => self.parts.push((self.all.len(), drawn)),
        }
        let (to, other) = if drawn { (&mut self.drawn, &mut self.not_drawn) } else { (&mut self.not_drawn, &mut self.drawn) };
        to.push_str(text);
        if !other.ends_with('\n') {
            other.push('\n');
        }
    }
}

type Rect = [f64; 4];

/// Where something can be seen or scrolled to: from and to, sideways and down. Each way on its own, as a box can cut one and scroll
/// the other.
type Area = [(f64, f64); 2];

/// A document that an element shows, and what that does to it: it isn't drawn, or can't be scrolled.
struct Frame {
    document: usize,
    gone: bool,
    still: bool,
}

/// What an element does to what is in it.
#[derive(Clone)]
struct Within {
    gone: bool,
    opacity: f64,
    area: Area,
    /// The same in the nearest box around it with a `position`, which is what holds one with `position: absolute`.
    holder: Area,
    /// The colour behind it, when it is one colour.
    behind: String,
}

struct Document<'a> {
    strings: &'a [Value],
    kinds: Vec<i64>,
    names: Vec<i64>,
    values: Vec<i64>,
    children: Vec<Vec<usize>>,
    roots: Vec<usize>,
    shadow: HashSet<usize>,
    open: HashSet<usize>,
    /// Frames with `scrolling=no`.
    still: HashSet<usize>,
    frames: HashMap<usize, usize>,
    layout: HashMap<usize, usize>,
    styles: Vec<&'a Value>,
    bounds: Vec<Option<Rect>>,
    /// Of each box, in the page's own points and not the screen's: its place and size, those of what is within its borders, and how
    /// far it is scrolled and how much there is to scroll.
    offset: Vec<Option<Rect>>,
    client: Vec<Option<Rect>>,
    scroll: Vec<Option<Rect>>,
    /// How far the document is scrolled, and how large it is.
    scrolled: [f64; 2],
    size: [f64; 2],
    /// See [`Document::points`].
    points: f64,
}

impl<'a> Document<'a> {
    fn new(strings: &'a [Value], doc: &'a Value) -> Self {
        let ints = |p: &str| -> Vec<i64> { doc.pointer(p).and_then(Value::as_array).map(|a| a.iter().map(|v| v.as_i64().unwrap_or(-1)).collect()).unwrap_or_default() };
        let at = |p: &str| -> Vec<usize> { ints(p).into_iter().filter_map(|i| usize::try_from(i).ok()).collect() };
        let parents = ints("/nodes/parentIndex");
        let mut children = vec![Vec::new(); parents.len()];
        let mut roots = Vec::new();
        for (i, parent) in parents.iter().enumerate() {
            match usize::try_from(*parent).ok().and_then(|p| children.get_mut(p)) {
                Some(of) => of.push(i),
                None => roots.push(i),
            }
        }
        let attributes = doc.pointer("/nodes/attributes").and_then(Value::as_array).map(Vec::as_slice).unwrap_or_default();
        let with = |is: &dyn Fn(&str, &str) -> bool| -> HashSet<usize> {
            let word = |v: &Value| text(strings, v.as_i64().unwrap_or(-1));
            let has = |a: &Value| a.as_array().is_some_and(|a| a.chunks_exact(2).any(|a| is(word(&a[0]), word(&a[1]))));
            attributes.iter().enumerate().filter(|(_, a)| has(a)).map(|(i, _)| i).collect()
        };
        let rects = |p: &str| -> Vec<Option<Rect>> { doc.pointer(p).and_then(Value::as_array).map(|a| a.iter().map(rect).collect()).unwrap_or_default() };
        let number = |key: &str| doc.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        let mut me = Self {
            strings,
            kinds: ints("/nodes/nodeType"),
            names: ints("/nodes/nodeName"),
            values: ints("/nodes/nodeValue"),
            children,
            roots,
            shadow: at("/nodes/shadowRootType/index").into_iter().collect(),
            open: with(&|name, _| name == "open"),
            still: with(&|name, value| name == "scrolling" && !matches!(value.to_ascii_lowercase().as_str(), "" | "yes" | "auto")),
            frames: at("/nodes/contentDocumentIndex/index").into_iter().zip(at("/nodes/contentDocumentIndex/value")).collect(),
            layout: at("/layout/nodeIndex").into_iter().enumerate().map(|(l, n)| (n, l)).collect(),
            styles: doc.pointer("/layout/styles").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default(),
            bounds: rects("/layout/bounds"),
            offset: rects("/layout/offsetRects"),
            client: rects("/layout/clientRects"),
            scroll: rects("/layout/scrollRects"),
            scrolled: [number("scrollOffsetX"), number("scrollOffsetY")],
            size: [number("contentWidth"), number("contentHeight")],
            points: 1.0,
        };
        me.points = me.points();
        me
    }

    fn style(&self, layout: usize, name: &str) -> &'a str {
        let k = STYLES.iter().position(|s| *s == name);
        k.and_then(|k| self.styles.get(layout)?.get(k)?.as_i64()).map_or("", |i| text(self.strings, i))
    }

    fn name(&self, i: usize) -> String {
        text(self.strings, self.names.get(i).copied().unwrap_or(-1)).to_ascii_uppercase()
    }

    fn bounds_of(&self, i: usize) -> Option<Rect> {
        self.layout.get(&i).and_then(|l| self.bounds.get(*l).copied().flatten())
    }

    fn cuts(&self, i: usize, way: usize) -> &'a str {
        self.layout.get(&i).map_or("", |l| self.style(*l, ["overflow-x", "overflow-y"][way]))
    }

    /// Whether element `i` cuts off or scrolls what sticks out of it.
    fn holds(&self, i: usize) -> bool {
        (0..2).any(|way| !matches!(self.cuts(i, way), "visible" | ""))
    }

    /// How many points of the screen, which boxes are told in, one of the page has: more than one on a sharp screen or a page made larger.
    fn points(&self) -> f64 {
        let sizes = self.html().and_then(|i| Some((self.bounds_of(i)?[2], self.offset.get(*self.layout.get(&i)?).copied().flatten()?[2])));
        sizes.filter(|(b, own)| *b > 0.0 && *own > 0.0).map_or(1.0, |(b, own)| b / own)
    }

    /// The part of the document that is on the screen. None of it when that isn't known.
    fn screen(&self) -> Area {
        let size = self.roots.iter().find(|i| self.name(**i) == "#DOCUMENT").and_then(|i| self.bounds_of(*i)).unwrap_or([0.0; 4]);
        [0, 1].map(|way| (self.scrolled[way], self.scrolled[way] + size[way + 2]))
    }

    /// The first element `name` in `of`. A doctype isn't one: the browser names it `html` too.
    fn child(&self, of: usize, name: &str) -> Option<usize> {
        self.children.get(of)?.iter().copied().find(|i| self.kinds.get(*i) == Some(&1) && self.name(*i) == name)
    }

    fn html(&self) -> Option<usize> {
        self.roots.iter().find_map(|root| self.child(*root, "HTML"))
    }

    /// The element whose `overflow` is the page's: `<html>`, or `<body>` when that one has none.
    fn page_element(&self) -> Option<usize> {
        let html = self.html()?;
        if self.holds(html) { Some(html) } else { self.child(html, "BODY") }
    }

    /// Where the document can be scrolled to: all of it, but only the screen where it is cut off, or the frame around it doesn't scroll.
    fn page_area(&self, still: bool) -> Area {
        let (screen, element) = (self.screen(), self.page_element());
        [0, 1].map(|way| {
            let cut = still || element.is_some_and(|i| matches!(self.cuts(i, way), "hidden" | "clip"));
            if cut { screen[way] } else { (0.0, self.size[way].max(screen[way].1)) }
        })
    }

    /// Where what is in box `l` can be scrolled to, one way. The box itself when that isn't certain: it is scaled on its own, or starts
    /// at its end.
    fn scroll_area(&self, l: usize, b: Rect, way: usize) -> (f64, f64) {
        let points = self.points;
        let of = |rects: &[Option<Rect>]| rects.get(l).copied().flatten();
        match (of(&self.offset), of(&self.client), of(&self.scroll)) {
            (Some(offset), Some(client), Some(scroll)) if (offset[way + 2] * points - b[way + 2]).abs() <= points && scroll[way] >= 0.0 => {
                let from = b[way] + (client[way] - scroll[way]) * points;
                (from, from + scroll[way + 2] * points)
            }
            _ => (b[way], b[way] + b[way + 2]),
        }
    }

    /// Adds the document's text to `out`; and the frames in it.
    fn read(&self, shown: &Frame, out: &mut Drawn) -> Vec<Frame> {
        let area = self.page_area(shown.still);
        let mut frames = Vec::new();
        let mut pieces = Vec::new();
        for root in &self.roots {
            self.visit(*root, Within { gone: shown.gone, opacity: 1.0, area, holder: area, behind: "rgb(255, 255, 255)".to_string() }, 0, &mut pieces, &mut frames);
        }
        // In the order of the page: a component's own parts are visited before what it is given.
        pieces.sort_by_key(|(i, _)| *i);
        for (i, drawn) in pieces {
            out.add(text(self.strings, self.values.get(i).copied().unwrap_or(-1)), drawn);
        }
        out.add("\n", true);
        out.add("\n", false);
        frames
    }

    /// All text under `i`, as not drawn.
    fn give_up(&self, i: usize, pieces: &mut Vec<(usize, bool)>) {
        let mut left = vec![i];
        while let Some(i) = left.pop() {
            if self.kinds.get(i) == Some(&3) {
                pieces.push((i, false));
            }
            left.extend(self.children.get(i).into_iter().flatten().copied());
        }
    }

    /// Adds the text under `i` to `pieces` and the frames in it to `frames`. Returns what the slots in it do to what they are given.
    fn visit(&self, i: usize, outside: Within, depth: usize, pieces: &mut Vec<(usize, bool)>, frames: &mut Vec<Frame>) -> Vec<Within> {
        // Deeper than any page is written.
        const DEEPEST: usize = 400;
        if depth > DEEPEST {
            self.give_up(i, pieces);
            return Vec::new();
        }
        if self.kinds.get(i) == Some(&3) {
            pieces.push((i, !outside.gone && self.shows(i, &outside)));
            return Vec::new();
        }
        let name = self.name(i);
        // Not text of the page, for `eval` neither: inline scripts are read as they are.
        if matches!(name.as_str(), "SCRIPT" | "STYLE" | "NOSCRIPT") {
            return Vec::new();
        }
        // The browser gives the document itself a box, but no styles.
        let inside = if name == "#DOCUMENT" { outside } else { self.inside(i, &name, outside) };
        if let Some(document) = self.frames.get(&i) {
            let seen = self.bounds_of(i).is_some_and(|b| b[2] >= TINY && b[3] >= TINY && whole(b, &inside.area));
            // Unlike in the page, nothing in a frame's document says that the frame is invisible.
            let visible = self.layout.get(&i).is_some_and(|l| self.style(*l, "visibility") == "visible");
            frames.push(Frame { document: *document, gone: inside.gone || inside.opacity < FAINT || !seen || !visible, still: self.still.contains(&i) });
        }
        let kids = self.children.get(i).map(Vec::as_slice).unwrap_or_default();
        let (roots, light): (Vec<usize>, Vec<usize>) = kids.iter().partition(|k| self.shadow.contains(k));
        let mut slots = Vec::new();
        for root in &roots {
            slots.extend(self.visit(*root, inside.clone(), depth + 1, pieces, frames));
        }
        // What stands between the tags of an element with a shadow root is where the slots there are: it must be seen in each.
        let given = if roots.is_empty() || slots.is_empty() {
            inside.clone()
        } else {
            let mut all = slots[0].clone();
            for slot in &slots[1..] {
                all.gone |= slot.gone;
                all.opacity = all.opacity.min(slot.opacity);
                all.area = [0, 1].map(|way| both(all.area[way], slot.area[way]));
                all.holder = [0, 1].map(|way| both(all.holder[way], slot.holder[way]));
            }
            all
        };
        // A closed fold draws its first summary only.
        let fold = name == "DETAILS" && !self.open.contains(&i);
        let mut found = if name == "SLOT" { vec![inside.clone()] } else { Vec::new() };
        let mut summary = false;
        for kid in light {
            let is_summary = !summary && self.name(kid) == "SUMMARY";
            summary |= is_summary;
            let mut to = if is_summary { inside.clone() } else { given.clone() };
            to.gone |= fold && !is_summary;
            found.extend(self.visit(kid, to, depth + 1, pieces, frames));
        }
        // Not the slots in its shadow root: those are for what stands between its own tags.
        found
    }

    /// What element `i` does to what is in it, on top of what is `outside` it.
    fn inside(&self, i: usize, name: &str, mut now: Within) -> Within {
        now.gone |= matches!(name, "TEMPLATE" | "OPTION" | "DATALIST");
        // Without a box of its own: `display: contents` or none, and then nothing in it has one.
        let Some(&l) = self.layout.get(&i) else { return now };
        let style = |name: &str| self.style(l, name);
        now.opacity *= style("opacity").parse::<f64>().unwrap_or(0.0);
        let none = |name: &str| matches!(style(name), "none" | "");
        now.gone |= style("content-visibility") == "hidden" || !none("filter") || !none("clip-path") || !none("-webkit-mask-image") || !none("mask-image");
        now.gone |= !matches!(style("clip"), "auto" | "");
        let behind = style("background-color");
        match alpha(behind) {
            Some(a) if a >= 1.0 - FAINT => now.behind = behind.to_string(),
            Some(a) if a > 0.0 => now.behind.clear(),
            _ => {}
        }
        // A fixed box stays where it is on the screen, however far the page is scrolled. An absolute one is neither moved nor cut off
        // by a box around it without a `position`: it counts only where both would show it.
        let position = style("position");
        let held = match position {
            "fixed" => self.screen(),
            "absolute" => now.holder,
            _ => now.area,
        };
        now.area = [0, 1].map(|way| both(now.area[way], held[way]));
        // `page_area` has what the page itself cuts off.
        if self.holds(i) && !(matches!(name, "HTML" | "BODY") && self.page_element() == Some(i)) {
            let Some(b) = self.bounds.get(l).copied().flatten().filter(|b| b[2] >= TINY && b[3] >= TINY) else {
                now.gone = true;
                return now;
            };
            for way in 0..2 {
                let own = (b[way], b[way] + b[way + 2]);
                now.area[way] = match self.cuts(i, way) {
                    "visible" | "" => now.area[way],
                    // A person can scroll to what is in it, and sees it there when the whole box is seen.
                    "auto" | "scroll" if lies_in(own, now.area[way]) => self.scroll_area(l, b, way),
                    "auto" | "scroll" => both(now.area[way], self.scroll_area(l, b, way)),
                    _ => both(now.area[way], own),
                };
            }
        }
        if position != "static" {
            now.holder = now.area;
        }
        now
    }

    /// Whether text node `i` is seen, whole.
    fn shows(&self, i: usize, within: &Within) -> bool {
        let Some(&l) = self.layout.get(&i) else { return false };
        let Some(b) = self.bounds.get(l).copied().flatten() else { return false };
        let style = |name: &str| self.style(l, name);
        let ink = |name: &str| alpha(style(name)).is_some_and(|a| a >= FAINT) && (within.behind.is_empty() || style(name) != within.behind);
        within.opacity >= FAINT
            && style("visibility") == "visible"
            && style("-webkit-text-security") == "none"
            && ink("color")
            && ink("-webkit-text-fill-color")
            && b[2] >= TINY
            && b[3] >= TINY
            && whole(b, &within.area)
    }
}

fn squeezed(text: &str) -> String {
    text.chars().filter(|c| !c.is_whitespace()).collect()
}

fn text(strings: &[Value], i: i64) -> &str {
    usize::try_from(i).ok().and_then(|i| strings.get(i)).and_then(Value::as_str).unwrap_or("")
}

fn rect(v: &Value) -> Option<Rect> {
    let a: Vec<f64> = v.as_array()?.iter().filter_map(Value::as_f64).collect();
    a.try_into().ok()
}

fn lies_in(b: (f64, f64), area: (f64, f64)) -> bool {
    b.0 >= area.0 - OVER && b.1 <= area.1 + OVER
}

/// Whether all of `b` is in `area`.
fn whole(b: Rect, area: &Area) -> bool {
    (0..2).all(|way| lies_in((b[way], b[way] + b[way + 2]), area[way]))
}

/// What two stretches have in common. One that ends before it starts holds nothing.
fn both(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0.max(b.0), a.1.min(b.1))
}

/// How opaque a colour is, as the browser writes one: `rgb(1, 2, 3)`, `rgba(1, 2, 3, 0.5)`, `oklch(0.5 0.1 20 / 0.5)`.
fn alpha(colour: &str) -> Option<f64> {
    let (kind, rest) = colour.split_once('(')?;
    let rest = rest.strip_suffix(')')?;
    match rest.rsplit_once('/') {
        Some((_, a)) => a.trim().parse().ok(),
        None if kind == "rgba" => rest.rsplit(',').next()?.trim().parse().ok(),
        None => Some(1.0),
    }
}

#[cfg(test)]
#[path = "drawn_tests.rs"]
mod tests;
