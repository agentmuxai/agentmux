// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Vault: the person's secrets, which agents use by name without seeing
//! them (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md).
//!
//! The person writes the Vault through the host (`server::vault_handlers`).
//! Agents list entries' names, ask for new ones, and create entries whose value
//! the Vault makes itself (`generate`), which no one has seen. Everything here
//! is blocking (the store, the keychain): call it off the async runtime.

pub mod account_key;
pub mod agent_changes;
pub mod agent_off;
pub mod notices;
pub mod agent_grants;
pub mod agent_set;
pub mod aws_import;
pub mod aws_import_batch;
pub mod backed;
pub mod capture;
pub mod changes;
pub mod card;
pub mod card_fill;
pub mod card_target;
pub mod code_add;
pub mod code_backup;
pub mod code_files;
pub mod code_import;
pub mod code_pace;
pub mod expiry;
pub mod files;
pub mod generate;
pub mod github_secret;
pub mod history;
pub mod import;
pub mod inspect;
pub mod kdbx_export;
pub mod kdbx_names;
pub mod key_backup;
pub mod key_holder;
pub mod key_reset;
pub mod kinds;
pub mod linked;
pub mod login_tags;
pub mod no_card;
pub mod pace;
pub mod pass;
pub mod passkeys;
pub mod proposals;
pub mod qr_read;
pub mod plain_export;
pub mod prompt_match;
pub mod request_match;
pub mod request_notes;
pub mod requests;
pub mod review;
pub mod endpoint_key;
pub mod route_key;
pub mod scrub;
pub mod seal;
pub mod setting_key;
pub mod shares;
pub mod signins;
pub mod signups;
pub mod slots;
pub mod source_link;
pub mod sharing;
pub mod sharing_history;
pub mod sharing_question;
pub mod sharing_rejoin;
pub mod sharing_remove;
pub mod sharing_review;
pub mod sharing_stop;
pub mod sync_activity;
pub mod sync_adapter;
pub mod sync_capture;
pub mod sync_pass;
mod sync_capture_kinds;
pub mod sync_grant;
pub mod sync_links;
pub mod sync_merge;
pub mod sync_record;
pub mod sync_seal;
pub mod sync_store;
pub mod sync_take;
mod sync_take_grants;
pub mod sync_tags;
pub mod tidy;
pub mod totp;
pub mod transfer;
pub mod use_pace;
pub mod uses;
pub mod vaults;
pub mod versions;
pub mod wordlist;

use std::cell::Cell;
use std::collections::BTreeMap;
use std::sync::{RwLock, RwLockReadGuard, RwLockWriteGuard};

use agentmux_common::time::now_ms;
use serde::{Deserialize, Serialize};

use crate::backend::storage::store::Store;
use crate::backend::storage::vault::{VaultActivityRow, VaultRow, PERSONAL_VAULT};
use kinds::VaultSection;
use seal::Parts;

/// The actor the activity log names for the person.
pub const PERSON: &str = "you";

/// Serializes a Vault write that seals a row with the Vault key against a key restore's
/// verify-then-write (`SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md` §3.4 step 5): a row written
/// while the key is being restored cannot be sealed with the old key and land under the new one.
/// Re-entrant within one thread, so a write that calls another write does not deadlock.
static VAULT_KEY_LOCK: RwLock<()> = RwLock::new(());
thread_local! {
    static VAULT_RESTORE_HELD: Cell<bool> = Cell::new(false);
    static VAULT_READ_DEPTH: Cell<usize> = Cell::new(0);
}

/// Holds the shared side of the Vault key lock for a write that seals with the Vault key, until dropped.
/// Writers run beside one another; only a restore's exclusive side excludes them.
pub(crate) struct VaultWriteLock {
    read: Option<RwLockReadGuard<'static, ()>>,
    counted: bool,
}

impl Drop for VaultWriteLock {
    fn drop(&mut self) {
        if self.counted {
            VAULT_READ_DEPTH.with(|depth| depth.set(depth.get().saturating_sub(1)));
        }
    }
}

/// Takes the shared side of the Vault key lock for a write that seals a row with the Vault key. A restore's
/// exclusive lock excludes every such write; writes do not exclude each other. Re-entrant on its thread.
pub(crate) fn write_lock() -> VaultWriteLock {
    if VAULT_RESTORE_HELD.with(|held| held.get()) {
        return VaultWriteLock { read: None, counted: false };
    }
    let depth = VAULT_READ_DEPTH.with(|d| d.get());
    if depth > 0 {
        VAULT_READ_DEPTH.with(|d| d.set(depth + 1));
        return VaultWriteLock { read: None, counted: true };
    }
    let guard = VAULT_KEY_LOCK.read().unwrap_or_else(|e| e.into_inner());
    VAULT_READ_DEPTH.with(|d| d.set(1));
    VaultWriteLock { read: Some(guard), counted: true }
}

/// Holds the exclusive side of the Vault key lock for a restore's verify-then-write, until dropped.
pub(crate) struct VaultRestoreLock {
    guard: Option<RwLockWriteGuard<'static, ()>>,
}

impl Drop for VaultRestoreLock {
    fn drop(&mut self) {
        if self.guard.is_some() {
            VAULT_RESTORE_HELD.with(|held| held.set(false));
        }
    }
}

/// Takes the Vault key lock exclusively for a restore's verify-then-write: every write that seals with
/// the Vault key waits until the restore is done, and the restore waits for the writes already sealing.
pub(crate) fn restore_lock() -> VaultRestoreLock {
    if VAULT_RESTORE_HELD.with(|held| held.get()) {
        return VaultRestoreLock { guard: None };
    }
    let guard = VAULT_KEY_LOCK.write().unwrap_or_else(|e| e.into_inner());
    VAULT_RESTORE_HELD.with(|held| held.set(true));
    VaultRestoreLock { guard: Some(guard) }
}

const MAX_LABEL: usize = 200;
const MAX_FIELD: usize = 4096;
/// §8.7's cap on one value.
const MAX_PART: usize = 1024 * 1024;
const MAX_TAGS: usize = 50;
const MAX_ID: usize = 48;

/// An entry as the pane shows it: no value, only which parts are set and
/// the main value's last characters.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultEntryInfo {
    pub id: String,
    /// The entry's opaque id for links (`agentmux://vault/entry/<link_id>`): says nothing about the entry (G2).
    /// Absent only when none could be assigned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub link_id: Option<String>,
    pub kind: String,
    pub section: VaultSection,
    pub label: String,
    /// The Vault it belongs to (`vaults::VaultInfo::id`).
    pub vault_id: String,
    pub fields: BTreeMap<String, String>,
    pub tags: Vec<String>,
    /// The parts that hold a value.
    pub parts_set: Vec<String>,
    /// The sites an agent may fill this entry into without asking again.
    pub grants: Vec<String>,
    pub tail: String,
    /// Earlier values kept for 7 days, which the person can put back.
    pub versions: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub conflicts: Option<u32>,
    /// The newest check of the entry's machine copy (`source_link`) against its value; absent when the entry has no
    /// link, or the place it names now was never checked.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub source_checked: Option<source_link::VaultSourceCheck>,
    /// What is known of each other place the entry names (`linked::copy_checks`); absent when it names none.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[ts(optional)]
    pub copies_checked: Option<Vec<linked::VaultCopyCheck>>,
    #[ts(type = "number")]
    pub created_at: i64,
    #[ts(type = "number")]
    pub updated_at: i64,
    #[ts(type = "number")]
    pub last_used_at: i64,
}

