// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Layout files — the `agentmux.layout` v1 format and its writer
//! (`docs/specs/SPEC_LAYOUT_FILES_2026_09_25.md`, Phase 1).
//!
//! A layout file describes a window's tabs, their split trees (as ratios)
//! and each pane's typed views, so it can be read, diffed, shared and — in
//! Phase 2 — reopened. It is **not** a dump of the store: every view is
//! written through a per-type allowlist ([`view_from_block`]), never by
//! copying block meta. The session-restore snapshot
//! (`server/service/session_restore.rs`) copies meta verbatim, which is fine
//! for an internal blob and wrong for a file a user hands to someone else:
//! session ids, instance ids, absolute paths and env would all leak.
//!
//! Every struct carries an `extra` map, so a reader keeps fields it doesn't
//! know and writes them back unchanged (spec §3.1).
//!
//! A workspace export (`SPEC_WORKSPACES_2026_10_23.md` §4.2) is the same
//! document with `scope: "workspace"`, the workspace's name, and every window
//! it holds, each with its `name` and its `state` (`open` or `closed`). Those
//! fields are optional, so it stays version 1: an older reader keeps them as
//! unknown fields, and a file without them reads as open, unnamed windows.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use agentmux_common::layout_types::LayoutNode;

use crate::backend::obj::{Block, LayoutState, MetaMapType, Tab, Window, Workspace};
use crate::backend::storage::store::Store;

/// The `format` discriminator. A reader refuses any other value.
pub const LAYOUT_FORMAT: &str = "agentmux.layout";
/// The format version this build writes and the newest it reads.
pub const LAYOUT_VERSION: u32 = 1;
/// Every layout file ends with this (spec §3.1): filterable in dialogs,
/// highlighted as JSON in any editor.
pub const LAYOUT_EXTENSION: &str = ".agentmux-layout.json";
/// An exported workspace ends with this.
pub const WORKSPACE_EXTENSION: &str = ".agentmux-workspace.json";
/// The `scope` of a workspace export.
pub const SCOPE_WORKSPACE: &str = "workspace";
/// A window's `state` in a workspace export: shown, or closed (kept to reopen).
pub const WINDOW_OPEN: &str = "open";
pub const WINDOW_CLOSED: &str = "closed";

