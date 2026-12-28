// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where a page shows a secret once, in its accessibility tree
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §15.1).
//!
//! A one-time secret's shape ([`agentmux_common::shown_once`]) is masked only where
//! a page shows one: in a `code` or `pre` element, in a read-only field, or in the
//! row or container of a button named like "Copy". A snapshot or `find` line that
//! masks one gets a reference, so the agent can save it with `Browser` `capture`.
//! (`kbd` and `samp` have no role of their own in the tree; the screenshot scan,
//! which sees tag names, covers them.)

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};

use agentmux_common::shown_once;
use serde_json::{json, Value};

use super::drawn::Drawn;

/// Roles whose text is shown as code.
const CODE_ROLES: &[&str] = &["code", "pre"];
/// How far up from a Copy button its container is looked for.
const MAX_CLIMB: usize = 4;

fn role(node: &Value) -> &str {
    node.get("role").and_then(|v| v.get("value")).and_then(Value::as_str).unwrap_or("")
}

fn name(node: &Value) -> &str {
    node.get("name").and_then(|v| v.get("value")).and_then(Value::as_str).unwrap_or("").trim()
}

/// Set on a Copy button before anything in its name is masked: what is around it is still where a page shows a secret.
const COPY_BUTTON: &str = "agentmuxCopyButton";

fn is_copy_button(node: &Value) -> bool {
    node.get(COPY_BUTTON).is_some() || (matches!(role(node), "button" | "link") && name(node).to_lowercase().contains("copy"))
}

/// Marks every Copy button, by the name the page gives it.
pub(super) fn mark_copy_buttons(nodes: &mut [Value]) {
    for node in nodes.iter_mut().filter(|n| is_copy_button(n)) {
        node[COPY_BUTTON] = json!(true);
    }
}

/// The nodes (by id) whose subtree is the row or container of a Copy button: the
/// button's nearest ancestor that holds more than the button itself.
pub fn copy_zones(nodes: &[Value]) -> HashSet<&str> {
    let by_id: std::collections::HashMap<&str, &Value> = nodes.iter().filter_map(|n| Some((n.get("nodeId")?.as_str()?, n))).collect();
    let mut zones = HashSet::new();
    for button in nodes.iter().filter(|n| is_copy_button(n)) {
        let mut at = button;
        for _ in 0..MAX_CLIMB {
            let Some(parent) = at.get("parentId").and_then(Value::as_str).and_then(|p| by_id.get(p)) else { break };
            at = parent;
            if at.get("childIds").and_then(Value::as_array).is_some_and(|k| k.len() > 1) {
                break;
            }
        }
        if let Some(id) = at.get("nodeId").and_then(Value::as_str) {
            if !std::ptr::eq(at, button) {
                zones.insert(id);
            }
        }
    }
    zones
}

/// Whether `node`'s subtree is somewhere a page shows a secret once (given that
/// its ancestors' isn't).
pub fn starts_zone(node: &Value, zones: &HashSet<&str>) -> bool {
    CODE_ROLES.contains(&role(node)) || node.get("nodeId").and_then(Value::as_str).is_some_and(|id| zones.contains(id))
}

/// Whether one of `node`'s ancestors starts a zone: a scoped snapshot that begins
/// inside one is still in it.
pub fn under_zone(node: &Value, by_id: &std::collections::HashMap<&str, &Value>, zones: &HashSet<&str>) -> bool {
    let mut at = node;
    for _ in 0..256 {
        let Some(parent) = at.get("parentId").and_then(Value::as_str).and_then(|p| by_id.get(p)) else { return false };
        if starts_zone(parent, zones) {
            return true;
        }
        at = parent;
    }
    false
}

/// `nodes`, with each secret a zone splits over several text nodes joined back
/// together. A syntax-highlighted `<code>` gives each token a span of its own, so
/// no piece alone has a secret's shape and each would be shown. The zone's text is
/// joined into its first piece, which takes the zone element's backend id (so
/// `capture` of its reference reads the whole element), and the other pieces are
/// emptied (an empty text node shows no line). Borrowed when nothing is split.
pub fn join_split(nodes: &[Value]) -> Cow<'_, [Value]> {
    let by_id: HashMap<&str, &Value> = nodes.iter().filter_map(|n| Some((n.get("nodeId")?.as_str()?, n))).collect();
    let zones = copy_zones(nodes);
    // The first piece's id → (joined text, the zone's backend id); others → "".
    let mut joined: HashMap<String, (String, Option<i64>)> = HashMap::new();
    let mut emptied: HashSet<String> = HashSet::new();
    for root in nodes.iter().filter(|n| starts_zone(n, &zones) && !under_zone(n, &by_id, &zones)) {
        let pieces = text_pieces(root, &by_id);
        if pieces.len() < 2 {
            continue;
        }
        // Only a secret no piece holds whole: one that does is masked on its own
        // line, and gluing it to its neighbours would make a token of them all.
        if pieces.iter().any(|(_, t)| shown_once::has_shown_once(t)) {
            continue;
        }
        let whole: String = pieces.iter().map(|(_, t)| *t).collect();
        if !shown_once::has_shown_once(&whole) {
            continue;
        }
        joined.insert(pieces[0].0.to_string(), (whole, root.get("backendDOMNodeId").and_then(Value::as_i64)));
        emptied.extend(pieces[1..].iter().map(|(id, _)| id.to_string()));
    }
    if joined.is_empty() {
        return Cow::Borrowed(nodes);
    }
    let mut out = nodes.to_vec();
    for n in &mut out {
        let Some(id) = n.get("nodeId").and_then(Value::as_str).map(str::to_string) else { continue };
        if let Some((text, backend)) = joined.get(&id) {
            n["name"] = json!({ "type": "computedString", "value": text });
            if let Some(b) = backend {
                n["backendDOMNodeId"] = json!(b);
            }
        } else if emptied.contains(&id) {
            n["name"] = json!({ "type": "computedString", "value": "" });
        }
    }
    Cow::Owned(out)
}

