// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Widget packages: user widgets as folders with a `widget.json` manifest,
//! which run only once the user approves them
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §5, §8).
//!
//! srv scans `~/.agentmux/widgets/` (shared by every channel), validates each
//! package's manifest, hashes every file, and keeps this instance's approval
//! record. A package's files are served (`/agentmux/widget-files/…`) only while
//! they still hash to what the user approved, checked per file on every read,
//! so an edit after approval can't run until it is approved again — whether
//! or not the folder watcher saw it.

use std::collections::{BTreeMap, HashMap};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::backend::wconfig::WidgetConfigType;
use super::signature::{self as sig, Pins, WidgetPublisherPin, WidgetSignatureInfo};

pub const MANIFEST_FILE: &str = "widget.json";
pub const MANIFEST_VERSION: u32 = 1;
pub const MAX_PACKAGE_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_PACKAGE_FILES: usize = 2000;
/// Palette commands and status bar items a package may add (spec §6.8).
pub const MAX_COMMANDS: usize = 20;
pub const MAX_STATUS_ITEMS: usize = 4;
const APPROVALS_FILE: &str = "widget-approvals.json";
/// Publisher → the key its first approved signed package was signed with.
const PUBLISHERS_FILE: &str = "widget-publishers.json";

/// Every permission a manifest may ask for (spec §6.4). `net:<origin>` is
/// checked separately.
pub const PERMISSIONS: &[&str] = &["storage", "files", "clipboard:write", "links:open", "panes", "agents:read", "agents:send", "tasks:read"];

// ── The manifest (spec §5.3) ────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum WidgetKind {
    Sandboxed,
    Trusted,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ManifestPane {
    pub name: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub default_meta: Option<serde_json::Map<String, serde_json::Value>>,
    #[serde(default)]
    pub singleton: bool,
}

/// A command palette entry (spec §6.8).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManifestCommand {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub icon: Option<String>,
    /// The pane it runs in; the first pane when left out.
    #[serde(default)]
    pub pane: Option<String>,
    #[serde(default)]
    pub keywords: Option<String>,
}

