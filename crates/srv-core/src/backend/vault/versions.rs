// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An entry's earlier values
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §4.4).
//!
//! A new value (an edit, a capture, later a rotation or a browser save) becomes
//! the current one; the value it replaces is kept for 7 days, marked when and by
//! whom it was replaced, and the person can put it back from the Vault pane. Only
//! the current value is ever filled or delivered, except a version a command names
//! (`id@previous`, a rotation's `id@pending`). A version is the entry's sealed blob
//! as it was: nothing here opens one except to show its last characters or to
//! hand it to such a command.
//!
//! A rotation (`Vault` `rotate`) keeps its new value as a **pending** version until
//! its commands succeed, then makes it current; if they fail, the pending version
//! stays for 7 days, marked with the step that failed, and the person can put it
//! in from the pane (the service may already hold it).

use agentmux_common::time::now_ms;
use serde::Serialize;

use super::{kinds, record, seal};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;
use crate::backend::storage::vault_versions::VaultVersionRow;

/// How long a replaced value is kept (§12, decision 8).
pub const KEEP_MS: i64 = 7 * 24 * 60 * 60 * 1000;
pub const PREVIOUS: &str = "previous";
/// A rotation's new value, not yet the entry's.
pub const PENDING: &str = "pending";
/// A password change's value that was typed and sent, and that nothing has said the site took. It may be the only one
/// that works there, so no clean-up deletes it until another change is taken or the person settles it.
pub const SENT: &str = "sent, not confirmed";
/// A pending value whose rotation never finished (srv stopped during it).
pub const INTERRUPTED: &str = "rotation interrupted";
/// A pending value that wasn't made current because the entry changed meanwhile.
pub const OVERTAKEN: &str = "rotation failed: the entry changed meanwhile";
/// What the state of a version that a sync conflict kept starts with, then why it was kept ("changed on <machine> at the
/// same time", `sync_merge::Kept::label`). Unlike the others it is not pruned after 7 days: the person settles it. A
/// version kept for a delete holds no value (an empty blob): it is only shown.
pub const KEPT_PREFIX: &str = "kept: ";
/// How long a rotation may run before its pending value counts as interrupted.
const ROTATION_MS: i64 = 30 * 60 * 1000;

/// A pending value whose rotation failed at `step` (2: `set`, 3: `verify`).
pub fn failed_at(step: u8) -> String {
    format!("rotation failed at step {step}")
}

/// A version the person may put back: an earlier value, or a rotation's value
/// that didn't become current (the service may hold it).
fn restorable(v: &VaultVersionRow) -> bool {
    let state = v.state.as_str();
    state == PREVIOUS || state == INTERRUPTED || state == SENT || state.starts_with("rotation failed") || (state.starts_with(KEPT_PREFIX) && !v.sealed.is_empty())
}

/// A version that a sync conflict kept, which is not past any 7 days.
fn is_kept(state: &str) -> bool {
    state.starts_with(KEPT_PREFIX)
}

/// A version with no 7 days to be past: kept by a conflict, or sent and not confirmed.
fn has_no_end(state: &str) -> bool {
    is_kept(state) || state == SENT
}

/// The value of `r` was typed and sent: it waits for the site's answer, however long that takes.
pub(super) fn mark_sent(store: &Store, r: &Rotation) -> Result<(), String> {
    store.vault_version_restate(r.seq, SENT, now_ms()).map_err(|e| e.to_string())
}

/// Another value is now `row`'s: what was sent and never confirmed gets its 7 days from now, like any value set aside.
pub(super) fn settle_sent(store: &Store, row: &VaultRow) {
    if let Err(e) = store.vault_versions_restate_of(&row.id, row.created_at, SENT, INTERRUPTED, now_ms()) {
        tracing::warn!(entry = %row.id, error = %e, "vault: couldn't settle a password that was sent and not confirmed");
    }
}

/// An earlier value as the pane shows it: when it was replaced and by whom, and
/// its last characters as the entry's own value shows them. No value.
#[derive(Debug, Clone, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct VaultVersionInfo {
    #[ts(type = "number")]
    pub seq: i64,
    #[ts(type = "number")]
    pub replaced_at: i64,
    pub replaced_by: String,
    pub how: String,
    pub tail: String,
    /// "previous", "pending", "rotation failed at step 2", "rotation interrupted".
    pub state: String,
    pub restorable: bool,
}

/// `row`'s current value as the version `by` replaces it with (`how`:
/// "replaced", "captured", …).
pub(super) fn of(row: &VaultRow, by: &str, how: &str) -> VaultVersionRow {
    VaultVersionRow {
        seq: 0,
        entry_id: row.id.clone(),
        entry_created_at: row.created_at,
        sealed: row.sealed.clone(),
        replaced_at: now_ms(),
        replaced_by: by.to_string(),
        how: how.to_string(),
        state: PREVIOUS.to_string(),
    }
}

