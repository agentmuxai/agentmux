// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What an agent's request for a new entry finds before anyone is asked
//! (docs/specs/SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §3).
//!
//! A request opens a form for the person only when nothing the agent may use fits. A login fits a request that names its
//! site (and user name, when the request gives one) by the one comparison every matcher of a login uses
//! ([`signins::same_site`]); anything else fits by the words of its label. A login the site refused, or one made on a
//! sign-up and never sent, does not fit: asking for it again is asking for a new password. No value is read, and the user
//! name is masked.

use std::collections::BTreeMap;

use serde::Serialize;

use super::{shares, signins, signups, vaults};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

/// The most matches an answer names.
pub const MAX_MATCHES: usize = 8;

/// Words that say nothing about which entry a label means.
const FILLER: [&str; 8] = ["the", "an", "for", "of", "and", "to", "my", "our"];

/// One entry that fits a request, as the agent may know it: never a value, the user name masked.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Match {
    pub id: String,
    pub label: String,
    pub kind: String,
    /// The Vault's name.
    pub vault: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub site: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub username: Option<String>,
    /// A login the person shared with this agent's own browser profile: `Browser` `signin` can use it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub shared_with_you: bool,
}

fn words(text: &str) -> Vec<String> {
    let mut out: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.chars().count() > 1 && !FILLER.contains(w))
        .map(str::to_string)
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether the login's saved fields fit the request's: its site, then its user name and realm when the request names them.
fn login_fits(have: &BTreeMap<String, String>, asked: &BTreeMap<String, String>) -> bool {
    let site = asked.get(signins::SITE).map(String::as_str).unwrap_or("");
    if !have.get(signins::SITE).is_some_and(|s| signins::same_site(s, site)) {
        return false;
    }
    let same = |key: &str, empty_fits: bool| match asked.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
        None => true,
        Some(want) => match have.get(key).map(|v| v.trim()).filter(|v| !v.is_empty()) {
            Some(got) => got.eq_ignore_ascii_case(want),
            None => empty_fits,
        },
    };
    same(signins::USERNAME, false) && same(signins::REALM, true)
}

/// The entries `agent` may use that fit a request for a `kind` entry labelled `label` with `fields` (as
/// [`super::requests::clean_fields`] left them), best first: shared with the agent's browser profile, then most recently
/// changed. `agent` is `None` for one that did not prove who it is; `uid` is the asking agent's permanent id.
pub fn find(store: &Store, agent: Option<&str>, uid: Option<&str>, kind: &str, label: &str, fields: &Option<BTreeMap<String, String>>) -> Result<Vec<Match>, String> {
    let empty = BTreeMap::new();
    let asked = fields.as_ref().unwrap_or(&empty);
    let by_site = kind == "login" && asked.get(signins::SITE).is_some_and(|s| !s.is_empty());
    let want = words(label);
    if !by_site && want.is_empty() {
        return Ok(Vec::new());
    }
    let vaults = store.vaults().map_err(|e| e.to_string())?;
    let mut open: BTreeMap<String, bool> = BTreeMap::new();
    let mut fit: Vec<(bool, i64, Match)> = Vec::new();
    for row in store.vault_list().map_err(|e| e.to_string())? {
        if row.kind != kind {
            continue;
        }
        // An entry in a Vault that is gone counts as Personal's.
        let usable = match open.get(&row.vault_id) {
            Some(u) => *u,
            None => {
                let u = vaults::entry_row_usable(store, &row.vault_id, agent)?;
                open.insert(row.vault_id.clone(), u);
                u
            }
        };
        if !usable {
            continue;
        }
        let vault = vaults.iter().find(|v| v.id == row.vault_id).map(|v| v.name.as_str()).unwrap_or("Personal");
        push_if_fits(&mut fit, &row, vault, by_site, asked, &want, uid);
    }
    fit.sort_by(|a, b| b.0.cmp(&a.0).then(b.1.cmp(&a.1)));
    Ok(fit.into_iter().take(MAX_MATCHES).map(|(_, _, m)| m).collect())
}

fn push_if_fits(out: &mut Vec<(bool, i64, Match)>, row: &VaultRow, vault: &str, by_site: bool, asked: &BTreeMap<String, String>, want: &[String], uid: Option<&str>) {
    let have = signins::fields_of(row);
    let tags = signins::tags_of(row);
    if tags.iter().any(|t| t == signins::REFUSED || t == signups::UNCONFIRMED) {
        return;
    }
    let fits = if by_site {
        login_fits(&have, asked)
    } else {
        let mut own = words(&row.label);
        own.extend(tags.iter().flat_map(|t| words(t)));
        want.iter().all(|w| own.contains(w))
    };
    if !fits {
        return;
    }
    let shared = uid.is_some_and(|u| shares::names(&have, u));
    out.push((
        shared,
        row.updated_at,
        Match {
            id: row.id.clone(),
            label: row.label.clone(),
            kind: row.kind.clone(),
            vault: vault.to_string(),
            site: have.get(signins::SITE).cloned().filter(|s| row.kind == "login" && !s.is_empty()),
            username: have.get(signins::USERNAME).filter(|u| row.kind == "login" && !u.is_empty()).map(|u| signins::mask(u)),
            shared_with_you: shared,
        },
    ));
}

#[cfg(test)]
mod tests;