/// A status bar item (spec §6.8).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManifestStatusItem {
    pub id: String,
    pub text: String,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub tooltip: Option<String>,
    /// One of the package's commands, run on a click; the first pane opens
    /// when left out.
    #[serde(default)]
    pub command: Option<String>,
    #[serde(default)]
    pub alignment: Option<StatusAlignment>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(rename_all = "lowercase")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum StatusAlignment {
    Left,
    #[default]
    Right,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ManifestContributes {
    #[serde(default)]
    pub panes: Vec<ManifestPane>,
    #[serde(default)]
    pub commands: Vec<ManifestCommand>,
    #[serde(default, rename = "statusItems")]
    pub status_items: Vec<ManifestStatusItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Manifest {
    pub manifest_version: u32,
    pub id: String,
    pub name: String,
    pub version: String,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub homepage: Option<String>,
    #[serde(default)]
    pub icon: Option<String>,
    #[serde(default)]
    pub default_hue: Option<i64>,
    #[serde(default)]
    pub kind: Option<WidgetKind>,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub min_agent_mux: Option<String>,
    pub contributes: ManifestContributes,
}

impl Manifest {
    pub fn kind(&self) -> WidgetKind {
        self.kind.clone().unwrap_or(WidgetKind::Sandboxed)
    }

    pub(crate) fn default_entry(&self) -> String {
        self.entry.clone().unwrap_or_else(|| match self.kind() {
            WidgetKind::Sandboxed => "index.html".to_string(),
            WidgetKind::Trusted => "index.js".to_string(),
        })
    }
}

pub(crate) fn is_slug(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub fn valid_id(id: &str) -> bool {
    id.len() <= 64 && matches!(id.split_once('.'), Some((a, b)) if is_slug(a) && is_slug(b))
}

/// Whether `view` names a widget's pane: `ext:<publisher>.<name>/<pane>` under the rules a manifest is held to, or a
/// `widgets.json` module's own `ext:<name>` ([`implied_from_v1`]).
pub fn is_widget_view(view: &str) -> bool {
    let Some(rest) = view.strip_prefix("ext:") else { return false };
    match rest.split_once('/') {
        Some((id, pane)) => valid_id(id) && is_slug(pane) && pane.len() <= 64,
        None => !rest.is_empty() && rest.len() <= 64 && rest.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b)),
    }
}

/// A Font Awesome name: lowercase letters, digits and `-`.
pub(crate) fn valid_icon(icon: &Option<String>) -> bool {
    icon.as_deref().is_none_or(|i| i.len() <= 60 && is_slug(i))
}

pub(crate) fn valid_semver(v: &str) -> bool {
    let core = v.split(['-', '+']).next().unwrap_or("");
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3 && parts.iter().all(|p| !p.is_empty() && p.bytes().all(|b| b.is_ascii_digit()))
}

/// A permission is a known name, or `net:<origin>`: `http(s)://host[:port]`,
/// where host may start with `*.` (subdomains), never a bare `*`.
pub fn valid_permission(p: &str) -> bool {
    if PERMISSIONS.contains(&p) {
        return true;
    }
    let Some(origin) = p.strip_prefix("net:") else {
        return false;
    };
    let Some(rest) = origin.strip_prefix("https://").or_else(|| origin.strip_prefix("http://")) else {
        return false;
    };
    if rest.is_empty() || rest.contains('/') || rest.contains('?') || rest.contains('#') || rest.contains('@') {
        return false;
    }
    let host = rest.rsplit_once(':').map(|(h, port)| (h, port)).map_or(rest, |(h, port)| {
        if port.bytes().all(|b| b.is_ascii_digit()) && !port.is_empty() {
            h
        } else {
            "\u{0}"
        }
    });
    let bare = host.strip_prefix("*.").unwrap_or(host);
    !bare.is_empty() && !bare.contains('*') && bare.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-' || b == b'[' || b == b']' || b == b':')
}

/// A path inside a package: relative, `/`-separated, no `..`.
fn valid_rel_path(p: &str) -> bool {
    !p.is_empty()
        && !p.starts_with('/')
        && !p.contains('\\')
        && Path::new(p).components().all(|c| matches!(c, Component::Normal(_)))
}

/// Check a manifest; the first problem, in words the user can act on.
pub fn validate(m: &Manifest, folder: &str) -> Result<(), String> {
    if m.manifest_version != MANIFEST_VERSION {
        return Err(format!(
            "manifestVersion {} isn't one this AgentMux reads (it reads {MANIFEST_VERSION})",
            m.manifest_version
        ));
    }
    if !valid_id(&m.id) {
        return Err(format!("id {:?} must look like publisher.name (lowercase letters, digits, -)", m.id));
    }
    if m.id != folder {
        return Err(format!("id {:?} must match its folder name {:?}", m.id, folder));
    }
    if m.name.trim().is_empty() || m.name.chars().count() > 60 {
        return Err("name must be 1–60 characters".to_string());
    }
    if !valid_semver(&m.version) {
        return Err(format!("version {:?} isn't semver (like 1.2.0)", m.version));
    }
    if m.description.as_deref().is_some_and(|d| d.chars().count() > 300) {
        return Err("description is longer than 300 characters".to_string());
    }
    if let Some(h) = &m.homepage {
        if !h.starts_with("https://") {
            return Err("homepage must be an https:// link".to_string());
        }
    }
    if let Some(h) = m.default_hue {
        if !(0..=359).contains(&h) {
            return Err("defaultHue must be 0–359".to_string());
        }
    }
    for p in &m.permissions {
        if !valid_permission(p) {
            return Err(format!("unknown permission {p:?}"));
        }
    }
    if m.contributes.panes.is_empty() {
        return Err("contributes.panes must list at least one pane".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    for pane in &m.contributes.panes {
        if !is_slug(&pane.name) {
            return Err(format!("pane name {:?} must be lowercase letters, digits and -", pane.name));
        }
        if !seen.insert(pane.name.as_str()) {
            return Err(format!("two panes are named {:?}", pane.name));
        }
        let entry = pane.entry.clone().unwrap_or_else(|| m.default_entry());
        if !valid_rel_path(&entry) {
            return Err(format!("entry {entry:?} must be a path inside the package"));
        }
        if let Some(meta) = &pane.default_meta {
            if let Some(k) = meta.keys().find(|k| !k.starts_with("widget:")) {
                return Err(format!("defaultMeta key {k:?} must start with \"widget:\""));
            }
        }
    }
    validate_contributions(m)
}

/// `contributes.commands` and `contributes.statusItems` (spec §6.8).
fn validate_contributions(m: &Manifest) -> Result<(), String> {
    let c = &m.contributes;
    if c.commands.len() > MAX_COMMANDS {
        return Err(format!("contributes.commands lists more than {MAX_COMMANDS} commands"));
    }
    let mut seen = std::collections::HashSet::new();
    for cmd in &c.commands {
        if !is_slug(&cmd.id) || cmd.id.len() > 60 {
            return Err(format!("command id {:?} must be lowercase letters, digits and -", cmd.id));
        }
        if !seen.insert(cmd.id.as_str()) {
            return Err(format!("two commands have the id {:?}", cmd.id));
        }
        if cmd.title.trim().is_empty() || cmd.title.chars().count() > 60 {
            return Err(format!("command {:?} needs a title of 1–60 characters", cmd.id));
        }
        if !valid_icon(&cmd.icon) {
            return Err(format!("command {:?}: icon must be a Font Awesome name", cmd.id));
        }
        if cmd.keywords.as_deref().is_some_and(|k| k.chars().count() > 200) {
            return Err(format!("command {:?}: keywords are longer than 200 characters", cmd.id));
        }
        if let Some(p) = &cmd.pane {
            if !c.panes.iter().any(|pane| &pane.name == p) {
                return Err(format!("command {:?} runs in pane {p:?}, which the package doesn't contribute", cmd.id));
            }
        }
    }
    if c.status_items.len() > MAX_STATUS_ITEMS {
        return Err(format!("contributes.statusItems lists more than {MAX_STATUS_ITEMS} items"));
    }
    let mut seen = std::collections::HashSet::new();
    for item in &c.status_items {
        if !is_slug(&item.id) || item.id.len() > 60 {
            return Err(format!("status item id {:?} must be lowercase letters, digits and -", item.id));
        }
        if !seen.insert(item.id.as_str()) {
            return Err(format!("two status items have the id {:?}", item.id));
        }
        if item.text.trim().is_empty() || item.text.chars().count() > 40 {
            return Err(format!("status item {:?} needs a text of 1–40 characters", item.id));
        }
        if item.tooltip.as_deref().is_some_and(|t| t.chars().count() > 120) {
            return Err(format!("status item {:?}: tooltip is longer than 120 characters", item.id));
        }
        if !valid_icon(&item.icon) {
            return Err(format!("status item {:?}: icon must be a Font Awesome name", item.id));
        }
        if let Some(cmd) = &item.command {
            if !c.commands.iter().any(|x| &x.id == cmd) {
                return Err(format!("status item {:?} runs command {cmd:?}, which the package doesn't contribute", item.id));
            }
        }
    }
    Ok(())
}

// ── Files and the content hash (spec §5.1, §8.2) ────────────────────────────

/// A file or folder the system adds to a folder, which is never part of a package: Finder's `.DS_Store`, the `._`
/// files it writes beside others on some disks, and the `__MACOSX` folder of a zip it makes. Left out of the hash,
/// the copy and the unzip alike, so it never changes an approval and is never served (a name that is left out has
/// no approved hash to be served under). The signing tool in sdk/widget-sdk leaves out the same names.
pub(crate) fn is_system_litter(name: &str) -> bool {
    name == ".DS_Store" || name.starts_with("._") || name == "__MACOSX"
}

/// Every file in `dir` (relative path → SHA-256 hex), within the limits, with
/// no symlinks. `widget.sig` at the root is left out: it signs the hash of
/// the rest (SPEC_WIDGET_SHARING_2026_10_10.md §2.1), and so is [`is_system_litter`].
pub fn hash_files(dir: &Path) -> Result<BTreeMap<String, String>, String> {
    hash_files_except(dir, sig::WIDGET.sig_file)
}

/// [`hash_files`], leaving out `sig_file` at the root instead: another
/// signing domain's signature file.
pub fn hash_files_except(dir: &Path, sig_file: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    let mut total: u64 = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let entries = std::fs::read_dir(&d).map_err(|e| format!("can't read {}: {e}", d.display()))?;
        for entry in entries {
            let entry = entry.map_err(|e| e.to_string())?;
            if is_system_litter(&entry.file_name().to_string_lossy()) {
                continue;
            }
            let ft = entry.file_type().map_err(|e| e.to_string())?;
            let path = entry.path();
            if ft.is_symlink() {
                return Err(format!("{} is a link; a package can't contain links", path.display()));
            }
            if ft.is_dir() {
                stack.push(path);
                continue;
            }
            let rel = path
                .strip_prefix(dir)
                .map_err(|e| e.to_string())?
                .components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("/");
            if rel == sig_file {
                continue;
            }
            let bytes = std::fs::read(&path).map_err(|e| format!("can't read {rel}: {e}"))?;
            total += bytes.len() as u64;
            if total > MAX_PACKAGE_BYTES {
                return Err(format!("the package is over {} MB", MAX_PACKAGE_BYTES / (1024 * 1024)));
            }
            out.insert(rel, hex::encode(Sha256::digest(&bytes)));
            if out.len() > MAX_PACKAGE_FILES {
                return Err(format!("the package has over {MAX_PACKAGE_FILES} files"));
            }
        }
    }
    Ok(out)
}

/// The package's content hash: SHA-256 over each file's path and hash, in
/// path order. Any change to any file changes it.
pub fn package_hash(files: &BTreeMap<String, String>) -> String {
    let mut h = Sha256::new();
    for (path, file_hash) in files {
        h.update(path.as_bytes());
        h.update([0]);
        h.update(file_hash.as_bytes());
        h.update([b'\n']);
    }
    hex::encode(h.finalize())
}

// ── Approvals (spec §8.3) ───────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Approval {
    pub hash: String,
    pub kind: WidgetKind,
    pub permissions: Vec<String>,
    /// Per-file hashes at approval: what the files route checks every read
    /// against.
    pub files: BTreeMap<String, String>,
    pub approved_at: i64,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// The publisher key that signed it (base64), if it was signed.
    #[serde(default)]
    pub signer: Option<String>,
}

fn yes() -> bool {
    true
}

pub type Approvals = BTreeMap<String, Approval>;

/// The approvals that read, each on its own: one this build cannot read (a kind a newer AgentMux wrote) is left out of the answer,
/// not the whole file, and [`write_approvals`] keeps it on disk as it was.
pub fn read_approvals(path: &Path) -> Approvals {
    crate::backend::json_keep::read_entries(path)
}

/// Writes `approvals`, and keeps every approval already on disk that this build cannot read, exactly as it was.
pub fn write_approvals(path: &Path, approvals: &Approvals) -> Result<(), String> {
    crate::backend::json_keep::write_entries(path, approvals)
}

/// [`write_approvals`] for an uninstall: the approval of `removed` is dropped from the file even when this build cannot read it.
pub fn write_approvals_removing(path: &Path, approvals: &Approvals, removed: &str) -> Result<(), String> {
    crate::backend::json_keep::write_entries_removing(path, approvals, &[removed])
}

// ── What the frontend sees (spec §8.1) ──────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[serde(rename_all = "snake_case")]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub enum WidgetState {
    Approved,
    NeedsApproval,
    Changed,
    Invalid,
    Disabled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetPaneInfo {
    /// `ext:<id>/<name>` (or a v1 widget's own `ext:<name>`).
    pub view: String,
    pub name: String,
    pub label: String,
    pub icon: String,
    pub entry: String,
    pub singleton: bool,
    #[ts(type = "Record<string, unknown>")]
    pub default_meta: serde_json::Map<String, serde_json::Value>,
}

/// A palette command, as the UI registers it (spec §6.8).
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetCommandInfo {
    pub id: String,
    pub title: String,
    pub icon: String,
    /// The view of the pane it runs in.
    pub view: String,
    pub keywords: String,
}

/// A status bar item, before any pane of the widget updates it.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetStatusItemInfo {
    pub id: String,
    pub text: String,
    pub icon: String,
    pub tooltip: Option<String>,
    pub command: Option<String>,
    pub alignment: StatusAlignment,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetPackageInfo {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: Option<String>,
    pub author: Option<String>,
    pub homepage: Option<String>,
    pub icon: String,
    #[ts(type = "number | null")]
    pub default_hue: Option<i64>,
    pub kind: WidgetKind,
    pub permissions: Vec<String>,
    /// Permissions the user granted, when approved (an update that asks for
    /// more is `changed` until approved again).
    pub granted: Vec<String>,
    pub state: WidgetState,
    pub error: Option<String>,
    /// The current content hash (empty when the files couldn't be read).
    pub hash: String,
    pub panes: Vec<WidgetPaneInfo>,
    pub commands: Vec<WidgetCommandInfo>,
    pub status_items: Vec<WidgetStatusItemInfo>,
    /// Who signed it, against this instance's pinned publishers.
    pub signature: WidgetSignatureInfo,
    /// Where its files are served, ending in `/`, while it is approved and
    /// enabled; relative to srv's web endpoint.
    pub files_url: Option<String>,
    /// A v1 `widgets.json` module entry, shown as an implied package.
    pub implied: bool,
    pub folder: String,
    /// The pack it came with, if it came with one (docs/specs/SPEC_PACK_FILE_2026_12_23.md).
    pub pack: Option<String>,
}

// ── The scan ────────────────────────────────────────────────────────────────

/// A package found on disk, before approval is applied.
#[derive(Debug, Clone)]
pub struct Found {
    pub id: String,
    pub dir: PathBuf,
    pub manifest: Result<Manifest, String>,
    pub files: Result<BTreeMap<String, String>, String>,
    pub implied: bool,
}

/// Every folder in `widgets_dir` (a missing folder is none).
pub fn scan(widgets_dir: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(widgets_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else { continue };
        if !ft.is_dir() {
            continue;
        }
        let dir = entry.path();
        let folder = entry.file_name().to_string_lossy().into_owned();
        out.extend(read_package(dir, folder));
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The package in `dir`, if it has a manifest; `folder` is the id the manifest must name. A v1 widget's module
/// folder (only an `index.js`, say) is not a package: its entry in widgets.json names it instead.
fn read_package(dir: PathBuf, folder: String) -> Option<Found> {
    let manifest_path = dir.join(MANIFEST_FILE);
    if !manifest_path.exists() {
        return None;
    }
    let bytes = std::fs::read(&manifest_path).map_err(|e| format!("can't read widget.json: {e}"));
    let manifest = bytes
        .as_ref()
        .map_err(Clone::clone)
        .and_then(|b| serde_json::from_slice::<Manifest>(b).map_err(|e| format!("widget.json: {e}")))
        .and_then(|m| validate(&m, &folder).map(|()| m));
    let files = bytes.and_then(|b| files_with_manifest(&dir, &b));
    Some(Found { id: folder, files, dir, manifest, implied: false })
}

/// [`hash_files`], with the manifest's hash taken from `parsed`, the bytes it was read from: the package's hash never names
/// one version of `widget.json` while the kind and permissions come from another.
fn files_with_manifest(dir: &Path, parsed: &[u8]) -> Result<BTreeMap<String, String>, String> {
    let mut files = hash_files(dir)?;
    // A case-insensitive disk may list it under another spelling than the one it was opened by.
    let name = files.keys().find(|k| *k == MANIFEST_FILE).or_else(|| files.keys().find(|k| k.eq_ignore_ascii_case(MANIFEST_FILE)));
    let name = name.cloned().ok_or("widget.json went while the package was read")?;
    files.insert(name, hex::encode(Sha256::digest(parsed)));
    Ok(files)
}

/// A v1 `widgets.json` entry with a `module` as an implied trusted package
/// (spec §5.5): its one module file is the package.
pub fn implied_from_v1(key: &str, entry: &WidgetConfigType, widgets_dir: &Path) -> Option<Found> {
    let module = entry.module.as_str();
    if module.is_empty() {
        return None;
    }
    let view = entry.block_def.meta.get("view").and_then(|v| v.as_str())?.to_string();
    let name = view.strip_prefix("ext:")?;
    if name.contains('/') {
        return None;
    }
    let raw = Path::new(module);
    let path = if raw.is_absolute() { raw.to_path_buf() } else { widgets_dir.join(raw) };
    let dir = path.parent()?.to_path_buf();
    let file = path.file_name()?.to_string_lossy().into_owned();
    let slug: String = name.chars().map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' }).collect();
    let id = format!("local.{slug}");
    let files = std::fs::read(&path)
        .map_err(|e| format!("can't read {}: {e}", path.display()))
        .map(|bytes| BTreeMap::from([(file.clone(), hex::encode(Sha256::digest(&bytes)))]));
    let manifest = Manifest {
        manifest_version: MANIFEST_VERSION,
        id: id.clone(),
        name: if entry.label.is_empty() { name.to_string() } else { entry.label.clone() },
        version: "0.0.0".to_string(),
        description: Some(format!("From widgets.json ({key})")),
        author: None,
        homepage: None,
        icon: Some(entry.icon.clone()).filter(|i| !i.is_empty()),
        default_hue: None,
        kind: Some(WidgetKind::Trusted),
        entry: Some(file),
        permissions: vec![],
        min_agent_mux: None,
        contributes: ManifestContributes {
            panes: vec![ManifestPane { name: slug, label: None, icon: None, entry: None, default_meta: None, singleton: false }],
            commands: vec![],
            status_items: vec![],
        },
    };
    Some(Found { id, dir, manifest: Ok(manifest), files, implied: true })
}

/// The view a pane opens as: `ext:<id>/<name>`, or a v1 widget's own name.
fn pane_view(found: &Found, m: &Manifest, pane: &ManifestPane, v1_view: Option<&str>) -> String {
    match (found.implied, v1_view) {
        (true, Some(v)) => v.to_string(),
        _ => format!("ext:{}/{}", m.id, pane.name),
    }
}

/// The files URL's unguessable part: HMAC(instance secret, id, hash), so a web
/// page outside AgentMux can't name a package's files (they aren't secret,
/// but nothing else needs them).
pub fn files_key(secret: &str, id: &str, hash: &str) -> String {
    let mut mac = Hmac::<Sha256>::new_from_slice(secret.as_bytes()).expect("any key length");
    mac.update(b"agentmux-widget-files\0");
    mac.update(id.as_bytes());
    mac.update(b"\0");
    mac.update(hash.as_bytes());
    hex::encode(&mac.finalize().into_bytes()[..16])
}

/// A pane's entry file that the package doesn't have.
fn missing_entry(m: &Manifest, files: &BTreeMap<String, String>) -> Option<String> {
    let entries = m.contributes.panes.iter().map(|p| p.entry.clone().unwrap_or_else(|| m.default_entry()));
    entries.into_iter().find(|entry| !files.contains_key(entry))
}

/// Combine what's on disk with this instance's approvals and pins.
pub fn describe(found: &Found, approvals: &Approvals, pins: &Pins, secret: &str, v1_view: Option<&str>) -> WidgetPackageInfo {
    let folder = found.dir.display().to_string();
    let invalid = |error: String| WidgetPackageInfo {
        id: found.id.clone(),
        name: found.id.clone(),
        version: String::new(),
        description: None,
        author: None,
        homepage: None,
        icon: "puzzle-piece".to_string(),
        default_hue: None,
        kind: WidgetKind::Sandboxed,
        permissions: vec![],
        granted: vec![],
        state: WidgetState::Invalid,
        error: Some(error),
        hash: String::new(),
        panes: vec![],
        commands: vec![],
        status_items: vec![],
        signature: sig::describe(&found.id, None, pins),
        files_url: None,
        implied: found.implied,
        folder: folder.clone(),
        pack: None,
    };
    let m = match &found.manifest {
        Ok(m) => m,
        Err(e) => return invalid(e.clone()),
    };
    let files = match &found.files {
        Ok(f) => f,
        Err(e) => return invalid(e.clone()),
    };
    if let Some(entry) = missing_entry(m, files) {
        return invalid(format!("its entry {entry:?} isn't in the package"));
    }
    let hash = package_hash(files);
    let signer = match sig::check(&sig::WIDGET, &found.dir, &m.id, &m.version, &hash) {
        None => None,
        Some(Ok(key)) => Some(key),
        Some(Err(e)) => return invalid(e),
    };
    let kind = m.kind();
    let approval = approvals.get(&m.id);
    let state = match approval {
        None => WidgetState::NeedsApproval,
        Some(a) if a.hash != hash || a.kind != kind || a.signer != signer => WidgetState::Changed,
        Some(a) if !a.enabled => WidgetState::Disabled,
        Some(_) => WidgetState::Approved,
    };
    let icon = m.icon.clone().unwrap_or_else(|| "puzzle-piece".to_string());
    let panes = m
        .contributes
        .panes
        .iter()
        .map(|p| WidgetPaneInfo {
            view: pane_view(found, m, p, v1_view),
            name: p.name.clone(),
            label: p.label.clone().unwrap_or_else(|| m.name.clone()),
            icon: p.icon.clone().unwrap_or_else(|| icon.clone()),
            entry: p.entry.clone().unwrap_or_else(|| m.default_entry()),
            singleton: p.singleton,
            default_meta: p.default_meta.clone().unwrap_or_default(),
        })
        .collect::<Vec<WidgetPaneInfo>>();
    let commands = m
        .contributes
        .commands
        .iter()
        .map(|c| {
            let pane = c.pane.as_deref().unwrap_or(&m.contributes.panes[0].name);
            WidgetCommandInfo {
                id: c.id.clone(),
                title: c.title.clone(),
                icon: c.icon.clone().unwrap_or_else(|| icon.clone()),
                view: panes.iter().find(|p| p.name == pane).map(|p| p.view.clone()).unwrap_or_default(),
                keywords: c.keywords.clone().unwrap_or_default(),
            }
        })
        .collect();
    let status_items = m
        .contributes
        .status_items
        .iter()
        .map(|s| WidgetStatusItemInfo {
            id: s.id.clone(),
            text: s.text.clone(),
            icon: s.icon.clone().unwrap_or_else(|| icon.clone()),
            tooltip: s.tooltip.clone(),
            command: s.command.clone(),
            alignment: s.alignment.unwrap_or_default(),
        })
        .collect();
    let files_url = (state == WidgetState::Approved)
        .then(|| format!("/agentmux/widget-files/{}/{}/{}/", m.id, hash, files_key(secret, &m.id, &hash)));
    WidgetPackageInfo {
        id: m.id.clone(),
        name: m.name.clone(),
        version: m.version.clone(),
        description: m.description.clone(),
        author: m.author.clone(),
        homepage: m.homepage.clone(),
        icon,
        default_hue: m.default_hue,
        kind: kind.clone(),
        permissions: if kind == WidgetKind::Trusted { vec![] } else { m.permissions.clone() },
        granted: approval.filter(|a| a.hash == hash).map(|a| a.permissions.clone()).unwrap_or_default(),
        state,
        error: None,
        hash,
        panes,
        commands,
        status_items,
        signature: sig::describe(&m.id, signer.as_deref(), pins),
        files_url,
        implied: found.implied,
        folder,
        pack: None,
    }
}

/// The widget-bar entries an approved, enabled package adds, keyed
/// `ext@<id>/<name>` (spec §5.4). v1 widgets already have theirs.
pub fn widget_entries(packages: &[WidgetPackageInfo]) -> HashMap<String, WidgetConfigType> {
    let mut out = HashMap::new();
    for p in packages.iter().filter(|p| p.state == WidgetState::Approved && !p.implied) {
        for pane in &p.panes {
            let mut entry = WidgetConfigType {
                label: pane.label.clone(),
                icon: pane.icon.clone(),
                description: p.description.clone().unwrap_or_default(),
                ..Default::default()
            };
            entry.block_def.meta.insert("view".to_string(), serde_json::Value::String(pane.view.clone()));
            for (k, v) in &pane.default_meta {
                entry.block_def.meta.insert(k.clone(), v.clone());
            }
            out.insert(format!("ext@{}/{}", p.id, pane.name), entry);
        }
    }
    out
}

// ── The service ─────────────────────────────────────────────────────────────

/// srv's view of the widgets folder and this instance's approvals.
pub struct WidgetPackages {
    pub widgets_dir: PathBuf,
    approvals_path: PathBuf,
    pins_path: PathBuf,
    secret: String,
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    found: Vec<Found>,
    v1_views: HashMap<String, String>,
    packages: Vec<WidgetPackageInfo>,
    approvals: Approvals,
    pins: Pins,
}

static SERVICE: OnceLock<Arc<WidgetPackages>> = OnceLock::new();

pub fn service() -> Option<&'static Arc<WidgetPackages>> {
    SERVICE.get()
}

/// `~/.agentmux/widgets`, shared by every channel (spec §3, decision 5).
pub fn widgets_dir() -> PathBuf {
    crate::srv_info::agentmux_home()
        .unwrap_or_else(crate::backend::base::get_mux_data_dir)
        .join("widgets")
}

impl WidgetPackages {
    pub fn new(widgets_dir: PathBuf, data_dir: &Path, secret: String) -> Self {
        let approvals_path = data_dir.join(APPROVALS_FILE);
        let approvals = read_approvals(&approvals_path);
        let pins_path = data_dir.join(PUBLISHERS_FILE);
        let pins = sig::read_pins(&pins_path);
        Self { widgets_dir, approvals_path, pins_path, secret, inner: Mutex::new(Inner { approvals, pins, ..Default::default() }) }
    }

    pub fn install_global(self) -> &'static Arc<WidgetPackages> {
        SERVICE.get_or_init(|| Arc::new(self))
    }

    /// The process-wide service for tests, in one temp folder that lives as
    /// long as the process: every test that needs the global service shares
    /// it, so each finds its own package by id.
    #[cfg(any(test, feature = "test-support"))]
    pub fn for_tests() -> &'static Arc<WidgetPackages> {
        static DIR: OnceLock<tempfile::TempDir> = OnceLock::new();
        let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
        WidgetPackages::new(dir.path().join("widgets"), &dir.path().join("data"), "test-secret-key".into()).install_global()
    }

    /// Scan again, with the v1 entries currently in the user's widgets.json.
    pub fn rescan(&self, v1_entries: &HashMap<String, WidgetConfigType>) -> Vec<WidgetPackageInfo> {
        let mut found = scan(&self.widgets_dir);
        let mut v1_views = HashMap::new();
        let mut keys: Vec<&String> = v1_entries.keys().collect();
        keys.sort();
        for key in keys {
            if let Some(f) = implied_from_v1(key, &v1_entries[key], &self.widgets_dir) {
                if found.iter().any(|x| x.id == f.id) {
                    continue;
                }
                if let Some(v) = v1_entries[key].block_def.meta.get("view").and_then(|v| v.as_str()) {
                    v1_views.insert(f.id.clone(), v.to_string());
                }
                found.push(f);
            }
        }
        let owners = crate::backend::pack::store::owners(&crate::backend::pack::store::root_beside(&self.widgets_dir));
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let packages = found
            .iter()
            .map(|f| {
                let mut info = describe(f, &inner.approvals, &inner.pins, &self.secret, v1_views.get(&f.id).map(String::as_str));
                if let Some(owner) = owners.get(&f.id) {
                    owner.apply(&mut info, &inner.pins);
                }
                info
            })
            .collect::<Vec<_>>();
        inner.found = found;
        inner.v1_views = v1_views;
        inner.packages = packages.clone();
        packages
    }

    pub fn list(&self) -> Vec<WidgetPackageInfo> {
        self.inner.lock().unwrap_or_else(|p| p.into_inner()).packages.clone()
    }

    /// Record the user's approval of exactly `hash`, signed by the key whose
    /// fingerprint the prompt showed (`shown_signer`, "" for unsigned); the
    /// host-only route calls this. Fails if the package or its signature
    /// changed since the prompt was shown: `widget.sig` isn't in the hash, so
    /// it is checked here (SPEC_WIDGET_SHARING_2026_10_10.md §2.3).
    pub fn approve(&self, id: &str, hash: &str, shown_signer: &str) -> Result<(), String> {
        // A widget that came with a pack changes with its pack: nothing waiting takes its place, and only the files the
        // pack put there are approved.
        let packs = crate::backend::pack::store::root_beside(&self.widgets_dir);
        let mut by_pack = None;
        if let Some(owner) = crate::backend::pack::store::owners(&packs).get(id) {
            self.drop_waiting(id);
            if !owner.holds(hash) {
                return Err(format!("{id} came with the pack {}; change the pack instead", owner.pack));
            }
            // What the list showed for a widget only the pack signs.
            by_pack = owner.shown_fingerprint(&self.pins());
        }
        self.bring_in_waiting(id, hash, shown_signer)?;
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let found = inner.found.iter().find(|f| f.id == id).ok_or("no such widget")?;
        let m = found.manifest.as_ref().map_err(|e| e.clone())?;
        let files = found.files.as_ref().map_err(|e| e.clone())?;
        if package_hash(files) != hash {
            return Err("the widget changed since you were asked; review it again".to_string());
        }
        let signer = match sig::check(&sig::WIDGET, &found.dir, &m.id, &m.version, hash) {
            None => None,
            Some(Ok(key)) => Some(key),
            Some(Err(e)) => return Err(e),
        };
        if signer.as_deref().map(sig::fingerprint).or(by_pack).unwrap_or_default() != shown_signer {
            return Err("the widget's signature changed since you were asked; review it again".to_string());
        }
        let approval = Approval {
            hash: hash.to_string(),
            kind: m.kind(),
            permissions: if m.kind() == WidgetKind::Trusted { vec![] } else { m.permissions.clone() },
            files: files.clone(),
            approved_at: chrono::Utc::now().timestamp(),
            enabled: true,
            signer,
        };
        // The first signed package of a publisher pins it to its key; a
        // later one signed otherwise doesn't move the pin
        // (SPEC_WIDGET_SHARING_2026_10_10.md §2.2).
        if batch::record_approval(&mut inner, id, approval) {
            sig::write_pins(&self.pins_path, &inner.pins)?;
        }
        write_approvals(&self.approvals_path, &inner.approvals)
    }

    /// Whether `kind` and `permissions`, as the person was shown them, are what version `hash` of `id` asks for. A version
    /// that is neither listed nor waiting is left for `approve` to refuse.
    pub fn check_shown(&self, id: &str, hash: &str, kind: WidgetKind, permissions: &[String]) -> Result<(), String> {
        let version = self.waiting(id).filter(|w| w.hash == hash).or_else(|| self.list().into_iter().find(|p| p.id == id && p.hash == hash));
        match version {
            Some(v) if v.kind != kind || v.permissions != permissions => Err("what the widget asks for isn't what you were shown; review it again".to_string()),
            _ => Ok(()),
        }
    }

    /// Who signed a package, against this instance's pins.
    pub fn describe_signature(&self, id: &str, signer: Option<&str>) -> WidgetSignatureInfo {
        sig::describe(id, signer, &self.inner.lock().unwrap_or_else(|p| p.into_inner()).pins)
    }

    /// An approved sandboxed package's approved bytes, for a bundle export
    /// (SPEC_WIDGET_SHARING_2026_10_10.md §3.4): every file hashed again
    /// against the approval, never a newer copy on disk, and its
    /// `widget.sig` when it still names the approved signer.
    pub fn approved_package(&self, id: &str) -> Result<(String, BTreeMap<String, Vec<u8>>), String> {
        let (dir, approval) = {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let a = inner.approvals.get(id).filter(|a| a.enabled).cloned().ok_or(format!("{id} isn't installed and turned on"))?;
            let dir = inner.found.iter().find(|f| f.id == id && !f.implied).map(|f| f.dir.clone()).ok_or(format!("{id} isn't a widget package"))?;
            (dir, a)
        };
        if approval.kind != WidgetKind::Sandboxed {
            return Err(format!("{id} is a trusted widget; bundles carry sandboxed widgets only"));
        }
        let mut files = BTreeMap::new();
        for (path, file_hash) in &approval.files {
            let bytes = std::fs::read(dir.join(path)).map_err(|e| format!("{id}: can't read {path}: {e}"))?;
            if hex::encode(Sha256::digest(&bytes)) != *file_hash {
                return Err(format!("{id} changed since you approved it; approve it again first"));
            }
            files.insert(path.clone(), bytes);
        }
        if let Some(signer) = &approval.signer {
            let text = std::fs::read(dir.join(sig::SIG_FILE)).map_err(|_| format!("{id} lost its signature since you approved it"))?;
            let manifest: Manifest = serde_json::from_slice(files.get(MANIFEST_FILE).ok_or("no widget.json")?).map_err(|e| e.to_string())?;
            if sig::check(&sig::WIDGET, &dir, id, &manifest.version, &approval.hash) != Some(Ok(signer.clone())) {
                return Err(format!("{id}'s signature changed since you approved it"));
            }
            files.insert(sig::SIG_FILE.to_string(), text);
        }
        Ok((approval.hash, files))
    }

    /// The publishers this instance has pinned to a key, for Settings.
    pub fn publishers(&self) -> Vec<WidgetPublisherPin> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.pins.iter().map(|(publisher, key)| WidgetPublisherPin { publisher: publisher.clone(), fingerprint: sig::fingerprint(key) }).collect()
    }

    /// Forget a publisher's key (the user's **Forget key**, through the host
    /// route): its next signed package pins it again.
    pub fn forget_publisher(&self, publisher: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        // A key this build cannot read is not in the map but is on disk, and is forgotten too.
        if inner.pins.remove(publisher).is_none() && !crate::backend::json_keep::has_record(&self.pins_path, publisher) {
            return Err(format!("no key is kept for {publisher:?}"));
        }
        sig::write_pins_removing(&self.pins_path, &inner.pins, publisher)
    }

    pub fn set_enabled(&self, id: &str, enabled: bool) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        let a = inner.approvals.get_mut(id).ok_or("that widget isn't approved")?;
        a.enabled = enabled;
        write_approvals(&self.approvals_path, &inner.approvals)
    }

    /// Forget a package's approval (uninstall does this; so does a v1 entry
    /// leaving widgets.json, at the next rescan's caller's choice).
    pub fn forget(&self, id: &str) -> Result<(), String> {
        self.forget_kept(id)?;
        self.forget_approval(id)
    }

    /// [`Self::forget`], leaving what is kept under `id` for its maker.
    pub fn forget_approval(&self, id: &str) -> Result<(), String> {
        let mut inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        self.drop_waiting(id);
        inner.approvals.remove(id);
        write_approvals_removing(&self.approvals_path, &inner.approvals, id)
    }

    pub fn package_dir(&self, id: &str) -> Option<(PathBuf, bool)> {
        let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
        inner.found.iter().find(|f| f.id == id).map(|f| (f.dir.clone(), f.implied))
    }

    /// The bytes of `path` in package `id`, if `hash` and `key` name its
    /// approved version and the file on disk still matches that approval
    /// (hashed now, not trusted from the last scan).
    pub fn read_file(&self, id: &str, hash: &str, key: &str, path: &str) -> Result<Vec<u8>, FileError> {
        if !valid_rel_path(path) {
            return Err(FileError::NotFound);
        }
        if !agentmux_common::secret_eq::secret_eq(key.as_bytes(), files_key(&self.secret, id, hash).as_bytes()) {
            return Err(FileError::NotFound);
        }
        let (dir, file_hash) = {
            let inner = self.inner.lock().unwrap_or_else(|p| p.into_inner());
            let approval = inner.approvals.get(id).filter(|a| a.hash == hash && a.enabled).ok_or(FileError::NotFound)?;
            let file_hash = approval.files.get(path).cloned().ok_or(FileError::NotFound)?;
            let dir = inner.found.iter().find(|f| f.id == id).map(|f| f.dir.clone()).ok_or(FileError::NotFound)?;
            (dir, file_hash)
        };
        let full = dir.join(path);
        // No links anywhere on the way: the approved bytes are the package's
        // own, not wherever a link points now.
        let mut p = dir.clone();
        for c in Path::new(path).components() {
            p.push(c);
            if std::fs::symlink_metadata(&p).map(|m| m.file_type().is_symlink()).unwrap_or(true) {
                return Err(FileError::NotFound);
            }
        }
        let bytes = std::fs::read(&full).map_err(|_| FileError::NotFound)?;
        if hex::encode(Sha256::digest(&bytes)) != file_hash {
            return Err(FileError::Changed);
        }
        Ok(bytes)
    }
}

