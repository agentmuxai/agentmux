// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A registered block's names (`Handler::block_names`).

/// A block's names. `display` is the one it registered under last, and is replaced, so that an old name can't make a later agent
/// ambiguous. `stable` is the `AGENTMUX_AGENT_ID` it was started with, and stays through a rename: pull requests carry it
/// (docs/incident/INCIDENT_2026_09_09_JEKT_STABLE_ID_ALIAS.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameBindings {
    pub display: String,
    pub stable: Option<String>,
}

impl NameBindings {
    /// Every lowercased key this block is bound under.
    pub(super) fn keys(&self) -> Vec<String> {
        let mut keys = vec![self.display.to_lowercase()];
        if let Some(s) = &self.stable {
            let k = s.to_lowercase();
            if !keys.contains(&k) {
                keys.push(k);
            }
        }
        keys
    }
}
