// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may change what about a supervised agent (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 6):
//! the rank of whoever set a mode, a mute or a limit, the rule that a lower rank cannot undo what a higher one set, and the
//! per-agent limits, which can only be lower than the fleet's. All of it is stored in the pane's meta beside
//! `supervisor:state`, so it survives a restart. No I/O here.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::backend::obj::MetaMapType;

use super::{Limits, SupervisorMode, SupervisorState};

/// Who set the mode now in force: a [`SetBy`].
pub const META_SET_BY: &str = "supervisor:setby";
/// A mute in force: a [`Mute`].
pub const META_MUTE: &str = "supervisor:mute";
/// Limits a lead set for this agent: [`AgentLimits`].
pub const META_LIMITS: &str = "supervisor:limits";
/// Whose mode, mute and limits a pane still holds after its agent left it (the agent's id).
pub const META_FOR: &str = "supervisor:for";

/// How long an agent may be muted at most, in minutes.
pub const MUTE_MAX_MINUTES: u64 = 240;

/// Who made a change. A lower rank cannot lower what a higher one set.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Rank {
    /// The agent itself.
    #[serde(rename = "self")]
    Own,
    /// The lead of the agent's seat, or the agent that spawned it.
    Lead,
    /// The person, in the app.
    Person,
}

impl Rank {
    pub fn word(self) -> &'static str {
        match self {
            Rank::Own => "the agent itself",
            Rank::Lead => "its lead",
            Rank::Person => "the person",
        }
    }

    /// The word the answers and the audit use.
    pub fn name(self) -> &'static str {
        match self {
            Rank::Own => "self",
            Rank::Lead => "lead",
            Rank::Person => "person",
        }
    }
}

/// Who set the mode now in force, and when.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SetBy {
    pub rank: Rank,
    /// The agent that did it (its slug); empty for the person.
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub at_ms: u64,
}

impl SetBy {
    pub fn from_meta(meta: &MetaMapType) -> Option<Self> {
        serde_json::from_value(meta.get(META_SET_BY)?.clone()).ok()
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }
}

/// A mute: no judging and no nudging until `until_ms`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Mute {
    pub until_ms: u64,
    pub rank: Rank,
    #[serde(default)]
    pub by: String,
    #[serde(default)]
    pub reason: String,
}

impl Mute {
    /// The mute in force at `now_ms`, if any.
    pub fn active_in(meta: &MetaMapType, now_ms: u64) -> Option<Self> {
        let mute: Mute = serde_json::from_value(meta.get(META_MUTE)?.clone()).ok()?;
        (mute.until_ms > now_ms).then_some(mute)
    }

    pub fn to_value(&self) -> Value {
        serde_json::to_value(self).unwrap_or(Value::Null)
    }

    /// The sentence the pane and the decision log show for a mute that has `until_ms` left at `now_ms`.
    pub fn describe(&self, now_ms: u64) -> String {
        let minutes = self.until_ms.saturating_sub(now_ms).div_ceil(60_000).max(1);
        let why = if self.reason.is_empty() { String::new() } else { format!(": {}", self.reason) };
        format!("Muted for {minutes} more minute{} by {}{why}.", if minutes == 1 { "" } else { "s" }, self.rank.word())
    }
}

