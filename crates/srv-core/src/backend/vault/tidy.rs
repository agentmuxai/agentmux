// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Agents tidy the Vault: `archive` an entry nobody needs and `merge` duplicate logins, restorably
//! (docs/specs/SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §5).
//!
//! An archived entry leaves every list, use and share (the store leaves it out of `vault_get` and `vault_list`) but keeps its
//! sealed value, shares and earlier values for 30 days. The person restores it from the strip's Undo or the pane; after 30
//! days [`purge`] deletes it. Each action writes a history line naming the agent and its reason, and nothing here opens a
//! value. An entry other agents share, or that a model route or a drone reads, is archived only with `force` and a reason.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};

use agentmux_common::time::now_ms;

use super::signins::{self, fields_of, same_site, PROFILE, PROXY, REALM, SITE, USERNAME};
use super::{expiry, history, inspect, record, record_line, requests, seal, shares, signups, Line, PERSON};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;
use crate::backend::storage::vault_changes::DetailsKept;

/// How long an archived entry is kept before it is deleted: 30 days.
pub const KEEP_MS: i64 = 30 * 24 * 60 * 60 * 1000;
/// The history action of an archive.
pub const ARCHIVED: &str = "archived";
/// The history action of a restore.
pub const RESTORED: &str = "restored from archive";
/// The history action on the login that kept what its duplicates had.
pub const MERGED: &str = "merged duplicates";
/// The history action of the removal after the 30 days.
pub const REMOVED: &str = "removed after 30 days archived";
/// The history's word for the person's own Delete.
pub const DELETED: &str = "deleted";
/// The most entries one merge takes.
const MOST_MERGED: usize = 10;
/// The longest reason a line carries (`history::MAX_REASON`).
const REASON_MAX: usize = 300;

#[derive(Debug, Clone, Deserialize)]
pub struct ArchiveRequest {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub reason: Option<String>,
    /// Archive although others use the entry: the reason must then say why.
    #[serde(default)]
    pub force: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MergeRequest {
    #[serde(default)]
    pub ids: Vec<String>,
    /// The entry that stays; when none is named, the most recently used of those that lose no sign-in.
    #[serde(default)]
    pub keep: Option<String>,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub force: bool,
}

/// An entry that was archived.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Archived {
    pub id: String,
    pub label: String,
    /// When the Vault deletes it for good, in ms.
    pub removed_at: i64,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Merged {
    pub kept: String,
    pub kept_label: String,
    pub archived: Vec<Archived>,
    pub message: String,
}

/// What an archive answers.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Done {
    #[serde(flatten)]
    pub entry: Archived,
    pub message: String,
}

fn message(what: &str) -> String {
    format!("{what} It leaves every list, use and share, is kept sealed for 30 days, and the person can restore it (the strip of agent changes has Undo); after that the Vault deletes it.")
}

/// The agents `row` is shared with other than the asking one (`uid`), as a phrase each; none when it is shared with no one else.
fn shared_with(row: &VaultRow, uid: Option<&str>) -> Vec<String> {
    let listed = shares::listed(&fields_of(row));
    if listed.iter().any(|w| w == shares::EVERY_AGENT) {
        return vec!["every agent (it is shared with all)".to_string()];
    }
    let others = listed.iter().filter(|w| Some(w.as_str()) != uid).count();
    (others > 0).then(|| format!("{others} other agent{}", if others == 1 { "" } else { "s" })).into_iter().collect()
}

/// What else reads `row`: a model route whose key it is, and `extra` (the drones srv found).
fn read_by(row: &VaultRow, extra: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    let label = row.label.to_lowercase();
    if row.kind == "api-key" {
        for route in crate::backend::model_gateway::catalog::ROUTES.iter().filter(|r| !r.key_label.is_empty()) {
            if label.starts_with(&route.key_label.to_lowercase()) {
                out.push(format!("the model route {}", route.label));
            }
        }
    }
    out.extend(extra.iter().cloned());
    out
}

fn needs_force(row: &VaultRow, users: &[String]) -> String {
    format!(
        "{} is used by {}: archiving it would stop that. Leave it, or archive it with force: true and a reason that says why it is safe",
        row.label,
        users.join(", ")
    )
}

/// Archives `row` for `actor`: the entry is marked, its pending asks are dropped and one line records who and why.
fn archive_row(store: &Store, row: &VaultRow, actor: &str, reason: &str, target: &str) -> Result<Archived, String> {
    let at = now_ms();
    if !store.vault_archive(&row.id, at, actor, reason).map_err(|e| e.to_string())? {
        return Err(format!("no entry {}", row.id));
    }
    // An agent asking again for the entry it was given must not get this id.
    requests::requests().forget_entry(&row.id);
    record_line(store, Line { entry_id: &row.id, label: &row.label, actor, action: ARCHIVED, target, outcome: "done", reason });
    Ok(Archived { id: row.id.clone(), label: row.label.clone(), removed_at: at + KEEP_MS })
}

