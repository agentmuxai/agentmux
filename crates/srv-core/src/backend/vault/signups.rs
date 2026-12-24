// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sign-ins made on a sign-up form (spec SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md
//! §6.2): the password srv generates for a new-password field is a `login`
//! entry of its own before the page sees it, tagged [`UNCONFIRMED`] until the
//! form is sent with it. It never joins another entry, even one for the same
//! user name: a sign-up the site refuses must not replace a password that works.

use std::collections::BTreeMap;

use super::setting_key::AGENTMUX;
use super::signins::{self, Space};
use super::{insert_in, record, seal, EntryChange, NewEntry, Parts, PERSON};
use crate::backend::storage::store::Store;

/// On a sign-in made on a sign-up form that hasn't been sent with it yet.
pub const UNCONFIRMED: &str = "unconfirmed: made on sign-up, not yet sent";
/// The same once a form was sent with it: nothing said the site took it, and it may well have. The person's own lists
/// offer it, marked; nothing fills it on its own and no agent is given it.
pub const SENT: &str = "unconfirmed: sent on sign-up, not confirmed";

/// Whether `tags` mark a password made on a sign-up that no site is known to have taken.
pub fn unconfirmed(tags: &[String]) -> bool {
    tags.iter().any(|t| t == UNCONFIRMED || t == SENT)
}

/// Whether `tags` mark one that was sent: [`SENT`].
pub(super) fn sent_unconfirmed(tags: &[String]) -> bool {
    tags.iter().any(|t| t == SENT)
}

/// A form was sent with `password`, made for entry `id` and not confirmed, as `username`: the entry is marked sent and
/// records the name. False for any other password, or an entry confirmed or gone.
pub fn mark_sent(store: &Store, id: &str, username: &str, password: &str) -> Result<bool, String> {
    let Some(row) = store.vault_get(id).map_err(|e| e.to_string())? else { return Ok(false) };
    let mut tags = signins::tags_of(&row);
    if row.kind != "login" || !unconfirmed(&tags) || seal::open(&seal::key(false)?, &row.id, &row.sealed)?.get("password") != Some(password) {
        return Ok(false);
    }
    tags.retain(|t| t != UNCONFIRMED && t != SENT);
    tags.push(SENT.to_string());
    let mut fields = signins::fields_of(&row);
    if !username.is_empty() {
        fields.insert(signins::USERNAME.to_string(), username.to_string());
    }
    super::update_as(store, EntryChange { id: row.id.clone(), label: row.label.clone(), fields, tags, parts: Parts::default(), clear: Vec::new() }, AGENTMUX, "", None)?;
    Ok(true)
}

/// The sent, unconfirmed entry of `s` that holds exactly `username` and `password`: what a sign-in with them confirms.
pub fn sent_as(store: &Store, s: &Space, username: &str, password: &str) -> Result<Option<String>, String> {
    for row in signins::held(store, s)? {
        let named = signins::fields_of(&row).get(signins::USERNAME).map(String::as_str).unwrap_or("") == username;
        if named && sent_unconfirmed(&signins::tags_of(&row)) && seal::open(&seal::key(false)?, &row.id, &row.sealed)?.get("password") == Some(password) {
            return Ok(Some(row.id));
        }
    }
    Ok(None)
}

/// On a password an agent made in an Incognito tab, which keeps no sign-ins: it
/// is kept in Personal, since the account it opened is real (spec §9.2).
pub const FROM_INCOGNITO: &str = "made in an Incognito tab";

/// Keeps `password`, made for a sign-up on `s`, as a new entry with the user
/// name typed so far. Returns its id and label.
pub fn create(store: &Store, s: &Space, username: &str, password: &str) -> Result<(String, String), String> {
    create_tagged(store, s, username, password, None)
}

/// [`create`], with one more tag.
pub fn create_tagged(store: &Store, s: &Space, username: &str, password: &str, extra: Option<&str>) -> Result<(String, String), String> {
    create_by(store, s, username, password, extra, PERSON)
}

/// [`create_tagged`], recorded as `by`: whoever had the Vault make the password.
pub fn create_by(store: &Store, s: &Space, username: &str, password: &str, extra: Option<&str>, by: &str) -> Result<(String, String), String> {
    let mut fields = BTreeMap::from([(signins::SITE.to_string(), s.origin.clone()), (signins::PROFILE.to_string(), s.profile.clone())]);
    if !username.is_empty() {
        fields.insert(signins::USERNAME.to_string(), username.to_string());
    }
    let mut parts = Parts::default();
    parts.0.insert("password".to_string(), password.to_string());
    let label = signins::label_for(s);
    let entry = NewEntry { kind: "login".into(), label: label.clone(), fields, tags: std::iter::once(UNCONFIRMED).chain(extra).map(str::to_string).collect(), parts };
    let id = insert_in(store, entry, by, "made", "on a sign-up form", &signins::vault_for(store, &s.profile)?)?;
    Ok((id, label))
}

