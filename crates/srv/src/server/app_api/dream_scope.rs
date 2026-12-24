// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which agents the automatic dream triggers may dream: the person's `dreams:groups` and `dreams:never` settings read
//! against what is true of each agent (SPEC_DREAMS_ANY_RUNNER_HARNESS_MODEL_CREDENTIAL §3). A dream a person asks for
//! is never held back by them.

use std::collections::HashMap;

use serde_json::Value;

use super::AppState;
use crate::backend::agent_seat::effective_seat_by_id;
use crate::backend::memory::dream_groups::{never_ids, parse_groups, place, Facts, Group, Place, SETTING_GROUPS, SETTING_NEVER};
use crate::backend::model_gateway::{catalog, launch};
use crate::backend::runtime_adapter::RuntimeKind;
use crate::backend::storage::AgentDefinition;
use agentmux_srv_core::privacy::{privacy_of, Subject};

/// What the selectors are asked about `def`, from the agent's own record and the person's settings.
pub(crate) fn facts_of(state: &AppState, settings: &HashMap<String, Value>, def: &AgentDefinition) -> Facts {
    facts_with(state, settings, def, || {
        let rows = crate::server::agent_runtime::list(state, agentmux_common::time::now_ms_u64());
        rows.into_iter().find(|r| r.agent_id == def.id).and_then(|r| r.model_id.or(r.model_label)).unwrap_or_default()
    })
}

/// [`facts_of`] for a caller that has read what `Agents list` shows already: `listed` answers the model shown for `def`, and is
/// asked only for an agent on its harness's own sign-in, which has no route model of its own to read.
pub(crate) fn facts_with(state: &AppState, settings: &HashMap<String, Value>, def: &AgentDefinition, listed: impl FnOnce() -> String) -> Facts {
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
        model: choice.map(|c| c.model).filter(|m| !m.is_empty()).unwrap_or_else(listed),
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
    // What an agent on its own sign-in shows as its model comes off `Agents list`, which is built for every agent, and this is
    // asked of each in turn: it is read only when a group asks about models.
    let facts = if asks_model(&groups) { facts_of(state, settings, def) } else { facts_with(state, settings, def, String::new) };
    place(&groups, &facts)
}

/// Whether any of `groups` includes or excludes agents by their model.
fn asks_model(groups: &[Group]) -> bool {
    groups.iter().flat_map(|g| g.selector.include.iter().chain(&g.selector.exclude)).any(|c| c.model.is_some())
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
