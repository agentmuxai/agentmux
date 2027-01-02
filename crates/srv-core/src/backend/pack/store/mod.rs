// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Installing a pack of widgets from a folder, updating it, going back one version and removing it
//! (docs/specs/SPEC_PACK_FILE_2026_12_23.md §6).
//!
//! A pack's files live in `packs/<id>/current` beside the widgets folder, and its widgets in the widgets folder like
//! any other. Nothing here runs without a person's answer: [`PackStore::stage`] checks a folder and keeps a copy of the
//! checked bytes waiting, and [`PackStore::approve`], which only the person's answer reaches, installs from that copy.

mod swap;
mod types;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use sha2::{Digest, Sha256};

use super::{check_folder, Files, PackWidget, Refusal, Report, MANIFEST_FILE};
use crate::backend::widget::access::sessions;
use crate::backend::widget::packages::{self, hash_files, package_hash, valid_id, WidgetPackageInfo, WidgetPackages};
use crate::backend::widget::signature::{self, Pins, SignatureState, WidgetSignatureInfo};
pub use types::*;

const WAITING_DIR: &str = "packs-waiting";
pub(crate) const KEPT_FILE: &str = "pack-kept.json";
const RECORD_FILE: &str = "record.json";
/// A question nobody answered goes after this long, and the copy with it.
const WAITING_SECS: i64 = 24 * 60 * 60;
/// What every waiting copy may take together; the oldest go first.
const MAX_WAITING_BYTES: u64 = 3 * super::MAX_PACK_BYTES;
/// The key in [`KEPT_FILE`] that says a removal counts.
pub(crate) const REMOVAL: &str = "@removal";
/// This instance's installs whose follow-up is still to do, by pack. Its data is its own, so another instance on the same
/// packs folder can't do this for it.
const UNSETTLED_FILE: &str = "pack-unsettled.json";

/// An install whose follow-up is still to do. It counts once this instance's approvals carry its `stamp`.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Unsettled {
    stamp: i64,
    widgets: Vec<String>,
    /// The key that signed the installed version.
    maker: Option<String>,
}

/// What the store needs from the app around it.
pub trait PackHost {
    /// Whether the widget has saved anything here; nothing when that can't be read.
    fn has_data(&self, widget: &str) -> Option<bool>;
    fn purge_data(&self, widget: &str) -> Result<(), String>;
    /// Gives everything saved under `from` to `to`.
    fn move_data(&self, from: &str, to: &str) -> Result<(), String>;
    /// Scans the widgets again and tells every window.
    fn rescan(&self);
}

fn refuse(code: &'static str, message: impl Into<String>) -> Refusal {
    Refusal { code, message: message.into() }
}

fn failed(e: impl std::fmt::Display) -> Refusal {
    refuse("failed", e.to_string())
}

/// The packs folder that goes with a widgets folder, or with the folder new versions wait in inside it.
pub fn root_beside(widgets_dir: &Path) -> PathBuf {
    let widgets = match widgets_dir.file_name() {
        Some(name) if name == ".pending" => widgets_dir.parent().unwrap_or(widgets_dir),
        _ => widgets_dir,
    };
    widgets.parent().unwrap_or(widgets).join("packs")
}

/// `path` as a pack folder: a folder with a `pack.yaml` and no `widget.json`, or that `pack.yaml` itself.
pub fn pack_folder(path: &Path) -> Option<PathBuf> {
    if path.file_name().is_some_and(|n| n == MANIFEST_FILE) && path.is_file() {
        return path.parent().map(Path::to_path_buf);
    }
    let pack = path.join(MANIFEST_FILE).is_file() && !path.join(packages::MANIFEST_FILE).exists();
    pack.then(|| path.to_path_buf())
}

/// Ends a change that was left half made, at start. Left alone while another AgentMux is changing packs: the folder's
/// lock is held for the whole of a change, so nobody repairs one that is still being made.
pub fn repair_at_start(widgets_dir: &Path) {
    let root = root_beside(widgets_dir);
    if !root.is_dir() {
        return;
    }
    let repaired = swap::try_lock(&root).and_then(|lock| match lock {
        Some(_lock) => swap::repair(&root),
        None => Ok(()),
    });
    if let Err(e) = repaired {
        tracing::warn!(error = %e, "can't repair the packs folder");
    }
}

/// What is kept about an installed pack, shared by every AgentMux on the computer as its files are.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    /// The key that signed it, base64. It stays once a pack was signed, so going back to an unsigned version never
    /// opens the pack to another maker.
    signer: Option<String>,
    /// The key that signed the version installed now: what a window says about who made it.
    signed_by: Option<String>,
    hash: String,
    version: String,
    source: String,
    /// The version that can be gone back to.
    previous: Option<String>,
    /// What that version's files were when it was installed: it is brought back only as it was.
    previous_hash: Option<String>,
    installed_at: i64,
    /// Every widget the pack has had: its content hash, or empty for one a later version dropped.
    widgets: BTreeMap<String, String>,
}

/// A widget's data kept after its pack was removed, for the same maker only.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub(crate) struct Kept {
    pub(crate) signer: Option<String>,
    stamp: i64,
    /// The person asked for it to be deleted, and that is still to be done.
    #[serde(default)]
    pub(crate) delete: bool,
}

/// What a removed pack left saved under a widget's id.
pub struct KeptData {
    /// The key it is kept for, base64.
    pub maker: Option<String>,
    /// It is to be deleted, not kept.
    pub delete: bool,
}

/// What a pack's widgets are planned against.
struct Against<'a> {
    candidate: &'a Candidate,
    installed: Option<&'a Record>,
    owners: BTreeMap<String, Owner>,
    kept: BTreeMap<String, Kept>,
    change: PackChange,
}

/// One widget's part of the plan: what is asked, another maker whose things are at its id, and what was compared.
type PlannedWidget = (PackAskWidget, Option<Option<String>>, Value);