// ── The file format (spec §3) ──

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayoutDoc {
    pub format: String,
    pub version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub saved_at: String,
    #[serde(default)]
    pub saved_by: SavedBy,
    #[serde(default)]
    pub scope: String,
    #[serde(default)]
    pub windows: Vec<LayoutWindow>,
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedBy {
    #[serde(default)]
    pub app: String,
    #[serde(default)]
    pub app_version: String,
    /// This install's WAN instance id (public), so Phase 2 can tell "saved
    /// here" from "came from elsewhere". Absent without a `wan.db`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instance: Option<String>,
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutWindow {
    /// The name the user gave the window (a workspace export).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// `open` or `closed` (a workspace export); absent reads as open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_tab: Option<usize>,
    #[serde(default)]
    pub tabs: Vec<LayoutTab>,
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutTab {
    #[serde(default)]
    pub name: String,
    /// The tab's colour, `#rrggbb`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub focused: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub magnified: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root: Option<TreeNode>,
    /// Keyed by file-local pane id (`p1`, `p2`, …) — never an OID.
    #[serde(default)]
    pub panes: BTreeMap<String, LayoutPane>,
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

/// A split (`{split, children}`) or a leaf (`{pane}`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum TreeNode {
    Split {
        /// `row` | `column` — the tree's own `flexDirection` values.
        split: String,
        children: Vec<TreeChild>,
        #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
        extra: Map<String, Value>,
    },
    Leaf {
        pane: String,
        #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
        extra: Map<String, Value>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TreeChild {
    /// Share of the parent split; siblings sum to 1.
    pub ratio: f64,
    pub node: TreeNode,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutPane {
    /// The pane's tabs, in order.
    pub views: Vec<LayoutView>,
    /// Index into `views`.
    #[serde(default)]
    pub active: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimized: Option<bool>,
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct LayoutView {
    #[serde(rename = "type")]
    pub view_type: String,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub config: Map<String, Value>,
    /// Opt-in, machine-local resume references (spec §3.3). Absent unless the
    /// user asked for them at save time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resume: Option<Map<String, Value>>,
    #[serde(flatten, default, skip_serializing_if = "Map::is_empty")]
    pub extra: Map<String, Value>,
}

// ── Export ──

/// Everything the exporter reads from outside the store, injected so tests
/// are deterministic.
pub struct ExportContext {
    /// The user's home dir; paths under it are written `~/…`.
    pub home: Option<PathBuf>,
    pub app_version: String,
    pub instance: Option<String>,
    /// RFC 3339.
    pub saved_at: String,
    /// Write the opt-in `resume` references (spec §3.3; off by default).
    pub include_resume: bool,
}

impl ExportContext {
    /// The live context: real home dir, this build's version, this install's
    /// WAN instance id if it has one, now.
    pub fn live(include_resume: bool) -> Self {
        Self {
            home: agentmux_common::home::dir(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
            instance: crate::backend::storage::wan_identity::global()
                .and_then(|w| w.instance_ensure(&crate::backend::reactive::registry::local_host_label()).ok())
                .map(|i| i.instance_id),
            saved_at: chrono::Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true),
            include_resume,
        }
    }
}

/// The result of exporting: the document, plus anything the user should be
/// told before it is written (spec §3.4).
#[derive(Debug, Clone, PartialEq)]
pub struct Exported {
    pub doc: LayoutDoc,
    pub warnings: Vec<String>,
}

/// Export one window — every tab of its workspace — as a layout document.
pub fn export_window(store: &Store, window_id: &str, name: &str, ctx: &ExportContext) -> Result<Exported, String> {
    let window = store
        .get::<Window>(window_id)
        .map_err(|e| format!("could not read window {window_id}: {e}"))?
        .ok_or_else(|| format!("no such window: {window_id}"))?;
    let mut warnings = Vec::new();
    let exported = export_contents(store, &window.workspaceid, ctx, &mut warnings)?
        .ok_or_else(|| "the window has no tabs with panes to save".to_string())?;
    Ok(Exported { doc: envelope(name, "window", vec![exported], ctx), warnings })
}

fn envelope(name: &str, scope: &str, windows: Vec<LayoutWindow>, ctx: &ExportContext) -> LayoutDoc {
    LayoutDoc {
        format: LAYOUT_FORMAT.to_string(),
        version: LAYOUT_VERSION,
        name: name.to_string(),
        saved_at: ctx.saved_at.clone(),
        saved_by: SavedBy {
            app: "agentmux".to_string(),
            app_version: ctx.app_version.clone(),
            instance: ctx.instance.clone(),
            extra: Map::new(),
        },
        scope: scope.to_string(),
        windows,
        extra: Map::new(),
    }
}

/// One window's contents (`workspace_id`, the srv object) as a layout
/// window. `Ok(None)` when no tab has a pane to write.
fn export_contents(
    store: &Store,
    workspace_id: &str,
    ctx: &ExportContext,
    warnings: &mut Vec<String>,
) -> Result<Option<LayoutWindow>, String> {
    let workspace = store
        .get::<Workspace>(workspace_id)
        .map_err(|e| format!("could not read the window's workspace: {e}"))?
        .ok_or_else(|| "the window has no workspace".to_string())?;
    let mut tabs = Vec::new();
    let mut active_tab = None;
    // `pinnedtabids` is legacy but can still hold a fresh workspace's only
    // tab — read both, as `session_restore::snapshot_workspace` does.
    for tab_id in workspace.pinnedtabids.iter().chain(workspace.tabids.iter()) {
        let Some(tab) = store.get::<Tab>(tab_id).ok().flatten() else { continue };
        let Some(exported) = export_tab(store, &tab, ctx, warnings) else { continue };
        if tab_id == &workspace.activetabid {
            active_tab = Some(tabs.len());
        }
        tabs.push(exported);
    }
    Ok((!tabs.is_empty()).then(|| LayoutWindow { active_tab, tabs, ..Default::default() }))
}

/// One window of a workspace export: its contents (the srv object), the
/// name the user gave it, and whether it is closed.
pub struct WorkspaceWindow {
    pub workspace_id: String,
    pub name: Option<String>,
    pub closed: bool,
}

/// Export a workspace (`SPEC_WORKSPACES_2026_10_23.md` §4.2): every window
/// in `windows`, each with its name and state, under the workspace's `name`.
/// A window with nothing to write is left out; none at all is an error.
pub fn export_workspace(
    store: &Store,
    name: &str,
    windows: &[WorkspaceWindow],
    ctx: &ExportContext,
) -> Result<Exported, String> {
    let mut warnings = Vec::new();
    let mut out = Vec::new();
    for w in windows {
        let Some(mut exported) = export_contents(store, &w.workspace_id, ctx, &mut warnings)? else { continue };
        exported.name = w.name.clone().filter(|n| !n.trim().is_empty());
        exported.state = Some(if w.closed { WINDOW_CLOSED } else { WINDOW_OPEN }.to_string());
        out.push(exported);
    }
    if out.is_empty() {
        return Err("the workspace has no windows with panes to export".to_string());
    }
    Ok(Exported { doc: envelope(name, SCOPE_WORKSPACE, out, ctx), warnings })
}

/// Pane ids are minted per tab in tree order; node ids are the tree's own,
/// used only to map focus/magnify onto them.
struct TabBuilder<'a> {
    store: &'a Store,
    ctx: &'a ExportContext,
    blocks: HashMap<String, Block>,
    panes: BTreeMap<String, LayoutPane>,
    pane_by_node: HashMap<String, String>,
    warnings: &'a mut Vec<String>,
}

fn export_tab(store: &Store, tab: &Tab, ctx: &ExportContext, warnings: &mut Vec<String>) -> Option<LayoutTab> {
    let layout = if tab.layoutstate.is_empty() {
        None
    } else {
        store.get::<LayoutState>(&tab.layoutstate).ok().flatten()
    };
    let rootnode = layout.as_ref().and_then(|l| l.rootnode.clone())?;
    let mut blocks: HashMap<String, Block> = tab
        .blockids
        .iter()
        .filter_map(|id| store.get::<Block>(id).ok().flatten().map(|b| (id.clone(), b)))
        .collect();
    add_parked(store, &rootnode, &tab.oid, &mut blocks);
    let mut builder = TabBuilder {
        store,
        ctx,
        blocks,
        panes: BTreeMap::new(),
        pane_by_node: HashMap::new(),
        warnings,
    };
    let root = builder.node(&rootnode)?;
    let layout = layout?;
    let focused = builder.pane_by_node.get(&layout.focusednodeid).cloned();
    let magnified = builder.pane_by_node.get(&layout.magnifiednodeid).cloned();
    Some(LayoutTab {
        name: tab.name.clone(),
        color: tab_color(tab),
        focused,
        magnified,
        root: Some(root),
        panes: builder.panes,
        extra: Map::new(),
    })
}

/// The colour a tab was given (`tab:color`), when it is a plain hex colour.
pub fn tab_color(tab: &Tab) -> Option<String> {
    tab.meta.get("tab:color").and_then(Value::as_str).and_then(hex_color)
}

/// `value` when it is `#rgb`, `#rrggbb` or `#rrggbbaa`. A colour from a file or a saved record ends up in the
/// page's styles, so nothing else passes.
pub fn hex_color(value: &str) -> Option<String> {
    let digits = value.strip_prefix('#')?;
    let hex = matches!(digits.len(), 3 | 6 | 8) && digits.bytes().all(|b| b.is_ascii_hexdigit());
    hex.then(|| value.to_string())
}

/// The blocks the tree shows that were parked from `tab_id`: a closed window's agents, which are out of its
/// `blockids` while their leaves are kept.
fn add_parked(store: &Store, node: &LayoutNode, tab_id: &str, blocks: &mut HashMap<String, Block>) {
    if let Some(data) = node.data.as_ref() {
        for id in crate::backend::layout::leaf_members(data) {
            let Some(block) = store.get::<Block>(&id).ok().flatten() else { continue };
            if meta_str(&block.meta, crate::persist_subscriber::parked::PARKED_FROM_TAB_META_KEY) == Some(tab_id) {
                blocks.insert(id, block);
            }
        }
    }
    for child in &node.children {
        add_parked(store, child, tab_id, blocks);
    }
}

impl TabBuilder<'_> {
    /// Convert one tree node; `None` if nothing under it resolves to a view
    /// (a pane whose blocks are gone is dropped, not written empty).
    fn node(&mut self, node: &LayoutNode) -> Option<TreeNode> {
        if node.children.is_empty() {
            return self.leaf(node);
        }
        let mut kept: Vec<(f64, TreeNode)> = Vec::new();
        for child in &node.children {
            if let Some(converted) = self.node(child) {
                kept.push((f64::from(child.size.max(0.0)), converted));
            }
        }
        match kept.len() {
            0 => None,
            // A split with one survivor is just that survivor.
            1 => kept.pop().map(|(_, n)| n),
            _ => Some(TreeNode::Split {
                split: match node.flex_direction {
                    agentmux_common::layout_types::FlexDirection::Column => "column",
                    _ => "row",
                }
                .to_string(),
                children: ratios(&kept.iter().map(|(s, _)| *s).collect::<Vec<_>>())
                    .into_iter()
                    .zip(kept.into_iter().map(|(_, n)| n))
                    .map(|(ratio, node)| TreeChild { ratio, node })
                    .collect(),
                extra: Map::new(),
            }),
        }
    }

    fn leaf(&mut self, node: &LayoutNode) -> Option<TreeNode> {
        let data = node.data.as_ref()?;
        let stack: Vec<&String> = if data.block_stack.is_empty() {
            vec![&data.block_id]
        } else {
            data.block_stack.iter().collect()
        };
        let active_block = if data.active_block_id.is_empty() { &data.block_id } else { &data.active_block_id };
        let mut views = Vec::new();
        let mut active = 0;
        for block_id in stack {
            let Some(block) = self.blocks.get(block_id) else { continue };
            if block_id == active_block {
                active = views.len();
            }
            let meta = crate::backend::storage::private_meta::saved(&block.meta);
            views.push(view_from_block(self.store, &meta, self.ctx, self.warnings));
        }
        if views.is_empty() {
            return None;
        }
        let pane_id = format!("p{}", self.panes.len() + 1);
        self.pane_by_node.insert(node.id.clone(), pane_id.clone());
        self.panes.insert(
            pane_id.clone(),
            LayoutPane {
                views,
                active,
                minimized: node.minimized.then_some(true),
                extra: Map::new(),
            },
        );
        Some(TreeNode::Leaf { pane: pane_id, extra: Map::new() })
    }
}

/// Flex sizes → ratios summing to exactly 1, rounded to 4 places for a
/// readable file (the last sibling absorbs the rounding). Non-positive sizes
/// share equally.
fn ratios(sizes: &[f64]) -> Vec<f64> {
    let total: f64 = sizes.iter().sum();
    let n = sizes.len();
    let raw: Vec<f64> = if total > 0.0 {
        sizes.iter().map(|s| s / total).collect()
    } else {
        vec![1.0 / n as f64; n]
    };
    let mut out: Vec<f64> = raw.iter().map(|r| (r * 10_000.0).round() / 10_000.0).collect();
    if let Some(last) = out.last_mut() {
        let rest: f64 = raw.iter().take(n - 1).map(|r| (r * 10_000.0).round() / 10_000.0).sum();
        *last = ((1.0 - rest) * 10_000.0).round() / 10_000.0;
    }
    out
}

/// Where a saved Armory pane goes, by its section (and, for the old Memory
/// section, its Global/Personal subsection): its pane, `connectors` or
/// `memory`, and that pane's section. The same mapping m0037_retire_old_pane_names.rs applied to
/// stored blocks; layout files live outside AgentMux, so their import still needs it.
fn armory_target(section: Option<&str>, subsection: Option<&str>) -> (&'static str, &'static str) {
    match section {
        Some("mcp") => ("connectors", "mcp"),
        Some("memory") if subsection == Some("personal") => ("memory", "personal"),
        Some("memory") => ("memory", "global"),
        Some("native_memory") => ("memory", "personal"),
        Some("skills") => ("memory", "skills"),
        Some("bundles") => ("memory", "bundles"),
        _ => ("connectors", "accounts"),
    }
}

fn meta_str<'a>(meta: &'a MetaMapType, key: &str) -> Option<&'a str> {
    meta.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A path under `home` as `~/…` (forward slashes); anything else unchanged.
fn home_relative(path: &str, home: Option<&Path>) -> String {
    let Some(home) = home.and_then(|h| h.to_str()) else { return path.to_string() };
    let home = home.trim_end_matches(['/', '\\']);
    // `get`, not `[..]`: the home dir's byte length can fall inside a
    // multi-byte character of `path`, and slicing there panics (ReAgent P1 on
    // #3787). Such a path can't be under home anyway.
    let (Some(prefix), Some(rest)) = (path.get(..home.len()), path.get(home.len()..)) else {
        return path.to_string();
    };
    let matches_prefix = if cfg!(windows) { prefix.eq_ignore_ascii_case(home) } else { prefix == home };
    if !matches_prefix {
        return path.to_string();
    }
    if rest.is_empty() {
        return "~".to_string();
    }
    if !rest.starts_with(['/', '\\']) {
        return path.to_string(); // `/home/alice2` is not under `/home/alice`
    }
    format!("~{}", rest.replace('\\', "/"))
}

/// A URL with its query string and fragment removed (spec §3.3/§3.4) —
/// they are where tokens, session ids and tracking live.
fn strip_query(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or("").to_string()
}

/// One pane tab, written from the per-type allowlist (spec §3.3). Anything
/// not named here — session ids, instance ids, env, runtime state, CLI
/// paths, failure records — is never written. An unknown view type is
/// written as `{type}` alone.
fn view_from_block(store: &Store, meta: &MetaMapType, ctx: &ExportContext, warnings: &mut Vec<String>) -> LayoutView {
    let mut view_type = meta_str(meta, "view").unwrap_or("unknown").to_string();
    let home = ctx.home.as_deref();
    let mut config = Map::new();
    let mut resume = None;
    // A saved Armory block the app hasn't moved to its new pane yet (it does
    // when the block loads) is written as that pane.
    if matches!(view_type.as_str(), "armory" | "trust") {
        let (pane, section) = armory_target(meta_str(meta, "armory:section"), meta_str(meta, "armory:memory:subsection"));
        view_type = pane.to_string();
        config.insert("section".into(), Value::String(section.to_string()));
    }
    // Memory was named Knowledge; a block saved then still says so, and keeps
    // its section under the old key until it's next changed.
    if view_type == "knowledge" {
        view_type = "memory".to_string();
        if let Some(section) = meta_str(meta, "memory:section").or_else(|| meta_str(meta, "knowledge:section")) {
            config.insert("section".into(), Value::String(section.to_string()));
        }
    }
    // Remotes was a pane of its own until it became a section of Connectors.
    if view_type == "remotes" {
        view_type = "connectors".to_string();
        config.insert("section".into(), Value::String("remotes".to_string()));
    }
    fold_moved_panes(&mut view_type, &mut config, meta);
    match view_type.as_str() {
        "agent" => {
            // The definition's portable identity, never its local row id.
            let def = meta_str(meta, "agentId").and_then(|id| store.agent_def_get(id).ok().flatten());
            let slug = def.as_ref().map(|d| d.slug.clone()).filter(|s| !s.is_empty());
            let name = def
                .as_ref()
                .map(|d| d.name.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| meta_str(meta, "agentName").map(str::to_string));
            let provider = def
                .as_ref()
                .map(|d| d.provider.clone())
                .filter(|s| !s.is_empty())
                .or_else(|| meta_str(meta, "agentProvider").map(str::to_string));
            if let Some(slug) = slug {
                config.insert("agent".into(), Value::String(slug));
            }
            if let Some(name) = name {
                config.insert("name".into(), Value::String(name));
            }
            if let Some(provider) = provider {
                config.insert("provider".into(), Value::String(provider));
            }
            if ctx.include_resume {
                if let Some(session) = meta_str(meta, "agent:sessionid") {
                    let mut r = Map::new();
                    r.insert("session_id".into(), Value::String(session.to_string()));
                    resume = Some(r);
                }
            }
        }
        "term" => {
            if let Some(cwd) = meta_str(meta, "cmd:cwd") {
                config.insert("cwd".into(), Value::String(home_relative(cwd, home)));
            }
            if let Some(cmd) = meta_str(meta, "cmd") {
                let args: Vec<String> = meta
                    .get("cmd:args")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                    .unwrap_or_default();
                let full = std::iter::once(cmd.to_string()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
                if crate::backend::reactive::sanitize::is_sensitive_message(&full) {
                    warnings.push(format!(
                        "A terminal command looks like it may contain a credential or a destructive operation: `{}` — check the file before sharing it.",
                        crate::backend::reactive::sanitize::sanitize_message(&full)
                    ));
                }
                config.insert("command".into(), Value::String(cmd.to_string()));
                if !args.is_empty() {
                    config.insert("args".into(), Value::Array(args.into_iter().map(Value::String).collect()));
                }
            }
        }
        "browser" => {
            if let Some(url) = meta_str(meta, "url") {
                config.insert("url".into(), Value::String(strip_query(url)));
            }
        }
        "editor" | "codeeditor" | "preview" => {
            if let Some(file) = meta_str(meta, "file") {
                config.insert("file".into(), Value::String(home_relative(file, home)));
            }
        }
        "media" => {
            if let Some(path) = meta_str(meta, "media:path") {
                config.insert("path".into(), Value::String(home_relative(path, home)));
            }
        }
        "files" => {
            if let Some(path) = meta_str(meta, "files:path") {
                config.insert("path".into(), Value::String(home_relative(path, home)));
            }
        }
        "sysinfo" => {
            if let Some(kind) = meta_str(meta, "sysinfo:type") {
                config.insert("sysinfo_type".into(), Value::String(kind.to_string()));
            }
            if let Some(area) = meta_str(meta, "sysinfo:focus") {
                config.insert("sysinfo_focus".into(), Value::String(area.to_string()));
            }
            if let Some(secs) = meta.get("graph:windowsecs").and_then(Value::as_u64).filter(|&s| s > 0) {
                config.insert("window_secs".into(), Value::from(secs));
            }
            if let Some(shown) = meta.get("sysinfo:showcontrols").and_then(Value::as_bool) {
                config.insert("show_controls".into(), Value::Bool(shown));
            }
        }
        "connectors" | "memory" | "drone" | "settings" | "vault" => {
            let own = meta_str(meta, &format!("{view_type}:section")).map(|s| exported_section(&view_type, s));
            if let Some(section) = own {
                config.insert("section".into(), Value::String(section.to_string()));
            }
        }
        // Singleton views and anything this build doesn't know: the type
        // alone is enough to reopen them, and nothing else is safe to assume.
        _ => {}
    }
    LayoutView { view_type, config, resume, extra: Map::new() }
}

// ── Write ──

/// Whether `path` is somewhere a layout may be written: absolute, and named
/// `*.agentmux-layout.json`.
pub fn is_layout_path(path: &Path) -> bool {
    has_extension(path, LAYOUT_EXTENSION)
}

/// Whether `path` is somewhere a workspace export may be written: absolute,
/// and named `*.agentmux-workspace.json`.
pub fn is_workspace_path(path: &Path) -> bool {
    has_extension(path, WORKSPACE_EXTENSION)
}

fn has_extension(path: &Path, extension: &str) -> bool {
    path.is_absolute()
        && path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.to_ascii_lowercase().ends_with(extension) && n.len() > extension.len())
}

/// Write `doc` to `path` atomically: a temp file beside it, then a rename,
/// so a crash or a full disk never leaves half a layout behind.
pub fn write_layout_file(path: &Path, doc: &LayoutDoc) -> Result<(), String> {
    if !is_layout_path(path) && !is_workspace_path(path) {
        return Err(format!(
            "a layout must be saved to an absolute path ending in {LAYOUT_EXTENSION} or {WORKSPACE_EXTENSION}: {}",
            path.display()
        ));
    }
    let dir = path.parent().ok_or_else(|| format!("no parent directory: {}", path.display()))?;
    std::fs::create_dir_all(dir).map_err(|e| format!("could not create {}: {e}", dir.display()))?;
    let mut json = serde_json::to_string_pretty(doc).map_err(|e| format!("could not encode the layout: {e}"))?;
    json.push('\n');
    let tmp = dir.join(format!(".{}.tmp-{}", path.file_name().and_then(|n| n.to_str()).unwrap_or("layout"), uuid::Uuid::new_v4()));
    std::fs::write(&tmp, json).map_err(|e| format!("could not write {}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        format!("could not save {}: {e}", path.display())
    })
}

/// Parse a layout document, refusing another format or a newer version
/// (spec §3.1). Unknown fields are kept in `extra`.
pub fn parse_layout(json: &str) -> Result<LayoutDoc, String> {
    let doc: LayoutDoc = serde_json::from_str(json).map_err(|e| format!("not a layout file: {e}"))?;
    if doc.format != LAYOUT_FORMAT {
        return Err(format!("not an AgentMux layout (format is \"{}\")", doc.format));
    }
    if doc.version > LAYOUT_VERSION {
        return Err(format!(
            "this layout was saved by a newer AgentMux (format version {}; this build reads up to {LAYOUT_VERSION})",
            doc.version
        ));
    }
    Ok(doc)
}

// ── Apply (spec §3.5, Phase 2) ──

/// Block meta key naming the agent definition a layout's agent pane should
/// launch. Set on the empty `{view:"agent"}` placeholder the plan creates;
/// `agent_open::open_agent_into_block` launches into it and clears the key.
pub const META_LAYOUT_AGENT: &str = "layout:agent";

/// A layout file larger than this is refused unread — real ones are a few KB.
pub const MAX_LAYOUT_FILE_BYTES: u64 = 1024 * 1024;
const MAX_TABS: usize = 50;
/// The most windows an imported workspace opens.
const MAX_WINDOWS: usize = 20;
const MAX_PANES_PER_TAB: usize = 64;
const MAX_TREE_DEPTH: usize = 32;

/// Views that need no config to open, beyond their type.
const PLAIN_VIEWS: &[&str] = &[
    "swarm", "kanban", "help", "drone", "workflows", "toolchain", "launcher", "shortcuts", "identity", "tower", "atlas",
    "move-in",
];

/// The sections of the Audit pane, as `frontend/app/view/audit/audit-sections.ts` has them.
const AUDIT_SECTIONS: &[&str] = &["events", "conversations", "typed", "storage"];

/// The pane a Warden section opens now, or None when it is the Jobs pane (now the Drone pane's Jobs
/// section). Host, no section and an unknown one open the Swarm, Warden's old default; sections
/// with no pane of their own (LAN, Internet, Ambient) open the Audit.
/// `frontend/app/store/pane-sections.ts` has the same table for panes opened in the app.
fn warden_section_pane(section: Option<&str>) -> Option<&'static str> {
    match section.unwrap_or("") {
        "jobs" => None,
        "vault" => Some("vault"),
        "history" => Some("history"),
        "host" => Some("swarm"),
        "kanban" => Some("kanban"),
        _ => Some("audit"),
    }
}

/// How to turn a file into panes.
pub struct PlanOptions {
    /// The user's home dir; `~/…` paths in the file resolve under it.
    pub home: Option<PathBuf>,
    /// Start terminal commands. Off unless the file came from this install or
    /// the user said so in the preview (spec §3.5 "Trust").
    pub run_commands: bool,
}

/// One tab ready for `session_restore::replay_tabs`: block metas, and a
/// tree whose leaves name them by `placeholder(i)`.
#[derive(Debug, Clone)]
pub struct PlanTab {
    pub name: String,
    pub color: Option<String>,
    pub blocks: Vec<Value>,
    pub rootnode: Option<LayoutNode>,
    pub focused: String,
    pub magnified: String,
    /// One human-readable line per pane tab, for the preview.
    pub summary: Vec<String>,
}

/// A layout file turned into panes, plus everything the user should see
/// before it opens.
#[derive(Debug, Clone, Default)]
pub struct ApplyPlan {
    pub name: String,
    pub tabs: Vec<PlanTab>,
    pub active_tab: Option<usize>,
    /// Terminal commands in the file, whether or not they will run.
    pub commands: Vec<String>,
    /// What couldn't be reproduced here, and what was left out.
    pub notes: Vec<String>,
}

/// Read and parse a layout file, refusing anything too large to be one.
pub fn read_layout_file(path: &Path) -> Result<LayoutDoc, String> {
    let meta = std::fs::metadata(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    if meta.len() > MAX_LAYOUT_FILE_BYTES {
        return Err(format!("{} is too large to be a layout file", path.display()));
    }
    let text = std::fs::read_to_string(path).map_err(|e| format!("could not read {}: {e}", path.display()))?;
    parse_layout(&text)
}

/// `~` / `~/x` resolved under `home`; anything else unchanged.
fn expand_home(path: &str, home: Option<&Path>) -> PathBuf {
    match (path.strip_prefix('~'), home) {
        (Some(""), Some(h)) => h.to_path_buf(),
        (Some(rest), Some(h)) if rest.starts_with(['/', '\\']) => h.join(rest.trim_start_matches(['/', '\\'])),
        _ => PathBuf::from(path),
    }
}

fn cfg_str<'a>(view: &'a LayoutView, key: &str) -> Option<&'a str> {
    view.config.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

/// A user agent (not a template) matching the file's slug, else its display
/// name — only if exactly one matches, so a name shared by two agents never
/// launches the wrong one.
fn resolve_agent<'a>(
    agents: &'a [crate::backend::storage::agents::AgentDefinition],
    slug: Option<&str>,
    name: Option<&str>,
) -> Option<&'a crate::backend::storage::agents::AgentDefinition> {
    fn unique<'a, T>(mut it: impl Iterator<Item = &'a T>) -> Option<&'a T> {
        let first = it.next()?;
        it.next().is_none().then_some(first)
    }
    let users = || agents.iter().filter(|a| a.is_seeded == 0);
    slug.and_then(|s| unique(users().filter(|a| a.slug.eq_ignore_ascii_case(s))))
        .or_else(|| name.and_then(|n| unique(users().filter(|a| a.name.eq_ignore_ascii_case(n)))))
}