/// `archive`: an entry in a Vault `agent` may use leaves the Vault for 30 days. `uid` is the agent's permanent uid (a share
/// to it is not another's use) and `extra` the drones that read the entry.
pub fn archive(store: &Store, req: &ArchiveRequest, agent: &str, uid: Option<&str>, extra: &[String]) -> Result<Done, String> {
    let reason = history::require_reason(req.reason.as_deref())?;
    let row = inspect::entry_for(store, &req.id, Some(agent))?;
    let mut used = shared_with(&row, uid);
    used.extend(read_by(&row, extra));
    if !used.is_empty() && !req.force {
        return Err(needs_force(&row, &used));
    }
    let target = if used.is_empty() { String::new() } else { format!("forced: used by {}", used.join(", ")) };
    let entry = archive_row(store, &row, agent, &reason, &target)?;
    Ok(Done { message: message(&format!("{} is archived.", entry.label)), entry })
}

/// Sync sets `row` aside: a delete that arrived would have destroyed a value changed apart from it. It is archived like any
/// other entry, so nothing reads it and the person can restore it for 30 days. One already archived stays as it was.
pub(super) fn set_aside(store: &Store, row: &VaultRow, reason: &str) -> Result<(), String> {
    if store.vault_archived_info(&row.id).map_err(|e| e.to_string())?.is_some() {
        return Ok(());
    }
    archive_row(store, row, expiry::ACTOR, reason, "").map(|_| ())
}

/// Whether the entry is one [`set_aside`] archived.
pub(super) fn is_set_aside(store: &Store, id: &str) -> Result<bool, String> {
    Ok(store.vault_archived_info(id).map_err(|e| e.to_string())?.is_some_and(|a| a.by_actor == expiry::ACTOR))
}

/// Whether `id` is an entry [`set_aside`] archived that still has a value that waits.
fn waits_set_aside(store: &Store, id: &str) -> Result<bool, String> {
    if !is_set_aside(store, id)? {
        return Ok(false);
    }
    match store.vault_get_any(id).map_err(|e| e.to_string())? {
        Some(row) => super::versions::holds_unsettled_value(store, &row),
        None => Ok(false),
    }
}

/// Puts back an entry [`set_aside`] archived; any other is left alone.
pub(super) fn bring_back(store: &Store, id: &str) -> Result<(), String> {
    if !is_set_aside(store, id)? {
        return Ok(());
    }
    let row = store.vault_get_any(id).map_err(|e| e.to_string())?;
    if let (Some(row), Some(_)) = (row, store.vault_unarchive(id).map_err(|e| e.to_string())?) {
        record(store, id, &row.label, expiry::ACTOR, RESTORED, "", "done");
    }
    Ok(())
}

/// What makes two logins the same account: the site, the user name, the realm and proxy of an HTTP prompt, and where the
/// login is offered (its browser profile and its Vault): a duplicate in another profile or Vault is not one, because
/// merging would take its sign-in away from that profile.
#[derive(PartialEq)]
pub(super) struct Account {
    site: String,
    user: String,
    realm: String,
    proxy: String,
    profile: String,
    vault: String,
}

pub(super) fn account_of(row: &VaultRow) -> Result<Account, String> {
    if row.kind != "login" {
        return Err(format!("{} is not a login: only logins are merged", row.label));
    }
    let fields = fields_of(row);
    let get = |k: &str| fields.get(k).map(|v| v.trim().to_string()).unwrap_or_default();
    let (site, user) = (get(SITE), get(USERNAME));
    if site.is_empty() || user.is_empty() {
        return Err(format!("{} has no site or no user name: set them (update) before it can be matched with another login", row.label));
    }
    Ok(Account { site, user: user.to_lowercase(), realm: get(REALM), proxy: get(PROXY), profile: get(PROFILE), vault: row.vault_id.clone() })
}

/// Whether two logins are one account. The sites are compared as origins, the rest as written.
pub(super) fn same_account(a: &Account, b: &Account) -> bool {
    same_site(&a.site, &b.site) && a.user == b.user && a.realm == b.realm && a.proxy == b.proxy && a.profile == b.profile && a.vault == b.vault
}

fn tags_of(row: &VaultRow) -> Vec<String> {
    serde_json::from_str(&row.tags).unwrap_or_default()
}

fn clipped(text: String) -> String {
    text.chars().take(REASON_MAX).collect()
}

/// What a login holds: a password, and a one-time code key. No value is kept or compared.
struct Holds {
    password: bool,
    code: bool,
}