/// The site refused the password made for entry `id` and the person asked for
/// another: the new one replaces it, the refused one kept as a previous
/// version. Only while the entry is still unconfirmed; `None` otherwise, and
/// the caller makes a new entry.
pub fn replace(store: &Store, id: &str, password: &str) -> Result<Option<String>, String> {
    replace_by(store, id, password, PERSON)
}

/// [`replace`], recorded as `by`: whoever asked for the new password.
pub fn replace_by(store: &Store, id: &str, password: &str, by: &str) -> Result<Option<String>, String> {
    let Some(row) = store.vault_get(id).map_err(|e| e.to_string())? else { return Ok(None) };
    let mut tags = signins::tags_of(&row);
    if !unconfirmed(&tags) {
        return Ok(None);
    }
    // The new password has not been sent.
    tags.retain(|t| t != SENT && t != UNCONFIRMED);
    tags.insert(0, UNCONFIRMED.to_string());
    let mut parts = Parts::default();
    parts.0.insert("password".to_string(), password.to_string());
    super::update_as(store, EntryChange { id: row.id.clone(), label: row.label.clone(), fields: signins::fields_of(&row), tags, parts, clear: Vec::new() }, by, "", None)?;
    Ok(Some(row.label))
}

/// A sign-up form was sent with `password` as `username`: if that is the
/// password made for entry `id`, which is still unconfirmed, the entry records
/// the user name sent and loses its tag. False for any other password (the
/// person typed their own), or an entry already confirmed or gone.
pub fn confirm(store: &Store, id: &str, username: &str, password: &str) -> Result<bool, String> {
    confirm_by(store, id, username, password, PERSON)
}

/// [`confirm`], recorded as `by`: the person who said to keep it, or AgentMux when it saw for itself.
pub fn confirm_by(store: &Store, id: &str, username: &str, password: &str, by: &str) -> Result<bool, String> {
    let Some(row) = store.vault_get(id).map_err(|e| e.to_string())? else { return Ok(false) };
    let mut tags = signins::tags_of(&row);
    if row.kind != "login" || !unconfirmed(&tags) {
        return Ok(false);
    }
    let parts = seal::open(&seal::key(false)?, &row.id, &row.sealed)?;
    if parts.get("password") != Some(password) {
        return Ok(false);
    }
    tags.retain(|t| t != UNCONFIRMED && t != SENT);
    let mut fields = signins::fields_of(&row);
    let site = fields.get(signins::SITE).cloned().unwrap_or_default();
    if !username.is_empty() {
        fields.insert(signins::USERNAME.to_string(), username.to_string());
    }
    super::update_as(store, EntryChange { id: row.id.clone(), label: row.label.clone(), fields, tags, parts: Parts::default(), clear: Vec::new() }, by, "", None)?;
    record(store, &row.id, &row.label, by, "sent on sign-up", &site, "done");
    Ok(true)
}

/// The form came back after [`confirm`], a sign-up's or a sign-in's: entry `id` is sent and unconfirmed again, so that another password
/// asked for replaces this one. False when the entry no longer holds `password`, or is unconfirmed already.
pub fn unconfirm(store: &Store, id: &str, password: &str) -> Result<bool, String> {
    let Some(row) = store.vault_get(id).map_err(|e| e.to_string())? else { return Ok(false) };
    let mut tags = signins::tags_of(&row);
    if row.kind != "login" || unconfirmed(&tags) {
        return Ok(false);
    }
    if seal::open(&seal::key(false)?, &row.id, &row.sealed)?.get("password") != Some(password) {
        return Ok(false);
    }
    tags.push(SENT.to_string());
    let fields = signins::fields_of(&row);
    let site = fields.get(signins::SITE).cloned().unwrap_or_default();
    super::update_as(store, EntryChange { id: row.id.clone(), label: row.label.clone(), fields, tags, parts: Parts::default(), clear: Vec::new() }, AGENTMUX, "", None)?;
    record(store, &row.id, &row.label, AGENTMUX, "sign-up not taken", &site, "done");
    Ok(true)
}

/// The unconfirmed entry made for `s` with exactly `password`, if there is one.
/// Found in the Vault, not in memory, so a form sent after an srv restart, or
/// long after the password was made, is still known. Changes nothing.
pub fn made_with(store: &Store, s: &Space, password: &str) -> Result<Option<String>, String> {
    let key = seal::key(false)?;
    for row in store.vault_list().map_err(|e| e.to_string())? {
        let fields = signins::fields_of(&row);
        let get = |k: &str| fields.get(k).map(String::as_str).unwrap_or("");
        if row.kind != "login" || get(signins::PROFILE) != s.profile || !signins::same_site(get(signins::SITE), &s.origin) || !unconfirmed(&signins::tags_of(&row)) {
            continue;
        }
        if seal::open(&key, &row.id, &row.sealed)?.get("password") == Some(password) {
            return Ok(Some(row.id));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "signups_tests.rs"]
mod tests;