/// Build the plan. Never touches the store beyond reading agent definitions.
pub fn plan_from_doc(store: &Store, doc: &LayoutDoc, opts: &PlanOptions) -> ApplyPlan {
    let agents = store.agent_def_list().unwrap_or_default();
    let mut plan = ApplyPlan { name: doc.name.clone(), ..Default::default() };
    let Some(window) = doc.windows.first() else {
        plan.notes.push("The file has no windows.".to_string());
        return plan;
    };
    if doc.windows.len() > 1 {
        plan.notes.push(format!("The file has {} windows; only the first is opened.", doc.windows.len()));
    }
    let (tabs, active_tab) = plan_window(&agents, window, opts, &mut plan.commands, &mut plan.notes);
    plan.tabs = tabs;
    plan.active_tab = active_tab;
    plan
}

/// One window of a [`WorkspacePlan`]: its tabs, as [`ApplyPlan`] has them.
#[derive(Debug, Clone, Default)]
pub struct WindowPlan {
    pub name: Option<String>,
    pub closed: bool,
    pub tabs: Vec<PlanTab>,
    pub active_tab: Option<usize>,
}

/// A whole file turned into panes, every window of it: what Import… opens
/// as a new workspace (`SPEC_WORKSPACES_2026_10_23.md` §3.2). A layout file
/// saved from one window is a workspace of that window.
#[derive(Debug, Clone, Default)]
pub struct WorkspacePlan {
    /// Only the windows with a tab that can be opened.
    pub windows: Vec<WindowPlan>,
    pub commands: Vec<String>,
    pub notes: Vec<String>,
}

