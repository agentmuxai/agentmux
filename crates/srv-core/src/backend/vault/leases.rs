// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Leases (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §3 and §5): the person lets one agent sign in with one
//! login, on the listed sites, without being asked each time, until a time and at most so many times a day. The agent
//! never holds the password: the browser types it, as for any sign-in; a lease only takes away the question.
//!
//! - A login tagged `test-account` by the person is a **test** account: an agent that asks is given a lease at once, with
//!   the tag's default limits ([`TEST_HOURS`] hours, [`TEST_CAP`] sign-ins a day, the login's own sites).
//! - A login tagged `master` is never leased.
//! - Any other login is a real account: its lease needs the person's yes (the card of `lease_card`, which starts at the
//!   defaults [`REAL_HOURS`] and [`REAL_CAP`] and lets the person shorten them), which an agent cannot give itself.
//!
//! A lease can be held by an agent of the entry's Vault only (the entry's Vault must be open to it), for a `login`, and
//! only on the origins the login is saved for (its `site` and `also_sites`): leasing a login for a site it was not made
//! for is the person's edit of the login first. Personal-section entries (IDs) and cards are never leased; the entry may
//! sit in the Vault named Personal, which is where the fleet's test account lives.
//!
//! Storage is `storage::vault_leases`, apart from the grants table: grants follow a shared Vault to the person's other
//! machines, and a lease is for this machine and a time.

use std::collections::BTreeMap;

use agentmux_common::time::now_ms;
use serde::Serialize;

use super::{agent_set, history, inspect, lease_card, signins, Line};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;
use crate::backend::storage::vault_leases::LeaseRow;

/// The tag the person puts on a login that is a throwaway or dedicated test account.
pub const TEST_TAG: &str = "test-account";
/// The flag that keeps a login from ever being leased.
pub const MASTER_TAG: &str = "master";

/// The `tier` of a lease on a test account.
pub const TIER_TEST: &str = "test";
/// The `tier` of a lease on a real account.
pub const TIER_LEASED: &str = "leased";

/// A test account's lease: hours, and sign-ins a day.
pub const TEST_HOURS: i64 = 24;
pub const TEST_CAP: i64 = 50;
/// A real account's lease, unless the person sets other limits: hours, and sign-ins a day.
pub const REAL_HOURS: i64 = 8;
pub const REAL_CAP: i64 = 10;
/// The longest a lease may run, in days, and the most sign-ins a day the person can give one.
pub const MAX_DAYS: i64 = 7;
pub const MAX_CAP: i64 = 200;

const HOUR_MS: i64 = 60 * 60 * 1000;
/// Milliseconds in a day: the unit `use_day` counts.
pub const DAY_MS: i64 = 24 * HOUR_MS;

/// The history actions of a lease.
pub const STARTED: &str = "started a lease";
pub const WIDENED: &str = "widened a lease";
pub const ENDED: &str = "ended a lease";
pub const USED: &str = "signed in under a lease";
pub const REFUSED: &str = "refused a lease";
pub const ASKED: &str = "asked for a lease";
pub const ALLOWED: &str = "allowed a lease";
pub const DECLINED: &str = "declined a lease";

/// What an agent is told when the login is a real account: the person decides on a card in the Vault pane.
pub const PENDING_TEXT: &str = "this account is not tagged test-account, so a lease on it is the person's to switch on: a card in the Vault pane asks them for the agent, the sites and a time. Ask again later, or sign in, which asks them as before";

/// Why a lease was not given.
#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The login is a real account: only the person's yes gives a lease on it, and the request (its id) waits on their card
    /// in the Vault pane.
    Pending(String),
    /// Nothing can lease it (the reason is for the agent).
    No(String),
}

impl Refusal {
    /// The line for the agent.
    pub fn text(&self) -> String {
        match self {
            Refusal::Pending(_) => PENDING_TEXT.to_string(),
            Refusal::No(why) => why.clone(),
        }
    }
}

fn no<T>(why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::No(why.into()))
}

/// An entry's tags.
pub(super) fn tags_of(row: &VaultRow) -> Vec<String> {
    serde_json::from_str(&row.tags).unwrap_or_default()
}

pub(super) fn has_tag(tags: &[String], tag: &str) -> bool {
    tags.iter().any(|t| t.trim().eq_ignore_ascii_case(tag))
}

/// The tier a lease on `row` has: a test account's, or a real account's (which needs the person). `Err` for a login that
/// can't be leased at all.
pub fn tier_of(row: &VaultRow) -> Result<&'static str, Refusal> {
    if row.kind != "login" {
        return no("only a login can be leased: a lease is for signing in");
    }
    let tags = tags_of(row);
    if has_tag(&tags, MASTER_TAG) {
        return no("this login is flagged master: it is never leased, and every sign-in with it is the person's step");
    }
    Ok(if has_tag(&tags, TEST_TAG) { TIER_TEST } else { TIER_LEASED })
}