/// An entry as an agent sees it (`Vault` `list`): what it is called, what
/// kind it is, when it expires (a date being no secret) and where its machine
/// copy is, if it has one. No value, tail, other field or grant.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct VaultAgentEntry {
    pub id: String,
    /// The entry's opaque id for a link to it (`agentmux://vault/entry/<link_id>`), which names nothing about it.
    pub link_id: String,
    pub label: String,
    pub kind: String,
    pub section: VaultSection,
    /// The Vault's name, so an agent can say where an entry is kept and name it in `request`.
    pub vault: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires: Option<String>,
    /// Where a copy of its value lives outside the Vault, and what the newest check of it found.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub source: Option<source_link::AgentLink>,
    /// A login the person shared with this agent's own browser profile (never with whom else, A8).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared_with_you: bool,
    /// A login that holds a one-time code key, so `Browser signin` with `part: "totp"` and a command's `<id>.totp` can make
    /// its codes. Only that: the key is never shown. Absent when the login has none, or the Vault key can't be read now.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub has_code: bool,
}

#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultActivity {
    #[ts(type = "number")]
    pub at: i64,
    pub entry_id: String,
    pub entry_label: String,
    pub actor: String,
    pub action: String,
    pub target: String,
    pub outcome: String,
    /// Order on this machine.
    #[ts(type = "number")]
    pub seq: i64,
    /// The value version this event made or used; 0 for one that touches no value.
    #[ts(type = "number")]
    pub version: i64,
    /// `agent`, `person` or `srv`; empty for a line made before this was kept.
    pub actor_kind: String,
    /// The machine it happened on; empty for a line made before this was kept.
    pub host: String,
    /// The agent's own reason; empty for the person's actions and for lines made before reasons were kept.
    pub reason: String,
    /// Short references the event relates to (a task, a PR).
    pub refs: Vec<String>,
    /// Whether it handed the entry's value to a process, a form or a sign-in (the history's "Uses").
    pub is_use: bool,
}

impl From<VaultActivityRow> for VaultActivity {
    fn from(r: VaultActivityRow) -> Self {
        VaultActivity {
            is_use: crate::backend::storage::vault::VALUE_USES.contains(&r.action.as_str()),
            refs: history::refs_of(&r.refs),
            at: r.at,
            entry_id: r.entry_id,
            entry_label: r.entry_label,
            actor: r.actor,
            action: r.action,
            target: r.target,
            outcome: r.outcome,
            seq: r.seq,
            version: r.version,
            actor_kind: r.actor_kind,
            host: r.host,
            reason: r.reason,
        }
    }
}

/// A new entry from the pane.
#[derive(Deserialize)]
pub struct NewEntry {
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub parts: Parts,
}

/// A change to an entry from the pane. A part left out keeps its value;
/// `clear` empties the parts it names.
#[derive(Deserialize)]
pub struct EntryChange {
    pub id: String,
    pub label: String,
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub parts: Parts,
    #[serde(default)]
    pub clear: Vec<String>,
}

fn validate(kind: &kinds::Kind, label: &str, fields: &BTreeMap<String, String>, tags: &[String], parts: &Parts) -> Result<(), String> {
    if label.trim().is_empty() {
        return Err("an entry needs a label".into());
    }
    if label.chars().count() > MAX_LABEL {
        return Err(format!("a label is at most {MAX_LABEL} characters"));
    }
    for (k, v) in fields {
        if !kind.fields.contains(&k.as_str()) && !source_link::is_field(k) && !linked::is_field(k) && !shares::is_field(kind.name, k) {
            return Err(format!("a {} entry has no field {k:?}", kind.name));
        }
        if v.len() > MAX_FIELD {
            return Err(format!("{k} is longer than {MAX_FIELD} bytes"));
        }
        if k == expiry::FIELD {
            expiry::parse(v)?;
        }
        if k == signins::PROFILE && !signins::is_profile(v) {
            return Err(format!("{v:?} isn't a browser profile: personal or profile:<id>"));
        }
        if k == shares::SHARED && v.split(',').any(|w| w.trim() != shares::EVERY_AGENT && !shares::is_uid(w.trim())) {
            return Err("shared lists agents by their permanent uid, or *".into());
        }
        if k == signins::PROXY && v != "yes" {
            return Err("proxy is \"yes\" for a proxy's sign-in, or left out".into());
        }
        if k == signins::ALSO {
            signins::settle_also(v)?;
        }
    }
    source_link::validate(fields)?;
    linked::validate(fields, !parts.0.is_empty())?;
    if tags.len() > MAX_TAGS || tags.iter().any(|t| t.chars().count() > MAX_LABEL) {
        return Err(format!("at most {MAX_TAGS} tags, each at most {MAX_LABEL} characters"));
    }
    for (k, v) in &parts.0 {
        if !kind.parts.contains(&k.as_str()) {
            return Err(format!("a {} entry has no part {k:?}", kind.name));
        }
        if v.len() > MAX_PART {
            return Err(format!("{k} is longer than 1 MiB"));
        }
    }
    Ok(())
}

/// Fields and parts with nothing in them aren't kept.
fn trimmed(fields: BTreeMap<String, String>) -> BTreeMap<String, String> {
    fields.into_iter().map(|(k, v)| (k, v.trim().to_string())).filter(|(_, v)| !v.is_empty()).collect()
}

fn drop_empty(parts: &mut Parts) {
    parts.0.retain(|_, v| !v.is_empty());
}

/// A card saved as the default takes the flag from the Vault's other cards: at most one has it.
/// Runs after the save has committed, so a failure here is the caller's to log, not to fail the save
/// with: the card is saved, and a card picker that finds two defaults takes the one saved last.
fn keep_one_default(store: &Store, kind: &str, vault_id: &str, id: &str, fields: &BTreeMap<String, String>) -> Result<(), String> {
    if kind != card::KIND || fields.get(card::DEFAULT).map(String::as_str) != Some("yes") {
        return Ok(());
    }
    let rows = store.vault_list().map_err(|e| format!("couldn't list the cards: {e}"))?;
    let mut failed = Vec::new();
    for row in rows.into_iter().filter(|r| r.id != id && r.kind == card::KIND && r.vault_id == vault_id) {
        let mut other: BTreeMap<String, String> = serde_json::from_str(&row.fields).unwrap_or_default();
        if other.remove(card::DEFAULT).is_none() {
            continue;
        }
        let cleared = serde_json::to_string(&other).map_err(|e| e.to_string()).and_then(|json| store.vault_set_fields_if(&row.id, row.created_at, &row.sealed, &row.fields, &json, now_ms()).map_err(|e| e.to_string()));
        if let Err(e) = cleared {
            failed.push(format!("{}: {e}", row.id));
        }
    }
    if failed.is_empty() {
        Ok(())
    } else {
        Err(format!("couldn't clear the default flag of {}", failed.join("; ")))
    }
}

