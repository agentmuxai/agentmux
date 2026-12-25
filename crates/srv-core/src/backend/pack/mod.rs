// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Packs: a signed folder of widgets, skills and a Factory plan (docs/specs/SPEC_PACK_FILE_2026_12_23.md).
//! This reads, checks, hashes and signs one; [`store`] installs it.

mod files;
mod manifest;
pub mod store;
mod yaml;

use std::collections::BTreeMap;
use std::path::Path;

use base64::Engine;
use ed25519_dalek::{Signer, SigningKey};
use sha2::{Digest, Sha256};

pub use files::{check_files, read_folder, Files, MAX_PACK_BYTES, MAX_PACK_FILES};
pub use manifest::{Manifest, MANIFEST_VERSION, PLAN_FILE};

use crate::backend::factory::plan::{self, Plan};
use crate::backend::skill_import::parse_skill_md;
use crate::backend::widget::packages::{self, is_slug, package_hash, WidgetKind};
use crate::backend::widget::signature::{self, Pins, WidgetSignatureInfo};

pub const MANIFEST_FILE: &str = "pack.yaml";
const MAX_MANIFEST_BYTES: usize = 64 * 1024;
/// The files a pack may hold at its root besides the manifest, the signature and the plan.
const DOCUMENTS: [&str; 2] = ["README.md", "LICENSE"];

