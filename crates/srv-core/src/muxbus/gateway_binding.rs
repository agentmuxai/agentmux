// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The gateway a channel's cloud state belongs to (SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md section 5.1).
//!
//! A channel's sign-in, per-agent credentials, people reached through the cloud and boards' cloud-read consent all belong to
//! the one cloud environment it first connected to. The channel records that environment (`production`, `staging` or a host)
//! in `cloud-gateway.json` in its own state folder, the first time a sign-in is read or made. If `cloud:gateway` names another
//! one on a later start, the channel starts **signed out of the cloud**: the stored sign-in is not read, a new one is not
//! begun, and the status says why. Local data is untouched. Signing out here clears the record, so the next sign-in binds to
//! the gateway then in use.
//!
//! One check and one recorded value stand in for a label on every cloud-tied row.

use std::path::Path;

const FILE: &str = "cloud-gateway.json";

/// The channel's recorded gateway differs from the one in use.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mismatch {
    pub bound: String,
    pub active: String,
}

impl Mismatch {
    /// What the person is told, in one sentence they can act on.
    pub fn message(&self) -> String {
        format!(
            "This channel's cloud sign-in belongs to {bound}, and cloud:gateway now names {active}, so it is signed out of the cloud. Use a channel of its own for {active} (AGENTMUX_CHANNEL=<name>), set cloud:gateway back to {bound}, or sign out here to start fresh on {active}. Signing out here also ends the sign-in of any other window of this channel still running on {bound}. Local data is untouched.",
            bound = self.bound,
            active = self.active
        )
    }
}

/// The gateway recorded in `dir`, if one is.
pub(super) fn read_in(dir: &Path) -> Option<String> {
    let text = std::fs::read_to_string(dir.join(FILE)).ok()?;
    let value: serde_json::Value = serde_json::from_str(&text).ok()?;
    value.get("gateway")?.as_str().map(str::to_string).filter(|g| !g.is_empty())
}

/// Record `label` in `dir`, whole or not at all.
pub(super) fn write_in(dir: &Path, label: &str) -> Result<(), String> {
    let tmp = dir.join(format!("{FILE}.{}.tmp", std::process::id()));
    let body = serde_json::json!({ "gateway": label }).to_string();
    std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, dir.join(FILE)).map_err(|e| {
        let _ = std::fs::remove_file(&tmp);
        e.to_string()
    })
}

pub(super) fn clear_in(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
}

/// Whether the recorded gateway in `dir` differs from `active`. A run with the environment override (tests, a local relay) is
/// never bound and never mismatched.
pub(super) fn check_in(dir: &Path, active: &str, env_override: bool) -> Option<Mismatch> {
    if env_override {
        return None;
    }
    let bound = read_in(dir)?;
    (bound != active).then(|| Mismatch { bound, active: active.to_string() })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_channel_with_nothing_recorded_is_not_mismatched_and_records_the_first_gateway() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_in(dir.path()), None);
        assert_eq!(check_in(dir.path(), "staging", false), None);
        write_in(dir.path(), "staging").unwrap();
        assert_eq!(read_in(dir.path()).as_deref(), Some("staging"));
        assert_eq!(check_in(dir.path(), "staging", false), None);
    }

    #[test]
    fn another_gateway_than_the_recorded_one_is_a_mismatch_the_person_can_act_on() {
        let dir = tempfile::tempdir().unwrap();
        write_in(dir.path(), "production").unwrap();
        let m = check_in(dir.path(), "staging", false).unwrap();
        assert_eq!((m.bound.as_str(), m.active.as_str()), ("production", "staging"));
        let said = m.message();
        assert!(said.contains("production") && said.contains("staging") && said.contains("AGENTMUX_CHANNEL") && said.contains("Local data is untouched"), "{said}");
        assert!(said.contains("any other window of this channel still running on production"), "signing out here ends the other process's sign-in too: {said}");
    }

    #[test]
    fn the_environment_override_is_never_bound_and_clearing_forgets_the_record() {
        let dir = tempfile::tempdir().unwrap();
        write_in(dir.path(), "production").unwrap();
        assert_eq!(check_in(dir.path(), "127.0.0.1:3100", true), None);
        clear_in(dir.path());
        assert_eq!(read_in(dir.path()), None);
        assert_eq!(check_in(dir.path(), "staging", false), None);
    }

    #[test]
    fn an_unreadable_record_is_no_record() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join(FILE), "not json").unwrap();
        assert_eq!(read_in(dir.path()), None);
        std::fs::write(dir.path().join(FILE), r#"{"gateway": ""}"#).unwrap();
        assert_eq!(read_in(dir.path()), None);
    }
}