/// Writes the new version beside the swap's journal, with the record that goes with it.
fn lay_out(candidate: &Candidate, before: Option<&Record>, new: &Path) -> Result<Record, Refusal> {
    let again = before.is_some_and(|r| r.hash == candidate.report.hash);
    let mut widgets: BTreeMap<String, String> =
        before.iter().flat_map(|r| r.widgets.keys()).map(|w| (w.clone(), String::new())).collect();
    write_tree(&new.join("current"), candidate.files.iter()).map_err(failed)?;
    for widget in candidate.report.widgets.iter().map(|w| &w.id) {
        let folder = new.join("widgets").join(widget);
        write_tree(&folder, candidate.widget_files(widget)).map_err(failed)?;
        widgets.insert(widget.clone(), folder_hash(&folder).ok_or_else(|| failed(format!("can't read {widget}")))?);
    }
    let record = Record {
        signer: candidate.report.signer.clone().or_else(|| before.and_then(|r| r.signer.clone())),
        signed_by: candidate.report.signer.clone(),
        previous_hash: match before {
            _ if candidate.rollback => None,
            Some(r) if again => r.previous_hash.clone(),
            r => r.map(|r| r.hash.clone()),
        },
        hash: candidate.report.hash.clone(),
        version: candidate.report.version.clone(),
        source: candidate.source.clone(),
        previous: match before {
            _ if candidate.rollback => None,
            Some(r) if again => r.previous.clone(),
            r => r.map(|r| r.version.clone()),
        },
        installed_at: chrono::Utc::now().timestamp(),
        widgets,
    };
    write_record(&new.join(RECORD_FILE), &record).map_err(failed)?;
    Ok(record)
}

/// The record of the pack in `pack_dir`, if a pack is there, and whether it is damaged: one that can't be read still
/// owns the widgets its files name.
fn read_record(pack_dir: &Path) -> Option<(Record, bool)> {
    let text = std::fs::read(pack_dir.join(RECORD_FILE));
    if let Some(mut record) = text.as_ref().ok().and_then(|t| serde_json::from_slice::<Record>(t).ok()) {
        // These names become folders that are moved and removed.
        record.widgets.retain(|widget, _| valid_id(widget));
        return Some((record, false));
    }
    let widgets = pack_dir.join("current").join("widgets");
    if text.is_err() && !pack_dir.join("current").is_dir() {
        return None;
    }
    let widgets = std::fs::read_dir(widgets)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().to_str().filter(|n| valid_id(n)).map(|n| (n.to_string(), String::new())))
        .collect();
    Some((Record { widgets, ..Default::default() }, true))
}

/// Every installed pack's id, record, and whether that record is damaged.
fn installed(root: &Path) -> Vec<(String, Record, bool)> {
    let Ok(entries) = std::fs::read_dir(root) else { return Vec::new() };
    let mut out: Vec<(String, Record, bool)> = entries
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str().filter(|n| valid_id(n))?.to_string();
            read_record(&e.path()).map(|(record, damaged)| (id, record, damaged))
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0));
    out
}

/// Which pack a widget belongs to.
#[derive(Debug, Clone)]
pub struct Owner {
    pub pack: String,
    signer: Option<String>,
    hash: String,
}

pub fn owners(root: &Path) -> BTreeMap<String, Owner> {
    let mut out = BTreeMap::new();
    for (pack, record, _) in installed(root) {
        for (widget, hash) in record.widgets {
            out.insert(widget, Owner { pack: pack.clone(), signer: record.signed_by.clone(), hash });
        }
    }
    out
}

impl Owner {
    /// Whether `hash` is this widget as its pack put it there.
    pub(crate) fn holds(&self, hash: &str) -> bool {
        self.hash == hash
    }

    /// The fingerprint a window shows for this widget when it carries no signature of its own.
    pub(crate) fn shown_fingerprint(&self, pins: &Pins) -> Option<String> {
        signature_of(&self.pack, self.signer.as_deref(), pins).fingerprint
    }

    /// Marks a listed widget as its pack's. One the pack's signature covers and that carries none of its own is shown
    /// as signed by the pack's maker.
    pub(crate) fn apply(&self, info: &mut WidgetPackageInfo, pins: &Pins) {
        info.pack = Some(self.pack.clone());
        if info.signature.fingerprint.is_none() && self.signer.is_some() && self.hash == info.hash {
            info.signature = signature_of(&self.pack, self.signer.as_deref(), pins);
        }
    }
}

/// What a window shows about who signed `id`. Under our own name nothing can be told yet.
fn signature_of(id: &str, signer: Option<&str>, pins: &Pins) -> WidgetSignatureInfo {
    let publisher = signature::publisher_of(id);
    if signature::is_reserved(publisher) {
        return WidgetSignatureInfo { state: SignatureState::Unsigned, publisher: publisher.to_string(), fingerprint: None, pinned: None };
    }
    signature::describe(id, signer, pins)
}

fn unknown_maker(id: &str) -> bool {
    signature::is_reserved(signature::publisher_of(id))
}

/// Where `widget`'s saved data waits while a widget of another maker has its id. Nobody can come back for what
/// nobody signed, and it stays there all the same: nothing is deleted to make room.
pub fn aside(widget: &str, maker: Option<&str>) -> String {
    format!("{widget}@{}", maker.unwrap_or("unsigned"))
}

fn can_keep_data(id: &str, record: &Record) -> bool {
    record.signer.is_some() && !unknown_maker(id)
}

/// `a` against `b`, both semver: by numbers, and a pre-release before its release.
fn compare_versions(a: &str, b: &str) -> std::cmp::Ordering {
    let split = |v: &str| {
        let v = v.split('+').next().unwrap_or(v);
        let (core, pre) = v.split_once('-').map_or((v, None), |(c, p)| (c, Some(p.to_string())));
        (core.split('.').map(|n| n.parse::<u64>().unwrap_or(0)).collect::<Vec<_>>(), pre)
    };
    let ((ac, ap), (bc, bp)) = (split(a), split(b));
    ac.cmp(&bc).then_with(|| match (ap, bp) {
        (None, None) => std::cmp::Ordering::Equal,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (Some(_), None) => std::cmp::Ordering::Less,
        (Some(a), Some(b)) => a.cmp(&b),
    })
}

/// A pack that passed the file's own checks and could be installed.
struct Candidate {
    report: Report,
    files: Files,
    source: String,
    rollback: bool,
    staged_by: Option<String>,
}

