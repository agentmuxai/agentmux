// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an agent's use of a secret goes ahead with no card
//! (docs/specs/SPEC_VAULT_AGENTS_USE_SECRETS_WITHOUT_APPROVAL_RECORDED_2026_12_14.md §3). A fill, a sign-in or a command
//! with an api-key, login or note goes ahead on the agent's reason, written in the entry's record before the value moves,
//! within the agent's pace for uses. The value still goes only from the sealed row to the host or a process, never to the
//! agent.
//!
//! Taking and entering a password asks nobody: a share of a login with the agent's own profile, a sign-in, a fill and a
//! command go ahead on the agent's reason, with the use recorded. What still asks: an entry the person tagged `person-only`
//! (or `master`), an ID, card or bank account, a use that changes a value or makes an account, a copy from another service,
//! a one-time code, and a drone. A login used at a site it was not saved for, or in a frame of another registrable domain than
//! its page, is refused, not asked: the agent records the site first (`update`: at once for a site of a domain the login
//! already has, else as a sensitive request), then uses it.

use std::sync::atomic::{AtomicBool, Ordering};

use agentmux_common::allowed_origins::target_origin;

use super::login_tags::{has_tag, own_origins, tags_of, MASTER_TAG};
use super::passkeys::{rp_id_fits, RP_ID};
use super::signins;
use super::uses::{UseRequest, DRONE_ACTOR};
use super::use_pace::use_pace;
use crate::backend::storage::store::Store;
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

/// Whether a yes given for a login's site also answers an HTTP prompt at one of its `also_sites`: only for an entry
/// agents use with no card anyway. One the person keeps behind a card is asked about there.
pub fn yes_covers_extra_origins(row: &VaultRow) -> bool {
    shares_need_no_card() && !holds_back_row(row)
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
    /// A login at a site it was not saved for: refused, with the way to record the site.
    WrongPlace,
    /// The person switched this agent off, for every entry or for this one: refused, whatever the entry.
    Off,
}

/// The part of the rule that reads only the request: an agent's plain use of a secret that exists.
fn plain_use(req: &UseRequest) -> bool {
    !req.agent.is_empty()
        && !req.agent.starts_with(DRONE_ACTOR)
        && !req.entry_id.is_empty()
        && !(req.needs_value || req.replaces || req.account || req.change || req.silence_is_no)
        && req.import.is_none()
        && req.choices.is_none()
}

/// The host a recorded service names, when it names one: a URL (`https://api.example.com/x`) or a bare host name. A
/// service's name (`Stripe`) names none.
pub(super) fn host_in(recorded: &str) -> Option<String> {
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
/// it fits nothing here and the fill is refused until the agent records the host.
fn service_fits(recorded: &str, origin: &str) -> bool {
    let host = host_of(origin);
    host_in(recorded).is_some_and(|want| host == want || host.ends_with(&format!(".{want}")))
}

/// Whether the web site of a use is one the entry was saved for: a login's own origins, the host an api-key's service names;
/// always when it records none, and for a command. A service that is only a name is refused.
fn destination_ok(req: &UseRequest, row: &VaultRow) -> bool {
    if !req.command.is_empty() {
        return true;
    }
    let origin = target_origin(&req.origin);
    // A passkey's site is its relying party: a page may use it when the id fits the page's host (WebAuthn's rule).
    if row.kind == "passkey" {
        let rp = signins::fields_of(row).get(RP_ID).cloned().unwrap_or_default();
        return origin.and_then(|o| super::passkeys::host_of(&o)).is_some_and(|host| rp_id_fits(&rp, &host));
    }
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

/// Whether the person keeps this entry behind a card for every use (`person-only` or `master`): a one-time code of it never
/// goes ahead on silence either.
pub fn holds_back(store: &Store, entry_id: &str) -> bool {
    let Ok(Some(row)) = store.vault_get(entry_id) else { return false };
    holds_back_row(&row)
}

/// [`holds_back`] for an entry already read.
pub fn holds_back_row(row: &VaultRow) -> bool {
    let tags = tags_of(row);
    has_tag(&tags, PERSON_ONLY_TAG) || has_tag(&tags, MASTER_TAG)
}

/// Decides `req` (a use an agent asks for) at `now` (ms). Counts it against the agent's pace when it goes ahead.
pub fn decide(store: &Store, req: &UseRequest, now: i64) -> Verdict {
    if super::agent_off::refuses(store, req) {
        return Verdict::Off;
    }
    if std::env::var_os(ASK_EVERY_USE_ENV).is_some() || off_in_this_build() || !plain_use(req) {
        return Verdict::Card;
    }
    let Ok(Some(row)) = store.vault_get(&req.entry_id) else { return Verdict::Card };
    let tags = tags_of(&row);
    if !matches!(row.kind.as_str(), "api-key" | "login" | "note" | "passkey") || has_tag(&tags, PERSON_ONLY_TAG) || has_tag(&tags, MASTER_TAG) {
        return Verdict::Card;
    }
    // A passkey is used only by its own step (`Browser` `passkey`), and that step uses only a passkey: any other use of one (a fill,
    // a command) asks, and so does a passkey step that names another kind of entry.
    if (row.kind == "passkey") != req.passkey {
        return Verdict::Card;
    }
    if req.share && row.kind != "login" {
        return Verdict::Card;
    }
    // A field in a frame of another registrable domain than the page it is on is not typed into, whatever the frame's origin.
    let framed_elsewhere = !req.page.is_empty() && !agentmux_common::popup_rules::same_site(&req.page, &req.origin);
    if framed_elsewhere || !destination_ok(req, &row) {
        return Verdict::WrongPlace;
    }
    if req.agent_reason.trim().is_empty() {
        return Verdict::NeedsReason;
    }
    match use_pace().admit(&req.agent, &req.entry_id, now) {
        Ok(()) => Verdict::Go,
        Err((why, minutes)) => Verdict::OverPace(why, minutes),
    }
}
