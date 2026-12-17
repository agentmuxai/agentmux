// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who is reading Global Memory, as far as the privacy level cares
//! (`docs/specs/SPEC_PRIVACY_LEVEL_PER_PROVIDER_2026_12_15.md` section 5). A [`Recipient`] is built from the agent and the
//! app settings; `operator_config_seed::global_bundles_for_agent` takes one and is the one place that narrows Global Memory
//! by it. A limited agent receives only the workspace entries the person marked "share with limited providers" (an app
//! setting, [`SHARED_SETTING`], because a bundle column would lock older builds out of a shared store), plus the system
//! entries the build's manifest shares.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, OnceLock};

use super::model_gateway::{catalog, launch};
use super::storage::store::Store;
use super::storage::AgentDefinition;
use crate::privacy::{privacy_of, Privacy, Subject};

/// The app setting that holds the ids of the workspace entries marked "share with limited providers": a list of
/// strings. Absent is none.
pub const SHARED_SETTING: &str = "memory:share_with_limited";

static CONFIG: OnceLock<Arc<super::wconfig::ConfigState>> = OnceLock::new();

/// Attach the live settings (bootstrap), so a launch can read the levels and the marked entries without each caller
/// carrying them.
pub fn install_config(config: Arc<super::wconfig::ConfigState>) {
    let _ = CONFIG.set(config);
}

/// The live app settings, or none before bootstrap (then every level is the default).
fn live_settings() -> HashMap<String, Value> {
    CONFIG.get().map(|c| c.get_settings().extra.clone()).unwrap_or_default()
}

/// Who reads Global Memory: an agent that gets all of it, or a limited agent that gets the marked part.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Recipient {
    limited: bool,
    shared: HashSet<String>,
}

impl Recipient {
    /// An agent that is given Global Memory whole: a private or trusted one, or a reader that is no agent.
    pub fn unrestricted() -> Self {
        Self::default()
    }

    /// A limited agent, given the workspace entries in `shared`.
    pub fn limited(shared: HashSet<String>) -> Self {
        Self { limited: true, shared }
    }

    pub fn is_limited(&self) -> bool {
        self.limited
    }

    /// Whether a limited agent is given the workspace entry `id`.
    pub fn shares(&self, id: &str) -> bool {
        self.shared.contains(id)
    }

    /// The recipient at `level`, with the marked entries from `settings`.
    pub fn at(level: Privacy, settings: &HashMap<String, Value>) -> Self {
        if level == Privacy::Limited {
            Self::limited(shared_ids(settings))
        } else {
            Self::unrestricted()
        }
    }

    /// The recipient for the agent definition `def`: its provider's and its route's level, the lower.
    pub fn for_def(mstore: &Store, settings: &HashMap<String, Value>, def: &AgentDefinition) -> Self {
        let route = launch::choice_of(mstore, &def.id)
            .and_then(|c| catalog::validate(&def.provider, &c.route, &c.model).ok())
            .map(|(route, _)| route.id);
        Self::at(privacy_of(settings, Subject::Agent { provider: &def.provider, route }), settings)
    }

    /// [`Self::for_def`] with the live app settings.
    pub fn for_agent(mstore: &Store, def: &AgentDefinition) -> Self {
        Self::for_def(mstore, &live_settings(), def)
    }

    /// The recipient for the agent whose definition id is `agent_id`; an unknown id is unrestricted.
    pub fn for_agent_id(mstore: &Store, agent_id: &str) -> Self {
        match mstore.agent_def_get(agent_id).ok().flatten() {
            Some(def) => Self::for_agent(mstore, &def),
            None => Self::unrestricted(),
        }
    }

    /// The recipient for the agent running in `block_id`; a block with no agent is unrestricted.
    pub fn for_block(mstore: &Store, settings: &HashMap<String, Value>, block_id: &str) -> Self {
        let def = mstore
            .instance_get_active_for_block(block_id)
            .ok()
            .flatten()
            .and_then(|instance| mstore.agent_def_get(&instance.definition_id).ok().flatten());
        match def {
            Some(def) => Self::for_def(mstore, settings, &def),
            None => Self::unrestricted(),
        }
    }
}

/// The ids of the workspace entries the person marked "share with limited providers".
pub fn shared_ids(settings: &HashMap<String, Value>) -> HashSet<String> {
    settings
        .get(SHARED_SETTING)
        .and_then(Value::as_array)
        .map(|ids| ids.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn settings(pairs: &[(&str, Value)]) -> HashMap<String, Value> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.clone())).collect()
    }

    #[test]
    fn the_marked_ids_are_read_from_the_setting_and_nothing_else_is() {
        let s = settings(&[(SHARED_SETTING, json!(["a", "b", 3, null]))]);
        assert_eq!(shared_ids(&s), ["a", "b"].iter().map(|s| s.to_string()).collect());
        assert!(shared_ids(&HashMap::new()).is_empty());
        assert!(shared_ids(&settings(&[(SHARED_SETTING, json!("a"))])).is_empty());
    }

    #[test]
    fn only_a_limited_level_makes_a_limited_recipient() {
        let s = settings(&[(SHARED_SETTING, json!(["a"]))]);
        let limited = Recipient::at(Privacy::Limited, &s);
        assert!(limited.is_limited() && limited.shares("a") && !limited.shares("b"));
        for level in [Privacy::Trusted, Privacy::Private] {
            assert_eq!(Recipient::at(level, &s), Recipient::unrestricted());
        }
    }
}
