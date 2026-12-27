// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which words of a page are drawn: the one place that decides it, for `eval` and for a snapshot.
//!
//! What a page draws is told from ordinary code by [`agentmux_common::shown_once::looks_shown_once`]. For what it doesn't draw the
//! wide [`agentmux_common::shown_once::may_be_shown_once`] goes. So a word counts as drawn only when that is certain: it is in text
//! that the browser laid out and shows, whole, and in no text of the page that it doesn't show. In doubt it isn't drawn: the layout
//! couldn't be read, the word is in an attribute or a template, or in a frame that isn't known or is another site's.
//!
//! Read from `DOMSnapshot.captureSnapshot`, asked for [`STYLES`]. Not told: text that lies under another element of the page.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use agentmux_common::shown_once::{looks_shown_once, may_be_shown_once};
use serde_json::Value;

/// The styles asked for, in the order `layout.styles` returns them. The first three are `visibility`'s.
pub(super) const STYLES: [&str; 15] = [
    "opacity", "overflow-x", "overflow-y", "visibility", "content-visibility", "color", "-webkit-text-fill-color", "-webkit-text-security", "background-color",
    "filter", "clip-path", "clip", "-webkit-mask-image", "display", "mask-image",
];

/// Less than this of something is as good as nothing: how opaque a text or a box is, and how many points of it there are.
const FAINT: f64 = 0.1;
const TINY: f64 = 4.0;
/// How far text can stick out of the box that clips it and still be whole.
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
        let mut next = vec![(0, false)];
        while let Some((i, gone)) = next.pop() {
            if let Some(document) = left.get_mut(i).and_then(Option::take) {
                next.extend(document.read(gone, &mut me));
            }
        }
        for document in left.into_iter().flatten() {
            document.read(true, &mut me);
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

/// What an element does to what is in it.
#[derive(Clone)]
struct Within {
    gone: bool,
    opacity: f64,
    clips: Vec<Rect>,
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
    frames: HashMap<usize, usize>,
    layout: HashMap<usize, usize>,
    styles: Vec<&'a Value>,
    bounds: Vec<Option<Rect>>,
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
        let has_open = |a: &Value| a.as_array().is_some_and(|a| a.iter().step_by(2).any(|n| text(strings, n.as_i64().unwrap_or(-1)) == "open"));
        Self {
            strings,
            kinds: ints("/nodes/nodeType"),
            names: ints("/nodes/nodeName"),
            values: ints("/nodes/nodeValue"),
            children,
            roots,
            shadow: at("/nodes/shadowRootType/index").into_iter().collect(),
            open: attributes.iter().enumerate().filter(|(_, a)| has_open(a)).map(|(i, _)| i).collect(),
            frames: at("/nodes/contentDocumentIndex/index").into_iter().zip(at("/nodes/contentDocumentIndex/value")).collect(),
            layout: at("/layout/nodeIndex").into_iter().enumerate().map(|(l, n)| (n, l)).collect(),
            styles: doc.pointer("/layout/styles").and_then(Value::as_array).map(|a| a.iter().collect()).unwrap_or_default(),
            bounds: doc.pointer("/layout/bounds").and_then(Value::as_array).map(|a| a.iter().map(rect).collect()).unwrap_or_default(),
        }
    }

    fn style(&self, layout: usize, name: &str) -> &'a str {
        let k = STYLES.iter().position(|s| *s == name);
        k.and_then(|k| self.styles.get(layout)?.get(k)?.as_i64()).map_or("", |i| text(self.strings, i))
    }

    /// Adds the document's text to `out`; and the frames in it, with whether they are gone.
    fn read(&self, gone: bool, out: &mut Drawn) -> Vec<(usize, bool)> {
        let mut frames = Vec::new();
        let mut pieces = Vec::new();
        for root in &self.roots {
            self.visit(*root, Within { gone, opacity: 1.0, clips: Vec::new(), behind: "rgb(255, 255, 255)".to_string() }, 0, &mut pieces, &mut frames);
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
    fn visit(&self, i: usize, outside: Within, depth: usize, pieces: &mut Vec<(usize, bool)>, frames: &mut Vec<(usize, bool)>) -> Vec<Within> {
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
        let name = text(self.strings, self.names.get(i).copied().unwrap_or(-1)).to_ascii_uppercase();
        // Not text of the page, for `eval` neither: inline scripts are read as they are.
        if matches!(name.as_str(), "SCRIPT" | "STYLE" | "NOSCRIPT") {
            return Vec::new();
        }
        // The browser gives the document itself a box, but no styles.
        let inside = if name == "#DOCUMENT" { outside } else { self.inside(i, &name, outside) };
        if let Some(document) = self.frames.get(&i) {
            let seen = self.layout.get(&i).and_then(|l| self.bounds.get(*l).copied().flatten()).is_some_and(|b| b[2] >= TINY && b[3] >= TINY && whole(b, &inside.clips));
            frames.push((*document, inside.gone || inside.opacity < FAINT || !seen));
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
                all.clips.extend(slot.clips.iter().copied());
            }
            all
        };
        // A closed fold draws its first summary only.
        let fold = name == "DETAILS" && !self.open.contains(&i);
        let mut found = if name == "SLOT" { vec![inside.clone()] } else { Vec::new() };
        let mut summary = false;
        for kid in light {
            let is_summary = !summary && text(self.strings, self.names.get(kid).copied().unwrap_or(-1)).eq_ignore_ascii_case("summary");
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
        let clips = |way: &str| !matches!(style(way), "visible" | "");
        // What the page itself cuts off, a person scrolls to.
        let is_page = matches!(name, "HTML" | "BODY");
        if !is_page && (clips("overflow-x") || clips("overflow-y")) {
            let Some(b) = self.bounds.get(l).copied().flatten() else {
                now.gone = true;
                return now;
            };
            let scrolls = |way: &str| matches!(style(way), "auto" | "scroll");
            if b[2] < TINY || b[3] < TINY {
                now.gone = true;
            } else if scrolls("overflow-x") || scrolls("overflow-y") {
                // A person can scroll to what is in it: only the box itself must be seen.
                now.gone |= !some(b, &now.clips);
                now.clips.clear();
            } else {
                now.clips.push(b);
            }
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
            && b[0] >= -OVER
            && b[1] >= -OVER
            && whole(b, &within.clips)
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

/// Whether `b` lies in each of `clips`.
fn whole(b: Rect, clips: &[Rect]) -> bool {
    clips.iter().all(|c| b[0] >= c[0] - OVER && b[1] >= c[1] - OVER && b[0] + b[2] <= c[0] + c[2] + OVER && b[1] + b[3] <= c[1] + c[3] + OVER)
}

/// Whether some of `b` lies in each of `clips`.
fn some(b: Rect, clips: &[Rect]) -> bool {
    clips.iter().all(|c| (b[0] + b[2]).min(c[0] + c[2]) - b[0].max(c[0]) >= TINY && (b[1] + b[3]).min(c[1] + c[3]) - b[1].max(c[1]) >= TINY)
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