// ── Keeping everyone current ────────────────────────────────────────────────

/// Scan again, merge the widget bar again, and tell every UI.
pub fn refresh(
    config_watcher: &Arc<crate::backend::wconfig::ConfigState>,
    event_bus: &Arc<crate::backend::eventbus::EventBus>,
    broker: &crate::backend::mps::Broker,
) -> Vec<WidgetPackageInfo> {
    let Some(svc) = service() else {
        return vec![];
    };
    let packages = svc.rescan(&crate::backend::user_widgets::last_v1_entries());
    crate::backend::user_widgets::recompute(config_watcher);
    crate::backend::config_watcher_fs::broadcast_full_config(config_watcher, event_bus);
    publish(broker, &packages);
    packages
}

/// `refresh` on a blocking thread: a rescan reads and hashes every file of
/// every package, which mustn't stall an async worker.
pub async fn refresh_off_thread(
    config_watcher: &Arc<crate::backend::wconfig::ConfigState>,
    event_bus: &Arc<crate::backend::eventbus::EventBus>,
    broker: &Arc<crate::backend::mps::Broker>,
) -> Vec<WidgetPackageInfo> {
    let (c, e, b) = (config_watcher.clone(), event_bus.clone(), broker.clone());
    tokio::task::spawn_blocking(move || refresh(&c, &e, &b)).await.unwrap_or_default()
}