impl Candidate {
    fn widget_files<'a>(&'a self, widget: &str) -> impl Iterator<Item = (&'a str, &'a Vec<u8>)> {
        let prefix = format!("widgets/{widget}/");
        self.files.iter().filter_map(move |(path, bytes)| Some((path.strip_prefix(prefix.as_str())?, bytes)))
    }

    /// The content hash its folder will have once it is in place.
    fn widget_hash(&self, widget: &str) -> String {
        let files = self
            .widget_files(widget)
            .filter(|(path, _)| *path != signature::WIDGET.sig_file)
            .map(|(path, bytes)| (path.to_string(), hex::encode(Sha256::digest(bytes))))
            .collect();
        package_hash(&files)
    }
}

/// What installing a candidate would change.
struct Plan {
    ask: PackAsk,
    /// A digest of everything on this computer the question was made against.
    basis: String,
    installed: Option<Record>,
    /// Widgets whose saved data here is another maker's, with that maker: it is set aside, and nothing of theirs
    /// carries over.
    foreign: Vec<(String, Option<String>)>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Waiting {
    question: String,
    basis: String,
    hash: String,
    signer: Option<String>,
    source: String,
    rollback: bool,
    staged_by: Option<String>,
    staged_at: i64,
}

fn write_tree(base: &Path, files: impl Iterator<Item = (impl AsRef<str>, impl AsRef<[u8]>)>) -> Result<(), String> {
    for (rel, bytes) in files {
        let path = base.join(rel.as_ref());
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        swap::write_synced(&path, bytes.as_ref()).map_err(|e| format!("can't write {}: {e}", rel.as_ref()))?;
    }
    Ok(())
}

/// The record, replaced whole.
fn write_record(path: &Path, record: &Record) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    swap::write_synced(&tmp, &serde_json::to_vec_pretty(record).map_err(|e| e.to_string())?)?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())
}

fn folder_hash(dir: &Path) -> Option<String> {
    hash_files(dir).ok().map(|files| package_hash(&files))
}

fn folder_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => folder_bytes(&e.path()),
            _ => e.metadata().map_or(0, |m| m.len()),
        })
        .sum()
}

pub struct PackStore {
    root: PathBuf,
    data_dir: PathBuf,
    widgets: Arc<WidgetPackages>,
    running: String,
    /// Tests stop the process's work at this step.
    #[cfg(test)]
    stop_at: std::sync::atomic::AtomicI32,
}

impl PackStore {
    /// The packs folder goes with `widgets`' folder; what is this instance's own goes beside its approvals.
    pub fn new(widgets: Arc<WidgetPackages>, running: &str) -> Self {
        Self {
            root: root_beside(&widgets.widgets_dir),
            data_dir: widgets.approvals_path().parent().map(Path::to_path_buf).unwrap_or_default(),
            widgets,
            running: running.to_string(),
            #[cfg(test)]
            stop_at: std::sync::atomic::AtomicI32::new(0),
        }
    }

    fn step(&self) {
        #[cfg(test)]
        if self.stop_at.fetch_sub(1, std::sync::atomic::Ordering::SeqCst) == 1 {
            panic!("stopped here");
        }
    }

    fn pack_dir(&self, id: &str) -> PathBuf {
        self.root.join(id)
    }

    fn waiting_dir(&self, id: &str) -> PathBuf {
        self.data_dir.join(WAITING_DIR).join(id)
    }

    fn kept(&self) -> BTreeMap<String, Kept> {
        crate::backend::json_keep::read_entries(&self.data_dir.join(KEPT_FILE))
    }

    /// The lock, with any change left half made ended first, and what still follows one that counts.
    fn hold(&self, host: &dyn PackHost) -> Result<std::fs::File, Refusal> {
        let lock = swap::lock(&self.root).map_err(failed)?;
        swap::repair(&self.root).map_err(failed)?;
        if let Err(e) = self.settle(host) {
            tracing::warn!(error = %e, "finishing a pack change waits for the next call");
        }
        Ok(lock)
    }

    /// Run when AgentMux starts, before any widget does: one that saved first would keep its maker from getting back
    /// what was set aside.
    pub fn settle_at_start(&self, host: &dyn PackHost) {
        if !self.root.is_dir() {
            return;
        }
        if let Err(e) = self.hold(host) {
            tracing::warn!(error = %e.message, "finishing a pack change waits for the next pack call");
        }
    }

    fn settle(&self, host: &dyn PackHost) -> Result<(), String> {
        self.forget_left_approvals()?;
        self.finish_deletions(host)?;
        let marks: BTreeMap<String, Unsettled> = crate::backend::json_keep::read_entries(&self.data_dir.join(UNSETTLED_FILE));
        for id in marks.keys() {
            self.settle_install(id, host)?;
        }
        Ok(())
    }

    /// A removal that was stopped before it dropped its widgets' approvals: data is kept for them and they are gone, so
    /// they are approved no more. The same files put back are asked about again.
    fn forget_left_approvals(&self) -> Result<(), String> {
        let left: Vec<String> = self
            .kept()
            .into_keys()
            .filter(|w| valid_id(w) && !self.widgets.widgets_dir.join(w).exists() && self.widgets.approval(w).is_some())
            .collect();
        if left.is_empty() {
            return Ok(());
        }
        self.widgets.forget_together(&left)
    }

    /// Deletes what a removal that counts was asked to delete. The marks are written in the same write that makes the
    /// removal count, so a stop never deletes for a removal that was undone, nor forgets one that stands.
    fn finish_deletions(&self, host: &dyn PackHost) -> Result<(), String> {
        let mut kept = self.kept();
        let marked: Vec<String> = kept.iter().filter(|(_, k)| k.delete).map(|(w, _)| w.clone()).collect();
        if marked.is_empty() {
            return Ok(());
        }
        for widget in &marked {
            host.purge_data(widget)?;
            kept.remove(widget);
            self.step();
        }
        let marked: Vec<&str> = marked.iter().map(String::as_str).collect();
        crate::backend::json_keep::write_entries_removing(&self.data_dir.join(KEPT_FILE), &kept, &marked)
    }

