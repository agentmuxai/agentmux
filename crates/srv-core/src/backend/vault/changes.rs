// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A password an agent changes on a site that already has an account
//! (docs/specs/SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §7.3).
//!
//! The new password is a **pending version** of the saved sign-in for that site and user
//! ([`super::versions`], as a rotation's is), not an entry of its own and not the entry's value: the
//! saved password stays the one that works until the site has taken the form with the new one. The
//! page's listener reports a password-change form sent with exactly the pending value ([`sent_with`]);
//! when the change form is then seen to be gone, the pending value becomes the entry's ([`taken`])
//! and the old one is kept 7 days, replaced by the agent that made the change, for the person to put
//! back. A form never sent, one that stays or comes back, and an outcome that can't be told leave the
//! saved password as it was, and the person is asked. A value
//! that was sent stays in the entry's earlier values with no end ([`versions::SENT`]), since the site may
//! have taken it, until another change is taken or the person settles it.

use super::setting_key::AGENTMUX;
use super::signins::{self, Space};
use super::versions::{self, Rotation};
use super::{record, seal, EntryChange, Parts};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

/// What the version is called in the entry's history.
pub const HOW: &str = "password change";
/// What the Activity line says when the site was sent the new password.
pub const CHANGED: &str = "changed password";
/// What it says when the change form came back after that.
pub const TAKEN_BACK: &str = "took back a changed password";

/// The saved sign-in the agent means: the one `profile` keeps for `s`'s site, for `username` (the one
/// the agent or the form names) or, when none is named, the site's only one. It must be in a Vault the
/// agent may use, and not one made on a sign-up that nothing confirmed.
pub fn saved_login(store: &Store, s: &Space, username: &str, agent: &str) -> Result<VaultRow, String> {
    let mut rows = Vec::new();
    for row in signins::held(store, s)? {
        let unconfirmed = super::signups::unconfirmed(&signins::tags_of(&row));
        if !unconfirmed && super::vaults::entry_usable(store, &row.id, Some(agent))? {
            rows.push(row);
        }
    }
    let named = |r: &VaultRow| signins::fields_of(r).get(signins::USERNAME).map(String::as_str).unwrap_or("") == username;
    let found: Vec<VaultRow> = if username.is_empty() { rows } else { rows.into_iter().filter(named).collect() };
    match found.len() {
        1 => found.into_iter().next().ok_or_else(|| "no sign-in".to_string()),
        0 => Err(format!(
            "the Vault has no saved sign-in for {} in this tab's profile that {agent} may use, so there is no password to change: sign in with it first, or ask the person",
            s.origin
        )),
        n => Err(format!("{n} sign-ins are saved for {} in this tab's profile: give username, the user name this account signs in with", s.origin)),
    }
}

/// Whose a password change is when its form names nobody, going by the sign-ins a tab of this profile could be offered
/// for the site (its own, ones that list the site, ones shared with `own_uid`, ones a sign-up sent).
#[derive(Debug, PartialEq, Eq)]
pub enum Unnamed {
    /// There is none: the change is kept as a sign-in of its own.
    New,
    /// There is one, and a save would write to it: its user name.
    Of(String),
    /// There are several, or one a save would not write to: there is no telling which.
    Unclear,
}

pub fn unnamed(store: &Store, s: &Space, own_uid: Option<&str>) -> Result<Unnamed, String> {
    let origins = [s.origin.clone()];
    let never_sent = |r: &VaultRow| signins::tags_of(r).iter().any(|t| t == super::signups::UNCONFIRMED);
    let held: Vec<VaultRow> = signins::held(store, s)?.into_iter().filter(|r| !never_sent(r)).collect();
    let mut all: std::collections::BTreeSet<String> = held.iter().map(|r| r.id.clone()).collect();
    all.extend(signins::offered_to_person(store, &s.profile, &origins)?.into_iter().map(|l| l.entry));
    if let Some(uid) = own_uid {
        all.extend(signins::shared_with(store, &origins, uid)?.into_iter().map(|found| found.0));
    }
    Ok(match (all.len(), held.as_slice()) {
        (0, _) => Unnamed::New,
        (1, [only]) => Unnamed::Of(signins::fields_of(only).get(signins::USERNAME).cloned().unwrap_or_default()),
        _ => Unnamed::Unclear,
    })
}

/// Keeps `password` as the pending change of `row`'s password, made by `agent`. A change made earlier and
/// never sent is set aside for the person (the site may still hold it).
pub fn start(store: &Store, row: &VaultRow, password: &str, agent: &str) -> Result<Rotation, String> {
    versions::set_aside_pending(store, row, HOW)?;
    versions::start_pending(store, &row.id, password, agent, HOW)
}