/// The origins a lease on `row` may name: the login's own site and the origins it also lists, each as an exact origin.
pub fn own_origins(row: &VaultRow) -> Vec<String> {
    let fields: BTreeMap<String, String> = signins::fields_of(row);
    let mut out: Vec<String> = Vec::new();
    // A site may be a login page's address (`https://example.com/login`): the lease is for its origin.
    let site = fields.get(signins::SITE).and_then(|s| agentmux_common::allowed_origins::target_origin(s));
    for origin in site.into_iter().chain(signins::also_of(&fields)) {
        if !out.contains(&origin) {
            out.push(origin);
        }
    }
    out
}

/// The sites a lease on `row` covers: those `asked` (each must be one of the login's own origins), or all of them when the
/// agent names none.
pub fn sites_for(row: &VaultRow, asked: &[String]) -> Result<Vec<String>, Refusal> {
    let own = own_origins(row);
    if own.is_empty() {
        return no("this login has no site, so there is nothing to lease it for: the person sets its site first");
    }
    if asked.is_empty() {
        return Ok(own);
    }
    let mut out: Vec<String> = Vec::new();
    for site in asked {
        let Some(origin) = own.iter().find(|o| signins::same_site(o, site)) else {
            return no(format!("{site} is not a site this login is saved for ({}): a lease covers the login's own sites, and the person adds more to the login first", own.join(", ")));
        };
        if !out.contains(origin) {
            out.push(origin.clone());
        }
    }
    Ok(out)
}

/// A lease as it was given.
#[derive(Debug, PartialEq, Eq)]
pub struct Issued {
    pub lease: LeaseRow,
    /// True when the agent already held a lease that covers what it asked: nothing new was made.
    pub already: bool,
}

/// The sites of a stored lease.
pub fn sites_of(lease: &LeaseRow) -> Vec<String> {
    serde_json::from_str(&lease.sites).unwrap_or_default()
}

/// Whether a lease on `site` is held: one of its sites is the same origin.
pub(super) fn covers(lease: &LeaseRow, site: &str) -> bool {
    sites_of(lease).iter().any(|s| signins::same_site(s, site))
}

/// An agent's request for a lease on entry `id`. For a test account the lease is made now; for a real account the request
/// waits for the person's card ([`Refusal::Pending`]), unless the agent holds a lease that covers it already. `uid` is the
/// agent's permanent uid, proven by the caller.
pub fn ask(store: &Store, id: &str, agent: &str, uid: &str, asked_sites: &[String], reason: Option<&str>) -> Result<Issued, Refusal> {
    let reason = history::require_reason(reason).map_err(Refusal::No)?;
    if uid.is_empty() || uid.contains('|') {
        return no("this agent has no permanent identity a lease could name");
    }
    let row = inspect::entry_for(store, id, Some(agent)).map_err(Refusal::No)?;
    if agent_set::is_unseen(store, &row.id) {
        let why = "an agent set this login's value or site and the person has not looked at it yet, so no lease is given on it: the person sees it in the Vault pane first";
        note(store, &row, agent, REFUSED, &asked_sites.join(", "), "refused", &reason, None);
        return no(why);
    }
    let found = tier_of(&row).and_then(|tier| sites_for(&row, asked_sites).map(|sites| (tier, sites)));
    let (tier, sites) = match found {
        Ok(found) => found,
        Err(refusal) => {
            note(store, &row, agent, REFUSED, &asked_sites.join(", "), "refused", &reason, None);
            return Err(refusal);
        }
    };
    if tier == TIER_LEASED {
        return lease_card::ask_person(store, &row, (uid, agent), sites, &reason, now_ms());
    }
    issue(store, &row, TIER_TEST, (uid, agent), sites, &reason, (TEST_HOURS, TEST_CAP), now_ms())
}