/// What else a write of `write` to a pane holding `pane` changes. The mode (the person's Off included), a mute and limits
/// are the agent's, not the pane's: an agent leaving (`agentId` cleared) keeps them on the pane, marked as its own, and a
/// different agent arriving removes them with the run. A write that does not touch `agentId` changes nothing else.
pub fn carried_settings(pane: &MetaMapType, write: &MetaMapType) -> MetaMapType {
    let mut also = MetaMapType::new();
    let Some(arriving) = write.get("agentId") else { return also };
    let named = |meta: &MetaMapType, key: &str| meta.get(key).and_then(Value::as_str).filter(|v| !v.is_empty()).map(str::to_string);
    let on_pane = named(pane, "agentId");
    let Some(arriving) = arriving.as_str().filter(|v| !v.is_empty()) else {
        if let Some(leaving) = on_pane {
            also.insert(META_FOR.to_string(), Value::String(leaving));
        }
        return also;
    };
    let Some(owner) = on_pane.or_else(|| named(pane, META_FOR)) else {
        // Left there by a version that kept no mark: whose they are is unknown, so they are not this one's.
        for key in [super::META_MODE, super::META_STATE, META_SET_BY, META_MUTE, META_LIMITS] {
            if pane.contains_key(key) && !write.contains_key(key) {
                also.insert(key.to_string(), Value::Null);
            }
        }
        return also;
    };
    if owner != arriving {
        for key in [super::META_MODE, super::META_STATE, META_SET_BY, META_MUTE, META_LIMITS] {
            also.insert(key.to_string(), Value::Null);
        }
    }
    // The summary of the leaving agent's initiatives is not the arriving one's (srv writes its own at the next pass).
    if owner != arriving && pane.contains_key(super::META_INITIATIVES) {
        also.insert(super::META_INITIATIVES.to_string(), Value::Null);
    }
    if pane.contains_key(META_FOR) {
        also.insert(META_FOR.to_string(), Value::Null);
    }
    also
}

/// The rank that set the mode in force. A mode on with no record (set from the Swarm before ranks were kept) is the
/// person's. Off is held only when the person set it: it stands until they change it, and anyone else's holds nothing.
pub fn mode_rank(meta: &MetaMapType) -> Option<Rank> {
    let set_by = SetBy::from_meta(meta);
    if SupervisorMode::from_meta(meta) == SupervisorMode::Off {
        return set_by.map(|s| s.rank).filter(|rank| *rank == Rank::Person);
    }
    Some(set_by.map_or(Rank::Person, |s| s.rank))
}

/// Whether `actor` may change the mode of a pane whose meta is `meta`. A mode that is on was set by someone; only that rank
/// or a higher one changes it, in either direction: an agent cannot switch off what its lead or the person turned on, and a
/// lead cannot override the person. The person's Off is theirs the same way: neither a lead nor the agent lifts it. Any
/// other agent that is not supervised may be put in any mode by anyone who may ask.
pub fn may_set_mode(meta: &MetaMapType, actor: Rank) -> Result<(), String> {
    match mode_rank(meta) {
        Some(held) if held > actor => Err(format!("SET_BY_HIGHER: {} set this mode, so only that rank or a higher one can change it", held.word())),
        _ => Ok(()),
    }
}

/// Whether `actor` may set a mute (`lifting` false) or lift one on a pane whose meta is `meta` at `now_ms`. Not over a mute a
/// higher rank set; and a mute is a way to switch the Supervisor off for a while, so not over a mode a higher rank set either.
/// Lifting a mute of one's own over such a mode is allowed: it only brings back what the higher rank set.
pub fn may_mute(meta: &MetaMapType, actor: Rank, now_ms: u64, lifting: bool) -> Result<(), String> {
    if let Some(held) = Mute::active_in(meta, now_ms).filter(|held| held.rank > actor) {
        return Err(format!("MUTED_BY_HIGHER: {} muted it, so only that rank or a higher one can change that", held.rank.word()));
    }
    // A mute switches nothing off where the mode is already Off.
    match mode_rank(meta).filter(|_| SupervisorMode::from_meta(meta) != SupervisorMode::Off) {
        Some(held) if !lifting && held > actor => Err(format!("SET_BY_HIGHER: {} set its mode, and a mute would switch that off for a while, so only that rank or a higher one can mute it", held.word())),
        _ => Ok(()),
    }
}

/// Limits a lead set for one agent. Each can only be lower than the fleet's own, so none widens what the person set.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentLimits {
    /// Continuations in a row, in either mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub continuations: Option<u32>,
    /// Minutes a run may last, in either mode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minutes: Option<u32>,
    /// Judge calls about this agent in a day.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub daily: Option<u32>,
}

/// The bounds a per-agent limit is held to (the fleet's own settings bound the same quantities).
const CONTINUATIONS: (u32, u32) = (1, 100);
const MINUTES: (u32, u32) = (1, 1440);
const DAILY: (u32, u32) = (1, 100_000);

