// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `lan:firewall:setup`: the person asks AgentMux to let other computers reach it through Windows Firewall
//! (`docs/specs/SPEC_LAN_FIREWALL_SETUP_2026_10_01.md` 4.2). Taken from the AgentMux window only: Windows then asks
//! for administrator permission, and that prompt should follow the person's own click.

use serde::{Deserialize, Serialize};

/// `lan:firewall:setup`: run the one-time setup now. No arguments.
#[derive(Debug, Clone, Default, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandLanFirewallSetupData {}

/// How the setup ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "kebab-case")]
pub enum SetupOutcome {
    /// The rules are in place.
    Done,
    /// The person said no to Windows' prompt.
    Cancelled,
    /// An administrator's policy decides the firewall's rules.
    Managed,
    /// The rules are in place, but some of the firewall's other rules could not be read.
    Unverified,
    /// It did not finish; `message` says why.
    Failed,
    /// This copy has nothing to run (not Windows, or no setup program beside it).
    Unavailable,
}

/// The answer: the outcome, and a sentence to show the person.
#[derive(Debug, Clone, PartialEq, Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct LanFirewallSetupResult {
    pub outcome: SetupOutcome,
    pub message: String,
}