    /// What follows an install that counts: what this maker had saved before another's widget held an id comes back, and
    /// nothing is kept apart for these ids any more. The mark says it is still to do, so a stop only delays it.
    fn settle_install(&self, id: &str, host: &dyn PackHost) -> Result<(), String> {
        let path = self.data_dir.join(UNSETTLED_FILE);
        let mut marks: BTreeMap<String, Unsettled> = crate::backend::json_keep::read_entries(&path);
        let Some(mark) = marks.remove(id) else { return Ok(()) };
        // An install that was taken back left no approval with its stamp.
        let ids: Vec<String> = mark
            .widgets
            .into_iter()
            .filter(|w| valid_id(w) && self.widgets.approval(w).is_some_and(|a| a.approved_at == mark.stamp))
            .collect();
        self.bring_back(&ids, mark.maker.as_deref(), host)?;
        self.step();
        self.forget_kept(&ids)?;
        crate::backend::json_keep::write_entries_removing(&path, &marks, &[id])
    }

    /// What to tell the person when a change could not be finished or taken back.
    pub fn notice(&self) -> Option<String> {
        let entry = std::fs::read_dir(&self.root).ok()?.flatten().find(|e| e.file_name().to_string_lossy().starts_with(swap::UNFINISHED))?;
        Some(format!(
            "A change to your packs was interrupted and couldn't be finished. What it had moved is in {}. Install the pack again to repair it.",
            entry.path().display()
        ))
    }

    // ── Asking ──────────────────────────────────────────────────────────────

    /// Checks the pack at `source` (its folder or its `pack.yaml`) and keeps it waiting for the person. A second one
    /// of the same pack replaces the first.
    pub fn stage(&self, source: &Path, staged_by: Option<&str>, host: &dyn PackHost) -> Result<PackAsk, Refusal> {
        let source = pack_folder(source).unwrap_or_else(|| source.to_path_buf());
        let _lock = self.hold(host)?;
        let (report, files) = check_folder(&source, &self.widgets.pins(), &self.running)?;
        let source = source.to_string_lossy().into_owned();
        let candidate = Candidate { report, files, source, rollback: false, staged_by: staged_by.map(str::to_string) };
        self.keep_waiting(candidate, host)
    }

    /// Asks to go back to the version before.
    pub fn stage_previous(&self, id: &str, staged_by: Option<&str>, host: &dyn PackHost) -> Result<PackAsk, Refusal> {
        let _lock = self.hold(host)?;
        let (record, _) = self.record(id)?;
        let previous = self.pack_dir(id).join("previous");
        if record.previous.is_none() || !previous.is_dir() {
            return Err(refuse("no-previous", format!("there is no earlier version of {id} to go back to")));
        }
        let (report, files) = check_folder(&previous, &self.widgets.pins(), &self.running)?;
        // Its own signature says who made these files, not that they are the ones that were installed.
        if record.previous_hash.as_deref() != Some(report.hash.as_str()) {
            return Err(refuse("changed", "the earlier version's files were changed since it was installed, so it can't be brought back"));
        }
        let candidate = Candidate { report, files, source: record.source, rollback: true, staged_by: staged_by.map(str::to_string) };
        self.keep_waiting(candidate, host)
    }

    fn record(&self, id: &str) -> Result<(Record, bool), Refusal> {
        Some(id)
            .filter(|id| valid_id(id))
            .and_then(|id| read_record(&self.pack_dir(id)))
            .ok_or_else(|| refuse("gone", format!("there is no pack {id:?} here")))
    }

    fn keep_waiting(&self, candidate: Candidate, host: &dyn PackHost) -> Result<PackAsk, Refusal> {
        let Plan { mut ask, basis, .. } = self.plan(&candidate, host)?;
        ask.question = uuid::Uuid::new_v4().to_string();
        let dir = self.waiting_dir(&ask.id);
        self.drop_waiting(&ask.id);
        write_tree(&dir.join("pack"), candidate.files.iter()).map_err(failed)?;
        let waiting = Waiting {
            question: ask.question.clone(),
            basis,
            hash: candidate.report.hash.clone(),
            signer: candidate.report.signer.clone(),
            source: candidate.source,
            rollback: candidate.rollback,
            staged_by: candidate.staged_by,
            staged_at: chrono::Utc::now().timestamp(),
        };
        std::fs::write(dir.join("ask.json"), serde_json::to_vec(&waiting).map_err(failed)?).map_err(failed)?;
        self.sweep(Some(&ask.id));
        Ok(ask)
    }

    /// The person said no to `question`: its waiting copy goes. A later question about the same pack stays.
    pub fn cancel(&self, id: &str, question: &str) {
        if self.read_question(id).is_some_and(|w| w.question == question) {
            self.drop_waiting(id);
        }
    }

    fn drop_waiting(&self, id: &str) {
        if valid_id(id) {
            let _ = std::fs::remove_dir_all(self.waiting_dir(id));
        }
    }

    /// Drops waiting copies that are old, and the oldest ones when together they take too much room.
    fn sweep(&self, newest: Option<&str>) {
        let Ok(entries) = std::fs::read_dir(self.data_dir.join(WAITING_DIR)) else { return };
        let now = chrono::Utc::now().timestamp();
        let mut waiting: Vec<(i64, String, u64)> = entries
            .flatten()
            .filter_map(|e| {
                let id = e.file_name().to_str()?.to_string();
                let staged_at = std::fs::read(e.path().join("ask.json"))
                    .ok()
                    .and_then(|b| serde_json::from_slice::<Waiting>(&b).ok())
                    .map_or(0, |w| w.staged_at);
                Some((staged_at, id, folder_bytes(&e.path())))
            })
            .collect();
        waiting.sort();
        let mut total: u64 = waiting.iter().map(|w| w.2).sum();
        for (staged_at, id, bytes) in waiting {
            let old = now - staged_at > WAITING_SECS;
            if newest != Some(id.as_str()) && (old || total > MAX_WAITING_BYTES) {
                let _ = std::fs::remove_dir_all(self.data_dir.join(WAITING_DIR).join(&id));
                total -= bytes;
            }
        }
    }

