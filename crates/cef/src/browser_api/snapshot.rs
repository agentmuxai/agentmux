// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The accessibility snapshot an agent reads a browser pane through, and the
//! element references it acts with (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §4.1).
//! Pure functions over CDP `Accessibility.getFullAXTree` output plus a few `DOM.describeNode`
//! facts, so the format and the secret-field rule are unit-testable without a browser.

use std::collections::{HashMap, HashSet};

use serde::Deserialize;
use serde_json::{json, Value};

use super::select_lists;
use super::choice_facts::choice_is_secret;
use super::text_read::{self, ids_of, matchable_name};
pub use super::text_read::with_text_limit;
pub use super::hidden_choices::{add_hidden_choices, HiddenChoice};
use super::hidden_choices::HIDDEN_FILE_PROP;

pub use super::secret::{is_secret, secret_reason};

/// Snapshot text is capped so one page can't flood an agent's context.
pub const MAX_SNAPSHOT_BYTES: usize = 40_000;

/// Roles an agent can act on: each gets a reference.
const INTERACTIVE_ROLES: &[&str] = &[
    "button", "link", "textbox", "searchbox", "combobox", "listbox", "option", "checkbox", "radio",
    "switch", "slider", "spinbutton", "menuitem", "menuitemcheckbox", "menuitemradio", "tab",
    "treeitem", "textarea", "PopUpButton", "ComboBoxMenuButton", "ComboBoxSelect",
    "DisclosureTriangle", "DisclosureTriangleGrouped", // a <details> summary: often the only way to read a review page
    // Native date, time, month, week and datetime-local inputs: `fill` sets them.
    "Date", "DateTime", "InputTime",
    // An element the page makes clickable with a script (`clickable.rs`): a div with a click handler.
    "clickable",
];

/// Native date/time inputs. Their segments aren't shown: the control is filled whole.
const DATE_ROLES: &[&str] = &["Date", "DateTime", "InputTime"];

/// Roles that carry no meaning of their own; their children are shown in their place.
const TRANSPARENT_ROLES: &[&str] = &[
    "generic", "none", "presentation", "InlineTextBox", "LineBreak", "RootWebArea", "WebArea",
    "Section", "GenericContainer", "Ignored", "IgnoredRole", "LabelText", "Legend", "MenuListPopup",
];

/// Text inside these is already shown (a label's text, or a field's `value=`).
pub(super) const TEXT_SHOWN_ELSEWHERE: &[&str] = &[
    "LabelText", "Legend", "textbox", "searchbox", "combobox", "spinbutton", "slider", "textarea",
];

/// What `DOM.describeNode` says that the AX tree doesn't: secret fields, file inputs.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DomFacts {
    pub local_name: String,
    pub attrs: HashMap<String, String>,
    /// The field's name as a person reads it (its label's text, or its accessible name).
    pub label: String,
}

impl DomFacts {
    /// From a `DOM.describeNode` result's `node` object.
    pub fn from_described(node: &Value) -> Self {
        let local_name = node.get("localName").and_then(|v| v.as_str()).unwrap_or("").to_ascii_lowercase();
        let mut attrs = HashMap::new();
        if let Some(list) = node.get("attributes").and_then(|v| v.as_array()) {
            for pair in list.chunks(2) {
                if let [k, v] = pair {
                    if let (Some(k), Some(v)) = (k.as_str(), v.as_str()) {
                        attrs.insert(k.to_ascii_lowercase(), v.to_string());
                    }
                }
            }
        }
        // Only the focused-field script reports a label in the node it returns.
        let label = node.get("label").and_then(|v| v.as_str()).unwrap_or("").to_string();
        Self { local_name, attrs, label }
    }

    /// The same facts with the field's accessible name filled in.
    pub fn with_label(mut self, label: &str) -> Self {
        self.label = label.to_string();
        self
    }

    pub(super) fn attr(&self, name: &str) -> &str {
        self.attrs.get(name).map(String::as_str).unwrap_or("")
    }

    pub fn is_file_input(&self) -> bool {
        self.local_name == "input" && self.attr("type").eq_ignore_ascii_case("file")
    }
}

/// The limits a field puts on what can be typed, as the browser enforces them:
/// ` [maxlength=350]`, ` [minlength=2]`, ` [pattern="[0-9]{9}"]`. Empty when none.
pub fn limits_of(f: &DomFacts) -> String {
    let mut out = String::new();
    if !takes_length_limits(f) {
        return out;
    }
    for key in ["maxlength", "minlength"] {
        if let Some(n) = f.attrs.get(key).and_then(|v| v.trim().parse::<u64>().ok()) {
            out.push_str(&format!(" [{key}={n}]"));
        }
    }
    if let Some(p) = f.attrs.get("pattern").filter(|p| !p.is_empty() && f.local_name == "input") {
        out.push_str(&format!(" [pattern={}]", quote(p)));
    }
    out
}

/// The `maxlength` of a field, if it has a valid one the browser enforces.
pub fn max_length(f: &DomFacts) -> Option<usize> {
    if !takes_length_limits(f) {
        return None;
    }
    f.attrs.get("maxlength").and_then(|v| v.trim().parse::<usize>().ok())
}

/// Whether the browser applies length/pattern limits to this field: a `textarea`, or a
/// text-like `input` (an unknown type is `text`); other inputs ignore them.
fn takes_length_limits(f: &DomFacts) -> bool {
    match f.local_name.as_str() {
        "textarea" => true,
        "input" => {
            let ty = f.attrs.get("type").map(|t| t.trim().to_ascii_lowercase()).unwrap_or_default();
            !matches!(
                ty.as_str(),
                "number" | "date" | "time" | "datetime-local" | "month" | "week" | "range" | "color" | "checkbox"
                    | "radio" | "file" | "hidden" | "submit" | "image" | "reset" | "button"
            )
        }
        _ => false,
    }
}

/// A rendered snapshot and the references it handed out (`e1` → backend node id).
#[derive(Debug, Clone, PartialEq)]
pub struct Snapshot {
    pub text: String,
    pub refs: Vec<(String, i64)>,
    pub queries: Vec<(String, ElementQuery)>, // role+name per ref, for re-finding after a re-render
    /// For each reference inside a frame, the frame's ordinal (`f2e5` → 2).
    /// References in the top frame are not listed.
    pub ref_frames: Vec<(String, usize)>,
    pub truncated: bool,
}

/// One iframe's accessibility tree, to be shown under the `<iframe>` element
/// that holds it (spec §4.2). Built by the route that read the tree.
#[derive(Debug, Clone, Default)]
pub struct FrameTree {
    /// `f{ordinal}` in references; 1.. in document order. The top frame is 0.
    pub ordinal: usize,
    /// The ordinal of the frame the `<iframe>` element is in (0: the top).
    pub parent: usize,
    /// The `<iframe>` element's backend node id, in the parent's tree.
    pub owner_backend: Option<i64>,
    pub origin: String,
    pub cross_origin: bool,
    pub nodes: Vec<Value>,
    pub facts: HashMap<i64, DomFacts>,
    /// Why the frame's contents aren't shown (it was over the limit, or its
    /// tree couldn't be read), shown on its line instead of a silent bare one.
    pub note: Option<String>,
    /// The frame's site isn't on the pane's allowed list: its contents are
    /// shown, but none of its lines gets a reference (spec §5.3).
    pub blocked: bool,
}

pub(super) fn str_of<'a>(node: &'a Value, key: &str) -> &'a str {
    node.get(key).and_then(|v| v.get("value")).and_then(|v| v.as_str()).unwrap_or("")
}

fn value_text(node: &Value) -> Option<String> {
    let v = node.get("value")?.get("value")?;
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        _ => None,
    }
}

fn prop<'a>(node: &'a Value, name: &str) -> Option<&'a Value> {
    node.get("properties")?
        .as_array()?
        .iter()
        .find(|p| p.get("name").and_then(|n| n.as_str()) == Some(name))
        .and_then(|p| p.get("value"))
        .and_then(|v| v.get("value"))
}

fn truthy(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s == "true",
        _ => false,
    }
}

fn quote(s: &str) -> String {
    let limit = text_read::limit();
    let one_line: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    // Hide a card, ID or bank number, a security or one-time code and a token the page prints in
    // plain text (docs/specs/SPEC_AGENT_DRIVEN_BROWSER_PANES_2026_10_07.md §5.1). The whole text is
    // masked first and cut to the larger of 2000 characters and the limit after (one more, to see it was cut), so nothing the
    // cut falls inside can show its first characters; the limit below then applies to the masked text.
    let one_line = agentmux_common::pii_mask::mask_bounded(&one_line, limit.max(text_read::MASK_WINDOW) + 1);
    let clipped: String = if one_line.chars().count() > limit {
        one_line.chars().take(limit.saturating_sub(3)).collect::<String>() + "…"
    } else {
        one_line
    };
    serde_json::to_string(&clipped).unwrap_or_else(|_| "\"\"".to_string())
}

/// Roles that carry a typed value, which the snapshot shows only once the
/// element's DOM facts prove it isn't a secret field.
pub const VALUE_ROLES: &[&str] =
    &["textbox", "searchbox", "combobox", "spinbutton", "slider", "textarea", "Date", "DateTime", "InputTime"];