/// The text nodes under `root`, in document order, with their raw text (spaces
/// kept: they separate words). A text node's own children repeat its text; a
/// button's or link's text ("Copy") is its name, never part of a secret.
fn text_pieces<'a>(root: &'a Value, by_id: &HashMap<&str, &'a Value>) -> Vec<(&'a str, &'a str)> {
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if role(node) == "StaticText" {
            let text = node.get("name").and_then(|v| v.get("value")).and_then(Value::as_str).unwrap_or("");
            if let Some(id) = node.get("nodeId").and_then(Value::as_str) {
                out.push((id, text));
            }
            continue;
        }
        if matches!(role(node), "button" | "link") {
            continue;
        }
        if let Some(kids) = node.get("childIds").and_then(Value::as_array) {
            stack.extend(kids.iter().rev().filter_map(|k| k.as_str().and_then(|id| by_id.get(id)).copied()));
        }
    }
    out
}

/// Masks, where a page shows a secret once (in a zone, and the value of a read-only field), each word that isn't certainly drawn and
/// could be one. What is drawn is left to [`mask_where`]. A masked node gets a reference, for `Browser` `capture`.
pub(super) fn mask_not_drawn(nodes: &mut [Value], drawn: &Drawn) {
    let only_undrawn = |w: &str| !shown_once::looks_shown_once(w) && drawn.is_secret(w);
    // Every word that is withheld in one of those places, also by the rule for what is drawn.
    let mut withheld: HashSet<String> = HashSet::new();
    let (in_zone, split) = {
        let by_id: HashMap<&str, usize> = nodes.iter().enumerate().filter_map(|(i, n)| Some((n.get("nodeId")?.as_str()?, i))).collect();
        let node_of: HashMap<&str, &Value> = by_id.iter().map(|(id, i)| (*id, &nodes[*i])).collect();
        let zones = copy_zones(nodes);
        let mut in_zone = vec![false; nodes.len()];
        let mut split: Vec<(usize, String, Option<i64>, Vec<usize>)> = Vec::new();
        for (r, root) in nodes.iter().enumerate().filter(|(_, n)| starts_zone(n, &zones)) {
            let mut left = vec![r];
            while let Some(i) = left.pop() {
                if !std::mem::replace(&mut in_zone[i], true) {
                    left.extend(nodes[i].get("childIds").and_then(Value::as_array).into_iter().flatten().filter_map(|k| by_id.get(k.as_str()?).copied()));
                }
            }
            if under_zone(root, &node_of, &zones) {
                continue;
            }
            // One that no piece of the text holds whole, as in `join_split`.
            let pieces = text_pieces(root, &node_of);
            let whole: String = pieces.iter().map(|(_, t)| *t).collect();
            let over_all = |w: &&str| shown_once::looks_shown_once(w) && !pieces.iter().any(|(_, t)| t.contains(w));
            withheld.extend(whole.split_whitespace().filter(over_all).map(str::to_string));
            let over_pieces = |w: &str| only_undrawn(w) && !drawn.is_drawn_run(w) && !pieces.iter().any(|(_, t)| t.contains(w));
            if pieces.len() > 1 && whole.split_whitespace().any(over_pieces) {
                withheld.extend(whole.split_whitespace().filter(|w| over_pieces(w)).map(str::to_string));
                let at: Vec<usize> = pieces.iter().filter_map(|(id, _)| by_id.get(id).copied()).collect();
                split.push((at[0], shown_once::mask_by(&whole, over_pieces), root.get("backendDOMNodeId").and_then(Value::as_i64), at[1..].to_vec()));
            }
        }
        for (node, in_zone) in nodes.iter().zip(&in_zone) {
            // The name of an element there can run together what is drawn in it.
            let run = |w: &&str| !is_text(node) && !shown_once::looks_shown_once(w) && drawn.is_drawn_run(w);
            for (field, here) in [("name", *in_zone), ("value", *in_zone || is_read_only(node))] {
                let text = node.pointer(&format!("/{field}/value")).and_then(Value::as_str).filter(|_| here).unwrap_or("");
                withheld.extend(text.split_whitespace().filter(|w| drawn.is_secret(w) && !run(w)).map(str::to_string));
            }
        }
        (in_zone, split)
    };
    for (first, text, backend, rest) in split {
        nodes[first]["name"] = json!({ "type": "computedString", "value": text });
        super::hidden_secrets::flag(&mut nodes[first]);
        if let Some(b) = backend {
            nodes[first]["backendDOMNodeId"] = json!(b);
        }
        for i in rest {
            nodes[i]["name"] = json!({ "type": "computedString", "value": "" });
        }
    }
    withhold_around(nodes, &in_zone, &withheld);
    for (node, in_zone) in nodes.iter_mut().zip(in_zone) {
        for (field, here) in [("name", in_zone), ("value", in_zone || is_read_only(node))] {
            let text = node.pointer(&format!("/{field}/value")).and_then(Value::as_str).unwrap_or("");
            if here && text.split_whitespace().any(only_undrawn) {
                node[field]["value"] = json!(shown_once::mask_by(text, only_undrawn));
                super::hidden_secrets::flag(node);
            }
        }
    }
}