    fn read_question(&self, id: &str) -> Option<Waiting> {
        let text = std::fs::read(Some(id).filter(|id| valid_id(id)).map(|id| self.waiting_dir(id))?.join("ask.json"));
        serde_json::from_slice(&text.ok()?).ok()
    }

    fn read_waiting(&self, id: &str) -> Result<(Candidate, Waiting), Refusal> {
        let waiting = self.read_question(id).ok_or_else(|| refuse("gone", format!("nothing is waiting for {id:?}")))?;
        let dir = self.waiting_dir(id);
        let changed = || refuse("changed", "the pack changed since you were asked; look again");
        let (report, files) = check_folder(&dir.join("pack"), &self.widgets.pins(), &self.running)?;
        if report.id != id || report.hash != waiting.hash || report.signer != waiting.signer {
            return Err(changed());
        }
        let (source, rollback, staged_by) = (waiting.source.clone(), waiting.rollback, waiting.staged_by.clone());
        Ok((Candidate { report, files, source, rollback, staged_by }, waiting))
    }

    /// The questions waiting for the person. One whose answer would no longer mean what it said, because something
    /// here changed, becomes a new question.
    pub fn waiting(&self, host: &dyn PackHost) -> Vec<PackAsk> {
        let Ok(_lock) = self.hold(host) else { return Vec::new() };
        self.sweep(None);
        let Ok(entries) = std::fs::read_dir(self.data_dir.join(WAITING_DIR)) else { return Vec::new() };
        let mut ids: Vec<String> = entries.flatten().filter_map(|e| e.file_name().to_str().map(str::to_string)).collect();
        ids.sort();
        ids.iter().filter_map(|id| self.question(id, host)).collect()
    }

    fn question(&self, id: &str, host: &dyn PackHost) -> Option<PackAsk> {
        let (candidate, mut waiting) = self.read_waiting(id).ok()?;
        let Plan { mut ask, basis, .. } = self.plan(&candidate, host).ok()?;
        if basis != waiting.basis {
            (waiting.basis, waiting.question) = (basis, uuid::Uuid::new_v4().to_string());
            std::fs::write(self.waiting_dir(id).join("ask.json"), serde_json::to_vec(&waiting).ok()?).ok()?;
        }
        ask.question = waiting.question;
        Some(ask)
    }

    /// What installing `candidate` would change, or why it can't be installed.
    fn plan(&self, candidate: &Candidate, host: &dyn PackHost) -> Result<Plan, Refusal> {
        let report = &candidate.report;
        let id = report.id.clone();
        let brings = match (report.skills.is_empty(), report.plan.is_none()) {
            (true, true) => None,
            (false, true) => Some("skills"),
            (true, false) => Some("a Factory plan"),
            (false, false) => Some("skills and a Factory plan"),
        };
        if let Some(brings) = brings {
            return Err(refuse("not-yet", format!("This pack also brings {brings}, which this AgentMux can't install yet.")));
        }
        let installed = match read_record(&self.pack_dir(&id)) {
            Some((_, true)) => {
                // Who made the installed one can't be told, so nothing may take its place and get what it saved.
                return Err(refuse(
                    "damaged",
                    "What AgentMux recorded about the pack you have can't be read. Remove it first; what its widgets saved is kept.",
                ));
            }
            record => record.map(|(record, _)| record),
        };
        let signer = report.signer.as_deref();
        // A signed pack that comes back under another key, or under none, is not an update: the one who sent it must
        // not get what the pack has saved. Going back to an earlier version the person installed is not that.
        // Going back may land on an unsigned version, but never on one another key signed: the pack hash leaves the
        // signature out, so the file could have been written since.
        let other_key = |r: &Record| {
            r.signer.as_deref() != signer && if candidate.rollback { signer.is_some() } else { r.signer.is_some() }
        };
        if installed.as_ref().is_some_and(other_key) {
            return Err(refuse(
                "other-maker",
                "This isn't from the maker of the pack you have. Remove that one first if you want this one.",
            ));
        }
        let owners = owners(&self.root);
        let kept = self.kept();
        let change = match &installed {
            None => PackChange::Install,
            Some(r) if r.hash == report.hash => PackChange::Reinstall,
            Some(r) if compare_versions(&report.version, &r.version).is_lt() => PackChange::Downgrade,
            Some(_) => PackChange::Update,
        };
        let (mut widgets, mut foreign) = (Vec::new(), Vec::<(String, Option<String>)>::new());
        let mut basis = vec![json!(installed.as_ref().map(|r| (&r.hash, &r.signer)))];
        let against = Against { candidate, installed: installed.as_ref(), owners, kept, change };
        for widget in &report.widgets {
            let (asked, stranger, compared) = self.plan_widget(&against, widget, host)?;
            widgets.push(asked);
            foreign.extend(stranger.map(|maker| (widget.id.clone(), maker)));
            basis.push(compared);
        }
        let removed_widgets = installed
            .iter()
            .flat_map(|r| r.widgets.iter())
            .filter(|(w, hash)| !hash.is_empty() && !report.widgets.iter().any(|x| &x.id == *w))
            .map(|(w, _)| self.widget_name(&id, w))
            .collect();
        let basis = hex::encode(Sha256::digest(Value::Array(basis).to_string()));
        let ask = PackAsk {
            question: String::new(),
            signature: signature_of(&id, signer, &self.widgets.pins()),
            unknown_maker: unknown_maker(&id),
            id,
            name: report.name.clone(),
            version: report.version.clone(),
            summary: report.summary.clone(),
            icon: report.icon.clone(),
            hash: report.hash.clone(),
            change,
            from_version: installed.as_ref().map(|r| r.version.clone()),
            rollback: candidate.rollback,
            widgets,
            removed_widgets,
            skills: Vec::new(),
            plan: None,
            other_files: report.other_files.clone(),
            skipped: report.skipped.clone(),
            source: candidate.source.clone(),
            staged_by: candidate.staged_by.clone(),
        };
        Ok(Plan { ask, basis, installed, foreign })
    }