/// Build the plan for every window of `doc`. Never touches the store beyond
/// reading agent definitions.
pub fn plan_workspace(store: &Store, doc: &LayoutDoc, opts: &PlanOptions) -> WorkspacePlan {
    let agents = store.agent_def_list().unwrap_or_default();
    let mut plan = WorkspacePlan::default();
    if doc.windows.is_empty() {
        plan.notes.push("The file has no windows.".to_string());
    }
    if doc.windows.len() > MAX_WINDOWS {
        plan.notes.push(format!("Only the first {MAX_WINDOWS} of {} windows are opened.", doc.windows.len()));
    }
    for (i, window) in doc.windows.iter().take(MAX_WINDOWS).enumerate() {
        let (tabs, active_tab) = plan_window(&agents, window, opts, &mut plan.commands, &mut plan.notes);
        if tabs.is_empty() {
            plan.notes.push(format!("Window {} has no panes that can be opened, so it is skipped.", i + 1));
            continue;
        }
        plan.windows.push(WindowPlan {
            name: window.name.clone().map(|n| n.trim().to_string()).filter(|n| !n.is_empty()),
            closed: window.state.as_deref() == Some(WINDOW_CLOSED),
            tabs,
            active_tab,
        });
    }
    plan
}

/// One window's tabs as plan tabs, and which of them is active.
fn plan_window(
    agents: &[crate::backend::storage::agents::AgentDefinition],
    window: &LayoutWindow,
    opts: &PlanOptions,
    commands: &mut Vec<String>,
    notes: &mut Vec<String>,
) -> (Vec<PlanTab>, Option<usize>) {
    let mut tabs = Vec::new();
    let mut active_tab = None;
    if window.tabs.len() > MAX_TABS {
        notes.push(format!("Only the first {MAX_TABS} of {} tabs are opened.", window.tabs.len()));
    }
    for (i, tab) in window.tabs.iter().take(MAX_TABS).enumerate() {
        let mut builder = PlanBuilder {
            doc_tab: tab,
            agents,
            opts,
            blocks: Vec::new(),
            summary: Vec::new(),
            node_by_pane: HashMap::new(),
            panes_used: 0,
            truncated: Vec::new(),
            commands,
            notes,
        };
        let rootnode = tab.root.as_ref().and_then(|root| builder.node(root, 100.0, 0));
        let (blocks, summary, node_by_pane) = (builder.blocks, builder.summary, builder.node_by_pane);
        if blocks.is_empty() {
            notes.push(format!("Tab “{}” has no panes that can be opened, so it is skipped.", tab.name));
            continue;
        }
        if window.active_tab == Some(i) {
            active_tab = Some(tabs.len());
        }
        let node_for = |pane: &Option<String>| pane.as_ref().and_then(|p| node_by_pane.get(p)).cloned().unwrap_or_default();
        tabs.push(PlanTab {
            name: tab.name.clone(),
            color: tab.color.as_deref().and_then(hex_color),
            blocks,
            rootnode,
            focused: node_for(&tab.focused),
            magnified: node_for(&tab.magnified),
            summary,
        });
    }
    (tabs, active_tab)
}