/// Tell every UI the package list (Settings → Widgets and the loader follow it).
pub fn publish(broker: &crate::backend::mps::Broker, packages: &[WidgetPackageInfo]) {
    broker.publish_event::<crate::backend::mps_events::WidgetPackages>(&crate::backend::mps_events::WidgetPackagesEvent { packages: packages.to_vec() }, vec![], 0);
}

/// Start the service: scan, merge, and watch the widgets folder.
pub fn start(
    data_dir: &Path,
    secret: String,
    pool: Arc<crate::backend::fs_watch::FsWatchPool>,
    config_watcher: Arc<crate::backend::wconfig::ConfigState>,
    event_bus: Arc<crate::backend::eventbus::EventBus>,
    broker: Arc<crate::backend::mps::Broker>,
) {
    let data_dir = if data_dir.as_os_str().is_empty() { crate::backend::base::get_mux_data_dir() } else { data_dir.to_path_buf() };
    let data_dir = data_dir.as_path();
    let dir = widgets_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        tracing::warn!(dir = %dir.display(), error = %e, "can't create the widgets folder; widget packages off");
        return;
    }
    // Before the first scan: a pack change that was stopped half way is finished or taken back.
    crate::backend::pack::store::repair_at_start(&dir);
    let service = WidgetPackages::new(dir.clone(), data_dir, secret).install_global();
    let packages = refresh(&config_watcher, &event_bus, &broker);
    tracing::info!(dir = %dir.display(), count = packages.len(), "widget packages scanned");
    service.ask_again_for_waiting(); // a UI reads the requests when it starts (`widgets.requests`)

    let mut events = pool.events();
    let _sub = pool.subscribe_dir_recursive(&dir);
    let watched = dir.canonicalize().unwrap_or(dir);
    tokio::spawn(async move {
        let _sub = _sub;
        loop {
            match events.recv().await {
                Ok(ev) if ev.path.starts_with(&watched) => {}
                Ok(_) => continue,
                Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => {}
            }
            // Coalesce a burst (an editor's save, a copy of a whole folder).
            tokio::time::sleep(std::time::Duration::from_millis(400)).await;
            while events.try_recv().is_ok() {}
            refresh_off_thread(&config_watcher, &event_bus, &broker).await;
        }
    });
}