/// Deletes what is past its 7 days, and marks a rotation's pending value that
/// has waited longer than any rotation runs as interrupted (its request was
/// dropped, or srv stopped): the person can then put it in. A failure is
/// logged, not raised.
pub fn prune(store: &Store) {
    if let Err(e) = store.vault_versions_restate_before(PENDING, now_ms() - ROTATION_MS, INTERRUPTED) {
        tracing::warn!(error = %e, "vault: couldn't mark interrupted rotations");
    }
    if let Err(e) = store.vault_versions_prune(now_ms() - KEEP_MS, KEPT_PREFIX, SENT) {
        tracing::warn!(error = %e, "vault: couldn't delete old versions");
    }
    if let Err(e) = store.vault_details_prune(now_ms() - KEEP_MS) {
        tracing::warn!(error = %e, "vault: couldn't delete old details");
    }
}

/// The entry's earlier values, newest first.
pub fn list(store: &Store, id: &str) -> Result<Vec<VaultVersionInfo>, String> {
    prune(store);
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {id} has an unknown kind"))?;
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    let key = if versions.is_empty() { None } else { Some(seal::key(false)?) };
    Ok(versions
        .into_iter()
        .map(|v| {
            let restorable = restorable(&v);
            let tail = key
                .as_ref()
                .and_then(|k| seal::open(k, &row.id, &v.sealed).ok())
                .and_then(|parts| parts.get(kind.parts[0]).map(|main| kinds::tail(kind, main)))
                .unwrap_or_default();
            VaultVersionInfo { seq: v.seq, replaced_at: v.replaced_at, replaced_by: v.replaced_by, how: v.how, tail, state: v.state, restorable }
        })
        .collect())
}

/// Puts version `seq` back as the entry's value, for the person; the value it
/// replaces is kept like any other.
pub fn restore(store: &Store, id: &str, seq: i64) -> Result<(), String> {
    let _writing = super::write_lock();
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    let chosen = store.vault_version_get(seq).map_err(|e| e.to_string())?;
    let kept_since = now_ms() - KEEP_MS;
    let Some(chosen) = chosen.filter(|v| v.entry_id == row.id && v.entry_created_at == row.created_at && restorable(v) && (v.replaced_at >= kept_since || has_no_end(&v.state))) else {
        return Err(format!("{} has no earlier value {seq}: it may be past its 7 days", row.label));
    };
    let now = now_ms();
    let current = VaultVersionRow {
        seq: 0,
        entry_id: row.id.clone(),
        entry_created_at: row.created_at,
        sealed: row.sealed.clone(),
        replaced_at: now,
        replaced_by: super::PERSON.to_string(),
        how: "restored".to_string(),
        state: PREVIOUS.to_string(),
    };
    // A version with no end is not past its time whenever it was kept.
    let since = if has_no_end(&chosen.state) { 0 } else { kept_since };
    if !store.vault_version_swap(&row.id, chosen.seq, &current, now, since).map_err(|e| e.to_string())? {
        return Err(format!("{} changed while restoring: nothing was changed", row.label));
    }
    // The person said which value is right.
    settle_sent(store, &row);
    super::signins::offer_again(store, &row.id, &row.sealed);
    if let Err(e) = super::resettle_card(store, &row.id) {
        tracing::warn!(entry = %row.id, error = %e, "vault: a restored card's brand and expiry date could not be worked out again");
    }
    let when = crate::backend::person_zone::format(chosen.replaced_at, "%Y-%m-%d %H:%M").unwrap_or_default();
    if is_kept(&chosen.state) {
        record(store, &row.id, &row.label, super::PERSON, "conflict resolved", "kept the other machine's value", "done");
    } else {
        record(store, &row.id, &row.label, super::PERSON, "restored", &format!("the value replaced {when}"), "done");
    }
    Ok(())
}

/// Settles a conflict by keeping the entry as it is: the version a sync conflict kept (`seq`) is let go, for good, and the history says the
/// person chose. Only a version a conflict kept: any other earlier value is not let go here.
pub fn keep_current(store: &Store, id: &str, seq: i64) -> Result<(), String> {
    let _writing = super::write_lock();
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    let kept = store.vault_version_get(seq).map_err(|e| e.to_string())?;
    if !kept.is_some_and(|v| v.entry_id == row.id && v.entry_created_at == row.created_at && is_kept(&v.state)) {
        return Err(format!("{} has no conflict {seq} to settle", row.label));
    }
    store.vault_version_delete(seq).map_err(|e| e.to_string())?;
    record(store, &row.id, &row.label, super::PERSON, "conflict resolved", "kept this value", "done");
    Ok(())
}