/// The nodes of the subtree rooted at the element with `backend_id`, in
/// document order (empty if it isn't in `nodes`).
pub fn subtree(nodes: &[Value], backend_id: i64) -> Vec<&Value> {
    let by_id: HashMap<&str, &Value> =
        nodes.iter().filter_map(|n| Some((n.get("nodeId")?.as_str()?, n))).collect();
    let Some(root) = nodes.iter().find(|n| n.get("backendDOMNodeId").and_then(|v| v.as_i64()) == Some(backend_id)) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut stack = vec![root];
    while let Some(n) = stack.pop() {
        out.push(n);
        if let Some(kids) = n.get("childIds").and_then(|v| v.as_array()) {
            for k in kids.iter().rev() {
                if let Some(c) = k.as_str().and_then(|id| by_id.get(id)) {
                    stack.push(c);
                }
            }
        }
    }
    out
}

/// Render the AX tree as an indented list, one line per meaningful node, a reference on
/// each interactive one (`{ref_prefix}e1`, …); `scope_backend_id` narrows to a subtree.
/// A value field without DOM facts is treated as possibly secret: fail closed.
pub fn render(
    nodes: &[Value],
    facts: &HashMap<i64, DomFacts>,
    scope_backend_id: Option<i64>,
    ref_prefix: &str,
) -> Snapshot {
    render_with_frames(nodes, facts, scope_backend_id, ref_prefix, &[])
}

/// [`render`], with each iframe's tree under its `<iframe>` element (`fNe1`, …).
pub fn render_with_frames(
    nodes: &[Value],
    facts: &HashMap<i64, DomFacts>,
    scope_backend_id: Option<i64>,
    ref_prefix: &str,
    frames: &[FrameTree],
) -> Snapshot {
    let nodes = super::orphan_labels::prepared(nodes);
    let nodes: &[Value] = &nodes;
    let by_id: HashMap<&str, &Value> =
        nodes.iter().filter_map(|n| Some((n.get("nodeId")?.as_str()?, n))).collect();
    let root = match scope_backend_id {
        Some(b) => nodes.iter().find(|n| n.get("backendDOMNodeId").and_then(|v| v.as_i64()) == Some(b)),
        None => nodes
            .iter()
            .find(|n| n.get("parentId").is_none())
            .or_else(|| nodes.first()),
    };
    let mut out = Snapshot { text: String::new(), refs: Vec::new(), queries: Vec::new(), ref_frames: Vec::new(), truncated: false };
    let zones = super::shown_once::copy_zones(nodes);
    if let Some(root) = root {
        // A scope inside a zone is still in it: its secret stays masked.
        let in_zone = super::shown_once::under_zone(root, &by_id, &zones);
        let counts = pair_counts(nodes);
        walk(root, &by_id, facts, &zones, in_zone, ref_prefix, 0, "", false, 0, frames, scope_backend_id, &counts, &mut out);
    }
    if out.truncated {
        out.text.push_str("- … snapshot truncated at 40 KB: use find (a role and name), or pass `scope` (a reference, or a role and quoted name) to read one part of the page\n");
    }
    out
}

fn walk(
    node: &Value,
    by_id: &HashMap<&str, &Value>,
    facts: &HashMap<i64, DomFacts>,
    zones: &HashSet<&str>,
    in_zone: bool,
    ref_prefix: &str,
    depth: usize,
    parent_name: &str,
    hide_text: bool,
    frame: usize,
    frames: &[FrameTree],
    scope_root: Option<i64>,
    counts: &HashMap<(String, String), u32>,
    out: &mut Snapshot,
) {
    if out.truncated {
        return;
    }
    let role = str_of(node, "role");
    let name = str_of(node, "name").trim();
    let backend = node.get("backendDOMNodeId").and_then(|v| v.as_i64());
    let transparent = is_transparent(node, role, name, hide_text, parent_name);
    let in_zone = in_zone || super::shown_once::starts_zone(node, zones);
    let frame_blocked = frame != 0 && frames.iter().any(|f| f.ordinal == frame && f.blocked);

    let mut child_depth = depth;
    let mut name_for_children = parent_name;
    // A closed dropdown with many options shows their count, not the options.
    let collapsed = select_lists::collapsed_option_count(node, role, truthy(prop(node, "expanded")), scope_root.is_some() && scope_root == backend, by_id);
    if !transparent {
        // The reference enters the table only once its line fits the cap.
        let r = (!frame_blocked && (takes_ref(role, backend, facts) || (backend.is_some() && (masks_shown_once(node, role, name, in_zone) || super::picture_refs::is_code_picture(role, name)))))
            .then(|| next_ref(out, ref_prefix, frame));
        let hide_selection = choice_is_secret(by_id, facts, node);
        let line = line_for(node, role, name, backend, facts, r.as_deref(), frame, frames, in_zone, hide_selection);
        let line = match collapsed {
            Some(n) => format!("{line} [{n} options]"),
            None => line,
        };
        let indent = "  ".repeat(depth);
        if out.text.len() + indent.len() + line.len() + 1 > MAX_SNAPSHOT_BYTES {
            out.truncated = true;
            return;
        }
        if let (Some(r), Some(b)) = (r, backend) {
            let unique = counts.get(&(role.to_string(), name.to_string())) == Some(&1);
            hand_out(out, r, b, frame, role, name, unique);
        }
        out.text.push_str(&indent);
        out.text.push_str(&line);
        out.text.push('\n');
        child_depth = depth + 1;
        name_for_children = name;
        // An iframe's own tree goes under its element.
        if let Some(inner) = frame_of_owner(frames, frame, role, backend) {
            if inner.note.is_none() {
                render_frame(inner, frames, child_depth, out);
            }
        }
    }
    if DATE_ROLES.contains(&role) && !transparent {
        return;
    }
    if !transparent && collapsed.is_some() {
        return;
    }
    if let Some(children) = node.get("childIds").and_then(|v| v.as_array()) {
        for c in children {
            if let Some(child) = c.as_str().and_then(|id| by_id.get(id)) {
                walk(child, by_id, facts, zones, in_zone, ref_prefix, child_depth, name_for_children, hide_text || TEXT_SHOWN_ELSEWHERE.contains(&role), frame, frames, scope_root, counts, out);
            }
        }
    }
}

/// The frame held by the `<iframe>` element `backend` in frame `frame`, if read.
fn frame_of_owner<'a>(frames: &'a [FrameTree], frame: usize, role: &str, backend: Option<i64>) -> Option<&'a FrameTree> {
    if !is_iframe_role(role) {
        return None;
    }
    let b = backend?;
    frames.iter().find(|f| f.parent == frame && f.owner_backend == Some(b))
}

/// An `<iframe>` element's role (`IframePresentational` when the frame says presentation).
fn is_iframe_role(role: &str) -> bool {
    matches!(role, "Iframe" | "IframePresentational")
}

/// Render one frame's tree at `depth`, under its `<iframe>` line.
fn render_frame(f: &FrameTree, frames: &[FrameTree], depth: usize, out: &mut Snapshot) {
    let nodes = super::orphan_labels::prepared(&f.nodes);
    let by_id: HashMap<&str, &Value> =
        nodes.iter().filter_map(|n| Some((n.get("nodeId")?.as_str()?, n))).collect();
    let root = nodes.iter().find(|n| n.get("parentId").is_none()).or_else(|| nodes.first());
    let zones = super::shown_once::copy_zones(&nodes);
    if let Some(root) = root {
        let counts = pair_counts(&nodes);
        walk(root, &by_id, &f.facts, &zones, false, "", depth, "", false, f.ordinal, frames, None, &counts, out);
    }
}

/// A node with no line of its own: its children are shown in its place.
fn is_transparent(node: &Value, role: &str, name: &str, hide_text: bool, parent_name: &str) -> bool {
    let ignored = node.get("ignored").and_then(|v| v.as_bool()).unwrap_or(false);
    ignored
        || TRANSPARENT_ROLES.contains(&role)
        || (role == "StaticText" && (hide_text || name.is_empty() || name == parent_name))
        || role.is_empty()
}

/// The role a line shows: `text` for text, `canvas` for a canvas, `file input` for a file input.
fn shown_role<'a>(role: &'a str, fact: Option<&DomFacts>) -> &'a str {
    if role == "StaticText" {
        "text"
    } else if super::canvas_clip::is_canvas_role(role) {
        "canvas"
    } else if fact.is_some_and(DomFacts::is_file_input) {
        "file input"
    } else {
        role
    }
}

/// Does this node get a reference: something an agent can act on.
fn takes_ref(role: &str, backend: Option<i64>, facts: &HashMap<i64, DomFacts>) -> bool {
    let Some(b) = backend else { return false };
    INTERACTIVE_ROLES.contains(&role) || super::canvas_clip::is_canvas_role(role) || facts.get(&b).is_some_and(DomFacts::is_file_input)
}

/// Whether an agent can act on a node of this role.
pub(super) fn is_actionable_role(role: &str) -> bool {
    INTERACTIVE_ROLES.contains(&role)
}

/// Whether `node`'s line masks a secret the page shows once: it then gets a
/// reference, for `Browser` `capture`.
fn masks_shown_once(node: &Value, role: &str, name: &str, in_zone: bool) -> bool {
    if super::hidden_secrets::is_withheld(node) {
        return true;
    }
    let value = if VALUE_ROLES.contains(&role) { value_text(node) } else { None };
    super::shown_once::masks(name, value.as_deref(), in_zone, truthy(prop(node, "readonly")))
}