#[derive(Debug, PartialEq)]
pub enum FileError {
    NotFound,
    /// The file no longer matches what the user approved.
    Changed,
}

/// The content type a widget file is served with.
pub fn content_type(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    match ext.as_str() {
        "html" | "htm" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" | "map" => "application/json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        "wasm" => "application/wasm",
        "txt" | "md" => "text/plain; charset=utf-8",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        _ => "application/octet-stream",
    }
}

/// The policy every widget file is served with (spec §6.1).
pub const WIDGET_CSP: &str = "default-src 'none'; script-src 'self' 'unsafe-inline' 'unsafe-eval' blob:; \
style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; media-src 'self' blob:; \
connect-src 'none'; frame-src 'none'; form-action 'none'; base-uri 'none'";

// ── Install and uninstall (spec §8.4) ───────────────────────────────────────

/// Copy the package at `source` (a folder, a `widget.json` in one, or a
/// `.zip`) into the widgets folder; returns its id. Validates first; refuses
/// to replace an existing package unless `replace`.
pub fn install(widgets_dir: &Path, source: &Path, replace: bool) -> Result<String, String> {
    install_package(widgets_dir, source, replace, MANIFEST_FILE, |root| validate_manifest(root).and_then(|id| not_a_packs(widgets_dir, id)))
}