/// The site took a password `agent` typed for `row` itself and the person said to keep it: it is the sign-in's, the old
/// one kept 7 days, in the agent's name.
pub fn keep_typed(store: &Store, row: &VaultRow, origin: &str, password: &str, agent: &str) -> Result<(), String> {
    let change = start(store, row, password, agent)?;
    let username = signins::fields_of(row).get(signins::USERNAME).cloned().unwrap_or_default();
    taken(store, &Sent { entry: row.id.clone(), origin: origin.to_string(), username, change }).map(|_| ())
}

/// The form of a change was never typed into: nothing saw the pending value, so none is kept.
pub fn abandon(store: &Store, change: &Rotation) -> Result<(), String> {
    versions::abandon_rotation(store, change)
}

/// The page was given `change`'s password, or may have been: the site can take it whether or not a sent form is
/// ever seen, so it is kept like one that was sent, until another change is taken or the person settles it.
pub fn typed(store: &Store, change: &Rotation) -> Result<(), String> {
    versions::mark_sent(store, change)
}

/// A pending change a form was just sent with, waiting for the site to take it. Holds no password.
pub struct Sent {
    entry: String,
    origin: String,
    /// The user name the changed sign-in is saved under.
    username: String,
    change: Rotation,
}

impl Sent {
    pub fn username(&self) -> &str {
        &self.username
    }
}

/// A password-change form of `s` was sent with `password`: the pending change it carries, if it is one of the
/// site's saved sign-ins'. The saved password stays as it is until [`taken`]. `None` for any other password:
/// the person's own, offered "Update password?" like any sign-in.
pub fn sent_with(store: &Store, s: &Space, password: &str) -> Result<Option<Sent>, String> {
    for row in signins::held(store, s)? {
        if let Some(change) = versions::pending_is(store, &row, password, HOW)? {
            versions::mark_sent(store, &change)?;
            let username = signins::fields_of(&row).get(signins::USERNAME).cloned().unwrap_or_default();
            return Ok(Some(Sent { entry: row.id, origin: s.origin.clone(), username, change }));
        }
    }
    Ok(None)
}

/// The site took the form `sent` stands for: the pending password becomes the sign-in's and the old one is kept
/// 7 days. Gives the entry; `None` when the change has since been set aside, or the entry is gone.
pub fn taken(store: &Store, sent: &Sent) -> Result<Option<String>, String> {
    let Some(row) = store.vault_get(&sent.entry).map_err(|e| e.to_string())? else { return Ok(None) };
    if !versions::still_pending(store, &row, &sent.change)? {
        return Ok(None);
    }
    versions::finish_rotation(store, &row.id, &sent.change, Ok(()), &sent.change.by)?;
    // The site took it: a sign-in it had turned down is worth offering again.
    let row = store.vault_get(&sent.entry).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {}", sent.entry))?;
    let tags: Vec<String> = signins::tags_of(&row).into_iter().filter(|t| !signins::is_refusal(t)).collect();
    if tags != signins::tags_of(&row) {
        let change = EntryChange { id: row.id.clone(), label: row.label.clone(), fields: signins::fields_of(&row), tags, parts: Parts::default(), clear: Vec::new() };
        super::update_as(store, change, AGENTMUX, "", None)?;
    }
    record(store, &row.id, &row.label, &sent.change.by, CHANGED, &sent.origin, "done");
    Ok(Some(row.id))
}

/// The change form came back after [`taken`]: the password it replaced is the sign-in's again, and `password`, the one
/// sent, waits for the person as sent, so neither is lost. `false` when the entry has been written since.
pub fn take_back(store: &Store, sent: &Sent, password: &str) -> Result<bool, String> {
    if !versions::undo_rotation(store, &sent.entry, &sent.change, password)? {
        return Ok(false);
    }
    let Some(row) = store.vault_get(&sent.entry).map_err(|e| e.to_string())? else { return Ok(false) };
    record(store, &row.id, &row.label, AGENTMUX, TAKEN_BACK, &sent.origin, "done");
    Ok(true)
}

/// Whether entry `id`'s current password is `password`: for tests and callers that must not hand it out.
#[cfg(test)]
pub(super) fn current_is(store: &Store, id: &str, password: &str) -> bool {
    let Ok(Some(row)) = store.vault_get(id) else { return false };
    seal::key(false).ok().and_then(|k| seal::open(&k, &row.id, &row.sealed).ok()).is_some_and(|p| p.get("password") == Some(password))
}

#[cfg(test)]
#[path = "changes_tests.rs"]
mod tests;
