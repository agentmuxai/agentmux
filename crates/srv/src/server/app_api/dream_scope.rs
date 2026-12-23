// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agents the automatic dream triggers may dream: the person's `dreams:groups` and `dreams:never` settings read
//! against what is true of each agent (SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL §3). A dream a person asks for
//! is never held back by them.

use std::collections::HashMap;

use serde_json::Value;

use super::AppState;
use crate::backend::agent_seat::effective_seat_by_id;
use crate::backend::memory::dream_groups::{never_ids, parse_groups, place, Facts, Place, SETTING_GROUPS, SETTING_NEVER};
use crate::backend::model_gateway::{catalog, launch};
use crate::backend::runtime_adapter::RuntimeKind;
use crate::backend::storage::AgentDefinition;
use agentmux_srv_core::privacy::{privacy_of, Subject};

/// What the selectors are asked about `def`, from the agent's own record and the person's settings.
pub(crate) fn facts_of(state: &AppState, settings: &HashMap<String, Value>, def: &AgentDefinition) -> Facts {
    let choice = launch::choice_of(&state.mstore, &def.id);
    let route = choice.as_ref().and_then(|c| catalog::validate(&def.provider, &c.route, &c.model).ok()).map(|(route, _)| route.id);
    let seat = effective_seat_by_id(&state.mstore, &def.id)
        .map(|s| [Some(s.role), s.qualifier, s.area].into_iter().flatten().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    let id = if def.slug.is_empty() { def.id.clone() } else { def.slug.clone() };
    let never = never_ids(settings.get(SETTING_NEVER));
    Facts {
        never: never.contains(&id) || never.contains(&def.id),
        id,
        definition_id: def.id.clone(),
        provider: def.provider.clone(),
        container: def.runtime() == RuntimeKind::Container,
        seat,
        model: choice.map(|c| c.model).unwrap_or_default(),
        host: state.hostname.clone(),
        privacy: privacy_of(settings, Subject::Agent { provider: &def.provider, route }),
        // Dream groups do not read these (parse_groups refuses a clause that asks), so they stay empty here.
        state: String::new(),
        account_id: String::new(),
        account_label: String::new(),
        groups: Vec::new(),
    }
}

/// Where `def` stands under the groups in `settings`. A groups setting that cannot be read leaves the agent dreaming as
/// it did before the setting existed, so a typo in it does not stop every dream.
pub(crate) fn place_in(state: &AppState, settings: &HashMap<String, Value>, def: &AgentDefinition) -> Place {
    let groups = match parse_groups(settings.get(SETTING_GROUPS)) {
        Ok(groups) => groups,
        Err(e) => {
            tracing::warn!("dream.scope: {e}; every agent is treated as in scope");
            Vec::new()
        }
    };
    place(&groups, &facts_of(state, settings, def))
}

/// The refusal for an automatic dream of `def`, or `None` when it may dream.
pub(crate) fn refusal(state: &AppState, def: &AgentDefinition) -> Option<String> {
    refusal_in(state, &state.config_watcher.get_settings().extra, def)
}

fn refusal_in(state: &AppState, settings: &HashMap<String, Value>, def: &AgentDefinition) -> Option<String> {
    match place_in(state, settings, def) {
        Place::Never => Some(format!("{} is marked never to dream", def.name)),
        Place::Outside => Some(format!("no dream group includes {}", def.name)),
        Place::Implicit | Place::Group { .. } => None,
    }
}

#[cfg(test)]
#[path = "tests/dream_scope_tests.rs"]
mod tests;