/// A widget that came with a pack changes with its pack, never by itself.
fn not_a_packs(widgets_dir: &Path, id: String) -> Result<String, String> {
    match crate::backend::pack::store::owners(&crate::backend::pack::store::root_beside(widgets_dir)).get(&id) {
        Some(owner) => Err(format!("{id} came with the pack {}; change the pack instead", owner.pack)),
        None => Ok(id),
    }
}

/// [`install`] for a package a container agent built in its workspace, whose host folder is `root`:
/// every file is read only if it is inside `root`. On Unix the copy walks open folders and follows no link
/// (`widget::beneath`); elsewhere each file is checked as it is opened (see [`open_within`]).
pub fn install_within(widgets_dir: &Path, source: &Path, replace: bool, root: &Path) -> Result<String, String> {
    let canonical = root.canonicalize().map_err(|e| format!("the workspace can't be read: {e}"))?;
    // `source` was built under the workspace as given. If that path goes through a link (macOS keeps /var and /tmp under
    // /private), the walk below, which refuses links, would reject it: name the same place under the canonical folder.
    let source = match source.strip_prefix(root) {
        Ok(rel) => canonical.join(rel),
        Err(_) => source.to_path_buf(),
    };
    let check = |root: &Path| validate_manifest(root).and_then(|id| not_a_packs(widgets_dir, id));
    install_checked(widgets_dir, &source, replace, MANIFEST_FILE, Some(&canonical), check)
}