/// A rotation under way: its pending version, and the entry as it was read.
#[derive(Debug)]
pub struct Rotation {
    pub seq: i64,
    pub label: String,
    /// Who started it, and what it is called in the entry's history ("rotated", "password change").
    pub by: String,
    how: String,
    created_at: i64,
    /// The entry's value when the rotation started: if anything else writes it
    /// meanwhile, the rotation doesn't overwrite that.
    was: Vec<u8>,
}

/// Starts a rotation of entry `id`: `value` goes into its main part as a pending
/// version that nothing is given yet. Refused while another rotation of it runs.
pub fn start_rotation(store: &Store, id: &str, value: &str, agent: &str) -> Result<Rotation, String> {
    start_pending(store, id, value, agent, "rotated")
}

/// [`start_rotation`] for a value that is called `how` in the entry's history: a password change on a site
/// (`changes.rs`) keeps its new password the same way, pending until the site was sent it.
pub(super) fn start_pending(store: &Store, id: &str, value: &str, agent: &str, how: &str) -> Result<Rotation, String> {
    let _writing = super::write_lock();
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {id} has an unknown kind"))?;
    let key = seal::key(false)?;
    let mut parts = seal::open(&key, &row.id, &row.sealed)?;
    if let Some(mut old) = parts.0.insert(kind.parts[0].to_string(), value.to_string()) {
        zeroize::Zeroize::zeroize(&mut old);
    }
    let now = now_ms();
    let pending = VaultVersionRow {
        seq: 0,
        entry_id: row.id.clone(),
        entry_created_at: row.created_at,
        sealed: seal::seal(&key, &row.id, &parts)?,
        replaced_at: now,
        replaced_by: agent.to_string(),
        how: how.to_string(),
        state: PENDING.to_string(),
    };
    prune(store);
    match store.vault_version_pending(&pending, now - ROTATION_MS, INTERRUPTED).map_err(|e| e.to_string())? {
        Some(seq) => Ok(Rotation { seq, label: row.label, by: agent.to_string(), how: how.to_string(), created_at: row.created_at, was: row.sealed }),
        None => Err(format!("{} is being rotated already: wait for that rotation to finish", row.label)),
    }
}

/// Ends a rotation: `Ok` makes its pending value the entry's, the value it
/// replaces kept like any other; `Err(step)` keeps it, marked with the step that
/// failed. An entry changed meanwhile is never overwritten: the pending value is
/// kept, marked, and the rotation fails.
pub fn finish_rotation(store: &Store, id: &str, r: &Rotation, outcome: Result<(), u8>, agent: &str) -> Result<(), String> {
    let _writing = super::write_lock();
    if let Err(step) = outcome {
        store.vault_version_mark(r.seq, &failed_at(step)).map_err(|e| e.to_string())?;
        return Ok(());
    }
    let changed = || format!("{} changed while it was rotated: the new value is kept as a version", r.label);
    let row = store.vault_get(id).map_err(|e| e.to_string())?.filter(|row| row.created_at == r.created_at).ok_or_else(changed)?;
    let now = now_ms();
    // Swapped only if the entry still holds the value the rotation started from.
    let previous = VaultVersionRow { sealed: r.was.clone(), ..of(&row, agent, &r.how) };
    if !store.vault_version_swap(&row.id, r.seq, &previous, now, now - KEEP_MS).map_err(|e| e.to_string())? {
        let _ = store.vault_version_mark(r.seq, OVERTAKEN);
        return Err(changed());
    }
    settle_sent(store, &row);
    super::signins::offer_again(store, &row.id, &r.was);
    if let Err(e) = super::resettle_card(store, &row.id) {
        tracing::warn!(entry = %row.id, error = %e, "vault: a rotated card's brand and expiry date could not be worked out again");
    }
    Ok(())
}

/// Undoes a [`finish_rotation`] that made `value` the entry's: the value `r` replaced is the entry's again, and
/// `value` waits as sent. `false`, with nothing changed, when the entry no longer holds `value` or the replaced one
/// is gone: something else has written it since.
pub(super) fn undo_rotation(store: &Store, id: &str, r: &Rotation, value: &str) -> Result<bool, String> {
    let _writing = super::write_lock();
    let Some(row) = store.vault_get(id).map_err(|e| e.to_string())?.filter(|row| row.created_at == r.created_at) else { return Ok(false) };
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {} has an unknown kind", row.id))?;
    if seal::open(&seal::key(false)?, &row.id, &row.sealed)?.get(kind.parts[0]) != Some(value) {
        return Ok(false);
    }
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    let Some(replaced) = versions.into_iter().find(|v| v.state == PREVIOUS && v.sealed == r.was) else { return Ok(false) };
    let now = now_ms();
    let sent = VaultVersionRow { state: SENT.to_string(), ..of(&row, &r.by, &r.how) };
    store.vault_version_swap(&row.id, replaced.seq, &sent, now, now - KEEP_MS).map_err(|e| e.to_string())
}