struct PlanBuilder<'a> {
    doc_tab: &'a LayoutTab,
    agents: &'a [crate::backend::storage::agents::AgentDefinition],
    opts: &'a PlanOptions,
    blocks: Vec<Value>,
    summary: Vec<String>,
    node_by_pane: HashMap<String, String>,
    panes_used: usize,
    truncated: Vec<Truncated>,
    commands: &'a mut Vec<String>,
    notes: &'a mut Vec<String>,
}

/// A per-tab limit the file hit. Each is noted once per tab, however many
/// panes or branches it cuts off.
#[derive(PartialEq)]
enum Truncated {
    Depth,
    Panes,
}

impl PlanBuilder<'_> {
    fn note_once(&mut self, what: Truncated) {
        if self.truncated.contains(&what) {
            return;
        }
        let tab = &self.doc_tab.name;
        self.notes.push(match what {
            Truncated::Depth => format!("Tab “{tab}” nests too deeply; the rest is skipped."),
            Truncated::Panes => format!("Tab “{tab}” has more than {MAX_PANES_PER_TAB} panes; only the first {MAX_PANES_PER_TAB} are opened."),
        });
        self.truncated.push(what);
    }

    fn node(&mut self, node: &TreeNode, size: f64, depth: usize) -> Option<LayoutNode> {
        if depth > MAX_TREE_DEPTH {
            self.note_once(Truncated::Depth);
            return None;
        }
        match node {
            TreeNode::Split { split, children, .. } => {
                let kids: Vec<LayoutNode> = children
                    .iter()
                    .filter_map(|c| self.node(&c.node, c.ratio.clamp(0.0, 1.0) * 100.0, depth + 1))
                    .collect();
                match kids.len() {
                    0 => None,
                    1 => kids.into_iter().next().map(|mut only| {
                        only.size = size as f32;
                        only
                    }),
                    _ => Some(LayoutNode {
                        id: uuid::Uuid::new_v4().to_string(),
                        flex_direction: if split == "column" {
                            agentmux_common::layout_types::FlexDirection::Column
                        } else {
                            agentmux_common::layout_types::FlexDirection::Row
                        },
                        size: size as f32,
                        children: kids,
                        ..Default::default()
                    }),
                }
            }
            TreeNode::Leaf { pane, .. } => {
                if self.panes_used >= MAX_PANES_PER_TAB {
                    self.note_once(Truncated::Panes);
                    return None;
                }
                let tab = &self.doc_tab.name;
                let Some(doc_pane) = self.doc_tab.panes.get(pane) else {
                    self.notes.push(format!("Tab “{tab}” refers to a pane “{pane}” the file doesn't define; it's left out."));
                    return None;
                };
                if doc_pane.views.is_empty() {
                    self.notes.push(format!("Pane “{pane}” in tab “{tab}” has nothing to show; it's left out."));
                    return None;
                }
                let mut placeholders = Vec::new();
                for view in &doc_pane.views {
                    let meta = self.view_meta(view);
                    placeholders.push(placeholder(self.blocks.len()));
                    self.blocks.push(meta);
                }
                self.panes_used += 1;
                let active = placeholders[doc_pane.active.min(placeholders.len() - 1)].clone();
                let id = uuid::Uuid::new_v4().to_string();
                self.node_by_pane.insert(pane.clone(), id.clone());
                let multi = placeholders.len() > 1;
                Some(LayoutNode {
                    id,
                    size: size as f32,
                    data: Some(agentmux_common::layout_types::LayoutNodeData {
                        block_id: active.clone(),
                        block_stack: if multi { placeholders } else { Vec::new() },
                        active_block_id: if multi { active } else { String::new() },
                        ..Default::default()
                    }),
                    minimized: doc_pane.minimized == Some(true),
                    ..Default::default()
                })
            }
        }
    }

    /// The reverse of the §3.3 allowlist: a fresh pane's meta from a view.
    fn view_meta(&mut self, view: &LayoutView) -> Value {
        let home = self.opts.home.as_deref();
        let mut meta = Map::new();
        let kind = crate::backend::wconfig::current_view_name(view.view_type.as_str());
        match kind {
            "agent" => {
                meta.insert("view".into(), "agent".into());
                let slug = cfg_str(view, "agent");
                let name = cfg_str(view, "name");
                let label = name.or(slug).unwrap_or("agent");
                match resolve_agent(self.agents, slug, name) {
                    Some(def) => {
                        meta.insert(META_LAYOUT_AGENT.into(), Value::String(def.id.clone()));
                        self.summary.push(format!("Agent: {}", def.name));
                    }
                    // A pane that showed the agent picker shows it again.
                    None if slug.is_none() && name.is_none() => self.summary.push("Agent picker".to_string()),
                    None => {
                        self.notes.push(format!("There's no agent “{label}” here — its pane opens the agent picker."));
                        self.summary.push(format!("Agent: {label} (not found — picker)"));
                    }
                }
            }
            "term" => {
                meta.insert("view".into(), "term".into());
                let cwd = cfg_str(view, "cwd").map(|c| expand_home(c, home));
                let mut where_ = String::new();
                if let Some(cwd) = cwd {
                    if cwd.is_dir() {
                        where_ = format!(" in {}", cwd.display());
                        meta.insert("cmd:cwd".into(), Value::String(cwd.to_string_lossy().to_string()));
                    } else {
                        self.notes.push(format!("Folder {} doesn't exist here — that terminal starts in the default folder.", cwd.display()));
                    }
                }
                let command = cfg_str(view, "command").map(|c| {
                    let args: Vec<String> = view
                        .config
                        .get("args")
                        .and_then(Value::as_array)
                        .map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect())
                        .unwrap_or_default();
                    (c.to_string(), args)
                });
                match command {
                    Some((cmd, args)) => {
                        let full = std::iter::once(cmd.clone()).chain(args.iter().cloned()).collect::<Vec<_>>().join(" ");
                        self.commands.push(full.clone());
                        if self.opts.run_commands {
                            meta.insert("controller".into(), "cmd".into());
                            meta.insert("cmd".into(), Value::String(cmd));
                            if !args.is_empty() {
                                meta.insert("cmd:args".into(), Value::Array(args.into_iter().map(Value::String).collect()));
                            }
                            self.summary.push(format!("Terminal{where_}: runs `{full}`"));
                        } else {
                            meta.insert("controller".into(), "shell".into());
                            self.summary.push(format!("Terminal{where_} (command not run: `{full}`)"));
                        }
                    }
                    None => {
                        meta.insert("controller".into(), "shell".into());
                        self.summary.push(format!("Terminal{where_}"));
                    }
                }
            }
            "browser" => {
                meta.insert("view".into(), "browser".into());
                match cfg_str(view, "url") {
                    Some(url) if url.starts_with("https://") || url.starts_with("http://") => {
                        meta.insert("url".into(), Value::String(url.to_string()));
                        self.summary.push(format!("Browser: {url}"));
                    }
                    Some(url) => {
                        self.notes.push(format!("Skipped a browser address that isn't http(s): {url}"));
                        self.summary.push("Browser".to_string());
                    }
                    None => self.summary.push("Browser".to_string()),
                }
            }
            "editor" | "codeeditor" | "preview" => {
                meta.insert("view".into(), "editor".into());
                match cfg_str(view, "file").map(|f| expand_home(f, home)) {
                    Some(file) => {
                        if !file.exists() {
                            self.notes.push(format!("File {} doesn't exist here.", file.display()));
                        }
                        self.summary.push(format!("Editor: {}", file.display()));
                        meta.insert("file".into(), Value::String(file.to_string_lossy().to_string()));
                    }
                    None => {
                        meta.insert("editor:scratch".into(), Value::Bool(true));
                        self.summary.push("Editor".to_string());
                    }
                }
            }
            // The Media pane is folded into the Editor
            // (SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.12.1): a
            // layout's media pane is an Editor following the file's folder.
            "media" => {
                meta.insert("view".into(), "editor".into());
                if let Some(path) = cfg_str(view, "path").map(|p| expand_home(p, home)) {
                    self.summary.push(format!("Editor: {}", path.display()));
                    meta.insert("file".into(), Value::String(path.to_string_lossy().to_string()));
                    meta.insert("editor:follow_folder".into(), Value::Bool(true));
                } else {
                    meta.insert("editor:scratch".into(), Value::Bool(true));
                    self.summary.push("Editor".to_string());
                }
            }
            "files" => {
                meta.insert("view".into(), "files".into());
                if let Some(path) = cfg_str(view, "path").map(|p| expand_home(p, home)) {
                    self.summary.push(format!("Files: {}", path.display()));
                    meta.insert("files:path".into(), Value::String(path.to_string_lossy().to_string()));
                } else {
                    self.summary.push("Files".to_string());
                }
            }
            "sysinfo" => {
                meta.insert("view".into(), "sysinfo".into());
                if let Some(k) = cfg_str(view, "sysinfo_type") {
                    meta.insert("sysinfo:type".into(), Value::String(k.to_string()));
                }
                if let Some(area) = cfg_str(view, "sysinfo_focus") {
                    meta.insert("sysinfo:focus".into(), Value::String(area.to_string()));
                }
                // A window from a file is a whole number of seconds, at most a day.
                let secs = view.config.get("window_secs").and_then(Value::as_u64);
                if let Some(secs) = secs.filter(|&s| s > 0 && s <= 86_400) {
                    meta.insert("graph:windowsecs".into(), Value::from(secs));
                }
                if let Some(shown) = view.config.get("show_controls").and_then(Value::as_bool) {
                    meta.insert("sysinfo:showcontrols".into(), Value::Bool(shown));
                }
                self.summary.push("System info".to_string());
            }
            // Files saved before the Armory was split say "armory", ones saved
            // before Memory was renamed say "knowledge", and ones saved before
            // Remotes became a section of Connectors say "remotes".
            "connectors" | "memory" | "knowledge" | "armory" | "remotes" => {
                let (pane, section) = match kind {
                    "armory" => {
                        let (pane, section) = armory_target(cfg_str(view, "section"), None);
                        (pane, Some(section))
                    }
                    "knowledge" => ("memory", cfg_str(view, "section")),
                    "remotes" => ("connectors", Some("remotes")),
                    pane => (pane, cfg_str(view, "section")),
                };
                meta.insert("view".into(), pane.into());
                if let Some(s) = section {
                    meta.insert(format!("{pane}:section"), Value::String(s.to_string()));
                }
                self.summary.push(if pane == "connectors" { "Connectors" } else { "Mind" }.to_string());
            }
            // Warden's old sections go through `warden_section_pane` (its Jobs is the Drone pane's Jobs);
            // a file's `vault/<sub>` keeps its sub, and a Drone pane's file names its own section.
            "warden" | "settings" | "vault" | "drone" => {
                let section = cfg_str(view, "section");
                let (pane, section, sub) = pane_section_for(kind, section);
                meta.insert("view".into(), pane.into());
                if let Some(s) = section {
                    meta.insert(format!("{pane}:section"), Value::String(s.to_string()));
                }
                if let Some(sub) = sub {
                    meta.insert("vault:section".into(), Value::String(sub.to_string()));
                }
                self.summary.push(pane_label(pane));
            }
            "reviews" => fold_reviews_meta(view, &mut meta, &mut self.summary),
            // The History pane is the Audit pane's Conversations section now; an Audit pane's file names its section.
            "history" | "audit" => fold_audit_meta(kind == "history", view, &mut meta, &mut self.summary),
            k if PLAIN_VIEWS.contains(&k) => {
                meta.insert("view".into(), Value::String(k.to_string()));
                self.summary.push(pane_label(k));
            }
            other => self.other_view_meta(other, &mut meta),
        }
        Value::Object(meta)
    }

    /// A view with no arm in [`Self::view_meta`]: a widget's pane keeps it; any other opens as an empty pane, and the
    /// preview says so.
    fn other_view_meta(&mut self, view: &str, meta: &mut Map<String, Value>) {
        // One installed here opens, and one that isn't says so in the pane.
        if crate::backend::widget::packages::is_widget_view(view) {
            meta.insert("view".into(), Value::String(view.to_string()));
            self.summary.push(format!("Widget: {view}"));
            return;
        }
        // Keep the type so the pane's header names it; the body shows the app's own "no view" placeholder.
        let shown: String = view.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_').take(40).collect();
        self.notes.push(format!("Pane type “{shown}” isn't known to this version — it opens as an empty pane."));
        meta.insert("view".into(), Value::String(shown.clone()));
        self.summary.push(format!("{shown} (unknown)"));
    }
}