fn validate_manifest(root: &Path) -> Result<String, String> {
    let manifest: Manifest =
        serde_json::from_str(&std::fs::read_to_string(root.join(MANIFEST_FILE)).map_err(|e| format!("can't read widget.json: {e}"))?)
            .map_err(|e| format!("widget.json: {e}"))?;
    validate(&manifest, &manifest.id)?;
    hash_files(root)?;
    Ok(manifest.id)
}

/// The package folder in an unpacked zip or a copied folder: `stage`
/// itself, or its one top folder, whichever holds `manifest_file`.
pub(crate) fn package_root(stage: &Path, manifest_file: &str) -> Result<PathBuf, String> {
    if stage.join(manifest_file).exists() {
        return Ok(stage.to_path_buf());
    }
    // A zip made by Finder holds a `__MACOSX` folder beside the package's: not a second top folder.
    let mut dirs = std::fs::read_dir(stage)
        .map_err(|e| e.to_string())?
        .flatten()
        .filter(|e| e.path().is_dir() && !is_system_litter(&e.file_name().to_string_lossy()));
    match (dirs.next(), dirs.next()) {
        (Some(d), None) if d.path().join(manifest_file).exists() => Ok(d.path()),
        _ => Err(format!("no {manifest_file} at the package's top level")),
    }
}

/// Copy the package at `source` (a folder, its `manifest_file`, or a
/// `.zip`) into `packages_dir`, in a folder named by the id `check` returns
/// once it has validated the staged copy. Shared by widgets and job
/// templates (docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.4).
pub(crate) fn install_package(
    packages_dir: &Path,
    source: &Path,
    replace: bool,
    manifest_file: &str,
    check: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<String, String> {
    install_checked(packages_dir, source, replace, manifest_file, None, check)
}

fn install_checked(
    packages_dir: &Path,
    source: &Path,
    replace: bool,
    manifest_file: &str,
    within: Option<&Path>,
    check: impl FnOnce(&Path) -> Result<String, String>,
) -> Result<String, String> {
    let is_zip = source.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"));
    let staging = tempfile::tempdir_in(packages_dir.parent().unwrap_or(packages_dir))
        .or_else(|_| tempfile::tempdir())
        .map_err(|e| format!("can't make a staging folder: {e}"))?;
    let stage = staging.path().join("pkg");
    let folder = if source.file_name().is_some_and(|n| n == manifest_file) { source.parent().unwrap_or(source) } else { source };
    match within {
        // A container agent's workspace is read through open folders, so no swap on the way is followed.
        #[cfg(unix)]
        Some(root) if is_zip => unzip_from(super::beneath::file_beneath(root, source).map_err(|e| beneath_error(source, e))?, &stage)?,
        #[cfg(unix)]
        Some(root) => {
            let dir = super::beneath::dir_beneath(root, folder).map_err(|e| beneath_error(folder, e))?;
            copy_tree_beneath(&dir, &stage, &mut Budget::default())?;
        }
        _ if is_zip => unzip_from(open_within(source, within)?, &stage)?,
        _ => copy_tree(folder, &stage, &mut Budget::default(), within)?,
    }
    // A zip may hold the package at its root or in one top-level folder.
    let root = package_root(&stage, manifest_file)?;
    let id = check(&root)?;
    std::fs::create_dir_all(packages_dir).map_err(|e| e.to_string())?;
    let dest = packages_dir.join(&id);
    // A replaced version moves aside first and comes back if the new one
    // can't be put in place, so a failed install never leaves nothing.
    let old = staging.path().join("old");
    let replacing = dest.exists();
    if replacing {
        if !replace {
            return Err(format!("{id} is already installed"));
        }
        std::fs::rename(&dest, &old).map_err(|e| format!("can't replace the installed version: {e}"))?;
    }
    if let Err(e) = put_in_place(&root, &dest) {
        let _ = std::fs::remove_dir_all(&dest);
        if replacing {
            let _ = std::fs::rename(&old, &dest);
        }
        return Err(e);
    }
    Ok(id)
}

/// Moves the staged package to `dest`, or copies it when they're on
/// different drives.
fn put_in_place(root: &Path, dest: &Path) -> Result<(), String> {
    if std::fs::rename(root, dest).is_ok() {
        return Ok(());
    }
    copy_tree(root, dest, &mut Budget::default(), None)
}

/// What a package may still take while it is copied or unpacked: the limits
/// apply to the bytes actually written, so neither a large folder nor a zip
/// whose header understates its sizes can fill the disk before hash_files.
#[derive(Default)]
struct Budget {
    bytes: u64,
    files: usize,
}

impl Budget {
    /// Copies `from` into `to`, counting what was written against the limits.
    fn copy(&mut self, from: &mut impl std::io::Read, to: &Path) -> Result<(), String> {
        self.files += 1;
        if self.files > MAX_PACKAGE_FILES {
            return Err(format!("the package has over {MAX_PACKAGE_FILES} files"));
        }
        let left = MAX_PACKAGE_BYTES - self.bytes;
        let mut w = std::fs::File::create(to).map_err(|e| e.to_string())?;
        let written = std::io::copy(&mut from.take(left + 1), &mut w).map_err(|e| e.to_string())?;
        if written > left {
            return Err(format!("the package is over {} MB", MAX_PACKAGE_BYTES / (1024 * 1024)));
        }
        self.bytes += written;
        Ok(())
    }
}

/// `p` without Windows' `\\?\` verbatim prefix, so a canonical path compares with a folder given without it.
fn plain(p: &Path) -> &Path {
    let s = p.to_str().unwrap_or_default();
    match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC\\") => Path::new(rest),
        _ => p,
    }
}