/// Why a pack is refused: a stable `code` another implementation of these rules can be held to, and what to tell
/// the author.
#[derive(Debug, Clone, PartialEq)]
pub struct Refusal {
    pub code: &'static str,
    pub message: String,
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

fn refuse(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal { code, message: message.into() }
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackWidget {
    pub id: String,
    pub name: String,
    pub version: String,
    pub permissions: Vec<String>,
    /// The key, as base64, of its own `widget.sig`.
    pub signer: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackSkill {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PackPlan {
    pub name: String,
    pub seats: Vec<String>,
}

/// What a pack that passed holds.
#[derive(Debug, Clone, PartialEq)]
pub struct Report {
    pub id: String,
    pub version: String,
    pub name: String,
    pub summary: String,
    pub icon: Option<String>,
    /// The content hash: what is signed and, later, approved.
    pub hash: String,
    pub files: usize,
    pub bytes: u64,
    pub widgets: Vec<PackWidget>,
    pub skills: Vec<PackSkill>,
    pub plan: Option<PackPlan>,
    /// Files of skills that aren't Markdown: an agent may run them.
    pub other_files: Vec<String>,
    /// Left out of the pack as a system's own litter.
    pub skipped: Vec<String>,
    pub signature: WidgetSignatureInfo,
    /// The key, as base64, that signed it.
    pub signer: Option<String>,
}

/// Check a folder. The files returned are the ones that were checked.
pub fn check_folder(dir: &Path, pins: &Pins, running: &str) -> Result<(Report, Files), Refusal> {
    let (files, skipped) = read_folder(dir)?;
    let mut report = check(&files, pins, running)?;
    report.skipped = skipped;
    Ok((report, files))
}

/// Check a pack's files against the publishers in `pins`, for an AgentMux of version `running`.
pub fn check(files: &Files, pins: &Pins, running: &str) -> Result<Report, Refusal> {
    check_files(files)?;
    let text = files.get(MANIFEST_FILE).ok_or_else(|| refuse("no-manifest", "there is no pack.yaml in this folder"))?;
    if text.len() > MAX_MANIFEST_BYTES {
        return Err(refuse("manifest-too-large", format!("pack.yaml is over {} KB", MAX_MANIFEST_BYTES / 1024)));
    }
    let text = std::str::from_utf8(text).map_err(|_| refuse("yaml", "pack.yaml isn't UTF-8 text"))?;
    let manifest = manifest::read(text, running)?;
    if manifest.widgets.is_empty() && manifest.skills.is_empty() && !manifest.factory {
        return Err(refuse("empty-pack", "the pack lists no widgets, no skills and no plan"));
    }

    let widgets = manifest.widgets.iter().map(|name| widget(files, &manifest.id, name)).collect::<Result<Vec<_>, _>>()?;
    let skills = manifest.skills.iter().map(|name| skill(files, name)).collect::<Result<Vec<_>, _>>()?;
    let plan = if manifest.factory { Some(factory(files)?) } else { None };
    check_nothing_unlisted(files, &manifest)?;

    let hashes: BTreeMap<String, String> = files
        .iter()
        .filter(|(path, _)| path.as_str() != signature::PACK.sig_file)
        .map(|(path, bytes)| (path.clone(), hex::encode(Sha256::digest(bytes))))
        .collect();
    let hash = package_hash(&hashes);
    let signer = match files.get(signature::PACK.sig_file) {
        None => None,
        Some(bytes) => Some(verified(&signature::PACK, bytes, &manifest.id, &manifest.version, &hash, signature::PACK.sig_file)?),
    };
    if let Some(key) = &signer {
        if let Some(widget) = widgets.iter().find(|w| w.signer.as_ref().is_some_and(|s| s != key)) {
            return Err(refuse("bad-signature", format!("widgets/{} is signed by another key than the pack", widget.id)));
        }
    }

    Ok(Report {
        signature: signature::describe(&manifest.id, signer.as_deref(), pins),
        signer,
        id: manifest.id,
        version: manifest.version,
        name: manifest.name,
        summary: manifest.summary,
        icon: manifest.icon,
        hash,
        files: files.len(),
        bytes: files.values().map(|b| b.len() as u64).sum(),
        widgets,
        skills,
        plan,
        other_files: files.keys().filter(|p| p.starts_with("skills/") && !p.to_ascii_lowercase().ends_with(".md")).cloned().collect(),
        skipped: Vec::new(),
    })
}

/// Sign the pack in `dir` with the key from `seed`, writing its `pack.sig`. Only a pack that passes is signed.
pub fn sign_folder(dir: &Path, seed: &[u8; 32], running: &str) -> Result<Report, Refusal> {
    let (mut files, skipped) = read_folder(dir)?;
    files.remove(signature::PACK.sig_file);
    let unsigned = check(&files, &Pins::new(), running)?;
    let key = SigningKey::from_bytes(seed);
    let b64 = base64::engine::general_purpose::STANDARD;
    let signed = key.sign(&signature::signed_message(&signature::PACK, &unsigned.id, &unsigned.version, &unsigned.hash));
    let text = serde_json::json!({
        "sigVersion": 1,
        "algorithm": "ed25519",
        "publicKey": b64.encode(key.verifying_key().as_bytes()),
        "signature": b64.encode(signed.to_bytes()),
    })
    .to_string()
        + "\n";
    files.insert(signature::PACK.sig_file.to_string(), text.clone().into_bytes());
    let mut report = check(&files, &Pins::new(), running)?;
    std::fs::write(dir.join(signature::PACK.sig_file), text).map_err(|e| refuse("unreadable", format!("can't write pack.sig: {e}")))?;
    report.skipped = skipped;
    Ok(report)
}

fn verified(domain: &signature::Domain, bytes: &[u8], id: &str, version: &str, hash: &str, shown: &str) -> Result<String, Refusal> {
    let text = std::str::from_utf8(bytes).map_err(|_| refuse("bad-signature", format!("{shown} isn't text")))?;
    signature::verify_text(domain, text, id, version, hash).map_err(|e| refuse("bad-signature", format!("{shown}: {e}")))
}

/// One listed widget: today's widget rules, sandboxed only, and the pack's own publisher.
fn widget(files: &Files, pack_id: &str, name: &str) -> Result<PackWidget, Refusal> {
    let folder = format!("widgets/{name}/");
    let own: BTreeMap<&str, &Vec<u8>> = files.iter().filter_map(|(path, bytes)| Some((path.strip_prefix(&folder)?, bytes))).collect();
    let manifest = own
        .get(packages::MANIFEST_FILE)
        .ok_or_else(|| refuse("missing", format!("widgets lists widgets/{name}, which has no widget.json")))?;
    let bad = |why: String| refuse("bad-widget", format!("widgets/{name}: {why}"));
    let m: packages::Manifest = serde_json::from_slice(manifest).map_err(|e| bad(format!("widget.json: {e}")))?;
    packages::validate(&m, name).map_err(bad)?;
    if matches!(m.kind(), WidgetKind::Trusted) {
        return Err(bad("packs carry sandboxed widgets only".to_string()));
    }
    let publisher = signature::publisher_of(pack_id);
    if signature::publisher_of(&m.id) != publisher {
        return Err(bad(format!("a pack carries only its own publisher's widgets ({publisher}.*)")));
    }
    let default_entry = m.default_entry();
    for pane in &m.contributes.panes {
        let entry = pane.entry.as_deref().unwrap_or(&default_entry);
        if !own.contains_key(entry) {
            return Err(bad(format!("its entry {entry:?} isn't in the widget's folder")));
        }
    }
    if own.len() > packages::MAX_PACKAGE_FILES {
        return Err(refuse("too-many-files", format!("widgets/{name} has over {} files", packages::MAX_PACKAGE_FILES)));
    }
    if own.values().map(|b| b.len() as u64).sum::<u64>() > packages::MAX_PACKAGE_BYTES {
        return Err(refuse("too-large", format!("widgets/{name} is over {} MB", packages::MAX_PACKAGE_BYTES / (1024 * 1024))));
    }
    let signer: Option<String> = match own.get(signature::WIDGET.sig_file) {
        None => None,
        Some(bytes) => {
            let hashes: BTreeMap<String, String> = own
                .iter()
                .filter(|(path, _)| **path != signature::WIDGET.sig_file)
                .map(|(path, bytes)| (path.to_string(), hex::encode(Sha256::digest(bytes))))
                .collect();
            let shown = format!("widgets/{name}/widget.sig");
            Some(verified(&signature::WIDGET, bytes, &m.id, &m.version, &package_hash(&hashes), &shown)?)
        }
    };
    Ok(PackWidget { id: m.id, name: m.name, version: m.version, permissions: m.permissions, signer })
}

/// One listed skill, read as the app reads a `SKILL.md`, and named as its folder.
fn skill(files: &Files, name: &str) -> Result<PackSkill, Refusal> {
    let bad = |why: String| refuse("bad-skill", format!("skills/{name}: {why}"));
    if !is_slug(name) || name.len() > 64 {
        return Err(bad("a skill's folder is named with lowercase letters, digits and -".to_string()));
    }
    let bytes = files
        .get(&format!("skills/{name}/SKILL.md"))
        .ok_or_else(|| refuse("missing", format!("skills lists skills/{name}, which has no SKILL.md")))?;
    let text = std::str::from_utf8(bytes).map_err(|_| bad("SKILL.md isn't UTF-8 text".to_string()))?;
    let (said, description, _) = parse_skill_md(text, "");
    if said != name {
        return Err(bad(format!("SKILL.md starts with a block between --- lines that says name: {name}")));
    }
    if description.is_empty() {
        return Err(bad("SKILL.md needs a description".to_string()));
    }
    Ok(PackSkill { name: said, description })
}

/// The fields of a plan, by the object they sit in. A field this build doesn't read would be approved unseen, so
/// it is refused.
const PLAN_FIELDS: [&str; 11] = ["schemaVersion", "id", "version", "type", "name", "description", "preview", "stages", "edges", "gates", "workers"];
const PLAN_LISTS: [(&str, &[&str]); 4] = [
    ("stages", &["id", "name", "colour", "takes", "seat", "wip", "age_limit_s", "enforce"]),
    ("edges", &["from", "to", "kind"]),
    ("gates", &["id", "label", "after", "who", "needs", "resets_on", "by"]),
    ("workers", &["seat", "harness", "suggested_model", "instructions"]),
];

/// The first field of `value` this build's plan doesn't have, as `stages.colur`.
fn unknown_plan_field(value: &serde_json::Value) -> Option<String> {
    let unknown = |object: &serde_json::Value, known: &[&str]| {
        object.as_object().into_iter().flatten().map(|(k, _)| k).find(|k| !known.contains(&k.as_str())).cloned()
    };
    if let Some(field) = unknown(value, &PLAN_FIELDS) {
        return Some(field);
    }
    PLAN_LISTS.iter().find_map(|(list, known)| {
        let items = value.get(list)?.as_array()?;
        items.iter().find_map(|item| unknown(item, known)).map(|field| format!("{list}.{field}"))
    })
}

fn factory(files: &Files) -> Result<PackPlan, Refusal> {
    let bytes = files.get(PLAN_FILE).ok_or_else(|| refuse("missing", format!("factory lists {PLAN_FILE}, which isn't there")))?;
    let bad = |why: String| refuse("bad-plan", format!("{PLAN_FILE}: {why}"));
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
    if let Some(field) = unknown_plan_field(&value) {
        return Err(refuse("unknown-field", format!("{PLAN_FILE} has a field this AgentMux doesn't know: {field:?}")));
    }
    let plan: Plan = serde_json::from_slice(bytes).map_err(|e| bad(e.to_string()))?;
    let why = plan::validate(&plan);
    if !why.is_empty() {
        return Err(bad(why.join("; ")));
    }
    Ok(PackPlan { seats: plan.workers.iter().map(|w| w.seat.clone()).collect(), name: plan.name })
}

/// Everything in the folder is something the manifest lists, so nothing is carried that nobody is shown.
fn check_nothing_unlisted(files: &Files, manifest: &Manifest) -> Result<(), Refusal> {
    let folders: Vec<String> = manifest
        .widgets
        .iter()
        .map(|n| format!("widgets/{n}/"))
        .chain(manifest.skills.iter().map(|n| format!("skills/{n}/")))
        .collect();
    let listed = |path: &str| {
        path == MANIFEST_FILE
            || path == signature::PACK.sig_file
            || DOCUMENTS.contains(&path)
            || (manifest.factory && path == PLAN_FILE)
            || folders.iter().any(|f| path.starts_with(f.as_str()))
    };
    match files.keys().find(|p| !listed(p)) {
        Some(path) => Err(refuse("unlisted", format!("{path} is in the folder but pack.yaml doesn't list it"))),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