/// The reference the next acted-on node in `frame` would get, without handing it out.
fn next_ref(out: &Snapshot, ref_prefix: &str, frame: usize) -> String {
    if frame == 0 {
        // Top-frame references count only themselves, not the frames'.
        format!("{ref_prefix}e{}", out.refs.len() - out.ref_frames.len() + 1)
    } else {
        let n = out.ref_frames.iter().filter(|(_, f)| *f == frame).count() + 1;
        format!("f{frame}e{n}")
    }
}

/// How many nodes carry each (role, name) pair in `nodes`.
fn pair_counts(nodes: &[Value]) -> HashMap<(String, String), u32> {
    let mut counts: HashMap<(String, String), u32> = HashMap::new();
    for n in nodes {
        *counts.entry((str_of(n, "role").to_string(), str_of(n, "name").trim().to_string())).or_default() += 1;
    }
    counts
}

fn hand_out(out: &mut Snapshot, r: String, backend: i64, frame: usize, role: &str, name: &str, unique: bool) {
    if frame != 0 {
        out.ref_frames.push((r.clone(), frame));
    }
    // A re-find query only for a pair exactly one node carries: with two
    // "Delete" buttons, re-finding by role and name after one vanishes
    // would act on the survivor as if it were the vanished one.
    if unique {
        out.queries.push((r.clone(), ElementQuery { role: Some(role.to_string()), name: name.to_string(), exact: true }));
    }
    out.refs.push((r, backend));
}

/// One node's line, with `r` as its reference if it has one.
fn line_for(
    node: &Value,
    role: &str,
    name: &str,
    backend: Option<i64>,
    facts: &HashMap<i64, DomFacts>,
    r: Option<&str>,
    frame: usize,
    frames: &[FrameTree],
    in_zone: bool,
    hide_selection: bool,
) -> String {
    let fact = backend.and_then(|b| facts.get(&b));
    let secret = fact.and_then(secret_reason);
    let mut line = if prop(node, HIDDEN_FILE_PROP).is_some() {
        "- file input (hidden)".to_string()
    } else {
        format!("- {}", shown_role(role, fact))
    };
    if !name.is_empty() {
        line.push(' ');
        line.push_str(&quote(&super::shown_once::mask_where(name, in_zone)));
    }
    if let Some(r) = r {
        line.push_str(&format!(" [ref={r}]"));
    }
    if let Some(inner) = frame_of_owner(frames, frame, role, backend) {
        let n = inner.ordinal;
        match &inner.note {
            None => {
                line.push_str(&format!(
                    " [frame=f{n} origin={} {}]",
                    if inner.origin.is_empty() { "unknown" } else { &inner.origin },
                    if inner.cross_origin { "cross-origin" } else { "same-origin" },
                ));
                if inner.blocked {
                    let add = if inner.origin.is_empty() { "its site".to_string() } else { inner.origin.clone() };
                    line.push_str(&format!(
                        " [blocked: this site isn't on the pane's allowed list, so nothing in it can be acted on; the user is asked to allow it in the pane's banner, so take a snapshot again after they answer, or open the pane with {add} in allowed_origins]"
                    ));
                }
            }
            Some(why) => line.push_str(&format!(" [frame=f{n} {why}]")),
        }
    }
    if role == "heading" {
        if let Some(level) = prop(node, "level").and_then(|v| v.as_i64()) {
            line.push_str(&format!(" [level={level}]"));
        }
    }
    if matches!(role, "checkbox" | "radio" | "switch" | "menuitemcheckbox" | "menuitemradio") {
        match prop(node, "checked") {
            Some(Value::String(s)) if s == "mixed" => line.push_str(" [checked=mixed]"),
            v => line.push_str(if truthy(v) { " [checked]" } else { " [checked=false]" }),
        }
    }
    if let Some(v) = prop(node, "expanded") {
        line.push_str(if truthy(Some(v)) { " [expanded]" } else { " [expanded=false]" });
    }
    if truthy(prop(node, "selected")) && !hide_selection {
        line.push_str(" [selected]");
    }
    for (p, label) in [("required", "required"), ("invalid", "invalid"), ("disabled", "disabled"), ("readonly", "readonly")] {
        // `invalid` is a token ("false", "true", "spelling", ...), not a bool.
        let on = match prop(node, p) {
            Some(Value::String(s)) => s != "false",
            other => truthy(other),
        };
        if on {
            line.push_str(&format!(" [{label}]"));
        }
    }
    if VALUE_ROLES.contains(&role) {
        if let Some(f) = fact {
            line.push_str(&limits_of(f));
        }
    }
    if let Some(why) = secret {
        line.push_str(&format!(" [secret: fill only a value you were given, else ask the user; {why}]"));
    } else if VALUE_ROLES.contains(&role) {
        match (fact, value_text(node)) {
            (Some(_), Some(v)) => line.push_str(&format!(" value={}", quote(&super::shown_once::mask_where(&v, in_zone || truthy(prop(node, "readonly")))))),
            // Not checked: it could be a secret field, so its value stays hidden.
            (None, Some(v)) if !v.is_empty() => line.push_str(" [value hidden: not checked; take a scoped snapshot to see it]"),
            _ => {}
        }
    }
    line
}

// ── find: the lines for elements named like this, not the whole page ──────

/// The most matches one `find` shows: enough to pick from, short enough to
/// be cheaper than a snapshot.
pub const MAX_FIND_MATCHES: usize = 20;

/// Elements by role (the role a snapshot line shows, any case) and accessible name
/// (part of it, any case, or with `exact` the whole name). Empty name matches all.
#[derive(Debug, Clone, Default, Deserialize, PartialEq)]
pub struct ElementQuery {
    #[serde(default)]
    pub role: Option<String>,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub exact: bool,
}

impl ElementQuery {
    pub(super) fn role(&self) -> Option<String> {
        self.role.as_deref().map(|r| r.trim().to_lowercase()).filter(|r| !r.is_empty())
    }

    /// Does a node match? Without `fact` the node's markup wasn't read, so a
    /// button counts as a possible `file input` (the route reads it, then asks again).
    fn matches(&self, role: &str, name: &str, fact: Option<&DomFacts>, checked: bool) -> bool {
        let role_ok = match self.role().as_deref() {
            // Text is shown only when asked for: otherwise a word in a
            // paragraph would crowd out the button named by it.
            None => role != "StaticText",
            Some("file input") => role == "button" && (fact.is_some_and(DomFacts::is_file_input) || (!checked && fact.is_none())),
            Some(want) => shown_role(role, fact).eq_ignore_ascii_case(want),
        };
        role_ok && self.name_matches(name)
    }

    fn name_matches(&self, name: &str) -> bool {
        let words = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
        let (want, have) = (words(&self.name), words(name));
        // No name asks for any name, exact or not: a role alone.
        if want.is_empty() {
            return true;
        }
        if self.exact {
            have == want
        } else {
            have.to_lowercase().contains(&want.to_lowercase())
        }
    }

    /// How the query reads in a message: `button "Save"`.
    pub fn describe(&self) -> String {
        match (self.role(), self.name.trim()) {
            (Some(r), "") => r,
            (Some(r), n) => format!("{r} {}", quote(n)),
            (None, n) => quote(n),
        }
    }
}

/// A shown node, its nearest shown ancestor with a name (`(role, name)`), and
/// whether it is where a page shows a secret once.
type Shown<'a> = (&'a Value, Option<(&'a str, &'a str)>, bool);

/// Every node a snapshot would show a line for, in document order, with its
/// nearest shown ancestor that has a name, for context.
fn shown_nodes(nodes: &[Value]) -> Vec<Shown<'_>> {
    let by_id: HashMap<&str, &Value> =
        nodes.iter().filter_map(|n| Some((n.get("nodeId")?.as_str()?, n))).collect();
    let zones = super::shown_once::copy_zones(nodes);
    let mut out = Vec::new();
    let root = nodes.iter().find(|n| n.get("parentId").is_none()).or_else(|| nodes.first());
    // (node, parent's name, hide text, named ancestor, in a zone): iterative,
    // children pushed in reverse so they come off in document order.
    type Pending<'a> = (&'a Value, &'a str, bool, Option<(&'a str, &'a str)>, bool);
    let mut stack: Vec<Pending> = root.map(|r| (r, "", false, None, false)).into_iter().collect();
    while let Some((node, parent_name, hide_text, context, in_zone)) = stack.pop() {
        let role = str_of(node, "role");
        let name = str_of(node, "name").trim();
        let in_zone = in_zone || super::shown_once::starts_zone(node, &zones);
        let (mut name_for_children, mut context_for_children) = (parent_name, context);
        if !is_transparent(node, role, name, hide_text, parent_name) {
            out.push((node, context, in_zone));
            name_for_children = name;
            if !name.is_empty() {
                context_for_children = Some((if role == "StaticText" { "text" } else { role }, name));
            }
        }
        let hide = hide_text || TEXT_SHOWN_ELSEWHERE.contains(&role);
        if let Some(kids) = node.get("childIds").and_then(|v| v.as_array()) {
            for k in kids.iter().rev() {
                if let Some(c) = k.as_str().and_then(|id| by_id.get(id)) {
                    stack.push((c, name_for_children, hide, context_for_children, in_zone));
                }
            }
        }
    }
    out
}