/// Opens `path` to read. With `within` (a canonical folder), the file must be one inside it: opened without
/// following a link, and the file at that path inside `within` right after is the one opened, so a path
/// whose folder was swapped for a link to somewhere else reads nothing from there.
pub(crate) fn open_within(path: &Path, within: Option<&Path>) -> Result<std::fs::File, String> {
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    if within.is_some() {
        std::os::unix::fs::OpenOptionsExt::custom_flags(&mut options, libc::O_NOFOLLOW);
    }
    let file = options.open(path).map_err(|e| format!("can't open {}: {e}", path.display()))?;
    if let Some(root) = within {
        let outside = || format!("{} is outside the workspace", path.display());
        let real = path.canonicalize().map_err(|_| outside())?;
        if !plain(&real).starts_with(plain(root)) {
            return Err(outside());
        }
        // The same file, on every platform (a Windows link is followed by the open, so the identity check is what catches it).
        let named = same_file::Handle::from_path(&real).map_err(|_| outside())?;
        let opened = same_file::Handle::from_file(file.try_clone().map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
        if named != opened {
            return Err(outside());
        }
    }
    Ok(file)
}

#[cfg(unix)]
fn beneath_error(path: &Path, e: std::io::Error) -> String {
    format!("{} is outside the workspace or a link ({e})", path.display())
}

/// [`copy_tree`] for a folder that is open: every entry is opened relative to it, and a link is an error.
#[cfg(unix)]
fn copy_tree_beneath(dir: &std::os::fd::OwnedFd, to: &Path, budget: &mut Budget) -> Result<(), String> {
    use super::beneath::Kind;
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for (name, kind) in super::beneath::entries(dir).map_err(|e| format!("can't read the folder: {e}"))? {
        if is_system_litter(&name.to_string_lossy()) {
            continue;
        }
        let target = to.join(&name);
        let shown = || name.to_string_lossy().into_owned();
        match kind {
            Kind::Link => return Err(format!("{} is a link; a package can't contain links", shown())),
            Kind::Dir => {
                let sub = super::beneath::subdir(dir, &name).map_err(|e| beneath_error(Path::new(&name), e))?;
                copy_tree_beneath(&sub, &target, budget)?;
            }
            Kind::File => {
                let mut f = super::beneath::file_in(dir, &name).map_err(|e| beneath_error(Path::new(&name), e))?;
                budget.copy(&mut f, &target)?;
            }
            Kind::Other => return Err(format!("{} isn't a regular file", shown())),
        }
    }
    Ok(())
}

fn copy_tree(from: &Path, to: &Path, budget: &mut Budget, within: Option<&Path>) -> Result<(), String> {
    if let Some(root) = within {
        if !from.canonicalize().is_ok_and(|real| plain(&real).starts_with(plain(root))) {
            return Err(format!("{} is outside the workspace", from.display()));
        }
    }
    std::fs::create_dir_all(to).map_err(|e| e.to_string())?;
    for entry in std::fs::read_dir(from).map_err(|e| format!("can't read {}: {e}", from.display()))? {
        let entry = entry.map_err(|e| e.to_string())?;
        if is_system_litter(&entry.file_name().to_string_lossy()) {
            continue;
        }
        let ft = entry.file_type().map_err(|e| e.to_string())?;
        let target = to.join(entry.file_name());
        if ft.is_symlink() {
            return Err(format!("{} is a link; a package can't contain links", entry.path().display()));
        } else if ft.is_dir() {
            copy_tree(&entry.path(), &target, budget, within)?;
        } else {
            let mut f = open_within(&entry.path(), within)?;
            budget.copy(&mut f, &target)?;
        }
    }
    Ok(())
}

pub(crate) fn unzip(zip_path: &Path, to: &Path) -> Result<(), String> {
    unzip_from(open_within(zip_path, None)?, to)
}

fn unzip_from(file: std::fs::File, to: &Path) -> Result<(), String> {
    let mut archive = zip::ZipArchive::new(file).map_err(|e| format!("not a zip file: {e}"))?;
    if archive.len() > MAX_PACKAGE_FILES {
        return Err(format!("the package has over {MAX_PACKAGE_FILES} files"));
    }
    let mut budget = Budget::default();
    for i in 0..archive.len() {
        let mut f = archive.by_index(i).map_err(|e| e.to_string())?;
        let raw_name = f.name().map_err(|e| format!("unreadable name in the zip: {e}"))?.into_owned();
        // Our own guard, not the zip library's normalization: a `..` component, an absolute name or a
        // drive letter is refused outright. An entry that is only the archive's root (`./`) carries
        // no path and is skipped, as some writers put it first.
        let rel = match crate::backend::bundle_export::sanitize_context_relative_path(&raw_name) {
            Some(rel) => rel,
            None if crate::backend::bundle_export::is_root_zip_entry(&raw_name) => continue,
            None => return Err(format!("unsafe path in the zip: {raw_name}")),
        };
        if rel.split('/').any(is_system_litter) {
            continue;
        }
        if f.is_symlink() {
            return Err(format!("{raw_name} is a link; a package can't contain links"));
        }
        let out = to.join(rel);
        if f.is_dir() {
            std::fs::create_dir_all(&out).map_err(|e| e.to_string())?;
            continue;
        }
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        budget.copy(&mut f, &out)?;
    }
    Ok(())
}

use std::io::Read as _;

pub(crate) mod batch;
mod gone;
pub mod pending;

#[cfg(test)]
#[path = "packages_tests.rs"]
mod tests;
