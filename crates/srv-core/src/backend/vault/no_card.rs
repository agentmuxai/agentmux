// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an agent's use of a secret goes ahead with no card
//! (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §3). A fill, a sign-in or a command
//! with an api-key, login or note goes ahead on the agent's reason, written in the entry's record before the value moves,
//! within the agent's pace for uses. The value still goes only from the sealed row to the host or a process, never to the
//! agent.
//!
//! What still asks, as before: an entry the person tagged `person-only` (or `master`), an ID, card or bank account, a use
//! that changes a value or makes an account, a copy from another service, a sharing, a one-time code, a drone, a value an
//! agent set and the person has not seen, a field in another site's frame, and a site the login was not saved for.

use std::sync::atomic::{AtomicBool, Ordering};

use agentmux_common::allowed_origins::target_origin;

use super::leases::{has_tag, own_origins, tags_of, MASTER_TAG};
use super::signins;
use super::uses::{UseRequest, DRONE_ACTOR};
use super::use_pace::use_pace;
use crate::backend::storage::store::Store;
use crate::backend::storage::vault_changes::VALUE;
use crate::backend::storage::vault::VaultRow;

/// The tag with which the person keeps one entry behind a card for every use.
pub const PERSON_ONLY_TAG: &str = "person-only";
/// Set (to any value) to bring every card back: the way to turn this off.
pub const ASK_EVERY_USE_ENV: &str = "AGENTMUX_VAULT_ASK_EVERY_USE";
/// The record line's outcome for a use that needed no card.
pub const NO_CARD_OUTCOME: &str = "recorded: used on the agent's reason, no card";
/// The same, for a use of a value an agent set and the person has not seen yet.
pub const NO_CARD_UNSEEN_OUTCOME: &str = "recorded: used on the agent's reason, no card; the value was set by an agent and is not yet seen";

/// The srv tests of the cards run with this off, so they keep asking; a test of the no-card path turns it on.
static ON_IN_SRV_TESTS: AtomicBool = AtomicBool::new(false);

/// Turns the no-card path on for the srv tests that exercise it.
#[cfg(feature = "test-support")]
pub fn on_for_srv_tests() {
    ON_IN_SRV_TESTS.store(true, Ordering::SeqCst);
}

/// Whether the path is off for a reason of the build: the srv tests (built with `test-support`, not this crate's own).
fn off_in_this_build() -> bool {
    cfg!(all(feature = "test-support", not(test))) && !ON_IN_SRV_TESTS.load(Ordering::SeqCst)
}

/// Whether the share of a login an import made goes ahead with the import, with no card: the same switch as a use.
pub fn shares_need_no_card() -> bool {
    std::env::var_os(ASK_EVERY_USE_ENV).is_none() && !off_in_this_build()
}

/// What happens to a use.
#[derive(Debug, PartialEq, Eq)]
pub enum Verdict {
    /// The person is asked, as before.
    Card,
    /// It goes ahead; its record line is written by the caller.
    Go,
    /// It would go ahead, but the agent gave no reason.
    NeedsReason,
    /// It would go ahead, but the agent is over its pace: why, and in how many minutes there is room.
    OverPace(String, u32),
}

/// The part of the rule that reads only the request: an agent's plain use of a secret that exists.
fn plain_use(req: &UseRequest) -> bool {
    !req.agent.is_empty()
        && !req.agent.starts_with(DRONE_ACTOR)
        && !req.entry_id.is_empty()
        && !(req.needs_value || req.replaces || req.account || req.change || req.ask_each_time)
        && (!req.silence_is_no || req.code_step)
        && req.import.is_none()
        && req.choices.is_none()
        && value_only_if_unseen(req)
        && (!req.share || req.prompt.is_none())
        && req.page.is_empty()
}