    /// What installing one of the pack's widgets would change; the maker whose data or approval is at its id, when
    /// that is another's; and what the answer is compared against.
    fn plan_widget(&self, at: &Against, widget: &PackWidget, host: &dyn PackHost) -> Result<PlannedWidget, Refusal> {
        let Against { candidate, installed, owners, kept, change } = at;
        let (id, signer, change) = (candidate.report.id.as_str(), candidate.report.signer.as_deref(), *change);
        let mut stranger = None;
        let wid = widget.id.clone();
        if let Some(owner) = owners.get(&wid).filter(|o| o.pack != id) {
            return Err(refuse("taken", format!("{wid} belongs to the pack {}. Remove that pack first.", owner.pack)));
        }
        let approval = self.widgets.approval(&wid);
        let theirs = |key: &str| Some(key) == signer || Some(key) == widget.signer.as_deref();
        let here = self.widgets.widgets_dir.join(&wid).exists();
        // A folder at the id of a widget the pack dropped is the person's own; what was saved there is still the pack's.
        let mine = installed.and_then(|r| r.widgets.get(&wid)).is_some_and(|hash| !hash.is_empty() || !here);
        let by_hand = !mine && here;
        if by_hand {
            // A widget installed by hand moves in and keeps its data, unless someone else signed it.
            if approval.as_ref().and_then(|a| a.signer.as_deref()).is_some_and(|key| !theirs(key)) {
                return Err(refuse(
                    "other-maker",
                    format!("This isn't from the maker of the widget {wid} you have. Remove that widget first if you want this one."),
                ));
            }
        } else if !mine && (approval.is_some() || kept.contains_key(&wid)) {
            let owner = kept.get(&wid).and_then(|k| k.signer.clone()).or_else(|| approval.as_ref().and_then(|a| a.signer.clone()));
            if !owner.as_deref().is_some_and(theirs) {
                stranger = Some(owner);
            }
        }
        let others = stranger.is_some();
        // What the installed one was let do; a new pack's widgets have nothing to compare with.
        let before = approval.as_ref().filter(|_| here).map(|a| a.permissions.clone());
        let added = match (&before, change) {
            (Some(before), _) => widget.permissions.iter().filter(|p| !before.contains(p)).cloned().collect(),
            (None, PackChange::Install) => Vec::new(),
            (None, _) => widget.permissions.clone(),
        };
        let dropped = before.unwrap_or_default().into_iter().filter(|p| !widget.permissions.contains(p)).collect();
        let approved = approval.as_ref().map(|a| (&a.hash, &a.signer, &a.permissions));
        let compared = json!((&wid, folder_hash(&self.widgets.widgets_dir.join(&wid)), approved, others));
        // Against the installed pack's copy of it, or the hand-installed widget it takes over.
        let now = installed.and_then(|r| r.widgets.get(&wid)).filter(|hash| !hash.is_empty()).cloned();
        let now = now.or_else(|| folder_hash(&self.widgets.widgets_dir.join(&wid)));
        let step = match now {
            None => PackWidgetChange::Added,
            Some(hash) if hash == candidate.widget_hash(&wid) => PackWidgetChange::Unchanged,
            Some(_) => PackWidgetChange::Updated,
        };
        let asked = PackAskWidget {
            change: step,
            replaces_installed_widget: by_hand,
            has_data: if others { Some(false) } else { host.has_data(&wid) },
            id: wid,
            name: widget.name.clone(),
            version: widget.version.clone(),
            permissions: widget.permissions.clone(),
            added_permissions: added,
            dropped_permissions: dropped,
        };
        Ok((asked, stranger, compared))
    }

    /// The name the installed pack gave one of its widgets.
    fn widget_name(&self, pack: &str, widget: &str) -> String {
        std::fs::read(self.pack_dir(pack).join("current").join("widgets").join(widget).join(packages::MANIFEST_FILE))
            .ok()
            .and_then(|b| serde_json::from_slice::<packages::Manifest>(&b).ok())
            .map_or_else(|| widget.to_string(), |m| m.name)
    }

    // ── The person's answers ────────────────────────────────────────────────

    /// Installs the pack waiting under `question`, which the person was shown as `hash` under the key `shown_signer`
    /// ("" for none). Refused when the pack, the installed one or a widget it would take over changed since.
    pub fn approve(&self, id: &str, question: &str, hash: &str, shown_signer: &str, host: &dyn PackHost) -> Result<(), Refusal> {
        let _lock = self.hold(host)?;
        let (candidate, waiting) = self.read_waiting(id)?;
        let plan = self.plan(&candidate, host)?;
        let signer = plan.ask.signature.fingerprint.as_deref().unwrap_or_default();
        if waiting.question != question || waiting.basis != plan.basis || plan.ask.hash != hash || signer != shown_signer {
            return Err(refuse("changed", "something changed since you were asked; look again"));
        }
        self.put_in_place(&candidate, plan, host)?;
        self.drop_waiting(id);
        Ok(())
    }