fn holds(rows: &[VaultRow]) -> Result<Vec<Holds>, String> {
    let key = seal::key(false)?;
    rows.iter()
        .map(|row| {
            let parts = seal::open(&key, &row.id, &row.sealed).map_err(|e| format!("{} can't be read, so nothing was merged: {e}", row.label))?;
            let has = |part: &str| parts.get(part).is_some_and(|v| !v.is_empty());
            Ok(Holds { password: has("password"), code: has("totp") })
        })
        .collect()
}

/// Refuses a merge that would lose a sign-in: an archived login is offered while the one kept is not, or holds a password
/// or a one-time code key that the one kept lacks.
fn check_nothing_lost(rows: &[VaultRow], keep: usize, holds: &[Holds]) -> Result<(), String> {
    for (i, other) in rows.iter().enumerate().filter(|(i, _)| *i != keep) {
        let why = if signins::offered(other) && !signins::offered(&rows[keep]) {
            "is offered for filling and the one kept is not (the site refused it, or it was never sent)"
        } else if holds[i].code && !holds[keep].code {
            "holds a one-time code key that the one kept lacks"
        } else if holds[i].password && !holds[keep].password {
            "holds a password that the one kept lacks"
        } else {
            continue;
        };
        return Err(format!("{} {why}: keep it instead, or leave them as they are. Nothing was merged.", other.label));
    }
    Ok(())
}

/// `merge`: logins for one site and one user name become the one that is kept; the others are archived and the kept one
/// gains their tags and shares. Values are not compared: each login is opened only to see which secrets it holds.
/// `extra` maps an entry id to the drones that read it.
pub fn merge(store: &Store, req: &MergeRequest, agent: &str, extra: &HashMap<String, Vec<String>>) -> Result<Merged, String> {
    let reason = history::require_reason(req.reason.as_deref())?;
    let mut ids: Vec<String> = Vec::new();
    for id in req.ids.iter().map(|i| i.trim()).filter(|i| !i.is_empty()) {
        if !ids.iter().any(|i| i == id) {
            ids.push(id.to_string());
        }
    }
    if ids.len() < 2 || ids.len() > MOST_MERGED {
        return Err(format!("merge needs 2 to {MOST_MERGED} different entry ids (list shows them)"));
    }
    let mut rows = Vec::new();
    for id in &ids {
        rows.push(inspect::entry_for(store, id, Some(agent))?);
    }
    let accounts: Vec<_> = rows.iter().map(account_of).collect::<Result<_, _>>()?;
    if let Some(other) = accounts.iter().position(|a| !same_account(&accounts[0], a)) {
        return Err(format!(
            "{} and {} are not the same account: logins merge only with the same site, the same user name, the same browser profile and the same Vault (different user names are different accounts)",
            rows[0].label, rows[other].label
        ));
    }
    let held = holds(&rows)?;
    let keep = match req.keep.as_deref().map(str::trim).filter(|k| !k.is_empty()) {
        Some(k) => rows.iter().position(|r| r.id == k).ok_or_else(|| format!("keep names {k}, which is not one of the ids to merge"))?,
        None => (0..rows.len()).max_by_key(|i| (signins::offered(&rows[*i]), held[*i].password, held[*i].code, rows[*i].last_used_at, rows[*i].updated_at)).unwrap_or(0),
    };
    check_nothing_lost(&rows, keep, &held)?;
    let none: Vec<String> = Vec::new();
    for (i, row) in rows.iter().enumerate().filter(|(i, _)| *i != keep) {
        // A share is carried to the login that stays, so only what else reads the login blocks the archive.
        let blocking = read_by(row, extra.get(&row.id).unwrap_or(&none));
        if !blocking.is_empty() && !req.force {
            return Err(needs_force(&rows[i], &blocking));
        }
    }
    let kept = rows[keep].clone();
    let (tags, shared) = union_of(&rows, keep)?;
    carry(store, &kept, &tags, &shared, agent)?;
    let mut archived = Vec::new();
    for (i, row) in rows.iter().enumerate().filter(|(i, _)| *i != keep) {
        let line = clipped(format!("merged into {}: {reason}", kept.label));
        archived.push(archive_row(store, row, agent, &line, &format!("duplicate of {}", rows[keep].id)).map_err(|e| format!("{} was not archived: {e}", rows[i].label))?);
    }
    let target = format!("{} duplicate{} archived", archived.len(), if archived.len() == 1 { "" } else { "s" });
    record_line(store, Line { entry_id: &kept.id, label: &kept.label, actor: agent, action: MERGED, target: &target, outcome: "done", reason: &reason });
    let message = message(&format!("{} stays; {} archived and its tags and shares were added to it.", kept.label, target));
    Ok(Merged { kept: kept.id, kept_label: kept.label, archived, message })
}