/// A pane's name in the import preview: the view id with a capital, as the other panes' lines read ("Browser",
/// "Files", "System info"). The `swarm` view is the Fleet pane.
fn pane_label(view: &str) -> String {
    let view = if view == "swarm" { "fleet" } else { view };
    let mut chars = view.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect::<String>()).unwrap_or_default()
}

/// The pane, section and Vault sub-section a Warden, Settings or Vault file entry opens: Warden's sections that are panes of
/// their own now are read through `warden_section_pane`; a Vault pane's file names its own section, and a file's
/// `vault/<sub>` section keeps its sub.
fn pane_section_for<'a>(kind: &'a str, section: Option<&'a str>) -> (&'a str, Option<&'a str>, Option<&'a str>) {
    match kind {
        "warden" => {
            let (id, sub) = match section.map(|s| s.split_once('/').unwrap_or((s, ""))) {
                Some((id, sub)) => (Some(id), Some(sub).filter(|s| !s.is_empty())),
                None => (None, None),
            };
            if id.is_none() || id == Some("jobs") {
                return ("drone", Some("drones"), None);
            }
            match warden_section_pane(id) {
                None => ("drone", Some("drones"), None),
                Some("vault") => ("vault", None, sub),
                Some("history") => ("audit", Some("conversations"), None),
                Some(pane) => (pane, None, None),
            }
        }
        "vault" => ("vault", None, section),
        "drone" => ("drone", Some(match section {
            None | Some("jobs") => "drones",
            Some(section) => section,
        }), None),
        pane => (pane, section, None),
    }
}

