// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person's card for a real account's lease (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §5.1): the agent's
//! request waits in [`lease_asks`]; the person allows it, with limits they may shorten, or declines it. Only these two
//! functions turn a request into a lease on a real account, and both are the person's: no agent path reaches them.

use super::lease_asks::{self, Asked};
use super::leases::{covers, issue, note, sites_of, tier_of, Issued, Refusal, ALLOWED, ASKED, DAY_MS, DECLINED, MAX_CAP, MAX_DAYS, REAL_CAP, REAL_HOURS, REFUSED, TIER_LEASED};
use super::{agent_set, signins, PERSON};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

const HOUR_MS: i64 = DAY_MS / 24;

/// The agent's request for a lease on real account `row`: nothing new when it holds one that covers `sites`, else it waits for
/// the person's card ([`Refusal::Pending`]).
pub fn ask_person(store: &Store, row: &VaultRow, (uid, agent): (&str, &str), sites: Vec<String>, reason: &str, now: i64) -> Result<Issued, Refusal> {
    let held = store.vault_leases_of(&row.id, uid, now).map_err(|e| Refusal::No(e.to_string()))?;
    if let Some(lease) = held.into_iter().find(|l| l.tier == TIER_LEASED && sites.iter().all(|s| covers(l, s))) {
        return Ok(Issued { lease, already: true });
    }
    let ask = Asked {
        id: String::new(),
        entry: row.id.clone(),
        label: row.label.clone(),
        agent: agent.to_string(),
        uid: uid.to_string(),
        sites: sites.clone(),
        reason: reason.to_string(),
        asked_at: now,
        entry_updated_at: row.updated_at,
        hours: REAL_HOURS,
        cap: REAL_CAP,
    };
    let (id, again) = lease_asks::add(ask);
    if !again {
        note(store, row, agent, ASKED, &sites.join(", "), "waiting for the person", reason, None);
    }
    Err(Refusal::Pending(id))
}

/// The person's yes to request `id`, with the limits they chose (shorter than the card's defaults, or longer up to the
/// caps). The login is read again: one that changed since the agent asked, was flagged master, or whose value an agent set
/// and the person has not seen is not leased on this yes.
pub fn allow(store: &Store, id: &str, (hours, cap): (i64, i64), now: i64) -> Result<Issued, String> {
    let ask = lease_asks::take(id, now).ok_or("that request has lapsed or was answered already: the agent asks again")?;
    let row = store.vault_get(&ask.entry).map_err(|e| e.to_string())?.ok_or("that login is gone")?;
    let refuse = |why: &str| {
        note(store, &row, PERSON, REFUSED, &ask.sites.join(", "), "refused", why, None);
        Err(why.to_string())
    };
    if agent_set::is_unseen(store, &row.id) {
        return refuse("an agent set this login's value or site and you have not looked at it yet");
    }
    if row.updated_at != ask.entry_updated_at {
        return refuse("the login changed since the agent asked: it asks again");
    }
    match tier_of(&row) {
        Ok(tier) if tier == TIER_LEASED => {}
        Ok(_) => return refuse("the login is now tagged test-account: the agent asks again and is given its lease at once"),
        Err(refusal) => return refuse(&refusal.text()),
    }
    let limits = (hours.clamp(1, MAX_DAYS * 24), cap.clamp(1, MAX_CAP));
    // The agent already holds a lease on this login and asked for more sites: the person's yes, with the limits they chose now,
    // replaces it (the sites it had and the new ones), so a wider ask never inherits the older, possibly broader, limits.
    let mut sites = ask.sites.clone();
    let failed = |e: crate::backend::storage::StoreError| e.to_string();
    if let Some(held) = store.vault_leases_of(&row.id, &ask.uid, now).map_err(failed)?.into_iter().find(|l| l.tier == TIER_LEASED) {
        for site in sites_of(&held) {
            if !sites.iter().any(|s| signins::same_site(s, &site)) {
                sites.push(site);
            }
        }
        store.vault_lease_end(&held.id, now, "replaced").map_err(failed)?;
    }
    let issued = issue(store, &row, TIER_LEASED, (&ask.uid, &ask.agent), sites, &ask.reason, limits, now).map_err(|r| r.text())?;
    let lease = &issued.lease;
    let outcome = format!("done, {} hours, {} a day, for {}", (lease.expires_at - lease.granted_at) / HOUR_MS, lease.cap_per_day, ask.agent);
    note(store, &row, PERSON, ALLOWED, &sites_of(lease).join(", "), &outcome, "", Some(&lease.id));
    Ok(issued)
}

/// The person's no to request `id`; false when it had lapsed or been answered.
pub fn decline(store: &Store, id: &str, now: i64) -> Result<bool, String> {
    let Some(ask) = lease_asks::take(id, now) else { return Ok(false) };
    if let Some(row) = store.vault_get(&ask.entry).map_err(|e| e.to_string())? {
        note(store, &row, PERSON, DECLINED, &ask.sites.join(", "), &format!("done, for {}", ask.agent), "", None);
    }
    Ok(true)
}

/// The cards waiting for the person at `now`.
pub fn waiting(now: i64) -> Vec<Asked> {
    lease_asks::waiting(now)
}

#[cfg(test)]
#[path = "lease_card_tests.rs"]
mod tests;