impl AgentLimits {
    pub fn from_meta(meta: &MetaMapType) -> Option<Self> {
        let limits: AgentLimits = serde_json::from_value(meta.get(META_LIMITS)?.clone()).ok()?;
        (limits != AgentLimits::default()).then_some(limits)
    }

    pub fn is_empty(&self) -> bool {
        *self == AgentLimits::default()
    }

    /// Read a request: each of `continuations`, `minutes` and `daily` is a whole number in its range, 0 (or null) for none.
    /// `Err` names the one that is out of range.
    pub fn from_request(body: &Value) -> Result<Self, String> {
        let one = |key: &str, (min, max): (u32, u32)| -> Result<Option<u32>, String> {
            match body.get(key) {
                None | Some(Value::Null) => Ok(None),
                Some(v) => match v.as_u64() {
                    Some(0) => Ok(None),
                    Some(n) if (u64::from(min)..=u64::from(max)).contains(&n) => Ok(Some(n as u32)),
                    _ => Err(format!("INVALID_ARG: {key} must be a whole number from {min} to {max} (0 for no limit of its own)")),
                },
            }
        };
        Ok(AgentLimits { continuations: one("continuations", CONTINUATIONS)?, minutes: one("minutes", MINUTES)?, daily: one("daily", DAILY)? })
    }

    /// These limits with the ones a request names changed: a key that is present replaces its limit (0 or null clears it),
    /// one that is absent keeps it. `Err` names the one that is out of range.
    pub fn updated(&self, body: &Value) -> Result<Self, String> {
        let asked = Self::from_request(body)?;
        let present = |key: &str| body.get(key).is_some();
        Ok(AgentLimits {
            continuations: if present("continuations") { asked.continuations } else { self.continuations },
            minutes: if present("minutes") { asked.minutes } else { self.minutes },
            daily: if present("daily") { asked.daily } else { self.daily },
        })
    }

    /// The fleet's `fleet` limits with this agent's own applied: the lower of each. A fleet with no time cap takes the
    /// agent's.
    pub fn applied_to(&self, fleet: Limits) -> Limits {
        let run_ms = self.minutes.map(|m| u64::from(m) * 60 * 1000);
        Limits {
            continuations: self.continuations.map_or(fleet.continuations, |c| c.min(fleet.continuations)),
            run_ms: match (fleet.run_ms, run_ms) {
                (Some(f), Some(a)) => Some(f.min(a)),
                (f, a) => a.or(f),
            },
            no_progress: fleet.no_progress,
        }
    }

    /// The limits as a short phrase: "4 continuations, 30 minutes, 20 judge calls a day".
    pub fn words(&self) -> String {
        let mut parts = Vec::new();
        if let Some(c) = self.continuations {
            parts.push(format!("{c} continuation{}", if c == 1 { "" } else { "s" }));
        }
        if let Some(m) = self.minutes {
            parts.push(format!("{m} minute{}", if m == 1 { "" } else { "s" }));
        }
        if let Some(d) = self.daily {
            parts.push(format!("{d} judge call{} a day", if d == 1 { "" } else { "s" }));
        }
        parts.join(", ")
    }

    /// The per-agent daily cap of judge calls: the lower of the fleet's (0 is none) and this agent's.
    pub fn daily_cap(&self, fleet: u32) -> u32 {
        match (fleet, self.daily) {
            (0, Some(a)) => a,
            (f, Some(a)) => f.min(a),
            (f, None) => f,
        }
    }
}

