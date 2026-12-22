// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What AgentMux's own record says against a pin change, and the evidence the super agent is shown
//! (`SPEC_UNVOUCHED_PIN_CHANGES_REVIEWED_BY_THE_SUPER_AGENT`, sections 4 and 5).
//!
//! A change is refused at once, with no review and no countdown, when the record says the key or install asked for would let a
//! different party speak for the name: the name's own computer answers and holds the name under another key, the pinned key
//! (or install) and the one refused both speak for the name within the same short window, or the refused key is one the name
//! once moved off. The same checks run again when the
//! countdown ends, because what was true at filing may not be true then. An answer that cannot be had (the host was not asked
//! yet, did not answer) refuses nothing by itself and is stated as such in the evidence.

use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::pins::{label, Change};
use super::pin_ask::Shown;
use super::AppState;
use crate::server::reactive::lan_cause::HostSays;
use crate::server::reactive::{lan_continuity, lan_refusals};

/// Both sides speaking for the name within this many seconds are two installs at once.
pub(crate) const TWO_INSTALLS_WINDOW_SECS: i64 = 120;

const HOST_DENIES: &str = "the computer that hosts this name answered and holds it under another key than the one shown, so it was not asked of the super agent";
const TWO_INSTALLS: &str = "the pinned key (or install) and the one shown are both speaking for this name right now, which two installs of one name do not do together, so it was not asked of the super agent";

/// The reason a change of `kind` for `agent` is refused at once, or `None` when the record does not stand against it. A forget
/// drops a pin and takes no key or install in, so these checks, which are about the one that would be taken in, do not apply.
pub(super) fn refuse_reason(kind: &str, agent: &str, channel: &str, how: Change, now_secs: i64) -> Option<String> {
    if how == Change::Forget {
        return None;
    }
    let (other_seen, host_says) = if kind == "lan" {
        (lan_refusals::get(agent).map(|r| r.last_seen_at), lan_refusals::get(agent).and_then(|r| r.host_says))
    } else {
        (wan_conflict_seen(agent, channel), None)
    };
    if matches!(host_says, Some(HostSays::HoldsPinnedKey | HostSays::HoldsOtherKey)) {
        return Some(HOST_DENIES.to_string());
    }
    let pinned_age = crate::backend::pin_seen::age_secs(kind, agent, if kind == "lan" { "" } else { channel }, now_secs);
    match (other_seen, pinned_age) {
        (Some(other), Some(pinned)) if now_secs - other <= TWO_INSTALLS_WINDOW_SECS && pinned <= TWO_INSTALLS_WINDOW_SECS => Some(TWO_INSTALLS.to_string()),
        _ => None,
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
    if how == Change::Adopt {
        parts.push(format!("refused for the name: {}{}", shown.to, if shown.to_install.is_empty() { String::new() } else { format!(" (install {})", shown.to_install) }));
        if kind == "lan" {
            if let Some(r) = lan_refusals::get(agent) {
                parts.push(format!("shown {} times, last {}; cause: {}", r.count, ago(now_secs, r.last_seen_at), r.cause.as_str()));
                parts.push(format!("what the name's host says: {}", r.host_says.map_or("not asked yet (no answer)", HostSays::as_str)));
            }
        } else if let Some(c) = crate::backend::storage::wan_identity::global().and_then(|w| w.agent_instance_pin_get(agent, channel).ok().flatten()).and_then(|p| p.conflict) {
            parts.push(format!("shown {} times, last {}; cause: another_install_speaks", c.count, ago(now_secs, c.last_seen_at)));
            parts.push(format!("the refused install is {}; what its host says: no answer (not asked for a WAN pin)", label(&c.host_hint, &c.instance_id)));
        }
    }
    let refused = refuse_reason(kind, agent, channel, how, now_secs);
    parts.push(if refused.is_some() { "a refusal check stands against it".to_string() } else { "no refusal check stands against it".to_string() });
    format!("AgentMux's own record: {}.", parts.join("; "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forget_is_never_refused_by_these_checks() {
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
