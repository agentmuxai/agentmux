// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What AgentMux's own record says against a pin change, and the evidence the super agent is shown
//! (`SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT`, sections 4 and 5).
//!
//! A change is refused at once, with no review and no countdown, when the record says it would let a different party speak for
//! the name: the name's own computer answers and holds the name under another key (for a forget: still under the pinned one), the
//! pinned key (or install) and another both speak for the name within the same window, or the refused key is one the name once
//! moved off. The same checks run again when the countdown ends, because what was true at filing may not be true then. An answer
//! that cannot be had (the host was not asked yet, did not answer) refuses nothing by itself: the evidence says so, the banner
//! says so and the countdown is longer.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::pins::{label, Change};
use super::pin_ask::Shown;
use super::AppState;
use crate::server::reactive::lan_cause::HostSays;
use crate::server::reactive::lan_continuity::{self, fingerprint};
use crate::server::reactive::lan_refusals;

/// Both sides speaking for the name within this many seconds are two installs at once. A real move only has to wait it out.
pub(crate) const TWO_INSTALLS_WINDOW_SECS: i64 = 600;

const HOST_DENIES: &str = "the computer that hosts this name answered and holds it under another key than the one shown, so it was not asked of the super agent";
const HOST_HOLDS_PINNED: &str = "the computer that hosts this name answered and still holds it under the pinned key, so there is nothing to forget and the super agent was not asked";
const TWO_INSTALLS: &str = "the pinned key (or install) and another are both speaking for this name, which two installs of one name do not do together, so it was not asked of the super agent; ask again once the pinned one has been quiet for 10 minutes";

/// The reason a change of `kind` for `agent` is refused at once, or `None` when the record does not stand against it. A forget
/// is checked too: the next key shown for a name with no pin can be accepted, so forgetting is a way to the same change.
pub(super) fn refuse_reason(kind: &str, agent: &str, channel: &str, how: Change, now_secs: i64) -> Option<String> {
    let (other_seen, host_says) = if kind == "lan" {
        lan_refusals::get(agent).map_or((None, None), |r| (Some(r.last_seen_at), r.host_says))
    } else {
        (wan_conflict_seen(agent, channel), None)
    };
    match (how, host_says) {
        (Change::Adopt, Some(HostSays::HoldsPinnedKey | HostSays::HoldsOtherKey)) => return Some(HOST_DENIES.to_string()),
        (Change::Forget, Some(HostSays::HoldsPinnedKey)) => return Some(HOST_HOLDS_PINNED.to_string()),
        _ => {}
    }
    let pinned_age = crate::backend::pin_seen::age_secs(kind, agent, if kind == "lan" { "" } else { channel }, now_secs);
    match (other_seen, pinned_age) {
        (Some(other), Some(pinned)) if now_secs - other <= TWO_INSTALLS_WINDOW_SECS && pinned <= TWO_INSTALLS_WINDOW_SECS => Some(TWO_INSTALLS.to_string()),
        _ => None,
    }
}

/// Whether the computer that hosts the name confirmed the change. For a move only its holding the refused key does: "not here"
/// says that the name left it, not that this is the right key, and a name deleted there looks the same as one that moved. For a
/// forget, any answer that does not hold the pinned key does. A WAN pin's host is not asked.
pub(super) fn host_confirms(kind: &str, agent: &str, how: Change) -> bool {
    let says = if kind == "lan" { lan_refusals::get(agent).and_then(|r| r.host_says) } else { None };
    match how {
        Change::Adopt => matches!(says, Some(HostSays::HoldsRefusedKey)),
        Change::Forget => matches!(says, Some(HostSays::HoldsRefusedKey | HostSays::HoldsOtherKey | HostSays::NotHere)),
    }
}

/// A key the name once moved off is not taken back by a review: the request is refused with the sentence that says when
/// and by whom it was retired.
pub(super) fn refuse_retired(state: &AppState, kind: &str, agent: &str, how: Change) -> Option<String> {
    if kind != "lan" || how != Change::Adopt {
        return None;
    }
    let key = BASE64.decode(lan_refusals::get(agent)?.key_b64).ok()?;
    lan_continuity::retired_reason(state, agent, &key)
}

/// When the install refused for the name last spoke for it.
fn wan_conflict_seen(agent: &str, channel: &str) -> Option<i64> {
    let wan = crate::backend::storage::wan_identity::global()?;
    wan.agent_instance_pin_get(agent, channel).ok().flatten()?.conflict.map(|c| c.last_seen_at)
}

/// How long ago, in words a reader can compare.
fn ago(now: i64, then: i64) -> String {
    format!("{} s ago", (now - then).max(0))
}