/// What `Supervisor status` tells about an agent's pane: its mode and who set it, the run so far, the last decisions, a mute
/// and the limits a lead set. `fleet` is the limits the settings give its mode.
pub fn status_of(meta: &MetaMapType, now_ms: u64, fleet: Limits) -> Value {
    let mode = SupervisorMode::from_meta(meta);
    let state = SupervisorState::from_meta(meta);
    let own = AgentLimits::from_meta(meta);
    let set_by = SetBy::from_meta(meta);
    let effective = own.unwrap_or_default().applied_to(fleet);
    json!({
        "mode": mode.as_str(),
        "supported": super::supports(meta),
        "set_by": mode_rank(meta).map(Rank::name),
        "set_by_agent": set_by.as_ref().map(|s| s.by.as_str()).filter(|b| !b.is_empty()),
        "state": state.as_ref().map(|s| json!({
            "status": s.status,
            "reason": s.reason,
            "continuations": s.continuations,
            "limit": s.limit,
            "no_progress": s.no_progress,
            "updated_at_ms": s.updated_at_ms,
            "decisions": s.history.iter().rev().map(|d| json!({
                "at_ms": d.at_ms, "action": d.action, "verdict": d.verdict, "reason": d.reason,
            })).collect::<Vec<_>>(),
        })),
        "muted": Mute::active_in(meta, now_ms).map(|m| json!({
            "until_ms": m.until_ms, "by": m.rank.name(), "by_agent": m.by, "reason": m.reason,
        })),
        "limits": own,
        "effective": { "continuations": effective.continuations, "minutes": effective.run_ms.map(|ms| ms / 60_000), "no_progress": effective.no_progress },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta_of(mode: Option<&str>, set_by: Option<Rank>) -> MetaMapType {
        let mut meta = MetaMapType::new();
        if let Some(mode) = mode {
            meta.insert(super::super::META_MODE.into(), json!(mode));
        }
        if let Some(rank) = set_by {
            meta.insert(META_SET_BY.into(), SetBy { rank, by: "a".into(), at_ms: 1 }.to_value());
        }
        meta
    }

    #[test]
    fn ranks_order_self_below_lead_below_person() {
        assert!(Rank::Own < Rank::Lead && Rank::Lead < Rank::Person);
        assert_eq!(serde_json::to_value(Rank::Own).unwrap(), json!("self"));
        assert_eq!(serde_json::from_value::<Rank>(json!("person")).unwrap(), Rank::Person);
    }

    #[test]
    fn a_mode_that_is_off_may_be_set_by_anyone_who_may_ask_unless_the_person_set_it_off() {
        for off in [meta_of(None, None), meta_of(Some("off"), Some(Rank::Lead)), meta_of(Some("off"), Some(Rank::Own))] {
            for rank in [Rank::Own, Rank::Lead, Rank::Person] {
                assert!(may_set_mode(&off, rank).is_ok());
            }
        }
        let by_person = meta_of(Some("off"), Some(Rank::Person));
        for rank in [Rank::Own, Rank::Lead] {
            assert!(may_set_mode(&by_person, rank).unwrap_err().contains("SET_BY_HIGHER"));
        }
        assert!(may_set_mode(&by_person, Rank::Person).is_ok());
        assert!(may_mute(&by_person, Rank::Lead, 1_000, false).is_ok(), "a mute switches nothing off there");
    }

    #[test]
    fn a_panes_settings_stay_with_their_agent_and_go_when_another_arrives() {
        let of = |entries: &[(&str, Value)]| entries.iter().map(|(k, v)| (k.to_string(), v.clone())).collect::<MetaMapType>();
        let pane = of(&[("agentId", json!("a")), (super::super::META_MODE, json!("off"))]);
        assert_eq!(carried_settings(&pane, &of(&[("agentId", Value::Null)])), of(&[(META_FOR, json!("a"))]));
        let left = of(&[(META_FOR, json!("a")), (super::super::META_MODE, json!("off"))]);
        assert_eq!(carried_settings(&left, &of(&[("agentId", json!("a"))])), of(&[(META_FOR, Value::Null)]), "its own stay");
        let gone = carried_settings(&left, &of(&[("agentId", json!("b"))]));
        for key in [super::super::META_MODE, super::super::META_STATE, META_SET_BY, META_MUTE, META_LIMITS, META_FOR] {
            assert_eq!(gone.get(key), Some(&Value::Null), "{key}");
        }
        assert_eq!(carried_settings(&pane, &of(&[("agentId", json!("b"))])).get(super::super::META_MODE), Some(&Value::Null), "replaced in place");
        assert!(carried_settings(&pane, &of(&[("term:zoom", json!(1.2))])).is_empty());
        assert!(carried_settings(&MetaMapType::new(), &of(&[("agentId", json!("b"))])).is_empty(), "an unused pane");
        assert!(carried_settings(&left, &of(&[("agentId", Value::Null)])).is_empty(), "leaving the picker keeps the mark");
        let unmarked = of(&[(super::super::META_MODE, json!("off"))]);
        assert_eq!(carried_settings(&unmarked, &of(&[("agentId", json!("b"))])).get(super::super::META_MODE), Some(&Value::Null), "nobody's");
    }

    #[test]
    fn a_lower_rank_cannot_change_what_a_higher_rank_set() {
        let by_lead = meta_of(Some("steady"), Some(Rank::Lead));
        assert!(may_set_mode(&by_lead, Rank::Own).unwrap_err().contains("SET_BY_HIGHER"));
        assert!(may_set_mode(&by_lead, Rank::Lead).is_ok());
        assert!(may_set_mode(&by_lead, Rank::Person).is_ok());
        let by_person = meta_of(Some("drive"), Some(Rank::Person));
        assert!(may_set_mode(&by_person, Rank::Lead).is_err());
        assert!(may_set_mode(&by_person, Rank::Own).is_err());
        let by_self = meta_of(Some("steady"), Some(Rank::Own));
        assert!(may_set_mode(&by_self, Rank::Own).is_ok(), "an agent may take back what it set itself");
        assert!(may_set_mode(&by_self, Rank::Lead).is_ok());
    }

    #[test]
    fn a_mode_with_no_record_of_who_set_it_is_the_person_s() {
        let old = meta_of(Some("drive"), None);
        assert_eq!(mode_rank(&old), Some(Rank::Person));
        assert!(may_set_mode(&old, Rank::Lead).is_err());
        assert!(may_set_mode(&old, Rank::Person).is_ok());
    }

    #[test]
    fn a_mute_says_how_long_is_left_and_who_set_it() {
        let mute = Mute { until_ms: 10 * 60_000, rank: Rank::Lead, by: "boss".into(), reason: "building".into() };
        assert_eq!(mute.describe(0), "Muted for 10 more minutes by its lead: building.");
        assert_eq!(mute.describe(10 * 60_000 - 1), "Muted for 1 more minute by its lead: building.");
        let bare = Mute { reason: String::new(), rank: Rank::Own, ..mute };
        assert_eq!(bare.describe(0), "Muted for 10 more minutes by the agent itself.");
    }

    #[test]
    fn a_mute_is_in_force_until_its_time_and_a_lower_rank_cannot_change_a_higher_one() {
        let mut meta = MetaMapType::new();
        meta.insert(META_MUTE.into(), Mute { until_ms: 5_000, rank: Rank::Lead, by: "boss".into(), reason: "building".into() }.to_value());
        assert!(Mute::active_in(&meta, 4_999).is_some());
        assert!(Mute::active_in(&meta, 5_000).is_none(), "over at its time");
        assert!(may_mute(&meta, Rank::Own, 1_000, false).unwrap_err().contains("MUTED_BY_HIGHER"));
        assert!(may_mute(&meta, Rank::Own, 1_000, true).unwrap_err().contains("MUTED_BY_HIGHER"), "nor lift it");
        assert!(may_mute(&meta, Rank::Lead, 1_000, false).is_ok());
        assert!(may_mute(&meta, Rank::Own, 6_000, false).is_ok(), "an old mute protects nothing");
    }

    #[test]
    fn a_mute_is_a_way_to_switch_off_so_it_needs_the_rank_that_set_the_mode() {
        let by_lead = meta_of(Some("drive"), Some(Rank::Lead));
        assert!(may_mute(&by_lead, Rank::Own, 1_000, false).unwrap_err().contains("SET_BY_HIGHER"));
        assert!(may_mute(&by_lead, Rank::Lead, 1_000, false).is_ok());
        assert!(may_mute(&by_lead, Rank::Person, 1_000, false).is_ok());
        assert!(may_mute(&by_lead, Rank::Own, 1_000, true).is_ok(), "lifting its own mute only brings the Supervisor back");
        let by_self = meta_of(Some("steady"), Some(Rank::Own));
        assert!(may_mute(&by_self, Rank::Own, 1_000, false).is_ok(), "an agent may quiet what it turned on itself");
        assert!(may_mute(&meta_of(None, None), Rank::Own, 1_000, false).is_ok(), "nothing is on, so nothing is switched off");
    }

    fn fleet() -> Limits {
        Limits { continuations: 15, run_ms: Some(120 * 60_000), no_progress: 2 }
    }

    #[test]
    fn an_agent_s_limits_can_only_be_lower_than_the_fleet_s() {
        let lower = AgentLimits { continuations: Some(4), minutes: Some(30), daily: None };
        let applied = lower.applied_to(fleet());
        assert_eq!((applied.continuations, applied.run_ms, applied.no_progress), (4, Some(30 * 60_000), 2));
        let higher = AgentLimits { continuations: Some(50), minutes: Some(600), daily: None };
        let applied = higher.applied_to(fleet());
        assert_eq!((applied.continuations, applied.run_ms), (15, Some(120 * 60_000)), "never above the fleet's");
        let no_time_cap = Limits { run_ms: None, ..fleet() };
        assert_eq!(AgentLimits { minutes: Some(10), ..Default::default() }.applied_to(no_time_cap).run_ms, Some(10 * 60_000));
        assert_eq!(AgentLimits::default().applied_to(fleet()), fleet());
    }

    #[test]
    fn the_daily_cap_is_the_lower_of_the_fleet_s_and_the_agent_s_and_zero_is_none() {
        let own = |d| AgentLimits { daily: d, ..Default::default() };
        assert_eq!(own(Some(10)).daily_cap(60), 10);
        assert_eq!(own(Some(100)).daily_cap(60), 60);
        assert_eq!(own(Some(10)).daily_cap(0), 10, "the fleet has no per-agent cap");
        assert_eq!(own(None).daily_cap(60), 60);
        assert_eq!(own(None).daily_cap(0), 0);
    }

    #[test]
    fn a_limits_update_changes_only_the_keys_it_names() {
        let own = AgentLimits { continuations: Some(4), minutes: Some(30), daily: Some(20) };
        let next = own.updated(&json!({ "minutes": 0, "daily": 5 })).unwrap();
        assert_eq!(next, AgentLimits { continuations: Some(4), minutes: None, daily: Some(5) });
        assert_eq!(own.updated(&json!({})).unwrap(), own);
        assert!(own.updated(&json!({ "continuations": 500 })).is_err());
    }

    #[test]
    fn limits_are_worded_for_the_log() {
        assert_eq!(AgentLimits { continuations: Some(4), minutes: Some(30), daily: Some(20) }.words(), "4 continuations, 30 minutes, 20 judge calls a day");
        assert_eq!(AgentLimits { continuations: Some(1), ..Default::default() }.words(), "1 continuation");
    }

    #[test]
    fn a_limits_request_is_checked_and_zero_clears_one() {
        let ok = AgentLimits::from_request(&json!({ "continuations": 4, "minutes": 0, "daily": 20 })).unwrap();
        assert_eq!(ok, AgentLimits { continuations: Some(4), minutes: None, daily: Some(20) });
        assert!(AgentLimits::from_request(&json!({ "continuations": 101 })).unwrap_err().contains("continuations"));
        assert!(AgentLimits::from_request(&json!({ "minutes": 1441 })).unwrap_err().contains("minutes"));
        assert!(AgentLimits::from_request(&json!({ "daily": "many" })).unwrap_err().contains("daily"));
        assert!(AgentLimits::from_request(&json!({})).unwrap().is_empty());
    }

    #[test]
    fn the_status_names_who_set_the_mode_and_what_applies() {
        let mut meta = meta_of(Some("drive"), Some(Rank::Lead));
        meta.insert(META_LIMITS.into(), json!({ "continuations": 3 }));
        let status = status_of(&meta, 1_000, fleet());
        assert_eq!(status["mode"], "drive");
        assert_eq!(status["set_by"], "lead");
        assert_eq!(status["effective"]["continuations"], 3);
        assert_eq!(status["effective"]["minutes"], 120);
        assert_eq!(status["muted"], Value::Null);
        let off = status_of(&meta_of(None, None), 1_000, fleet());
        assert_eq!((off["mode"].as_str(), off["set_by"].is_null()), (Some("off"), true));
    }
}