/// The nodes that may match `q` before their markup is read, in document order.
pub fn find_candidates<'a>(nodes: &'a [Value], q: &ElementQuery) -> Vec<&'a Value> {
    // Matched with a split secret joined back together, as `find` shows it.
    let joined = super::orphan_labels::prepared(nodes);
    let by_id = ids_of(&joined);
    let zones = super::shown_once::copy_zones(&joined);
    let ids: HashSet<String> = shown_nodes(&joined)
        .into_iter()
        .filter(|(n, _, in_zone)| q.matches(str_of(n, "role"), &matchable_name(n, *in_zone, &by_id, &zones, q), None, false))
        .filter_map(|(n, _, _)| Some(n.get("nodeId")?.as_str()?.to_string()))
        .collect();
    nodes.iter().filter(|n| n.get("nodeId").and_then(Value::as_str).is_some_and(|id| ids.contains(id))).collect()
}

/// The element a `scope` given by role and name narrows a snapshot to: the
/// first match, as `find` would list it. A word given alone that is a role as a
/// snapshot line writes it (`main`, `tabpanel`) is the first element with that
/// role; where there is none, it is a name.
pub fn first_match(nodes: &[Value], q: &ElementQuery) -> Option<i64> {
    let backend = |n: &Value| n.get("backendDOMNodeId").and_then(|v| v.as_i64());
    if q.role().is_none() && !q.exact {
        let word = q.name.trim();
        let by_role = ElementQuery { role: Some(word.to_string()), ..Default::default() };
        let found = find_candidates(nodes, &by_role)
            .into_iter()
            .filter(|n| shown_role(str_of(n, "role"), None) == word)
            .find_map(backend);
        if found.is_some() {
            return found;
        }
    }
    find_candidates(nodes, q).into_iter().find_map(backend)
}

/// `find`'s answer: the matching lines, the references on them, and how
/// many matched in all.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub text: String,
    pub refs: Vec<(String, i64)>,
    pub queries: Vec<(String, ElementQuery)>, // per ref: the find that handed it out
    /// Every match, shown or not: the text holds the first `MAX_FIND_MATCHES`.
    pub total: usize,
    /// The page's iframes, whose contents `find` doesn't search.
    pub frames: usize,
}