/// A card whose sealed value was swapped for another (a restored version, a rotated number) gets its
/// brand and expiry date worked out again from the parts it holds now. The parts themselves are not rewritten.
pub(crate) fn resettle_card(store: &Store, id: &str) -> Result<(), String> {
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    if row.kind != card::KIND {
        return Ok(());
    }
    let key = seal::key(false)?;
    let mut parts = seal::open(&key, &row.id, &row.sealed)?;
    let before: BTreeMap<String, String> = serde_json::from_str(&row.fields).unwrap_or_default();
    let mut fields = before.clone();
    card::settle(card::KIND, &mut fields, &mut parts)?;
    if fields != before {
        let json = serde_json::to_string(&fields).map_err(|e| e.to_string())?;
        store.vault_set_fields(&row.id, &json).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// A part as a fill or a command asks for it: a card's older `expiry` is read from its month and year when it has no such part.
fn part_of(kind: &str, parts: &Parts, part: &str) -> Option<String> {
    if kind == passkeys::KIND {
        // A passkey's key is never given out: a use of it is `Browser` `passkey`, which hands it to the browser only.
        None
    } else if kind == card::KIND {
        card::part_value(parts, part)
    } else {
        parts.get(part).map(str::to_string)
    }
}

/// A readable id that never changes: the kind and the label, e.g.
/// `ssn-alex`, unique with a number when taken. No `.`: P3 names a part as
/// `<id>.<part>`.
fn new_id(store: &Store, kind: &str, label: &str) -> Result<String, String> {
    new_id_besides(store, kind, label, &[])
}

/// [`new_id`], also skipping the ids in `taken`: ones chosen for entries not
/// written yet (a capture's rules, written together).
fn new_id_besides(store: &Store, kind: &str, label: &str, taken: &[String]) -> Result<String, String> {
    let mut slug = String::new();
    for c in format!("{kind}-{label}").chars().flat_map(char::to_lowercase) {
        if c.is_ascii_alphanumeric() {
            slug.push(c);
        } else if !slug.ends_with('-') {
            slug.push('-');
        }
    }
    let mut base: String = slug.trim_matches('-').chars().take(MAX_ID).collect();
    base = base.trim_end_matches('-').to_string();
    for n in 1..1000 {
        let id = if n == 1 { base.clone() } else { format!("{base}-{n}") };
        // An archived entry still holds its id: the new one must not take it.
        if !taken.contains(&id) && store.vault_get_any(&id).map_err(|e| e.to_string())?.is_none() {
            return Ok(id);
        }
    }
    Err("too many entries with that label".into())
}

/// The actions that use an entry's value: one of an expired entry says so.
const USES: &[&str] = &["filled a web form", signins::SIGNED_IN, prompt_match::SIGNED_IN_AT_PROMPT, totp::TYPED, "ran a command", "revealed", "copied", route_key::USED];

/// Adds a line to the activity log; a failure to is logged, not raised.
pub fn record(store: &Store, entry_id: &str, entry_label: &str, actor: &str, action: &str, target: &str, outcome: &str) {
    let row = VaultActivityRow {
        entry_id: entry_id.into(),
        entry_label: entry_label.into(),
        actor: actor.into(),
        action: action.into(),
        target: target.into(),
        outcome: outcome.into(),
        ..Default::default()
    };
    record_row(store, row);
}

/// A line of the record for something an agent did with an entry, with the reason it gave.
pub struct Line<'a> {
    pub entry_id: &'a str,
    pub label: &'a str,
    pub actor: &'a str,
    pub action: &'a str,
    pub target: &'a str,
    pub outcome: &'a str,
    pub reason: &'a str,
}

/// [`record`] for an agent's use or change, with its reason.
pub fn record_line(store: &Store, l: Line<'_>) {
    record_line_with_refs(store, l, &[]);
}

/// [`record_line`] with references on the row (a sign-in's picture is `shot:<sha256>`, see `history::refs_text`).
pub fn record_line_with_refs(store: &Store, l: Line<'_>, refs: &[String]) {
    record_row(
        store,
        VaultActivityRow {
            entry_id: l.entry_id.into(),
            entry_label: l.label.into(),
            actor: l.actor.into(),
            action: l.action.into(),
            target: l.target.into(),
            outcome: l.outcome.into(),
            reason: l.reason.into(),
            refs: history::refs_text(refs),
            ..Default::default()
        },
    );
}

/// [`record`] with the line's other parts given too: the agent's reason and references.
pub fn record_row(store: &Store, mut row: VaultActivityRow) {
    if USES.contains(&row.action.as_str()) && !row.entry_id.is_empty() {
        if let Ok(Some(entry)) = store.vault_get(&row.entry_id) {
            if expiry::expired(&entry, expiry::today()) {
                row.target = if row.target.is_empty() { "(expired)".into() } else { format!("{} (expired)", row.target) };
            }
        }
    }
    row.at = now_ms();
    history::append(store, row);
}

/// Saves a new entry from the person; returns its id.
pub fn create(store: &Store, entry: NewEntry) -> Result<String, String> {
    insert(store, entry, PERSON, "created", "")
}

/// [`create`] in the Vault `vault_id`, which must exist.
pub fn create_in(store: &Store, entry: NewEntry, vault_id: &str) -> Result<String, String> {
    insert_in(store, entry, PERSON, "created", "", vault_id)
}

/// Saves a new entry and records who made it and how.
fn insert(store: &Store, entry: NewEntry, actor: &str, action: &str, target: &str) -> Result<String, String> {
    insert_in(store, entry, actor, action, target, PERSONAL_VAULT)
}

/// [`insert`] in the Vault `vault_id`.
fn insert_in(store: &Store, entry: NewEntry, actor: &str, action: &str, target: &str, vault_id: &str) -> Result<String, String> {
    insert_in_why(store, entry, actor, action, target, vault_id, "")
}

/// [`insert_in`], recording the agent's `reason` for making the entry.
fn insert_in_why(store: &Store, entry: NewEntry, actor: &str, action: &str, target: &str, vault_id: &str, reason: &str) -> Result<String, String> {
    let (id, label) = insert_unrecorded(store, entry, vault_id)?;
    record_line(store, Line { entry_id: &id, label: &label, actor, action, target, outcome: "done", reason });
    Ok(id)
}

/// Saves a new entry in the Vault `vault_id` and leaves the record of it to the caller: its id and label.
fn insert_unrecorded(store: &Store, entry: NewEntry, vault_id: &str) -> Result<(String, String), String> {
    insert_unrecorded_bound(store, entry, vault_id, None)
}

fn insert_unrecorded_bound(store: &Store, mut entry: NewEntry, vault_id: &str, link_id: Option<&str>) -> Result<(String, String), String> {
    let _writing = write_lock();
    store.vault_info(vault_id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no Vault {vault_id}"))?;
    let kind = kinds::kind(&entry.kind).ok_or_else(|| format!("unknown kind {:?}", entry.kind))?;
    drop_empty(&mut entry.parts);
    let mut fields = trimmed(std::mem::take(&mut entry.fields));
    if fields.contains_key(shares::SHARED) {
        return Err("a login is shared with an agent after it is saved (the Share button on its card), never when it is made".into());
    }
    signins::normalize_site(kind.name, &mut fields);
    signins::normalize_also(kind.name, &mut fields);
    signins::settle_profile(kind.name, &mut fields);
    card::settle(kind.name, &mut fields, &mut entry.parts)?;
    validate(kind, &entry.label, &fields, &entry.tags, &entry.parts)?;
    if let Some(code) = entry.parts.get("totp").filter(|_| kind.name == "login") {
        totp::Totp::parse(code)?;
    }
    // A login that holds only a one-time code key (an authenticator account with no password yet) is a login too.
    let code_only = kind.name == "login" && entry.parts.get("totp").is_some();
    // A linked entry is the one kind of entry with no value: it says where the key lives.
    if !linked::is_linked(&fields) && !code_only && entry.parts.get(kind.parts[0]).is_none() {
        return Err(format!("a {} entry needs its {}", kind.name, kind.parts[0]));
    }
    let key = seal::key(store.vault_count().map_err(|e| e.to_string())? == 0)?;
    let label = entry.label.trim().to_string();
    let id = new_id(store, kind.name, &label)?;
    let now = now_ms();
    let row = VaultRow {
        id: id.clone(),
        kind: kind.name.into(),
        label: label.clone(),
        fields: serde_json::to_string(&fields).map_err(|e| e.to_string())?,
        tags: serde_json::to_string(&entry.tags).map_err(|e| e.to_string())?,
        sealed: seal::seal(&key, &id, &entry.parts)?,
        created_at: now,
        updated_at: now,
        last_used_at: 0,
        vault_id: vault_id.to_string(),
    };
    store.vault_insert_bound(&row, link_id).map_err(|e| e.to_string())?;
    if let Err(e) = keep_one_default(store, kind.name, vault_id, &id, &fields) {
        tracing::warn!(entry = %id, error = %e, "vault: the new default card is saved, but another card still has the default flag");
    }
    Ok((id, label))
}

/// The kinds `generate` makes, and the part it fills: a value no person needs to
/// choose. An ID number or a card is the person's, never made up.
pub const GENERATED_KINDS: &[(&str, &str)] = &[("api-key", "value"), ("login", "password"), ("note", "text")];

/// What an agent asks `generate` for.
#[derive(Debug, Deserialize)]
pub struct GenerateRequest {
    pub kind: String,
    pub label: String,
    #[serde(default)]
    pub why: String,
    /// Why the agent needs it: one line of 8 to 300 characters, required (`why` is the same thing, as it was called).
    #[serde(default)]
    pub reason: Option<String>,
    /// Plain fields of the kind (a login's site and username, an API key's service).
    #[serde(default)]
    pub fields: BTreeMap<String, String>,
    #[serde(default)]
    pub rules: generate::RulesRequest,
    /// When the value stops working (`YYYY-MM-DD`), if the agent knows: the person
    /// is reminded before then (spec §15.2).
    #[serde(default)]
    pub expires: Option<String>,
    /// The Vault to make it in, by name or id; the agent's first Vault when left out.
    #[serde(default)]
    pub vault: Option<String>,
}

/// What `generate` made: the entry, never its value.
#[derive(Debug, Serialize, PartialEq)]
pub struct Generated {
    pub id: String,
    pub label: String,
    pub kind: String,
    /// The rules it was made under, e.g. "20 characters from 66 choices, 123 bits".
    pub made: String,
}

/// Creates an entry whose main value the Vault makes, for `actor` (the agent that
/// asked). The value goes from the generator into the sealed row and nowhere else. A login with a site is made for no
/// browser profile ([`generate_entry_in`] says which).
pub fn generate_entry(store: &Store, req: GenerateRequest, actor: &str) -> Result<Generated, String> {
    generate_entry_in(store, req, actor, None)
}

/// [`generate_entry`] for an agent whose own browser profile is `own_profile` (`profile:<id>`). A login it makes with
/// a site belongs to that profile, and goes in the Vault the profile keeps its sign-ins in when the agent may use it:
/// never Personal's or another profile's, which are the person's. The site and the user name are the agent's to give; where
/// the sign-in is offered (a realm, a proxy, a profile) is the person's.
pub fn generate_entry_in(store: &Store, req: GenerateRequest, actor: &str, own_profile: Option<&str>) -> Result<Generated, String> {
    let reason = history::require_reason(req.reason.as_deref().filter(|r| !r.trim().is_empty()).or(Some(req.why.as_str())))?;
    let Some((kind, part)) = GENERATED_KINDS.iter().find(|(k, _)| *k == req.kind) else {
        let names: Vec<&str> = GENERATED_KINDS.iter().map(|(k, _)| *k).collect();
        return Err(format!("generate makes {} entries, not {:?}: an ID number or a card is the person's, so ask for it with request", names.join(", "), req.kind));
    };
    if let Some(name) = [shares::SHARED, signins::PROFILE, signins::ALSO].into_iter().find(|f| req.fields.contains_key(*f)) {
        return Err(inspect::person_only_refusal(name));
    }
    if let Some(site) = req.fields.get(signins::SITE).filter(|s| !s.trim().is_empty()) {
        inspect::agent_origin(site)?;
    }
    let signin_profile = match (*kind == "login" && req.fields.get(signins::SITE).is_some_and(|s| !s.trim().is_empty()), own_profile) {
        (false, _) => None,
        (true, Some(profile)) => Some(profile.to_string()),
        (true, None) => return Err("a login for a site is made for your own browser profile, and this call doesn't name one: sign in to AgentMux as the agent, or leave the site out".into()),
    };
    let rules = generate::rules(&req.rules)?;
    let value = generate::generate(&rules)?;
    let mut parts = Parts::default();
    parts.0.insert(part.to_string(), value.to_string());
    let target = generate::describe(&rules);
    let mut fields = req.fields;
    if let Some(profile) = &signin_profile {
        fields.insert(signins::PROFILE.to_string(), profile.clone());
    }
    if let Some(date) = req.expires.filter(|d| !d.trim().is_empty()) {
        fields.insert(expiry::FIELD.to_string(), date);
    }
    let entry = NewEntry { kind: kind.to_string(), label: req.label, fields, tags: Vec::new(), parts };
    let label = entry.label.trim().to_string();
    let vault_id = match req.vault.as_deref().map(str::trim).filter(|v| !v.is_empty()) {
        Some(which) => vaults::resolve(store, which, Some(Some(actor)))?.id,
        None => match &signin_profile {
            // Offered only from the Vault its profile keeps its sign-ins in.
            Some(profile) => {
                let kept = signins::vault_for(store, profile)?;
                if vaults::entry_row_usable(store, &kept, Some(actor))? {
                    kept
                } else {
                    vaults::default_for(store, Some(actor))?
                }
            }
            None => vaults::default_for(store, Some(actor))?,
        },
    };
    let id = insert_in_why(store, entry, actor, "generated", &target, &vault_id, &reason)?;
    if signin_profile.is_some() {
        // A site the person never saw: a use there never goes ahead on silence (R9).
        agent_set::mark_site(store, &id, actor);
    }
    Ok(Generated { id, label, kind: kind.to_string(), made: generate::describe(&rules) })
}

/// Changes an entry's label, fields, tags and the parts given.
pub fn update(store: &Store, change: EntryChange) -> Result<(), String> {
    update_as(store, change, PERSON, "", None)
}

/// [`update`] as `actor`, with the reason it gives, the history line saying `action` (when given) in place of "changed" or
/// "replaced". A one-time code key that can't make codes is refused here, so a bad key fails when it is saved and not at a
/// sign-in.
pub fn update_as(store: &Store, change: EntryChange, actor: &str, reason: &str, action: Option<&str>) -> Result<(), String> {
    write_change(store, change, actor, reason, action, None)
}

/// [`update`] from the pane's edit form, which sends back every field and tag as they were when it opened, the entry
/// having the `updated_at` of `opened_at` then. Refused once the entry has changed since: the save would undo that change.
pub fn update_from_form(store: &Store, change: EntryChange, opened_at: Option<i64>) -> Result<(), String> {
    write_change(store, change, PERSON, "", None, opened_at)
}

fn write_change(store: &Store, mut change: EntryChange, actor: &str, reason: &str, action: Option<&str>, opened_at: Option<i64>) -> Result<(), String> {
    let _writing = write_lock();
    let row = store.vault_get(&change.id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {}", change.id))?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {} has an unknown kind", row.id))?;
    if opened_at.is_some_and(|at| at != row.updated_at) {
        return Err(format!("{} changed while you were editing it, so nothing was saved: open it again", row.label));
    }
    // A passkey's key is the browser's: whoever acts here, an agent never sets or clears it.
    if row.kind == passkeys::KIND && actor != PERSON && (!change.parts.0.is_empty() || !change.clear.is_empty()) {
        return Err(format!("{} is a passkey: its key is fixed when the browser makes it", row.label));
    }
    drop_empty(&mut change.parts);
    let mut fields = trimmed(std::mem::take(&mut change.fields));
    signins::normalize_site(kind.name, &mut fields);
    signins::normalize_also(kind.name, &mut fields);
    signins::settle_profile(kind.name, &mut fields);
    let old_fields: BTreeMap<String, String> = serde_json::from_str(&row.fields).unwrap_or_default();
    // Who a login is shared with changes only by `shares::add` and `shares::remove`, which check the Vault and end an
    // "Always" (A5, A7): an edit of the other fields leaves it as it is.
    match old_fields.get(shares::SHARED) {
        Some(v) => fields.insert(shares::SHARED.to_string(), v.clone()),
        None => fields.remove(shares::SHARED),
    };
    validate(kind, &change.label, &fields, &change.tags, &change.parts)?;
    if linked::mark(&fields) != linked::mark(&old_fields) {
        return Err(linked::SET_WHEN_MADE.into());
    }
    if change.clear.iter().any(|p| p == kind.parts[0]) {
        return Err(format!("a {} entry needs its {}", kind.name, kind.parts[0]));
    }
    let key = seal::key(false)?;
    let mut parts = seal::open(&key, &row.id, &row.sealed)?;
    if let Some(new) = change.parts.0.get("totp").filter(|n| kind.name == "login" && parts.0.get("totp") != Some(*n)) {
        totp::Totp::parse(new)?;
    }
    for p in &change.clear {
        if let Some(mut v) = parts.0.remove(p) {
            zeroize::Zeroize::zeroize(&mut v);
        }
    }
    // A new main value is the person's: the next rotation is theirs, not the agent's that made the old one.
    let replaced = change.parts.0.contains_key(kind.parts[0]);
    // A new password is a different secret. The pane edit sends the tags it loaded, so a remembered yes for the old
    // password is dropped here rather than carried into the new one, and so is "the site refused it".
    if replaced && kind.name == "login" {
        change.tags.retain(|t| t != signins::APPROVED_USE && !signins::is_refusal(t));
    }
    // A login's one-time code key is a second factor with no other copy: a different one replacing it is kept for 7 days
    // like a replaced password, so a wrong key put on a login can be put back. The same key again changes nothing.
    let key_replaced = kind.name == "login" && matches!((parts.0.get("totp"), change.parts.0.get("totp")), (Some(old), Some(new)) if old != new);
    let new_main = change.parts.0.get(kind.parts[0]).is_some_and(|v| parts.get(kind.parts[0]) != Some(v.as_str()));
    let kept = (replaced || key_replaced).then(|| versions::of(&row, &history::actor_label(actor), "replaced"));
    if replaced || key_replaced {
        versions::prune(store);
    }
    let (was, was_fields) = (row.sealed.clone(), row.fields.clone());
    for (k, v) in std::mem::take(&mut change.parts.0) {
        if let Some(mut old) = parts.0.insert(k, v) {
            zeroize::Zeroize::zeroize(&mut old);
        }
    }
    card::settle(kind.name, &mut fields, &mut parts)?;
    let label = change.label.trim().to_string();
    let target = match (old_fields.get(expiry::FIELD), fields.get(expiry::FIELD)) {
        (old, Some(new)) if old != Some(new) => format!("expires {new}"),
        (Some(_), None) => "no expiry date".to_string(),
        _ => String::new(),
    };
    let changed = VaultRow {
        label: label.clone(),
        fields: serde_json::to_string(&fields).map_err(|e| e.to_string())?,
        tags: serde_json::to_string(&change.tags).map_err(|e| e.to_string())?,
        sealed: seal::seal(&key, &row.id, &parts)?,
        updated_at: now_ms(),
        ..row
    };
    // Only over the value read above, and keeping the one it replaces in the same
    // transaction: a capture or restore that landed meanwhile is never lost.
    if !store.vault_update_kept(&changed, &was, &was_fields, kept.as_ref()).map_err(|e| e.to_string())? {
        return Err(format!("{label} changed while you were editing it, so nothing was saved: open it again"));
    }
    if new_main {
        versions::settle_sent(store, &changed);
    }
    if let Err(e) = keep_one_default(store, kind.name, &changed.vault_id, &changed.id, &fields) {
        tracing::warn!(entry = %changed.id, error = %e, "vault: the new default card is saved, but another card still has the default flag");
    }
    let action = action.unwrap_or(if replaced || key_replaced { "replaced" } else { "changed" });
    record_line(store, Line { entry_id: &changed.id, label: &label, actor, action, target: &target, outcome: "done", reason });
    Ok(())
}

/// One part's value, for the person: shown in the pane (`revealed`) or put on
/// the clipboard by the host (`copied`). Only the host reaches this, after the
/// OS has confirmed the person. A reveal is logged here, the value never is; a
/// copy is logged by `record_copy` once the host has put it on the clipboard, so
/// the trail never says copied when nothing was.
///
/// Nothing is given without a fresh pass for exactly this entry, part and use (`pass`): a refusal is
/// logged on the entry and says so.
pub fn reveal(store: &Store, id: &str, part: &str, action: &str) -> Result<zeroize::Zeroizing<String>, String> {
    if action != "revealed" && action != "copied" {
        return Err(format!("unknown use {action:?}"));
    }
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {id} has an unknown kind"))?;
    if !kind.parts.contains(&part) {
        return Err(format!("a {} entry has no part {part:?}", kind.name));
    }
    if row.kind == passkeys::KIND {
        // Its key is of no use to read or copy, and one more place it could leak from: only the browser uses it.
        return Err(format!("{} is a passkey: its key is shown to no one, the browser uses it", row.label));
    }
    if !pass::spend(id, part, action) {
        // Not as `revealed` or `copied`: the trail never says a value was shown when it was not.
        let refused = if action == "copied" { "refused a copy" } else { "refused a reveal" };
        record(store, &row.id, &row.label, PERSON, refused, part, "refused");
        return Err("the person hasn't confirmed it is them for this".to_string());
    }
    let value = if linked::is_backed_row(&row) {
        // A backed entry keeps its value in AWS Secrets Manager, so what the person sees is what is there now.
        backed_part(&row, part)?
    } else {
        let key = seal::key(false)?;
        let parts = seal::open(&key, &row.id, &row.sealed)?;
        let value = parts.get(part).ok_or_else(|| format!("{} has no {part} saved", row.label))?;
        zeroize::Zeroizing::new(value.to_string())
    };
    if action == "revealed" {
        store.vault_touch(&row.id, now_ms()).map_err(|e| e.to_string())?;
        record(store, &row.id, &row.label, PERSON, action, part, "done");
    }
    Ok(value)
}

/// The name the person's "Show code" and "Copy code" give the one-time code a login's key makes: a part of the use, not of the
/// entry, so the same confirmation and pass as Reveal and Copy apply to it and the key itself is never what is given.
pub const CODE_PART: &str = "code";

/// The one-time code the login `id` makes now, for the person who just confirmed it is them (`pass`, for the part [`CODE_PART`]),
/// and the seconds left in its step. Never reaches an agent: only the host's reveal and copy ask for it.
pub fn reveal_code(store: &Store, id: &str, action: &str) -> Result<(zeroize::Zeroizing<String>, u64), String> {
    if action != "revealed" && action != "copied" {
        return Err(format!("unknown use {action:?}"));
    }
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    if row.kind != "login" || linked::is_backed_row(&row) {
        return Err(format!("{} holds no one-time code key", row.label));
    }
    if !pass::spend(id, CODE_PART, action) {
        let refused = if action == "copied" { "refused a copy" } else { "refused a reveal" };
        record(store, &row.id, &row.label, PERSON, refused, CODE_PART, "refused");
        return Err("the person hasn't confirmed it is them for this".to_string());
    }
    let key = seal::key(false)?;
    let parts = seal::open(&key, &row.id, &row.sealed)?;
    let seed = totp::Totp::parse(parts.get("totp").ok_or_else(|| format!("{} holds no one-time code key", row.label))?)?;
    let now = now_ms() as u64 / 1000;
    let code = seed.code_at(now)?;
    if action == "revealed" {
        store.vault_touch(&row.id, now_ms()).map_err(|e| e.to_string())?;
        record(store, &row.id, &row.label, PERSON, action, CODE_PART, "done");
    }
    Ok((code, seed.seconds_left(now)))
}

/// For tests of other behaviour: `reveal` after the person's confirmation, as the host makes it.
#[cfg(test)]
pub(crate) fn reveal_confirmed(store: &Store, id: &str, part: &str, action: &str) -> Result<zeroize::Zeroizing<String>, String> {
    pass::issue(id, part, action);
    let out = reveal(store, id, part, action);
    // A reveal that failed before it reached the pass leaves it unspent: take it back.
    let _ = pass::spend(id, part, action);
    out
}

/// The host's report of what became of a copy: `done` notes the use, `failed`
/// only says it didn't happen.
pub fn record_copy(store: &Store, id: &str, part: &str, done: bool) -> Result<(), String> {
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    if !kinds::kind(&row.kind).is_some_and(|k| k.parts.contains(&part) || (row.kind == "login" && part == CODE_PART)) {
        return Err(format!("{} has no part {part:?}", row.label));
    }
    if row.kind == passkeys::KIND {
        return Err(format!("{} is a passkey: its key is shown to no one, the browser uses it", row.label));
    }
    if done {
        store.vault_touch(&row.id, now_ms()).map_err(|e| e.to_string())?;
    }
    record(store, &row.id, &row.label, PERSON, "copied", part, if done { "done" } else { "failed" });
    Ok(())
}

/// What a web form fill needs to know about an entry, before anything is asked:
/// the entry, the part, and the kind of field that part belongs in.
#[derive(Clone)]
pub struct FillTarget {
    /// Empty for a value the person will type, with no entry yet.
    pub id: String,
    /// The kind's name.
    pub kind: &'static str,
    /// There is no entry: the person types the value (spec section 6.5).
    pub typed: bool,
    /// The kind, for keeping what they typed.
    pub kind_info: &'static kinds::Kind,
    pub label: String,
    pub part: &'static str,
    pub slot: Option<&'static str>,
    pub what: String,
    /// Which incarnation of the id this is: a deleted entry's id is reused by a
    /// new one of the same kind and label, and neither a grant nor a value may
    /// cross from one to the other while the person decides.
    pub created_at: i64,
    /// The entry's `updated_at` as it was read. A grant is for that revision, so an edit that keeps `created_at` gets none.
    pub updated_at: i64,
    /// A version a command names instead of the current value: `previous` (the
    /// value the last change replaced) or `pending` (a rotation's new value).
    pub version: Option<&'static str>,
}

/// The entry `id` for an agent's use. One in a Vault the agent may not use is refused as an
/// entry that isn't there, so an agent learns nothing about Vaults it can't use.
fn usable_entry(store: &Store, id: &str, agent: Option<&str>) -> Result<VaultRow, String> {
    let none = || format!("no Vault entry {id:?}: Vault's list action shows the entries");
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(none)?;
    if !vaults::entry_row_usable(store, &row.vault_id, agent)? {
        return Err(none());
    }
    if let Some(no_value) = linked::no_value(&row) {
        return Err(no_value);
    }
    Ok(row)
}

/// Resolves `"id"` or `"id.part"` for a fill, or says why it can't be filled.
pub fn fill_target(store: &Store, vault: &str, agent: Option<&str>) -> Result<FillTarget, String> {
    let (id, part) = slots::split(vault);
    let row = usable_entry(store, id, agent)?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {id} has an unknown kind"))?;
    let part = slots::fillable_part(kind, part)?;
    let slot = slots::slot(kind, part);
    let what = slots::what(kind, part);
    Ok(FillTarget { id: row.id, kind: kind.name, typed: false, kind_info: kind, label: row.label, part, slot, what, created_at: row.created_at, updated_at: row.updated_at, version: None })
}

/// For a value no entry holds yet: the kind's main part, to be typed by the person.
pub fn request_target(kind: &str, label: &str) -> Result<FillTarget, String> {
    let kind = kinds::kind(kind).ok_or_else(|| format!("unknown kind {kind:?}"))?;
    let label = label.trim();
    if label.is_empty() || label.chars().count() > MAX_LABEL {
        return Err("request_value needs a label saying what the value is, e.g. \"Alex's SSN\"".into());
    }
    let part = slots::fillable_part(kind, None)?;
    Ok(FillTarget { id: String::new(), kind: kind.name, typed: true, kind_info: kind, label: label.to_string(), part, slot: slots::slot(kind, part), what: slots::what(kind, part), created_at: 0, updated_at: 0, version: None })
}

/// What a command's `secrets` entry names (`"id"` or `"id.part"`): the entry and
/// the part handed to the process, the kind's main part unless another is named.
/// Unlike a web form, a command may be given any kind of entry; the person is
/// asked first (spec section 7.3).
pub fn command_target(store: &Store, vault: &str, agent: Option<&str>) -> Result<FillTarget, String> {
    // `id@previous` or `id@pending`, then `.part` as usual.
    let (vault, version) = match vault.trim().split_once('@') {
        Some((id, rest)) => {
            let (which, part) = rest.split_once('.').map(|(w, p)| (w, Some(p))).unwrap_or((rest, None));
            let which = match which {
                "previous" => "previous",
                "pending" => "pending",
                other => return Err(format!("{id}@{other}: a command can name {id}@previous (the value the last change replaced), not @{other}")),
            };
            (part.map(|p| format!("{id}.{p}")).unwrap_or_else(|| id.to_string()), Some(which))
        }
        None => (vault.to_string(), None),
    };
    let mut target = command_target_now(store, &vault, agent)?;
    target.version = version;
    if let Some(v) = version {
        target.what = format!("{} ({v} value)", target.what);
    }
    Ok(target)
}

fn command_target_now(store: &Store, vault: &str, agent: Option<&str>) -> Result<FillTarget, String> {
    let (id, part) = slots::split(vault);
    let row = usable_entry(store, id, agent)?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {id} has an unknown kind"))?;
    if kind.name == passkeys::KIND {
        return Err(format!("{} is a passkey: its key is never given to a command, the browser uses it with Browser passkey", row.label));
    }
    let part = match part {
        None => kind.parts[0],
        Some(p) => *kind.parts.iter().find(|x| **x == p).ok_or_else(|| format!("{} has no part {p:?}; its parts are {}", row.label, kind.parts.join(", ")))?,
    };
    Ok(FillTarget { id: row.id, kind: kind.name, typed: false, kind_info: kind, label: row.label, part, slot: None, what: slots::what(kind, part), created_at: row.created_at, updated_at: row.updated_at, version: None })
}

/// What the pane's strip is told of the keyring that holds the Vault key.
#[derive(serde::Serialize)]
pub struct KeyringState {
    pub keyring_locked: bool,
    /// Whether the Vault's entries open all the same: its key has been read.
    pub vault_opens: bool,
    /// Whether this keyring can lock at all, so is worth another look.
    pub can_lock: bool,
}

/// Reads the lock state only: no dialog, and nothing noted.
pub fn keyring_state() -> KeyringState {
    let vault_opens = seal::cached().is_some();
    let keyring_locked = crate::identity::linux_keyring::is_locked();
    let can_lock = cfg!(target_os = "linux") && crate::identity::secret_store::backend_name() == "keychain";
    KeyringState { keyring_locked, vault_opens, can_lock }
}

/// What a sign-in is told when a login's one-time code seed can't be read: the lock when that is why, else that there
/// is none.
pub fn no_code_seed(read_error: String) -> String {
    if seal::cached().is_none() && crate::identity::linux_keyring::is_locked() {
        return read_error;
    }
    "this login has no one-time code seed saved, so no code was typed".to_string()
}

/// A part's value for the host to type; never returned to an agent. The use is
/// logged by the caller, with the site and the outcome.
pub fn value_for_fill(store: &Store, id: &str, created_at: i64, part: &str) -> Result<zeroize::Zeroizing<String>, String> {
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    if row.created_at != created_at {
        return Err(format!("{} was replaced while the person was deciding: nothing was typed", row.label));
    }
    // A login's user name is a plain field of the entry, not a sealed part: it is the one part of a login an agent may fill.
    if row.kind == "login" && part == "username" {
        let user = signins::fields_of(&row).get("username").cloned().filter(|u| !u.is_empty());
        return user.map(zeroize::Zeroizing::new).ok_or_else(|| format!("{} has no user name saved", row.label));
    }
    if linked::is_backed_row(&row) {
        return backed_part(&row, part);
    }
    let key = seal::key(false)?;
    let parts = seal::open(&key, &row.id, &row.sealed)?;
    let value = part_of(&row.kind, &parts, part).ok_or_else(|| format!("{} has no {part} saved", row.label))?;
    Ok(zeroize::Zeroizing::new(value))
}

/// The value of a backed entry's main part, read from AWS Secrets Manager now; any other part isn't there.
fn backed_part(row: &VaultRow, part: &str) -> Result<zeroize::Zeroizing<String>, String> {
    let main = kinds::kind(&row.kind).map(|k| k.parts[0]);
    if main != Some(part) {
        return Err(format!("{} has no {part} saved", row.label));
    }
    backed::value_of(row)
}

/// Whether `part` of a `kind` entry is a one-time code key, which makes codes and is never handed out as it is.
pub fn is_code_part(kind: &str, part: &str) -> bool {
    kind == "login" && part == "totp"
}

/// A part's value for a command: the current value, or the version `t` names
/// (`id@previous`, a rotation's `id@pending`). Never returned to an agent.
pub fn value_for_command(store: &Store, t: &FillTarget) -> Result<zeroize::Zeroizing<String>, String> {
    // A login's `totp` part is a key: a command is given the code it makes now, never the key.
    if is_code_part(t.kind, t.part) {
        if t.version.is_some() {
            return Err("a command is given the current one-time code, not an earlier key".to_string());
        }
        let key = value_for_fill(store, &t.id, t.created_at, t.part)?;
        return totp::code_for_command(&key);
    }
    let Some(which) = t.version else { return value_for_fill(store, &t.id, t.created_at, t.part) };
    let row = store.vault_get(&t.id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {}", t.id))?;
    if row.created_at != t.created_at {
        return Err(format!("{} was replaced while the person was deciding: nothing was run", row.label));
    }
    if linked::is_backed_row(&row) {
        return Err(backed::no_versions(&row, which));
    }
    let (_, sealed) = versions::sealed_version(store, &row, which)?;
    let key = seal::key(false)?;
    let parts = seal::open(&key, &row.id, &sealed)?;
    let value = part_of(&row.kind, &parts, t.part).ok_or_else(|| format!("{}'s {which} value has no {}", row.label, t.part))?;
    Ok(zeroize::Zeroizing::new(value))
}

pub fn delete(store: &Store, id: &str) -> Result<(), String> {
    // An archived entry is deleted here too: the person emptying "Recently archived".
    let row = store.vault_get_any(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    store.vault_delete(id).map_err(|e| e.to_string())?;
    // An agent asking again for the entry it was given must not get this id.
    requests::requests().forget_entry(id);
    record(store, id, &row.label, PERSON, tidy::DELETED, "", "done");
    Ok(())
}

/// The prefix of every link id.
pub const LINK_ID_PREFIX: &str = "e_";

/// A new link id: the prefix and 16 random lowercase letters and digits, so it says nothing about the entry.
fn new_link_id() -> String {
    let hex = uuid::Uuid::new_v4().simple().to_string();
    format!("{LINK_ID_PREFIX}{}", &hex[..16])
}

/// The link id of each entry in `ids`, given to those that have none yet (an id is assigned once and kept).
pub fn link_ids(store: &Store, ids: &[&str]) -> Result<std::collections::HashMap<String, String>, String> {
    let mut known = store.vault_link_ids().map_err(|e| e.to_string())?;
    for id in ids {
        if known.contains_key(*id) {
            continue;
        }
        for _ in 0..8 {
            if let Some(link) = store.vault_link_id_assign(id, &new_link_id()).map_err(|e| e.to_string())? {
                known.insert(id.to_string(), link);
                break;
            }
        }
    }
    Ok(known)
}

/// The entry a link id names, if it still exists.
pub fn entry_of_link(store: &Store, link_id: &str) -> Result<Option<String>, String> {
    store.vault_open_entry_of_link(link_id).map_err(|e| e.to_string())
}

/// Every entry for the pane, and why the values couldn't be opened if they
/// couldn't (the tails are then empty).
pub fn list_for_pane(store: &Store) -> Result<(Vec<VaultEntryInfo>, Option<String>), String> {
    tidy::purge(store);
    let rows = store.vault_list().map_err(|e| e.to_string())?;
    let mut grants = store.vault_grants().map_err(|e| e.to_string())?;
    versions::prune(store);
    let counts = store.vault_version_counts().map_err(|e| e.to_string())?;
    let conflicts = store.vault_kept_counts(versions::KEPT_PREFIX).map_err(|e| e.to_string())?;
    let mut links = link_ids(store, &rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>())?;
    let key = if rows.is_empty() { Ok(None) } else { seal::key(false).map(Some) };
    // A locked keyring is not reported here: the pane says it on its own, with Unlock.
    let mut problem = key.as_ref().err().filter(|_| !crate::identity::linux_keyring::is_locked()).cloned();
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        let Some(kind) = kinds::kind(&row.kind) else { continue };
        let (parts_set, tail) = match &key {
            Ok(Some(key)) => match seal::open(key, &row.id, &row.sealed) {
                Ok(parts) => (parts.0.keys().cloned().collect(), parts.get(kind.parts[0]).map(|v| kinds::tail(kind, v)).unwrap_or_default()),
                Err(e) => {
                    problem.get_or_insert(e);
                    (Vec::new(), String::new())
                }
            },
            _ => (Vec::new(), String::new()),
        };
        let source_checked = source_link::Link::of_row(&row).and_then(|link| source_link::last_check(store, &row, &link));
        let copies_checked = Some(linked::copy_checks(store, &row)).filter(|copies| !copies.is_empty());
        out.push(VaultEntryInfo {
            source_checked,
            copies_checked,
            fields: serde_json::from_str(&row.fields).unwrap_or_default(),
            tags: serde_json::from_str(&row.tags).unwrap_or_default(),
            section: kind.section,
            grants: grants.remove(&row.id).unwrap_or_default().into_iter().map(setting_key::shown_grant).collect(),
            versions: counts.get(&row.id).filter(|(created, _)| *created == row.created_at).map(|(_, n)| *n).unwrap_or(0),
            conflicts: conflicts.get(&row.id).filter(|(created, _)| *created == row.created_at).map(|(_, n)| *n),
            link_id: links.remove(&row.id),
            id: row.id,
            kind: row.kind,
            label: row.label,
            vault_id: row.vault_id,
            parts_set,
            tail,
            created_at: row.created_at,
            updated_at: row.updated_at,
            last_used_at: row.last_used_at,
        });
    }
    Ok((out, problem))
}

/// Every entry `agent` may use, as it may see it. Reads no value, so it never needs the
/// keychain. An agent that isn't proven (`None`) sees the Vaults open to every agent.
pub fn list_for_agent(store: &Store, agent: Option<&str>) -> Result<Vec<VaultAgentEntry>, String> {
    list_for_agent_as(store, agent, None)
}

/// [`list_for_agent`], telling the agent whose permanent uid is `uid` which logins are shared with it.
pub fn list_for_agent_as(store: &Store, agent: Option<&str>, uid: Option<&str>) -> Result<Vec<VaultAgentEntry>, String> {
    let vaults = store.vaults().map_err(|e| e.to_string())?;
    let rows = store.vault_list().map_err(|e| e.to_string())?;
    let mut links = link_ids(store, &rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>())?;
    // Read once, and only if there is a login to ask about: a list of anything else never touches the key.
    let key = rows.iter().any(|r| r.kind == "login").then(|| seal::key(false).ok()).flatten();
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            let vault = vaults.iter().find(|v| v.id == r.vault_id);
            if !vaults::open_to(vault, &r.vault_id, agent) {
                return None;
            }
            let section = kinds::kind(&r.kind)?.section;
            let expires = expiry::of(&r).map(|d| d.to_string());
            let vault = vault.map(|v| v.name.clone()).unwrap_or_default();
            let source = source_link::for_agent(store, &r);
            let shared_with_you = uid.is_some_and(|u| shares::names(&signins::fields_of(&r), u));
            let link_id = links.remove(&r.id).unwrap_or_default();
            let has_code = r.kind == "login" && key.as_ref().and_then(|k| seal::open(k, &r.id, &r.sealed).ok()).is_some_and(|p| p.get("totp").is_some_and(|t| !t.trim().is_empty()));
            Some(VaultAgentEntry { id: r.id, link_id, label: r.label, kind: r.kind, section, vault, expires, source, shared_with_you, has_code })
        })
        .collect())
}

pub fn activity(store: &Store, limit: i64) -> Result<Vec<VaultActivity>, String> {
    Ok(store
        .vault_activity_list(limit.clamp(1, 1000))
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(VaultActivity::from)
        .collect())
}

#[cfg(test)]
mod agent_changes_tests;
#[cfg(test)]
mod agent_place_tests;
#[cfg(test)]
mod card_scan_tests;
#[cfg(test)]
mod history_tests;
#[cfg(test)]
mod agent_off_tests;

#[cfg(test)]
mod notices_tests;
#[cfg(test)]
mod no_card_tests;
#[cfg(test)]
mod review_tests;
#[cfg(test)]
mod tests;
#[cfg(test)]
mod tidy_tests;
#[cfg(test)]
mod transfer_tests;
