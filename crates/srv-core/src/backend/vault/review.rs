// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What in the Vault is worth the person's review (the notifications item's Vault notice): entries past their date, logins a site
//! refused, logins with no site, duplicate logins, entries not used for 90 days or never used,
//! what agents changed that the person has not looked at, and proposals waiting. Everything here is read from the entry rows
//! and the record, with no key and no value: an entry is named by its id and label only, which is what its row in the list
//! already shows.

use serde::Serialize;

use super::signins::{self, fields_of, SITE};
use super::tidy::{account_of, same_account};
use super::{agent_changes, expiry, proposals};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

/// How long an entry goes unused before it is listed: 90 days.
pub const UNUSED_MS: i64 = 90 * 24 * 60 * 60 * 1000;
/// How old an entry that was never opened has to be before it is listed: 30 days.
pub const NEVER_USED_AFTER_MS: i64 = 30 * 24 * 60 * 60 * 1000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub id: String,
    pub label: String,
}

/// Entries of one kind of review.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub count: usize,
    pub entries: Vec<Item>,
}

/// Logins that are the same account more than once, in groups of two or more.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Duplicates {
    pub count: usize,
    pub groups: Vec<Vec<Item>>,
}

/// Changes agents made that the person has not seen: the history lines' numbers.
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Seqs {
    pub count: usize,
    pub seqs: Vec<i64>,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize)]
pub struct Review {
    pub expired: Group,
    pub refused: Group,
    pub no_site: Group,
    pub unused: Group,
    pub never_used: Group,
    pub duplicates: Duplicates,
    pub agent_changes: Seqs,
    pub proposals: Group,
}

fn item(row: &VaultRow) -> Item {
    Item { id: row.id.clone(), label: row.label.clone() }
}

fn group(rows: impl Iterator<Item = Item>) -> Group {
    let entries: Vec<Item> = rows.collect();
    Group { count: entries.len(), entries }
}

/// The logins that are one account, grouped; a login that cannot be matched (no site or no user name) is in no group.
fn duplicate_groups(rows: &[VaultRow]) -> Duplicates {
    let accounts: Vec<(&VaultRow, _)> = rows.iter().filter_map(|r| account_of(r).ok().map(|a| (r, a))).collect();
    let mut taken = vec![false; accounts.len()];
    let mut groups = Vec::new();
    for i in 0..accounts.len() {
        if taken[i] {
            continue;
        }
        let mut same = vec![item(accounts[i].0)];
        for j in i + 1..accounts.len() {
            if !taken[j] && same_account(&accounts[i].1, &accounts[j].1) {
                taken[j] = true;
                same.push(item(accounts[j].0));
            }
        }
        if same.len() > 1 {
            groups.push(same);
        }
    }
    Duplicates { count: groups.len(), groups }
}

/// The review of the Vault at `today` and `now` (ms).
pub fn review(store: &Store, today: chrono::NaiveDate, now: i64) -> Result<Review, String> {
    let rows = store.vault_list().map_err(|e| e.to_string())?;
    let logins = || rows.iter().filter(|r| r.kind == "login");
    let waiting = proposals::list(store)?;
    let mut proposed: Vec<String> = Vec::new();
    for p in &waiting {
        if !proposed.contains(&p.entry_id) {
            proposed.push(p.entry_id.clone());
        }
    }
    let changes = agent_changes::list(store, None, false)?;
    let seqs: Vec<i64> = changes.iter().filter(|c| c.kind != "proposal").map(|c| c.seq).collect();
    Ok(Review {
        expired: group(rows.iter().filter(|r| expiry::expired(r, today)).map(item)),
        refused: group(logins().filter(|r| signins::tags_of(r).iter().any(|t| t == signins::REFUSED)).map(item)),
        no_site: group(logins().filter(|r| fields_of(r).get(SITE).map(|s| s.trim().is_empty()).unwrap_or(true)).map(item)),
        unused: group(rows.iter().filter(|r| r.last_used_at > 0 && now - r.last_used_at > UNUSED_MS).map(item)),
        never_used: group(rows.iter().filter(|r| r.last_used_at == 0 && now - r.created_at > NEVER_USED_AFTER_MS).map(item)),
        duplicates: duplicate_groups(&rows),
        agent_changes: Seqs { count: seqs.len(), seqs },
        proposals: group(proposed.iter().filter_map(|id| rows.iter().find(|r| &r.id == id)).map(item)),
    })
}