/// The lines of the elements matching `q`, as in a snapshot, with `(in <role> "<name>")`
/// naming the nearest named ancestor. References `{ref_prefix}e1`, …; top frame only.
pub fn find(nodes: &[Value], facts: &HashMap<i64, DomFacts>, q: &ElementQuery, ref_prefix: &str) -> Found {
    let mut found = Found { text: String::new(), refs: Vec::new(), queries: Vec::new(), total: 0, frames: 0 };
    let nodes = super::orphan_labels::prepared(nodes);
    let by_id = ids_of(&nodes);
    let zones = super::shown_once::copy_zones(&nodes);
    let counts = pair_counts(&nodes);
    for (node, context, in_zone) in shown_nodes(&nodes) {
        let role = str_of(node, "role");
        let name = str_of(node, "name").trim();
        if is_iframe_role(role) {
            found.frames += 1;
        }
        let backend = node.get("backendDOMNodeId").and_then(|v| v.as_i64());
        if !q.matches(role, &matchable_name(node, in_zone, &by_id, &zones, q), backend.and_then(|b| facts.get(&b)), true) {
            continue;
        }
        found.total += 1;
        if found.total > MAX_FIND_MATCHES {
            continue;
        }
        let r = (takes_ref(role, backend, facts) || (backend.is_some() && (masks_shown_once(node, role, name, in_zone) || super::picture_refs::is_code_picture(role, name) || super::picture_refs::asked_for(role, q.role().as_deref()))))
            .then(|| format!("{ref_prefix}e{}", found.refs.len() + 1));
        let mut line = line_for(node, role, name, backend, facts, r.as_deref(), 0, &[], in_zone, choice_is_secret(&by_id, facts, node));
        if let Some((in_role, in_name)) = context {
            line.push_str(&format!(" (in {in_role} {})", quote(&super::shown_once::mask_where(in_name, in_zone))));
        }
        if let (Some(r), Some(b)) = (r, backend) {
            // The re-find query is this node's exact role and name, and only
            // when exactly one node carries the pair (see `hand_out`): the
            // find's own query may name a whole result set.
            if counts.get(&(role.to_string(), name.to_string())) == Some(&1) {
                found.queries.push((r.clone(), ElementQuery { role: Some(role.to_string()), name: name.to_string(), exact: true }));
            }
            found.refs.push((r, b));
        }
        found.text.push_str(&line);
        found.text.push('\n');
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn n(id: &str, parent: Option<&str>, role: &str, name: &str, backend: Option<i64>, kids: &[&str]) -> Value {
        let mut v = json!({
            "nodeId": id,
            "role": { "type": "role", "value": role },
            "name": { "type": "computedString", "value": name },
            "childIds": kids,
            "ignored": false,
        });
        if let Some(p) = parent {
            v["parentId"] = json!(p);
        }
        if let Some(b) = backend {
            v["backendDOMNodeId"] = json!(b);
        }
        v
    }

    fn facts(pairs: &[(i64, &str, &[(&str, &str)])]) -> HashMap<i64, DomFacts> {
        pairs
            .iter()
            .map(|(b, tag, attrs)| {
                (
                    *b,
                    DomFacts {
                        local_name: tag.to_string(),
                        attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
                        label: String::new(),
                    },
                )
            })
            .collect()
    }

    /// Facts for every backend id given, as plain text inputs.
    fn plain(ids: &[i64]) -> HashMap<i64, DomFacts> {
        ids.iter().map(|b| (*b, DomFacts { local_name: "input".into(), attrs: HashMap::new(), label: String::new() })).collect()
    }

    #[test]
    fn a_long_closed_dropdown_shows_its_option_count_not_the_options() {
        let kids: Vec<String> = (0..20).map(|i| format!("o{i}")).collect();
        let kid_refs: Vec<&str> = kids.iter().map(String::as_str).collect();
        let mut nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2"]),
            n("2", Some("1"), "combobox", "State", Some(20), &["3"]),
            n("3", Some("2"), "MenuListPopup", "", Some(30), &kid_refs),
        ];
        nodes.extend(kids.iter().enumerate().map(|(i, id)| n(id, Some("3"), "option", &format!("State {i}"), Some(100 + i as i64), &[])));
        let s = render(&nodes, &plain(&[20]), None, "");
        assert!(s.text.contains("[20 options]"), "{}", s.text);
        assert!(!s.text.contains("State 7"), "{}", s.text);
        // Scoped to the dropdown, its options are listed.
        let scoped = render(&nodes, &plain(&[20]), Some(20), "e2.");
        assert!(scoped.text.contains("State 7"), "{}", scoped.text);
    }

    #[test]
    fn a_field_whose_type_was_not_checked_never_shows_its_value() {
        // Fail closed: no facts (the lookup was capped or failed) means it
        // could be a password field.
        let mut f = n("2", Some("1"), "textbox", "Code", Some(20), &[]);
        f["value"] = json!({ "type": "string", "value": "123456" });
        let nodes = vec![n("1", None, "RootWebArea", "", Some(1), &["2"]), f];
        let s = render(&nodes, &HashMap::new(), None, "");
        assert!(!s.text.contains("123456"), "{}", s.text);
        assert!(s.text.contains("[value hidden"), "{}", s.text);
    }

    #[test]
    fn subtree_collects_one_branch_in_document_order() {
        let nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2", "3"]),
            n("2", Some("1"), "form", "", Some(2), &["4", "5"]),
            n("3", Some("1"), "textbox", "Outside", Some(3), &[]),
            n("4", Some("2"), "textbox", "A", Some(4), &[]),
            n("5", Some("2"), "textbox", "B", Some(5), &[]),
        ];
        let ids: Vec<i64> = subtree(&nodes, 2).iter().filter_map(|n| n["backendDOMNodeId"].as_i64()).collect();
        assert_eq!(ids, vec![2, 4, 5]);
        assert!(subtree(&nodes, 99).is_empty());
    }

    #[test]
    fn scoped_references_carry_their_prefix_from_the_start() {
        // A page can't spoof a reference by putting "[ref=e1]" in its text:
        // references are generated with their final names, never rewritten.
        let nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2"]),
            n("2", Some("1"), "form", "Login [ref=e1]", Some(2), &["3"]),
            n("3", Some("2"), "button", "Go", Some(3), &[]),
        ];
        let s = render(&nodes, &HashMap::new(), Some(2), "e4.");
        assert_eq!(s.text, "- form \"Login [ref=e1]\"\n  - button \"Go\" [ref=e4.e1]\n");
        assert_eq!(s.refs, vec![("e4.e1".to_string(), 3)]);
    }

    #[test]
    fn a_form_renders_with_references_on_what_can_be_acted_on() {
        let mut email = n("4", Some("2"), "textbox", "Email", Some(40), &[]);
        email["properties"] = json!([{ "name": "required", "value": { "type": "boolean", "value": true } }]);
        email["value"] = json!({ "type": "string", "value": "a@b.c" });
        let mut agree = n("5", Some("2"), "checkbox", "I agree", Some(50), &[]);
        agree["properties"] = json!([{ "name": "checked", "value": { "type": "tristate", "value": "false" } }]);
        let mut h = n("3", Some("2"), "heading", "Submit a file", Some(30), &["7"]);
        h["properties"] = json!([{ "name": "level", "value": { "type": "integer", "value": 1 } }]);
        let nodes = vec![
            n("1", None, "RootWebArea", "Page", Some(1), &["2"]),
            n("2", Some("1"), "generic", "", Some(2), &["3", "4", "5", "6"]),
            h,
            email,
            agree,
            n("6", Some("2"), "button", "Continue", Some(60), &[]),
            n("7", Some("3"), "StaticText", "Submit a file", None, &[]),
        ];
        let s = render(&nodes, &plain(&[40]), None, "");
        assert_eq!(
            s.text,
            "- heading \"Submit a file\" [level=1]\n\
             - textbox \"Email\" [ref=e1] [required] value=\"a@b.c\"\n\
             - checkbox \"I agree\" [ref=e2] [checked=false]\n\
             - button \"Continue\" [ref=e3]\n"
        );
        assert_eq!(s.refs, vec![("e1".into(), 40), ("e2".into(), 50), ("e3".into(), 60)]);
        assert_eq!(s.queries.iter().map(|(r, q)| (r.as_str(), q.role.as_deref(), q.name.as_str(), q.exact)).collect::<Vec<_>>(), vec![("e1", Some("textbox"), "Email", true), ("e2", Some("checkbox"), "I agree", true), ("e3", Some("button"), "Continue", true)]);
        assert!(!s.truncated);
    }

    #[test]
    fn label_text_and_field_text_are_not_repeated() {
        let mut name = n("4", Some("3"), "textbox", "Your name", Some(40), &["5"]);
        name["value"] = json!({ "type": "string", "value": "Lark" });
        let nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2"]),
            n("2", Some("1"), "LabelText", "", Some(2), &["6", "3"]),
            n("3", Some("2"), "generic", "", Some(3), &["4"]),
            name,
            n("5", Some("4"), "StaticText", "Lark", None, &[]),
            n("6", Some("2"), "StaticText", "Your name", None, &[]),
        ];
        let s = render(&nodes, &plain(&[40]), None, "");
        assert_eq!(s.text, "- textbox \"Your name\" [ref=e1] value=\"Lark\"\n");
    }

    #[test]
    fn a_password_field_is_marked_secret_and_its_value_never_shown() {
        let mut pw = n("2", Some("1"), "textbox", "Password", Some(20), &[]);
        pw["value"] = json!({ "type": "string", "value": "hunter2" });
        let nodes = vec![n("1", None, "RootWebArea", "", Some(1), &["2"]), pw];
        let f = facts(&[(20, "input", &[("type", "password")])]);
        let s = render(&nodes, &f, None, "");
        assert!(s.text.contains("[secret"), "{}", s.text);
        assert!(!s.text.contains("hunter2"), "{}", s.text);
    }

    #[test]
    fn a_file_input_is_named_as_one_and_gets_a_reference() {
        let nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2"]),
            n("2", Some("1"), "button", "Select the file", Some(20), &[]),
        ];
        let f = facts(&[(20, "input", &[("type", "file")])]);
        let s = render(&nodes, &f, None, "");
        assert_eq!(s.text, "- file input \"Select the file\" [ref=e1]\n");
    }

    #[test]
    fn scope_narrows_to_one_subtree() {
        let nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2", "3"]),
            n("2", Some("1"), "form", "Login", Some(2), &["4"]),
            n("3", Some("1"), "link", "Elsewhere", Some(3), &[]),
            n("4", Some("2"), "button", "Go", Some(4), &[]),
        ];
        let s = render(&nodes, &HashMap::new(), Some(2), "");
        assert_eq!(s.text, "- form \"Login\"\n  - button \"Go\" [ref=e1]\n");
    }

    #[test]
    fn a_huge_page_is_truncated_with_a_hint() {
        let mut nodes = vec![];
        let kids: Vec<String> = (0..4000).map(|i| format!("c{i}")).collect();
        let kid_refs: Vec<&str> = kids.iter().map(String::as_str).collect();
        nodes.push(n("root", None, "RootWebArea", "", Some(1), &kid_refs));
        for (i, k) in kids.iter().enumerate() {
            nodes.push(n(k, Some("root"), "link", &format!("Link number {i} with a fairly long name"), Some(10 + i as i64), &[]));
        }
        let s = render(&nodes, &HashMap::new(), None, "");
        assert!(s.truncated);
        assert!(s.text.len() <= MAX_SNAPSHOT_BYTES + 200);
        assert!(s.text.ends_with("use find (a role and name), or pass `scope` (a reference, or a role and quoted name) to read one part of the page\n"));
    }

    #[test]
    fn a_checkbox_hidden_behind_its_label_gets_a_line_and_a_reference() {
        // <label><input type=checkbox style="display:none"><span class=cr></span><b>Short Form Good Standing</b></label>
        let mut nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2"]),
            n("2", Some("1"), "cell", "Short Form Good Standing (Check if Additional Language Required)", Some(2), &["3", "5"]),
            n("3", Some("2"), "LabelText", "", Some(20), &["4"]),
            n("4", Some("3"), "StaticText", "Short Form Good Standing", None, &[]),
            n("5", Some("2"), "link", "", Some(30), &[]),
        ];
        let choice = |label_backend| HiddenChoice {
            input_backend: 21,
            label_backend,
            file: false,
            radio: false,
            name: "Short Form Good Standing".into(),
            checked: false,
            disabled: false,
        };
        add_hidden_choices(&mut nodes, &[choice(20)]);
        let s = render(&nodes, &HashMap::new(), None, "");
        assert!(s.text.contains("  - checkbox \"Short Form Good Standing\" [ref=e1] [checked=false]\n"), "{}", s.text);
        assert_eq!(s.refs[0], ("e1".to_string(), 21), "the reference is the input's");
        // The checkbox comes before the help link beside it.
        assert!(s.text.find("checkbox").unwrap() < s.text.find("- link").unwrap(), "{}", s.text);

        // A label missing from the tree: the checkbox still gets a line, at the end.
        let mut nodes = vec![n("1", None, "RootWebArea", "", Some(1), &["2"]), n("2", Some("1"), "button", "Next", Some(2), &[])];
        add_hidden_choices(&mut nodes, &[HiddenChoice { radio: true, checked: true, ..choice(99) }]);
        let s = render(&nodes, &HashMap::new(), None, "");
        let lines: Vec<&str> = s.text.lines().collect();
        assert_eq!(lines.last().copied(), Some("- radio \"Short Form Good Standing\" [ref=e2] [checked]"), "{}", s.text);
    }

    #[test]
    fn a_hidden_file_input_is_listed_as_one_and_find_can_locate_it() {
        // <label class=drop>Drop files<input type=file hidden></label>: no box of its own.
        let mut nodes = vec![
            n("1", None, "RootWebArea", "", Some(1), &["2"]),
            n("2", Some("1"), "generic", "", Some(2), &[]),
        ];
        let hidden = HiddenChoice {
            input_backend: 21,
            label_backend: 2,
            file: true,
            radio: false,
            name: "Upload your passport".into(),
            checked: false,
            disabled: false,
        };
        add_hidden_choices(&mut nodes, &[hidden]);
        let input = DomFacts { local_name: "input".into(), attrs: HashMap::from([("type".to_string(), "file".to_string())]), label: String::new() };
        let facts = HashMap::from([(21, input)]);
        let s = render(&nodes, &facts, None, "");
        assert!(s.text.contains("- file input (hidden) \"Upload your passport\" [ref=e1]"), "{}", s.text);
        assert!(!s.text.contains("[checked"), "a file input has no checked state: {}", s.text);
        assert_eq!(s.refs[0], ("e1".to_string(), 21), "the reference is the input's");
        let found = find(&nodes, &facts, &q(Some("file input"), "passport", false), "n1");
        assert_eq!(found.refs.len(), 1, "{:?}", found.text);
    }

    #[test]
    fn a_secret_mark_says_why() {
        let nodes = vec![
            n("root", None, "RootWebArea", "", None, &["pw"]),
            n("pw", Some("root"), "textbox", "Your SSN", Some(7), &[]),
        ];
        let mut facts = HashMap::new();
        facts.insert(7, DomFacts { local_name: "input".into(), attrs: HashMap::new(), label: "Your SSN".into() });
        let s = render(&nodes, &facts, None, "");
        assert!(
            s.text.contains("[secret: fill only a value you were given, else ask the user; its name or label says Social Security or taxpayer ID number]"),
            "{}",
            s.text
        );
    }

    #[test]
    fn a_tax_id_field_is_marked_secret_in_the_snapshot_and_its_value_hidden() {
        let nodes = vec![
            n("root", None, "RootWebArea", "", Some(1), &["tin"]),
            {
                let mut v = n("tin", Some("root"), "textbox", "Taxpayer's TIN", Some(7), &[]);
                v["value"] = json!({ "type": "string", "value": "123456789" });
                v
            },
        ];
        let mut facts = HashMap::new();
        facts.insert(
            7,
            DomFacts { local_name: "input".into(), attrs: HashMap::new(), label: "Taxpayer's TIN".into() },
        );
        let s = render(&nodes, &facts, None, "");
        assert!(s.text.contains("[secret: fill only a value you were given, else ask the user;"), "{}", s.text);
        assert!(!s.text.contains("123456789"), "{}", s.text);
    }

    fn frame_page() -> (Vec<Value>, FrameTree) {
        let top = vec![
            n("root", None, "RootWebArea", "", Some(1), &["b", "ifr", "c"]),
            n("b", Some("root"), "button", "Top button", Some(2), &[]),
            n("ifr", Some("root"), "Iframe", "Application form", Some(3), &[]),
            n("c", Some("root"), "link", "Top link", Some(4), &[]),
        ];
        let mut inner_nodes = vec![
            n("r", None, "RootWebArea", "", Some(1), &["h", "t", "go"]),
            n("h", Some("r"), "heading", "Step 3", Some(2), &[]),
            n("t", Some("r"), "textbox", "Taxpayer's TIN", Some(10), &[]),
            n("go", Some("r"), "button", "Next", Some(11), &[]),
        ];
        inner_nodes[2]["value"] = json!({ "type": "string", "value": "123456789" });
        let mut facts = HashMap::new();
        facts.insert(10, DomFacts { local_name: "input".into(), attrs: HashMap::new(), label: "Taxpayer's TIN".into() });
        let frame = FrameTree {
            ordinal: 1,
            parent: 0,
            owner_backend: Some(3),
            origin: "https://forms.example.gov".into(),
            cross_origin: true,
            nodes: inner_nodes,
            facts,
            note: None,
            blocked: false,
        };
        (top, frame)
    }

    #[test]
    fn an_iframe_the_page_marks_presentational_still_shows_its_tree() {
        // The Azure portal's blades: `<iframe role="presentation">` is `IframePresentational`.
        let (mut top, frame) = frame_page();
        top[2]["role"] = json!({ "type": "role", "value": "IframePresentational" });
        let s = render_with_frames(&top, &HashMap::new(), None, "", &[frame]);
        let lines: Vec<&str> = s.text.lines().collect();
        assert_eq!(
            lines[1],
            "- IframePresentational \"Application form\" [frame=f1 origin=https://forms.example.gov cross-origin]"
        );
        assert!(lines[3].starts_with("  - textbox \"Taxpayer's TIN\" [ref=f1e1]"), "{}", lines[3]);
        assert!(is_iframe_role("Iframe") && is_iframe_role("IframePresentational") && !is_iframe_role("generic"));
    }

    #[test]
    fn an_iframes_tree_is_shown_under_it_with_frame_prefixed_references() {
        let (top, frame) = frame_page();
        let s = render_with_frames(&top, &HashMap::new(), None, "", &[frame]);
        let lines: Vec<&str> = s.text.lines().collect();
        assert_eq!(lines[0], "- button \"Top button\" [ref=e1]");
        assert_eq!(
            lines[1],
            "- Iframe \"Application form\" [frame=f1 origin=https://forms.example.gov cross-origin]"
        );
        assert_eq!(lines[2], "  - heading \"Step 3\"");
        assert!(lines[3].starts_with("  - textbox \"Taxpayer's TIN\" [ref=f1e1]"), "{}", lines[3]);
        assert_eq!(lines[4], "  - button \"Next\" [ref=f1e2]");
        assert_eq!(lines[5], "- link \"Top link\" [ref=e2]", "top-frame numbering carries on after the frame");
        assert_eq!(
            s.refs.iter().map(|(r, b)| (r.as_str(), *b)).collect::<Vec<_>>(),
            vec![("e1", 2), ("f1e1", 10), ("f1e2", 11), ("e2", 4)]
        );
        assert_eq!(s.ref_frames, vec![("f1e1".to_string(), 1), ("f1e2".to_string(), 1)]);
    }

    #[test]
    fn a_secret_field_inside_a_frame_is_marked_and_its_value_hidden() {
        let (top, frame) = frame_page();
        let s = render_with_frames(&top, &HashMap::new(), None, "", &[frame]);
        assert!(s.text.contains("[secret: fill only a value you were given, else ask the user;"), "{}", s.text);
        assert!(!s.text.contains("123456789"), "{}", s.text);
    }

    #[test]
    fn a_blocked_frame_shows_its_contents_but_hands_out_no_references() {
        let (top, mut frame) = frame_page();
        frame.blocked = true;
        let s = render_with_frames(&top, &HashMap::new(), None, "", &[frame]);
        assert!(s.text.contains("Step 3"), "{}", s.text);
        assert!(s.text.contains("[blocked: this site isn't on the pane's allowed list"), "{}", s.text);
        assert!(s.text.contains("open the pane with https://forms.example.gov in allowed_origins"), "names the site to add: {}", s.text);
        assert!(!s.text.contains("[ref=f1"), "{}", s.text);
        assert!(s.refs.iter().all(|(r, _)| !r.starts_with("f1")), "{:?}", s.refs);
        assert!(s.text.contains("[ref=e1]") && s.text.contains("[ref=e2]"), "the top frame keeps its references: {}", s.text);
    }

    #[test]
    fn a_frame_that_isnt_shown_says_why_on_its_own_line() {
        let (top, mut frame) = frame_page();
        frame.note = Some("not shown: over the frame limit".into());
        frame.nodes.clear();
        let s = render_with_frames(&top, &HashMap::new(), None, "", &[frame]);
        assert!(s.text.contains("- Iframe \"Application form\" [frame=f1 not shown: over the frame limit]"), "{}", s.text);
        assert!(!s.text.contains("Step 3"));
    }

    #[test]
    fn a_frame_inside_a_frame_nests_and_numbers_its_own_references() {
        let (top, outer) = frame_page();
        let mut outer = outer;
        // The outer frame's tree gets an iframe of its own (backend 12) ...
        outer.nodes.push(n("deep", Some("r"), "Iframe", "Inner", Some(12), &[]));
        outer.nodes[0]["childIds"] = json!(["h", "t", "go", "deep"]);
        // ... holding a text field.
        let inner = FrameTree {
            ordinal: 2,
            parent: 1,
            owner_backend: Some(12),
            origin: "https://other.example".into(),
            cross_origin: true,
            nodes: vec![
                n("r", None, "RootWebArea", "", Some(1), &["x"]),
                n("x", Some("r"), "textbox", "City", Some(20), &[]),
            ],
            facts: HashMap::from([(20, DomFacts { local_name: "input".into(), attrs: HashMap::new(), label: String::new() })]),
            note: None,
            blocked: false,
        };
        let s = render_with_frames(&top, &HashMap::new(), None, "", &[outer, inner]);
        assert!(s.text.contains("    - textbox \"City\" [ref=f2e1]"), "{}", s.text);
        assert!(s.text.contains("  - Iframe \"Inner\" [frame=f2 origin=https://other.example cross-origin]"), "{}", s.text);
    }

    #[test]
    fn an_iframe_with_no_frame_read_stays_a_bare_line() {
        let (top, _) = frame_page();
        let s = render_with_frames(&top, &HashMap::new(), None, "", &[]);
        assert!(s.text.contains("- Iframe \"Application form\"\n"), "{}", s.text);
        assert!(s.ref_frames.is_empty());
    }

    /// Every reference handed out is on a line the agent reads, once.
    fn assert_every_ref_is_shown(s: &Snapshot) {
        for (r, _) in &s.refs {
            assert_eq!(s.text.matches(&format!("[ref={r}]")).count(), 1, "{r} is in the table but not in the text once");
        }
        assert_eq!(s.text.matches("[ref=").count(), s.refs.len(), "a line shows a reference the table doesn't have");
    }

    #[test]
    fn no_reference_is_handed_out_for_a_line_cut_by_the_cap() {
        // Many sizes, so the line that crosses the cap falls on every kind of
        // boundary: a link, a field with a value, a heading without a ref.
        for name_len in [5usize, 17, 40, 61, 99, 150] {
            let count = MAX_SNAPSHOT_BYTES / (name_len + 10) + 50;
            let kids: Vec<String> = (0..count).map(|i| format!("c{i}")).collect();
            let kid_refs: Vec<&str> = kids.iter().map(String::as_str).collect();
            let mut nodes = vec![n("root", None, "RootWebArea", "", Some(1), &kid_refs)];
            let mut ids = Vec::new();
            for (i, k) in kids.iter().enumerate() {
                let role = ["link", "textbox", "heading", "button"][i % 4];
                let name = format!("{i:05}{}", "x".repeat(name_len));
                let mut node = n(k, Some("root"), role, &name, Some(10 + i as i64), &[]);
                if role == "textbox" {
                    node["value"] = json!({ "type": "string", "value": "v" });
                    ids.push(10 + i as i64);
                }
                nodes.push(node);
            }
            let s = render(&nodes, &plain(&ids), None, "");
            assert!(s.truncated, "{name_len}: the fixture should be over the cap");
            assert_every_ref_is_shown(&s);
        }
        // And when nothing is cut.
        let (top, frame) = frame_page();
        assert_every_ref_is_shown(&render_with_frames(&top, &HashMap::new(), None, "", &[frame]));
    }

    /// A page with a dialog, a toolbar, text, a password field and an iframe.
    fn find_page() -> (Vec<Value>, HashMap<i64, DomFacts>) {
        let mut pw = n("pw", Some("form"), "textbox", "Password", Some(31), &[]);
        pw["value"] = json!({ "type": "string", "value": "hunter2" });
        let mut title = n("title", Some("dlg"), "textbox", "Title", Some(21), &[]);
        title["value"] = json!({ "type": "string", "value": "Draft one" });
        let nodes = vec![
            n("root", None, "RootWebArea", "Page", Some(1), &["bar", "p", "dlg", "form", "ifr"]),
            n("bar", Some("root"), "toolbar", "Actions", Some(10), &["sd", "si", "upl"]),
            n("sd", Some("bar"), "button", "Save draft", Some(11), &["sdt"]),
            n("sdt", Some("sd"), "StaticText", "Save draft", None, &[]),
            n("si", Some("bar"), "link", "Saved   items", Some(12), &[]),
            n("upl", Some("bar"), "button", "Attach", Some(13), &[]),
            n("p", Some("root"), "paragraph", "", Some(14), &["pt"]),
            n("pt", Some("p"), "StaticText", "Save your work often", None, &[]),
            n("dlg", Some("root"), "dialog", "Edit item", Some(20), &["g"]),
            n("g", Some("dlg"), "generic", "", Some(19), &["title", "save", "cancel"]),
            title,
            n("save", Some("g"), "button", "Save", Some(22), &[]),
            n("cancel", Some("g"), "button", "Cancel", Some(23), &[]),
            n("form", Some("root"), "form", "", Some(30), &["pw"]),
            pw,
            n("ifr", Some("root"), "Iframe", "Payment", Some(40), &[]),
        ];
        let mut f = plain(&[21]);
        f.extend(facts(&[(31, "input", &[("type", "password")]), (13, "input", &[("type", "file")]), (11, "button", &[]), (22, "button", &[])]));
        (nodes, f)
    }

    fn q(role: Option<&str>, name: &str, exact: bool) -> ElementQuery {
        ElementQuery { role: role.map(str::to_string), name: name.to_string(), exact }
    }

    #[test]
    fn a_duplicated_role_and_name_gets_no_refind_query_in_a_snapshot_or_a_find() {
        let nodes = vec![n("root", None, "RootWebArea", "Page", Some(1), &["a", "b", "c"]), n("a", Some("root"), "button", "Delete", Some(2), &[]), n("b", Some("root"), "button", "Delete", Some(3), &[]), n("c", Some("root"), "button", "Save", Some(4), &[])];
        let snap = render(&nodes, &HashMap::new(), None, "");
        assert_eq!(snap.refs.len(), 3);
        assert_eq!(snap.queries.len(), 1, "only the lone Save may be re-found: {:?}", snap.queries);
        let found = find(&nodes, &HashMap::new(), &q(Some("button"), "Delete", false), "n1");
        assert_eq!(found.refs.len(), 2);
        assert!(found.queries.is_empty(), "a find's own query names a result set, not one element");
    }

    #[test]
    fn find_returns_only_matching_lines_with_references_and_context() {
        let (nodes, f) = find_page();
        let found = find(&nodes, &f, &q(None, "SAVE", false), "n1");
        assert_eq!(
            found.text,
            "- button \"Save draft\" [ref=n1e1] (in toolbar \"Actions\")\n\
             - link \"Saved items\" [ref=n1e2] (in toolbar \"Actions\")\n\
             - button \"Save\" [ref=n1e3] (in dialog \"Edit item\")\n"
        );
        assert_eq!(found.refs, vec![("n1e1".into(), 11), ("n1e2".into(), 12), ("n1e3".into(), 22)]);
        assert_eq!((found.total, found.frames), (3, 1));
    }

    #[test]
    fn find_narrows_by_role_in_any_case_and_by_the_exact_name() {
        let (nodes, f) = find_page();
        let by_role = find(&nodes, &f, &q(Some("Button"), "save", false), "n2");
        assert_eq!(by_role.refs.iter().map(|(_, b)| *b).collect::<Vec<_>>(), vec![11, 22]);
        let exact = find(&nodes, &f, &q(None, "Save", true), "n3");
        assert_eq!(exact.refs, vec![("n3e1".into(), 22)]);
        // Exact is the whole name as written, spaces aside.
        assert_eq!(find(&nodes, &f, &q(None, "save", true), "n4").total, 0);
        assert_eq!(find(&nodes, &f, &q(None, " Saved items ", true), "n4").total, 1);
        // A role alone lists every element of that role.
        assert_eq!(find(&nodes, &f, &q(Some("dialog"), "", false), "n5").text, "- dialog \"Edit item\"\n");
        // Exact with no name is still a role alone, not "nameless only".
        assert_eq!(find(&nodes, &f, &q(Some("dialog"), "", true), "n6").text, "- dialog \"Edit item\"\n");
    }

    #[test]
    fn find_shows_text_only_when_asked_for_and_it_takes_no_reference() {
        let (nodes, f) = find_page();
        assert!(!find(&nodes, &f, &q(None, "your work", false), "n1").text.contains("text"));
        let text = find(&nodes, &f, &q(Some("text"), "your work", false), "n1");
        assert_eq!(text.text, "- text \"Save your work often\"\n");
        assert!(text.refs.is_empty());
    }

    #[test]
    fn find_masks_secret_fields_like_a_snapshot() {
        let (nodes, f) = find_page();
        let pw = find(&nodes, &f, &q(None, "password", false), "n1");
        assert!(pw.text.contains("[secret: fill only a value you were given, else ask the user;"), "{}", pw.text);
        assert!(!pw.text.contains("hunter2"), "{}", pw.text);
        // A field whose markup wasn't read keeps its value hidden.
        let unread = find(&nodes, &HashMap::new(), &q(None, "title", false), "n1");
        assert!(unread.text.contains("[value hidden"), "{}", unread.text);
        assert!(!unread.text.contains("Draft one"), "{}", unread.text);
        let read = find(&nodes, &f, &q(None, "title", false), "n1");
        assert!(read.text.contains("value=\"Draft one\""), "{}", read.text);
    }

    #[test]
    fn find_names_a_file_input_by_its_shown_role() {
        let (nodes, f) = find_page();
        // Before the markup is read every button may be one ...
        let maybe: Vec<i64> = find_candidates(&nodes, &q(Some("file input"), "", false))
            .iter()
            .filter_map(|n| n["backendDOMNodeId"].as_i64())
            .collect();
        assert_eq!(maybe, vec![11, 13, 22, 23]);
        // ... after, only the real one is listed, and as a file input.
        let found = find(&nodes, &f, &q(Some("file input"), "", false), "n1");
        assert_eq!(found.text, "- file input \"Attach\" [ref=n1e1] (in toolbar \"Actions\")\n");
        assert_eq!(find(&nodes, &f, &q(Some("button"), "attach", false), "n1").total, 0);
    }

    #[test]
    fn find_shows_at_most_twenty_and_counts_the_rest() {
        let kids: Vec<String> = (0..30).map(|i| format!("b{i}")).collect();
        let kid_refs: Vec<&str> = kids.iter().map(String::as_str).collect();
        let mut nodes = vec![n("root", None, "RootWebArea", "", Some(1), &kid_refs)];
        for (i, k) in kids.iter().enumerate() {
            nodes.push(n(k, Some("root"), "menuitem", &format!("Delete item {i}"), Some(100 + i as i64), &[]));
        }
        let found = find(&nodes, &HashMap::new(), &q(Some("menuitem"), "delete", false), "n7");
        assert_eq!(found.total, 30);
        assert_eq!(found.refs.len(), MAX_FIND_MATCHES);
        assert_eq!(found.text.lines().count(), MAX_FIND_MATCHES);
        assert_eq!(found.refs.last().unwrap().0, "n7e20");
    }

    #[test]
    fn a_name_on_the_page_cant_pass_for_a_reference() {
        let nodes = vec![
            n("root", None, "RootWebArea", "", Some(1), &["b"]),
            n("b", Some("root"), "button", "Go [ref=e1]", Some(2), &[]),
        ];
        let found = find(&nodes, &HashMap::new(), &q(None, "go", false), "n1");
        assert_eq!(found.text, "- button \"Go [ref=e1]\" [ref=n1e1]\n");
    }

    #[test]
    fn a_scope_by_name_is_the_first_match() {
        let (nodes, _) = find_page();
        assert_eq!(first_match(&nodes, &q(Some("dialog"), "edit", false)), Some(20));
        assert_eq!(first_match(&nodes, &q(None, "save", false)), Some(11));
        assert_eq!(first_match(&nodes, &q(Some("dialog"), "nothing like it", false)), None);
        assert_eq!(q(Some("Dialog"), "Edit item", false).describe(), "dialog \"Edit item\"");
    }

    #[test]
    fn a_bare_role_scopes_to_the_first_element_with_it() {
        let nodes = vec![
            n("root", None, "RootWebArea", "", Some(1), &["m", "p1", "p2", "b"]),
            n("m", Some("root"), "main", "", Some(30), &[]),
            n("p1", Some("root"), "tabpanel", "Files", Some(31), &[]),
            n("p2", Some("root"), "tabpanel", "Domain main", Some(32), &[]),
            n("b", Some("root"), "button", "Search", Some(33), &[]),
        ];
        assert_eq!(first_match(&nodes, &q(None, "main", false)), Some(30), "the role comes before a name holding the word");
        assert_eq!(first_match(&nodes, &q(None, "tabpanel", false)), Some(31));
        // A word that is no role on the page is still a name, and so is one not written as a snapshot writes the role.
        assert_eq!(first_match(&nodes, &q(None, "files", false)), Some(31));
        assert_eq!(first_match(&nodes, &q(None, "Main", false)), Some(32));
        assert_eq!(first_match(&nodes, &q(None, "Search", false)), Some(33));
        // A role with a name is as it was, and nothing matching is still nothing.
        assert_eq!(first_match(&nodes, &q(Some("tabpanel"), "main", false)), Some(32));
        assert_eq!(first_match(&nodes, &q(None, "navigation", false)), None);
    }

    #[test]
    fn a_fields_length_limits_and_pattern_show_on_its_line() {
        let nodes = vec![
            n("root", None, "RootWebArea", "", Some(1), &["a", "b", "c"]),
            n("a", Some("root"), "textbox", "Restrictions", Some(2), &[]),
            n("b", Some("root"), "textbox", "ZIP", Some(3), &[]),
            n("c", Some("root"), "textbox", "Name", Some(4), &[]),
        ];
        let f = facts(&[
            (2, "textarea", &[("maxlength", "350")]),
            (3, "input", &[("minlength", "5"), ("maxlength", "9"), ("pattern", "[0-9]{5,9}")]),
            (4, "input", &[("maxlength", "lots")]),
        ]);
        let s = render(&nodes, &f, None, "");
        assert!(s.text.contains("textbox \"Restrictions\" [ref=e1] [maxlength=350]"), "{}", s.text);
        assert!(s.text.contains("textbox \"ZIP\" [ref=e2] [maxlength=9] [minlength=5] [pattern=\"[0-9]{5,9}\"]"), "{}", s.text);
        assert!(s.text.contains("textbox \"Name\" [ref=e3]\n"), "an invalid maxlength is not shown: {}", s.text);
    }

    #[test]
    fn limits_are_shown_and_enforced_only_where_the_browser_applies_them() {
        let f = |tag: &str, attrs: &[(&str, &str)]| DomFacts {
            local_name: tag.into(),
            attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            label: String::new(),
        };
        let number = f("input", &[("type", "number"), ("maxlength", "2")]);
        assert_eq!(limits_of(&number), "");
        assert_eq!(max_length(&number), None, "a number input ignores maxlength");
        assert_eq!(max_length(&f("input", &[("type", "date"), ("maxlength", "4")])), None);
        assert_eq!(max_length(&f("div", &[("contenteditable", "true"), ("maxlength", "4")])), None);
        assert_eq!(max_length(&f("input", &[("type", "email"), ("maxlength", "40")])), Some(40));
        assert_eq!(max_length(&f("input", &[("type", "bogus"), ("maxlength", "5")])), Some(5), "an unknown type is text");
        assert_eq!(limits_of(&f("textarea", &[("maxlength", "9"), ("pattern", "x")])), " [maxlength=9]", "a textarea has no pattern");
    }

    #[test]
    fn a_summary_gets_a_reference_so_a_section_can_be_opened() {
        let nodes = vec![
            n("root", None, "RootWebArea", "", Some(1), &["d"]),
            n("d", Some("root"), "DisclosureTriangle", "Market Values", Some(2), &[]),
        ];
        let s = render(&nodes, &HashMap::new(), None, "");
        assert!(s.text.contains("- DisclosureTriangle \"Market Values\" [ref=e1]"), "{}", s.text);
    }

    #[test]
    fn a_date_input_is_one_field_with_its_value_not_three_spin_buttons() {
        let mut date = n("d", Some("root"), "Date", "Date of transfer", Some(2), &["m", "dd", "y"]);
        date["value"] = json!({ "type": "string", "value": "2026-10-15" });
        let nodes = vec![
            n("root", None, "RootWebArea", "", Some(1), &["d"]),
            date,
            n("m", Some("d"), "spinbutton", "Month", Some(3), &[]),
            n("dd", Some("d"), "spinbutton", "Day", Some(4), &[]),
            n("y", Some("d"), "spinbutton", "Year", Some(5), &[]),
        ];
        let facts = HashMap::from([(2, DomFacts::from_described(&json!({ "localName": "input", "attributes": ["type", "date"] })))]);
        let s = render(&nodes, &facts, None, "");
        assert!(s.text.contains("- Date \"Date of transfer\" [ref=e1] value=\"2026-10-15\""), "{}", s.text);
        assert!(!s.text.contains("spinbutton"), "{}", s.text);
        assert_eq!(s.refs, vec![("e1".to_string(), 2)]);
    }

    #[test]
    fn describe_node_facts_parse() {
        let d = DomFacts::from_described(&json!({ "localName": "INPUT", "attributes": ["type", "File", "Name", "upload"] }));
        assert!(d.is_file_input());
        assert_eq!(d.attrs.get("name").map(String::as_str), Some("upload"));
    }

    /// A checkout page whose fields the markup doesn't call secrets: names like `field_1`, no
    /// `autocomplete`, only what a person reads next to each (the accessible name).
    fn checkout() -> (Vec<Value>, HashMap<i64, DomFacts>) {
        let field = |id: &str, name: &str, value: &str, backend: i64| {
            let mut v = n(id, Some("2"), "textbox", name, Some(backend), &[]);
            v["value"] = json!({ "type": "string", "value": value });
            v
        };
        let nodes = vec![
            n("1", None, "RootWebArea", "Checkout", Some(1), &["2"]),
            n("2", Some("1"), "generic", "", Some(2), &["10", "11", "12", "13", "14", "15", "16", "17", "18"]),
            field("10", "Card number", "4111 1111 1111 1111", 10),
            field("11", "Expiry (MM/YY)", "12/29", 11),
            field("12", "Security code", "123", 12),
            field("13", "Name on card", "Alex Doe", 13),
            field("14", "Routing number", "021000021", 14),
            field("15", "Account number", "000123456789", 15),
            field("16", "Email", "alex@example.test", 16),
            field("17", "Passport expiry", "2030-01-02", 17),
            n("18", Some("2"), "StaticText", "Order total $40. Paid with card 4111-1111-1111-1111, CVV: 123. Your verification code is 482913.", None, &[]),
        ];
        let input = |attrs: &[(&str, &str)], label: &str| DomFacts {
            local_name: "input".into(),
            attrs: attrs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            label: label.into(),
        };
        let facts = HashMap::from([
            (10, input(&[("name", "field_1")], "Card number")),
            (11, input(&[("name", "field_2"), ("placeholder", "MM/YY")], "Expiry (MM/YY)")),
            (12, input(&[("name", "field_3")], "Security code")),
            (13, input(&[("name", "field_4")], "Name on card")),
            (14, input(&[("name", "field_5")], "Routing number")),
            (15, input(&[("name", "field_6")], "Account number")),
            (16, input(&[("name", "email"), ("type", "email")], "Email")),
            (17, input(&[("name", "field_8")], "Passport expiry")),
        ]);
        (nodes, facts)
    }

    #[test]
    fn a_checkout_page_never_shows_a_card_bank_or_id_value_even_when_the_markup_does_not_name_it() {
        let (nodes, f) = checkout();
        let s = render(&nodes, &f, None, "");
        for secret in ["4111", "12/29", "123\"", "021000021", "000123456789", "482913"] {
            assert!(!s.text.contains(secret), "{secret} shown in:
{}", s.text);
        }
        for named in ["Card number", "Expiry (MM/YY)", "Security code", "Routing number", "Account number"] {
            let line = s.text.lines().find(|l| l.contains(named)).unwrap_or_else(|| panic!("no line for {named}: {}", s.text));
            assert!(line.contains("[secret:") && !line.contains("value="), "{line}");
        }
        // What is not a secret still shows: a name on a card, an email, a passport's expiry.
        assert!(s.text.contains("value=\"Alex Doe\""), "{}", s.text);
        assert!(s.text.contains("value=\"alex@example.test\""), "{}", s.text);
        assert!(s.text.contains("value=\"2030-01-02\""), "{}", s.text);
    }

    #[test]
    fn a_page_that_prints_a_card_number_in_plain_text_has_it_hidden() {
        let (nodes, f) = checkout();
        let s = render(&nodes, &f, None, "");
        let echo = s.text.lines().find(|l| l.contains("Order total")).unwrap_or_else(|| panic!("{}", s.text));
        assert!(echo.contains("[card number hidden]") && echo.contains("CVV: [code hidden]") && echo.contains("verification code is [code hidden]"), "{echo}");
        assert!(echo.contains("Order total $40."), "the rest of the text stays: {echo}");
    }

    #[test]
    fn find_and_a_scoped_read_hide_them_too() {
        let (nodes, f) = checkout();
        let found = find(&nodes, &f, &q(Some("textbox"), "", false), "n1");
        assert!(!found.text.contains("4111") && !found.text.contains("021000021"), "{}", found.text);
        let echo = find(&nodes, &f, &q(Some("text"), "order total", false), "n1");
        assert!(!echo.text.contains("4111") && echo.text.contains("[card number hidden]"), "{}", echo.text);
    }

    #[test]
    fn a_number_the_line_cut_falls_inside_does_not_show_its_first_digits() {
        let padding = "x ".repeat(78);
        let line = quote(&format!("{padding}4111 1111 1111 1111 and more words after it"));
        assert!(!line.contains("4111"), "{line}");
    }
}