/// An Audit pane's file entry: `history` (the pane that became Audit's Conversations section) opens Conversations, and
/// an Audit pane's file names its own section.
fn fold_audit_meta(history: bool, view: &LayoutView, meta: &mut Map<String, Value>, summary: &mut Vec<String>) {
    meta.insert("view".into(), Value::String("audit".to_string()));
    let section = if history { Some("conversations") } else { cfg_str(view, "section").filter(|s| AUDIT_SECTIONS.contains(s)) };
    if let Some(section) = section {
        meta.insert("audit:section".into(), Value::String(section.to_string()));
    }
    summary.push(pane_label("audit"));
}

/// A Drone block saved on the old jobs section is written as the pane's default, Drones.
fn exported_section<'a>(view_type: &str, section: &'a str) -> &'a str {
    if view_type == "drone" && section == "jobs" { "drones" } else { section }
}

/// A block saved on a pane or section that has moved is written as the pane that holds it now.
/// Warden was split: a block saved on a section that has a pane of its own now (the app moves it when the block
/// loads) is written as that pane; its Jobs is the Drone pane's Jobs section now, so a Warden block with no
/// section or Jobs is written as Drone on Jobs. A Drone block keeps its own section. History became the Audit
/// pane's Conversations section, so a block saved before that (or a Warden one on History) is written as it, and
/// an Audit pane keeps the section it shows.
fn fold_moved_panes(view_type: &mut String, config: &mut Map<String, Value>, meta: &MetaMapType) {
    if view_type == "warden" {
        let section = meta_str(meta, "warden:section").filter(|s| !s.is_empty());
        if section.is_none() || section == Some("jobs") {
            *view_type = "drone".to_string();
            config.insert("section".into(), Value::String("drones".to_string()));
        } else if let Some(pane) = section.and_then(|s| warden_section_pane(Some(s))) {
            *view_type = pane.to_string();
        }
    }
    if view_type == "drone" {
        if !config.contains_key("section") {
            if let Some(section) = meta_str(meta, "drone:section").filter(|s| matches!(*s, "jobs" | "drones" | "runs")) {
                config.insert("section".into(), Value::String(if section == "jobs" { "drones" } else { section }.to_string()));
            }
        } else if config.get("section").and_then(Value::as_str) == Some("jobs") {
            config.insert("section".into(), Value::String("drones".to_string()));
        }
    }
    if view_type == "history" {
        *view_type = "audit".to_string();
        config.insert("section".into(), Value::String("conversations".to_string()));
    }
    if view_type == "audit" && !config.contains_key("section") {
        if let Some(section) = meta_str(meta, "audit:section").filter(|s| AUDIT_SECTIONS.contains(s)) {
            config.insert("section".into(), Value::String(section.to_string()));
        }
    }
}