    fn put_in_place(&self, candidate: &Candidate, plan: Plan, host: &dyn PackHost) -> Result<(), Refusal> {
        let id = plan.ask.id.clone();
        let (pack_dir, swap_dir) = (self.pack_dir(&id), swap::swap_dir(&self.root));
        let (new, old) = (swap_dir.join("new"), swap_dir.join("old"));
        let ids: Vec<String> = candidate.report.widgets.iter().map(|w| w.id.clone()).collect();

        let before = plan.installed.as_ref();
        let again = before.is_some_and(|r| r.hash == candidate.report.hash);
        let record = lay_out(candidate, before, &new)?;

        // A stamp no earlier approval of these widgets has, so the journal can tell this change's write from them.
        let latest = ids.iter().filter_map(|w| self.widgets.approval(w)).map(|a| a.approved_at).max().unwrap_or(0);
        let stamp = chrono::Utc::now().timestamp().max(latest + 1);
        let expect: BTreeMap<String, Map<String, Value>> = ids
            .iter()
            .map(|w| {
                let fields: Map<String, Value> = [("hash".to_string(), json!(record.widgets[w])), ("approved_at".to_string(), json!(stamp))]
                    .into_iter()
                    .collect();
                (w.clone(), fields)
            })
            .collect();

        let gone: Vec<String> = plan
            .installed
            .iter()
            .flat_map(|r| r.widgets.iter())
            .filter(|(w, hash)| !hash.is_empty() && !ids.contains(*w))
            .map(|(w, _)| w.clone())
            .collect();
        // Before the install can count: what follows it in this instance is noted.
        self.note_unsettled(&id, Unsettled { stamp, widgets: ids.clone(), maker: record.signed_by.clone() }).map_err(failed)?;

        let folder = |w: &String, new_one: bool| {
            swap::Move::new(
                self.widgets.widgets_dir.join(w),
                old.join("widgets").join(w),
                new_one.then(|| new.join("widgets").join(w)),
            )
        };
        let mut moves: Vec<swap::Move> = ids.iter().map(|w| folder(w, true)).chain(gone.iter().map(|w| folder(w, false))).collect();
        moves.push(swap::Move::new(pack_dir.join("current"), old.join("current"), Some(new.join("current"))));
        moves.push(swap::Move::new(pack_dir.join(RECORD_FILE), old.join(RECORD_FILE), Some(new.join(RECORD_FILE))));
        let journal = swap::Journal {
            finish: match () {
                _ if candidate.rollback || before.is_none() => swap::Finish::DropPrevious,
                _ if again => swap::Finish::LeavePrevious,
                _ => swap::Finish::KeepAsPrevious,
            },
            old_pack: before.map(|_| old.join("current")),
            pack_dir,
            moves,
            commit: swap::Commit { file: self.widgets.approvals_path().to_path_buf(), expect },
        };
        std::fs::create_dir_all(&self.widgets.widgets_dir).map_err(failed)?;
        std::fs::create_dir_all(&journal.pack_dir).map_err(failed)?;
        self.step();
        swap::write_journal(&self.root, &journal).map_err(failed)?;
        self.step();

        // Every pane of these widgets ends before anything moves, and none opens until the new version is listed.
        let touched: Vec<&String> = ids.iter().chain(gone.iter()).collect();
        touched.iter().for_each(|w| sessions().begin_removal(w));
        let publisher = signature::publisher_of(&id);
        let done = swap::apply(&journal, &|| self.step())
            .and_then(|()| {
                // Set aside before the approvals count, so the new widget never sees it. A second try moves nothing.
                for (widget, maker) in &plan.foreign {
                    host.move_data(widget, &aside(widget, maker.as_deref()))?;
                }
                let strangers: Vec<String> = plan.foreign.iter().map(|(w, _)| w.clone()).collect();
                self.widgets.forget_together(&strangers)?;
                let pin = candidate.report.signer.as_deref().map(|key| (publisher, key));
                self.widgets.approve_together(&ids, stamp, pin)?;
                let _ = swap::sync(self.widgets.approvals_path());
                Ok(())
            })
            .map(|()| self.step());
        // Finishes when the approvals were written, and puts everything back when they weren't.
        let ended = swap::repair(&self.root);
        if done.is_ok() && ended.is_ok() {
            // A version of one of these widgets that was still waiting is of what was there before.
            touched.iter().for_each(|w| self.widgets.drop_waiting(w));
            if let Err(e) = self.settle_install(&id, host) {
                tracing::warn!(pack = %id, error = %e, "finishing the install waits for the next pack call");
            }
        }
        host.rescan();
        touched.iter().for_each(|w| sessions().end_removal(w));
        done.map_err(failed)?;
        ended.map_err(failed)?;
        tracing::info!(pack = %id, version = %candidate.report.version, "pack installed");
        Ok(())
    }

    fn note_unsettled(&self, id: &str, mark: Unsettled) -> Result<(), String> {
        let path = self.data_dir.join(UNSETTLED_FILE);
        let mut marks: BTreeMap<String, Unsettled> = crate::backend::json_keep::read_entries(&path);
        marks.insert(id.to_string(), mark);
        crate::backend::json_keep::write_entries(&path, &marks)?;
        let _ = swap::sync(&path);
        Ok(())
    }

    fn bring_back(&self, ids: &[String], maker: Option<&str>, host: &dyn PackHost) -> Result<(), String> {
        let Some(maker) = maker else { return Ok(()) };
        for widget in ids {
            let waiting = aside(widget, Some(maker));
            if host.has_data(widget) != Some(false) || host.has_data(&waiting) != Some(true) {
                continue;
            }
            host.move_data(&waiting, widget)?;
        }
        Ok(())
    }

    fn forget_kept(&self, ids: &[String]) -> Result<(), String> {
        let mut kept = self.kept();
        let removed: Vec<&str> = ids.iter().map(String::as_str).filter(|w| kept.remove(*w).is_some()).collect();
        if removed.is_empty() {
            return Ok(());
        }
        crate::backend::json_keep::write_entries_removing(&self.data_dir.join(KEPT_FILE), &kept, &removed)
    }

    /// Whether the files now in `widget`'s folder are the ones the person approved.
    fn approved_as_it_is(&self, widget: &str) -> bool {
        let here = folder_hash(&self.widgets.widgets_dir.join(widget));
        here.is_some() && self.widgets.approval(widget).map(|a| a.hash) == here
    }