/// What the super agent reads next to the request, from AgentMux's own record only: nothing in it is the asking agent's words.
pub(super) fn evidence(kind: &str, agent: &str, channel: &str, how: Change, shown: &Shown, now_secs: i64) -> String {
    let mut parts = vec![format!("pinned {}{}", shown.from, if shown.from_install.is_empty() { String::new() } else { format!(" (bound to {})", shown.from_install) })];
    let pinned_age = crate::backend::pin_seen::age_secs(kind, agent, if kind == "lan" { "" } else { channel }, now_secs);
    parts.push(match pinned_age {
        Some(age) => format!("the pinned side last spoke {age} s ago"),
        None => "the pinned side has not spoken since this AgentMux started".to_string(),
    });
    // A forget is shown the same lines as a move: what else has spoken for the name is what forgetting the pin would let in.
    if kind == "lan" {
        match lan_refusals::get(agent).filter(|r| fingerprint(&r.key_b64) != shown.from) {
            Some(r) => {
                let install = r.cert.as_ref().map(|c| format!(" (install {})", label(&c.host_hint, &c.instance_id))).unwrap_or_default();
                parts.push(format!("refused for the name: {}{install}", fingerprint(&r.key_b64)));
                parts.push(format!("shown {} times, last {}; cause: {}", r.count, ago(now_secs, r.last_seen_at), r.cause.as_str()));
                parts.push(format!("what the name's host says: {}", r.host_says.map_or("not asked yet (no answer)", HostSays::as_str)));
            }
            None => parts.push("no other key has been shown for the name since this AgentMux started".to_string()),
        }
    } else {
        match crate::backend::storage::wan_identity::global().and_then(|w| w.agent_instance_pin_get(agent, channel).ok().flatten()).and_then(|p| p.conflict) {
            Some(c) => {
                parts.push(format!("refused for the name: {}", label(&c.host_hint, &c.instance_id)));
                parts.push(format!("shown {} times, last {}; cause: another_install_speaks", c.count, ago(now_secs, c.last_seen_at)));
                parts.push("what its host says: no answer (not asked for a WAN pin)".to_string());
            }
            None => parts.push("no other install has spoken for the name".to_string()),
        }
    }
    if how == Change::Forget {
        parts.push("forgetting lets the next key shown for the name be accepted".to_string());
    }
    let refused = refuse_reason(kind, agent, channel, how, now_secs);
    parts.push(if refused.is_some() { "a refusal check stands against it".to_string() } else { "no refusal check stands against it".to_string() });
    format!("AgentMux's own record: {}.", parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forget_with_nothing_else_shown_for_the_name_is_not_refused() {
        crate::backend::pin_seen::note_at("lan", "checks-forget", "", 1_000);
        assert_eq!(refuse_reason("lan", "checks-forget", "", Change::Forget, 1_010), None);
    }

    #[test]
    fn two_installs_in_the_same_window_are_refused_and_one_alone_is_not() {
        lan_refusals::pin_mismatch("checks-two", "key-other");
        let seen = lan_refusals::get("checks-two").unwrap().last_seen_at;
        assert_eq!(refuse_reason("lan", "checks-two", "", Change::Adopt, seen + 10), None, "the pinned side never spoke");
        crate::backend::pin_seen::note_at("lan", "checks-two", "", seen + 5);
        assert!(refuse_reason("lan", "checks-two", "", Change::Adopt, seen + 10).unwrap().contains("both speaking"));
        assert_eq!(refuse_reason("lan", "checks-two", "", Change::Adopt, seen + TWO_INSTALLS_WINDOW_SECS + 60), None, "well apart, they are not at once");
        lan_refusals::clear("checks-two");
    }

    #[test]
    fn a_host_that_holds_another_key_refuses_and_one_that_did_not_answer_does_not() {
        lan_refusals::pin_mismatch("checks-host", "key-other");
        let key = lan_refusals::get("checks-host").unwrap().key_b64;
        lan_refusals::set_host_says("checks-host", &key, HostSays::NoAnswer);
        assert_eq!(refuse_reason("lan", "checks-host", "", Change::Adopt, 5), None);
        lan_refusals::set_host_says("checks-host", &key, HostSays::NotHere);
        assert_eq!(refuse_reason("lan", "checks-host", "", Change::Adopt, 5), None, "a name that moved off its host is a legitimate move");
        lan_refusals::set_host_says("checks-host", &key, HostSays::HoldsPinnedKey);
        assert!(refuse_reason("lan", "checks-host", "", Change::Adopt, 5).unwrap().contains("hosts this name"));
        lan_refusals::set_host_says("checks-host", &key, HostSays::HoldsOtherKey);
        assert!(refuse_reason("lan", "checks-host", "", Change::Adopt, 5).is_some());
        lan_refusals::clear("checks-host");
    }
}