/// A pending value of entry `row` that is exactly `value`, started as `how`: the change a site was just sent.
/// Found in the Vault, not in memory, so it counts across an srv restart. The pending value is never given back.
pub(super) fn pending_is(store: &Store, row: &VaultRow, value: &str, how: &str) -> Result<Option<Rotation>, String> {
    let kind = kinds::kind(&row.kind).ok_or_else(|| format!("entry {} has an unknown kind", row.id))?;
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    // More than one can wait: a later change beside an earlier one that was sent and not confirmed.
    for waiting in versions.into_iter().filter(|v| (v.state == PENDING || v.state == SENT) && v.how == how) {
        let parts = seal::open(&seal::key(false)?, &row.id, &waiting.sealed)?;
        if parts.get(kind.parts[0]) == Some(value) {
            return Ok(Some(Rotation { seq: waiting.seq, label: row.label.clone(), by: waiting.replaced_by, how: waiting.how, created_at: row.created_at, was: row.sealed.clone() }));
        }
    }
    Ok(None)
}

/// Whether `r`'s value still waits as the pending one: not finished, set aside or dropped since.
pub(super) fn still_pending(store: &Store, row: &VaultRow, r: &Rotation) -> Result<bool, String> {
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    Ok(versions.iter().any(|v| v.seq == r.seq && (v.state == PENDING || v.state == SENT)))
}

/// Entry `row`'s earlier pending values started as `how` that no site is known to hold any longer: kept 7 days
/// for the person to put in, as an interrupted rotation's is, so a new one can start.
pub(super) fn set_aside_pending(store: &Store, row: &VaultRow, how: &str) -> Result<(), String> {
    for v in store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())? {
        if v.state == PENDING && v.how == how {
            store.vault_version_mark(v.seq, INTERRUPTED).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

/// Drops a rotation whose `set` never started: no service saw its value, so
/// there is nothing to keep or put back.
pub fn abandon_rotation(store: &Store, r: &Rotation) -> Result<(), String> {
    store.vault_version_delete(r.seq).map_err(|e| e.to_string())
}

/// Version `seq` of entry `id` (this incarnation), for a command that names it:
/// its sealed blob, or why it can't be had.
pub fn sealed_version(store: &Store, row: &VaultRow, which: &str) -> Result<(i64, Vec<u8>), String> {
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    let kept_since = now_ms() - KEEP_MS;
    let found = match which {
        "previous" => versions.into_iter().find(|v| v.state == PREVIOUS && v.replaced_at >= kept_since),
        "pending" => versions.into_iter().find(|v| v.state == PENDING || v.state == SENT),
        other => return Err(format!("{}@{other}: name @previous or @pending", row.id)),
    };
    found.map(|v| (v.seq, v.sealed)).ok_or_else(|| format!("{} has no {which} value", row.label))
}

/// Whether `row` has a value beside it that may be nowhere else: a version is never synced, so deleting the entry destroys
/// it. Every version with a value counts but a plain earlier one: what a conflict kept, and what a rotation or a password
/// change holds and a site may have taken.
pub(super) fn holds_value_only_here(store: &Store, row: &VaultRow) -> Result<bool, String> {
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    Ok(versions.iter().any(|v| v.state != PREVIOUS && !v.sealed.is_empty()))
}

/// Whether `row` has a value that waits on the person or the site, however long that takes ([`has_no_end`]): no clean-up
/// deletes it.
pub(super) fn holds_unsettled_value(store: &Store, row: &VaultRow) -> Result<bool, String> {
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    Ok(versions.iter().any(|v| has_no_end(&v.state) && !v.sealed.is_empty()))
}

/// Whether `row` still has a value a conflict kept, which the person has not settled. It may be nowhere but here.
pub(super) fn holds_kept_value(store: &Store, row: &VaultRow) -> Result<bool, String> {
    let versions = store.vault_versions(&row.id, row.created_at).map_err(|e| e.to_string())?;
    Ok(versions.iter().any(|v| v.state.starts_with(KEPT_PREFIX) && !v.sealed.is_empty()))
}

#[cfg(test)]
#[path = "versions_tests.rs"]
mod tests;