    /// Removes a pack and its widgets. What they saved is kept for a pack of the same key unless the person ticked
    /// `delete`; for a pack nobody can be told to have made it is deleted, as there is nobody to keep it for. When the
    /// record can't be read it is kept.
    ///
    /// Only what the pack has now is taken from the widgets folder. A folder at the id of a widget it dropped is the
    /// person's own: it stays, and one they approved stays as it is, with what it saved.
    pub fn remove(&self, id: &str, delete: bool, host: &dyn PackHost) -> Result<(), Refusal> {
        let _lock = self.hold(host)?;
        let (mut record, damaged) = self.record(id)?;
        let delete_data = !damaged && (delete || !can_keep_data(id, &record));
        if damaged {
            let current = self.pack_dir(id).join("current");
            record.signer = check_folder(&current, &Pins::new(), &self.running).ok().and_then(|(report, _)| report.signer);
        }
        let pack_dir = self.pack_dir(id);
        let old = swap::swap_dir(&self.root).join("old");
        // A damaged record has no hashes, and names only what the pack has now.
        let has_now = |w: &String| damaged || !record.widgets[w].is_empty();
        let ids: Vec<String> = record.widgets.keys().filter(|w| has_now(w) || !self.approved_as_it_is(w)).cloned().collect();
        let mut moves: Vec<swap::Move> = ids
            .iter()
            .filter(|w| has_now(w))
            .map(|w| swap::Move::new(self.widgets.widgets_dir.join(w), old.join("widgets").join(w), None))
            .collect();
        moves.push(swap::Move::new(pack_dir.join("current"), old.join("current"), None));
        moves.push(swap::Move::new(pack_dir.join(RECORD_FILE), old.join(RECORD_FILE), None));
        let kept_path = self.data_dir.join(KEPT_FILE);
        let mut kept = self.kept();
        let stamp = chrono::Utc::now().timestamp().max(kept.get(REMOVAL).map_or(0, |k| k.stamp) + 1);
        let expect: BTreeMap<String, Map<String, Value>> = [(REMOVAL.to_string(), [("stamp".to_string(), json!(stamp))].into_iter().collect())].into_iter().collect();
        let journal = swap::Journal {
            pack_dir,
            finish: swap::Finish::DropPack,
            old_pack: None,
            moves,
            commit: swap::Commit { file: kept_path.clone(), expect },
        };
        swap::write_journal(&self.root, &journal).map_err(failed)?;
        self.step();

        // The approvals go either way: a later package at one of these ids is new, whatever data is kept for it.
        ids.iter().for_each(|w| sessions().begin_removal(w));
        // One write makes the removal count and says what is still to be deleted: nothing of the person's goes before it.
        let done = swap::apply(&journal, &|| self.step()).and_then(|()| {
            kept.insert(REMOVAL.to_string(), Kept { signer: None, stamp, delete: false });
            for w in &ids {
                let signer = record.signer.clone().filter(|_| !delete_data);
                kept.insert(w.clone(), Kept { signer, stamp, delete: delete_data });
            }
            crate::backend::json_keep::write_entries(&kept_path, &kept)?;
            let _ = swap::sync(&kept_path);
            Ok(())
        });
        self.step();
        let ended = swap::repair(&self.root);
        let cleared = match &done {
            Ok(()) => self.widgets.forget_together(&ids).and_then(|()| self.finish_deletions(host)),
            Err(_) => Ok(()),
        };
        self.drop_waiting(id);
        host.rescan();
        ids.iter().for_each(|w| sessions().end_removal(w));
        done.map_err(failed)?;
        ended.map_err(failed)?;
        cleared.map_err(failed)?;
        tracing::info!(pack = %id, delete_data, "pack removed");
        Ok(())
    }

    // ── Listing ─────────────────────────────────────────────────────────────

    pub fn list(&self, host: &dyn PackHost) -> Result<Vec<PackInfo>, Refusal> {
        let _lock = self.hold(host)?;
        Ok(installed(&self.root).into_iter().map(|(id, record, damaged)| self.describe(id, record, damaged, host)).collect())
    }

    fn describe(&self, id: String, record: Record, damaged: bool, host: &dyn PackHost) -> PackInfo {
        let pins = self.widgets.pins();
        let checked = check_folder(&self.pack_dir(&id).join("current"), &pins, &self.running);
        let current: Vec<&String> = record.widgets.iter().filter(|(_, hash)| !hash.is_empty()).map(|(w, _)| w).collect();
        let icon = checked.as_ref().ok().and_then(|(report, _)| report.icon.clone());
        let (name, summary, widgets, mut error) = match &checked {
            Ok((report, _)) => (
                report.name.clone(),
                report.summary.clone(),
                report
                    .widgets
                    .iter()
                    .map(|w| PackWidgetInfo {
                        has_data: host.has_data(&w.id),
                        id: w.id.clone(),
                        name: w.name.clone(),
                        version: w.version.clone(),
                        permissions: w.permissions.clone(),
                    })
                    .collect(),
                (report.hash != record.hash).then(|| "its files were changed after it was installed".to_string()),
            ),
            Err(refusal) => (id.clone(), String::new(), Vec::new(), Some(refusal.message.clone())),
        };
        if damaged {
            error = Some("what AgentMux recorded about this pack can't be read; remove it and install it again".to_string());
        }
        for widget in current {
            let hash = &record.widgets[widget];
            if folder_hash(&self.widgets.widgets_dir.join(widget)).as_ref() != Some(hash) {
                error.get_or_insert_with(|| format!("{widget} was changed or removed after the pack was installed"));
            } else if self.widgets.approval(widget).is_none_or(|a| &a.hash != hash) {
                error.get_or_insert_with(|| "you haven't approved this version here; update it to approve it".to_string());
            }
        }
        let (newer, source_problem) = self.at_source(&id, &record, host);
        PackInfo {
            signature: signature_of(&id, record.signed_by.as_deref(), &pins),
            unknown_maker: unknown_maker(&id),
            can_keep_data: (!damaged).then(|| can_keep_data(&id, &record)),
            state: if error.is_some() { PackState::Broken } else { PackState::Ok },
            error,
            name,
            summary,
            icon,
            version: record.version,
            hash: record.hash,
            widgets,
            skills: Vec::new(),
            plan: None,
            previous: record.previous,
            source: record.source,
            source_problem,
            newer,
            id,
        }
    }

    /// What the folder a pack was installed from holds now.
    fn at_source(&self, id: &str, record: &Record, host: &dyn PackHost) -> (Option<String>, Option<SourceProblem>) {
        let source = Path::new(&record.source);
        if !source.is_dir() {
            return (None, Some(SourceProblem::Missing));
        }
        let Ok((report, files)) = check_folder(source, &self.widgets.pins(), &self.running) else {
            return (None, Some(SourceProblem::Other));
        };
        let version = report.version.clone();
        let candidate = Candidate { report, files, source: record.source.clone(), rollback: false, staged_by: None };
        if candidate.report.id != id || self.plan(&candidate, host).is_err() {
            return (None, Some(SourceProblem::Other));
        }
        (compare_versions(&version, &record.version).is_gt().then_some(version), None)
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