/// The Reviews pane is part of the Kanban now: an old file's Reviews pane opens the Kanban on the filter that showed
/// what it did (cards with open pull requests), and its task, if it named one, is opened.
fn fold_reviews_meta(view: &LayoutView, meta: &mut serde_json::Map<String, Value>, summary: &mut Vec<String>) {
    summary.push(pane_label("kanban"));
    meta.insert("view".into(), Value::String("kanban".to_string()));
    meta.insert("kanban:waits".into(), Value::String("open".to_string()));
    if let Some(task) = cfg_str(view, "task") {
        meta.insert("kanban:open".into(), Value::String(task.to_string()));
    }
}

/// Whether a file counts as trusted (spec §3.5): saved by this install and
/// sitting in its default layouts folder. Only trusted files start terminal
/// commands without the user's say-so.
pub fn is_trusted(doc: &LayoutDoc, path: &Path, own_instance: Option<&str>, layouts_dir: Option<&Path>) -> bool {
    let saved_here = own_instance.is_some_and(|own| doc.saved_by.instance.as_deref() == Some(own));
    let in_folder = layouts_dir.is_some_and(|dir| path.parent().is_some_and(|p| p == dir));
    saved_here && in_folder
}

/// The stand-in for the block at position `idx` in a saved snapshot (`server/service/session_restore.rs`).
pub fn placeholder(idx: usize) -> String {
    format!("__snap_block_{idx}__")
}

pub fn placeholder_idx(s: &str) -> Option<usize> {
    s.strip_prefix("__snap_block_")?.strip_suffix("__")?.parse().ok()
}

#[cfg(test)]
mod tests;