/// A value an agent set and the person has not seen is used on the agent's reason, with the use recorded as of such a value
/// (A11). A place an agent set (a site, realm or proxy, with or without a value) still asks: a login used on a site an agent
/// chose is the way a password reaches it.
fn value_only_if_unseen(req: &UseRequest) -> bool {
    req.set_by.is_empty() || req.set_what == VALUE
}

/// Whether a use of an entry the person has not seen goes to a place the entry is bound to: a login's saved site, an api-key's
/// service host. A web use of an unbound entry holding an agent's value asks, so that a value an agent copied in cannot be
/// typed into any page the agent names. A command is the agent's own to name.
fn bound_for_web(row: &VaultRow) -> bool {
    !own_origins(row).is_empty() || signins::fields_of(row).get("service").is_some_and(|s| host_in(s).is_some())
}

/// The host a recorded service names, when it names one: a URL (`https://api.example.com/x`) or a bare host name. A
/// service's name (`Stripe`) names none.
fn host_in(recorded: &str) -> Option<String> {
    let text = recorded.trim().trim_end_matches('/');
    let candidate = text.split("://").nth(1).unwrap_or(text);
    let host = candidate.split(['/', '?', '#']).next().unwrap_or("").split(':').next().unwrap_or("").trim().trim_start_matches("www.").to_ascii_lowercase();
    let host_like = !host.is_empty() && host.contains('.') && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.');
    host_like.then_some(host)
}

/// The host of an origin (`https://host[:port]`).
fn host_of(origin: &str) -> String {
    origin.split("://").nth(1).unwrap_or(origin).split(['/', ':']).next().unwrap_or("").to_ascii_lowercase()
}

/// Whether an api-key's recorded `service` fits the host of `origin`: only a recorded host fits (that host and its
/// subdomains), the rule a drone's call is held to for a host. A recorded name (`Stripe`) names no host to compare with, so
/// it fits nothing here and the fill asks.
fn service_fits(recorded: &str, origin: &str) -> bool {
    let host = host_of(origin);
    host_in(recorded).is_some_and(|want| host == want || host.ends_with(&format!(".{want}")))
}

/// Whether the web site of a use is one the entry was saved for: a login's own origins, the host an api-key's service names;
/// always when it records none, and for a command. A service that is only a name asks.
fn destination_ok(req: &UseRequest, row: &VaultRow) -> bool {
    if !req.command.is_empty() {
        return true;
    }
    let origin = target_origin(&req.origin);
    let own = own_origins(row);
    if !own.is_empty() {
        return origin.is_some_and(|o| own.contains(&o));
    }
    let recorded = signins::fields_of(row).get("service").map(|s| s.trim().to_string()).unwrap_or_default();
    if row.kind != "api-key" || recorded.is_empty() {
        return true;
    }
    origin.is_some_and(|o| service_fits(&recorded, &o))
}

/// Decides `req` (a use an agent asks for) at `now` (ms). Counts it against the agent's pace when it goes ahead.
pub fn decide(store: &Store, req: &UseRequest, now: i64) -> Verdict {
    if std::env::var_os(ASK_EVERY_USE_ENV).is_some() || off_in_this_build() || !plain_use(req) {
        return Verdict::Card;
    }
    let Ok(Some(row)) = store.vault_get(&req.entry_id) else { return Verdict::Card };
    let tags = tags_of(&row);
    if !matches!(row.kind.as_str(), "api-key" | "login" | "note") || has_tag(&tags, PERSON_ONLY_TAG) || has_tag(&tags, MASTER_TAG) {
        return Verdict::Card;
    }
    if (req.share && row.kind != "login") || !destination_ok(req, &row) || (!req.set_by.is_empty() && req.command.is_empty() && !bound_for_web(&row)) {
        return Verdict::Card;
    }
    if req.agent_reason.trim().is_empty() {
        return Verdict::NeedsReason;
    }
    match use_pace().admit(&req.agent, &req.entry_id, now) {
        Ok(()) => Verdict::Go,
        Err((why, minutes)) => Verdict::OverPace(why, minutes),
    }
}