/// The lease agent `uid` (called `agent`) holds on `row`: one per agent and login. Asking again for more sites widens it and
/// keeps its expiry, its cap and today's count, so asking for another site never makes a fresh allowance; a lease of the
/// other tier (the login's tag changed) is ended and replaced.
#[allow(clippy::too_many_arguments)]
pub fn issue(store: &Store, row: &VaultRow, tier: &str, (uid, agent): (&str, &str), sites: Vec<String>, reason: &str, (hours, cap): (i64, i64), now: i64) -> Result<Issued, Refusal> {
    let failed = |e: crate::backend::storage::StoreError| Refusal::No(e.to_string());
    // A second look when another ask made the lease first: the unique index stops a second live one.
    for _ in 0..2 {
        if let Some(held) = store.vault_leases_of(&row.id, uid, now).map_err(failed)?.into_iter().next() {
            if held.tier == tier {
                return widen(store, row, agent, held, &sites, reason);
            }
            store.vault_lease_end(&held.id, now, "replaced").map_err(failed)?;
        }
        let lease = new_lease(row, tier, (uid, agent), &sites, reason, (hours, cap), now);
        match store.vault_lease_add(&lease) {
            Ok(true) => {
                note(store, row, agent, STARTED, &sites.join(", "), &format!("done, {} hours, {} a day", (lease.expires_at - lease.granted_at) / HOUR_MS, lease.cap_per_day), reason, Some(&lease.id));
                return Ok(Issued { lease, already: false });
            }
            Ok(false) => return no("the login changed while the lease was being made: ask again"),
            Err(e) if e.to_string().contains("UNIQUE") => continue,
            Err(e) => return no(e.to_string()),
        }
    }
    no("the lease could not be made: ask again")
}

fn new_lease(row: &VaultRow, tier: &str, (uid, agent): (&str, &str), sites: &[String], reason: &str, (hours, cap): (i64, i64), now: i64) -> LeaseRow {
    LeaseRow {
        id: format!("lease-{}", uuid::Uuid::new_v4()),
        entry_id: row.id.clone(),
        entry_created_at: row.created_at,
        agent_uid: uid.to_string(),
        agent: agent.to_string(),
        sites: serde_json::to_string(sites).unwrap_or_else(|_| "[]".into()),
        tier: tier.to_string(),
        reason: reason.to_string(),
        granted_at: now,
        expires_at: now + hours.clamp(1, MAX_DAYS * 24) * HOUR_MS,
        cap_per_day: cap.max(1),
        use_day: 0,
        use_count: 0,
        ended_at: 0,
        ended_by: String::new(),
    }
}

/// The agent's lease with `sites` added to it: nothing changes when it covers them already.
fn widen(store: &Store, row: &VaultRow, agent: &str, mut held: LeaseRow, sites: &[String], reason: &str) -> Result<Issued, Refusal> {
    // The sites are set only over the sites that were read: another ask that widened the lease first is read again and
    // added to, never written over.
    for _ in 0..4 {
        let mut all = sites_of(&held);
        let before = all.len();
        for s in sites {
            if !all.iter().any(|a| signins::same_site(a, s)) {
                all.push(s.clone());
            }
        }
        if all.len() == before {
            return Ok(Issued { lease: held, already: true });
        }
        let json = serde_json::to_string(&all).unwrap_or_else(|_| "[]".into());
        if store.vault_lease_set_sites(&held.id, &held.sites, &json).map_err(|e| Refusal::No(e.to_string()))? {
            let lease = LeaseRow { sites: json, ..held };
            note(store, row, agent, WIDENED, &all.join(", "), "done", reason, Some(&lease.id));
            return Ok(Issued { lease, already: false });
        }
        held = match store.vault_lease_get(&held.id).map_err(|e| Refusal::No(e.to_string()))? {
            Some(l) if l.ended_at == 0 => l,
            _ => return no("the lease ended while it was being widened: ask again"),
        };
    }
    no("the lease kept changing while it was being widened: ask again")
}

/// What a sign-in found when it looked for a lease.
#[derive(Debug, PartialEq, Eq)]
pub enum Use {
    /// No lease of this agent covers the entry on this site now: ask the person as before.
    None,
    /// A lease covers it, and the sign-in is counted against it (its id).
    Counted(String),
    /// A lease covers it, but today's sign-ins are used up (its id): ask the person.
    Capped(String),
}

/// The leases of agent `uid` on `entry_id` that cover `origin` at `now`. The tags are read again at each use: a test
/// account's lease stops when the person takes the tag off, and no lease survives a master flag. A login whose value or
/// site an agent set and the person has not seen never goes ahead on silence, a lease included. Any failure to read the
/// store is "no lease": the person is asked.
fn covering(store: &Store, entry_id: &str, uid: &str, origin: &str, now: i64) -> Vec<LeaseRow> {
    if uid.is_empty() || agent_set::is_unseen(store, entry_id) {
        return Vec::new();
    }
    let Ok(held) = store.vault_leases_of(entry_id, uid, now) else { return Vec::new() };
    let Ok(Some(row)) = store.vault_get(entry_id) else { return Vec::new() };
    let Ok(tier) = tier_of(&row) else { return Vec::new() };
    held.into_iter().filter(|l| covers(l, origin) && tier_holds(l, tier)).collect()
}