/// Whether a tag says something of one login's own sign-in, so a merge does not carry it to the login that stays: the
/// test-account tag (it lets a lease go ahead without the person), the site's refusal, a sign-up never sent, and a
/// remembered yes.
fn own_to_its_login(tag: &str) -> bool {
    tag.trim().eq_ignore_ascii_case(super::login_tags::TEST_TAG) || [signups::UNCONFIRMED, signins::APPROVED_USE].contains(&tag) || signins::is_refusal(tag)
}

/// The tags and the shares of every row, the kept row's first. A tag of another login's own sign-in stays behind.
fn union_of(rows: &[VaultRow], keep: usize) -> Result<(Vec<String>, Vec<String>), String> {
    let mut order: Vec<&VaultRow> = vec![&rows[keep]];
    order.extend(rows.iter().enumerate().filter(|(i, _)| *i != keep).map(|(_, r)| r));
    let (mut tags, mut shared): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    for (n, row) in order.into_iter().enumerate() {
        for t in tags_of(row) {
            if n > 0 && own_to_its_login(&t) {
                continue;
            }
            if !tags.contains(&t) {
                tags.push(t);
            }
        }
        for w in shares::listed(&fields_of(row)) {
            if !shared.contains(&w) {
                shared.push(w);
            }
        }
    }
    if shared.len() > shares::MAX_SHARES {
        return Err(format!("the merged login would be shared with {} agents; an entry is shared with at most {}", shared.len(), shares::MAX_SHARES));
    }
    Ok((tags, shared))
}

/// Writes the union of tags and shares onto the kept login, keeping its earlier details 7 days, when it gains anything.
fn carry(store: &Store, kept: &VaultRow, tags: &[String], shared: &[String], agent: &str) -> Result<(), String> {
    let mut fields: BTreeMap<String, String> = fields_of(kept);
    let had_shared = shares::listed(&fields);
    if shared != had_shared.as_slice() {
        fields.insert(shares::SHARED.to_string(), shared.join(","));
    }
    let new_tags = serde_json::to_string(tags).map_err(|e| e.to_string())?;
    let new_fields = serde_json::to_string(&fields).map_err(|e| e.to_string())?;
    if new_tags == kept.tags && new_fields == kept.fields {
        return Ok(());
    }
    let what = [(new_tags != kept.tags).then_some("tags"), (new_fields != kept.fields).then_some("field shared")].into_iter().flatten().collect::<Vec<_>>().join(", ");
    let details = DetailsKept {
        id: 0,
        entry_id: kept.id.clone(),
        entry_created_at: kept.created_at,
        label: kept.label.clone(),
        fields: kept.fields.clone(),
        tags: kept.tags.clone(),
        changed_at: now_ms(),
        changed_by: history::actor_label(agent),
        what,
    };
    let row = VaultRow { fields: new_fields, tags: new_tags, updated_at: now_ms().max(kept.updated_at + 1), ..kept.clone() };
    if !store.vault_update_details_kept(&row, &kept.sealed, &kept.fields, &details, None).map_err(|e| e.to_string())? {
        return Err(format!("{} changed while this was being merged, so nothing was changed: look at it again", kept.label));
    }
    Ok(())
}

/// An archived entry, as the pane's "Recently archived" lists it. Never a value.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct ArchivedEntry {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub vault_id: String,
    pub archived_at: i64,
    pub removed_at: i64,
    /// The agent that archived it (or `you`).
    pub by: String,
    pub reason: String,
}

/// The archived entries, the latest first.
pub fn list(store: &Store) -> Result<Vec<ArchivedEntry>, String> {
    purge(store);
    Ok(store
        .vault_archived()
        .map_err(|e| e.to_string())?
        .into_iter()
        .map(|(row, info)| ArchivedEntry {
            id: row.id,
            kind: row.kind,
            label: row.label,
            vault_id: row.vault_id,
            archived_at: info.archived_at,
            removed_at: info.archived_at + KEEP_MS,
            by: history::agent_of(&info.by_actor).to_string(),
            reason: info.reason,
        })
        .collect())
}

/// The person puts an archived entry back, as their own action.
pub fn restore(store: &Store, id: &str) -> Result<String, String> {
    let row = store.vault_get_any(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    store.vault_unarchive(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("{} is not archived", row.label))?;
    record(store, id, &row.label, PERSON, RESTORED, "", "done");
    Ok(row.label)
}

/// Deletes from this machine the entries archived more than 30 days ago, each with a line saying so. Other machines that
/// share the Vault keep them. One sync set aside stays while it has a value that waits on the person or the site.
pub fn purge(store: &Store) {
    let gone = store.vault_purge_archived(now_ms() - KEEP_MS, |id| waits_set_aside(store, id).unwrap_or(true)).unwrap_or_default();
    for (id, label) in gone {
        record(store, &id, &label, expiry::ACTOR, REMOVED, "", "done");
    }
}