/// Takes each word of `withheld` out of the names and descriptions of the other elements: the browser names a heading, a link, a
/// button or a labelled field from what is in it. Text of the page is left as it is: it is judged where it is.
fn withhold_around(nodes: &mut [Value], in_zone: &[bool], withheld: &HashSet<String>) {
    if withheld.is_empty() {
        return;
    }
    for (node, in_zone) in nodes.iter_mut().zip(in_zone) {
        if is_text(node) {
            continue;
        }
        for field in ["name", "description"] {
            let text = node.pointer(&format!("/{field}/value")).and_then(Value::as_str).unwrap_or("");
            let Some(now) = without(text, withheld) else { continue };
            // A line that only says so stands for the text in it, and so is what `capture` needs a reference to.
            if (*in_zone || now.trim() == shown_once::SHOWN_ONCE) && !super::snapshot::is_actionable_role(role(node)) {
                super::hidden_secrets::flag(node);
            }
            node[field]["value"] = json!(now);
        }
    }
}

/// `text` with every word that holds one of `words` masked, also one that comes apart in it: a name can have spaces between the
/// pieces it is made of. `None` when it holds none.
fn without(text: &str, words: &HashSet<String>) -> Option<String> {
    let (mut run, mut at) = (String::new(), Vec::new());
    for (i, c) in text.char_indices().filter(|(_, c)| !c.is_whitespace()) {
        run.push(c);
        at.resize(run.len(), i);
    }
    let mut parts: Vec<(usize, usize)> = Vec::new();
    for (from, word) in words.iter().filter(|w| !w.is_empty()).flat_map(|w| run.match_indices(w.as_str())) {
        let (from, last) = (at[from], at[from + word.len() - 1]);
        let start = text[..from].char_indices().rev().find(|(_, c)| c.is_whitespace()).map_or(0, |(i, c)| i + c.len_utf8());
        let end = text[last..].find(char::is_whitespace).map_or(text.len(), |i| last + i);
        parts.push((start, end));
    }
    if parts.is_empty() {
        return None;
    }
    parts.sort_unstable();
    let (mut out, mut done) = (String::with_capacity(text.len()), 0);
    for (start, end) in parts {
        if start >= done {
            out.push_str(&text[done..start]);
            out.push_str(shown_once::SHOWN_ONCE);
        }
        done = done.max(end);
    }
    out.push_str(&text[done..]);
    Some(out)
}

fn is_text(node: &Value) -> bool {
    matches!(role(node), "StaticText" | "InlineTextBox")
}

fn is_read_only(node: &Value) -> bool {
    let properties = node.get("properties").and_then(Value::as_array);
    properties.into_iter().flatten().any(|p| p.get("name").and_then(Value::as_str) == Some("readonly") && p.pointer("/value/value").is_some_and(|v| v == &json!(true) || v == "true"))
}

/// Whether a line masks a one-time secret: in its name, inside a zone, or in its
/// value, inside a zone or in a read-only field.
pub fn masks(name: &str, value: Option<&str>, in_zone: bool, readonly: bool) -> bool {
    (in_zone && shown_once::has_shown_once(name)) || ((in_zone || readonly) && value.is_some_and(shown_once::has_shown_once))
}

/// The name a query (`find`, a scope by name) is matched against: the one a line
/// shows, with a secret the page shows once masked. Matching the raw name would
/// let a query read it a piece at a time (`find name=<prefix>`, counting matches).
pub fn shown_name(node: &Value, in_zone: bool) -> String {
    mask_where(name(node), in_zone).into_owned()
}

/// `text` with a one-time secret masked, where one is shown.
pub fn mask_where(text: &str, shown: bool) -> std::borrow::Cow<'_, str> {
    if shown {
        std::borrow::Cow::Owned(shown_once::mask(text))
    } else {
        std::borrow::Cow::Borrowed(text)
    }
}

#[cfg(test)]
#[path = "shown_once_tests.rs"]
mod tests;