/// A test account's lease holds only while the login is still tagged a test account (its `tier` now).
fn tier_holds(lease: &LeaseRow, tier_now: &str) -> bool {
    lease.tier != TIER_TEST || tier_now == TIER_TEST
}

/// Looks for a lease of agent `uid` on entry `entry_id` for `origin` at `now`, and counts one sign-in against it.
pub fn use_one(store: &Store, entry_id: &str, uid: &str, origin: &str, now: i64) -> Use {
    let mut capped = None;
    for lease in covering(store, entry_id, uid, origin, now) {
        if store.vault_lease_use(&lease.id, now / DAY_MS, now).unwrap_or(false) {
            return Use::Counted(lease.id);
        }
        capped = Some(lease.id);
    }
    capped.map_or(Use::None, Use::Capped)
}

/// Whether a lease of the agent covers the entry on `origin` now, counting nothing: a one-time code typed in the middle of
/// a sign-in is part of that sign-in, which was counted when it began.
pub fn holds(store: &Store, entry_id: &str, uid: &str, origin: &str, now: i64) -> Option<String> {
    covering(store, entry_id, uid, origin, now).into_iter().next().map(|l| l.id)
}

/// A lease as the Vault pane lists it: who may sign in with which login, where, until when and how much of today is used.
/// Never a user name, a password or a code.
#[derive(Debug, Serialize)]
pub struct Listed {
    pub id: String,
    pub entry: String,
    pub label: String,
    pub agent: String,
    /// A test account's lease (given at once), not a real account's.
    pub test: bool,
    pub sites: Vec<String>,
    pub granted_at: i64,
    pub expires_at: i64,
    pub cap_per_day: i64,
    pub used_today: i64,
    /// The count of `used_today` is for the day that ends then; after it, none is used.
    pub used_until: i64,
}

/// The leases that hold at `now`, oldest first, and that a sign-in would still go ahead under: a test account's lease
/// stops being listed when the person takes the tag off, and none is listed for a master login or one whose value or site an
/// agent set and the person has not seen.
pub fn listed(store: &Store, now: i64) -> Vec<Listed> {
    let Ok(live) = store.vault_leases_live(now) else { return Vec::new() };
    live.into_iter()
        .filter_map(|l| {
            let row = store.vault_get(&l.entry_id).ok().flatten()?;
            let tier = tier_of(&row).ok()?;
            if !tier_holds(&l, tier) || agent_set::is_unseen(store, &l.entry_id) {
                return None;
            }
            let label = row.label;
            Some(Listed {
                sites: sites_of(&l),
                used_today: if l.use_day == now / DAY_MS { l.use_count } else { 0 },
                used_until: (l.use_day + 1) * DAY_MS,
                test: l.tier == TIER_TEST,
                id: l.id,
                entry: l.entry_id,
                label,
                agent: l.agent,
                granted_at: l.granted_at,
                expires_at: l.expires_at,
                cap_per_day: l.cap_per_day,
            })
        })
        .collect()
}

/// Ends lease `id` now, by `by` (the person, or `srv` when it runs out of its own): the lease as it was, or `None` when it
/// had ended already.
pub fn end(store: &Store, id: &str, by: &str) -> Result<Option<LeaseRow>, String> {
    let Some(lease) = store.vault_lease_get(id).map_err(|e| e.to_string())? else { return Ok(None) };
    if !store.vault_lease_end(id, now_ms(), by).map_err(|e| e.to_string())? {
        return Ok(None);
    }
    if let Ok(Some(row)) = store.vault_get(&lease.entry_id) {
        note(store, &row, by, ENDED, &sites_of(&lease).join(", "), &format!("done, {}'s lease", lease.agent), "", Some(&lease.id));
    }
    Ok(Some(lease))
}

/// A line of the entry's history about a lease, with the lease's id as its reference.
#[allow(clippy::too_many_arguments)]
pub fn note(store: &Store, row: &VaultRow, actor: &str, action: &str, target: &str, outcome: &str, reason: &str, lease: Option<&str>) {
    let refs: Vec<String> = lease.map(|id| vec![id.to_string()]).unwrap_or_default();
    let line = Line { entry_id: &row.id, label: &row.label, actor, action, target, outcome, reason };
    if refs.is_empty() {
        super::record_line(store, line);
        return;
    }
    super::record_row(
        store,
        crate::backend::storage::vault::VaultActivityRow {
            entry_id: line.entry_id.into(),
            entry_label: line.label.into(),
            actor: line.actor.into(),
            action: line.action.into(),
            target: line.target.into(),
            outcome: line.outcome.into(),
            reason: line.reason.into(),
            refs: history::refs_text(&refs),
            ..Default::default()
        },
    );
}

#[cfg(test)]
#[path = "leases_tests.rs"]
mod tests;
