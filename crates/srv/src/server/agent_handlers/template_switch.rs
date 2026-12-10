// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent on a removed harness, or one another harness has replaced (Gemini CLI, replaced by Antigravity CLI), offered a way on:
//! a copy of it on a harness AgentMux offers.
//!
//! The agent keeps its provider for good (`check_provider_unchanged`) and its history is read with the format that
//! provider wrote, so the move is a copy: the new agent has the old one's content, skills and settings on the chosen
//! harness, and the old one stays until the person deletes it, with its history.

use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;

/// A copy of `source_id`, an agent on a removed or replaced harness, on `provider`, a harness AgentMux offers. Named `Name (provider)`.
/// What belongs to the removed harness (its flags, its vendor URL) is not carried. The caller publishes `AgentsChanged`.
pub(crate) fn switch_removed_harness(
    mstore: &Store,
    id_store: &Store,
    identity_store: &Store,
    source_id: &str,
    provider: &str,
) -> Result<AgentDefinition, String> {
    let source = mstore
        .agent_def_list()
        .map_err(|e| format!("forkagentdefinition: {e}"))?
        .into_iter()
        .find(|a| a.id == source_id)
        .ok_or_else(|| format!("forkagentdefinition: source not found: {source_id}"))?;
    let from = id_store.resolve_effective_provider_id(&source);
    if crate::backend::providers::retired_reason(&from).is_none() && crate::backend::providers::superseded_by(&from).is_none() {
        return Err(format!("forkagentdefinition: {} is not on a removed or replaced harness, so it keeps its own", source.name));
    }
    let to = crate::backend::providers::get_provider(provider)
        .ok_or_else(|| format!("forkagentdefinition: {provider} is not a harness AgentMux offers"))?;
    let label = format!("{} ({})", source.name, to.id);
    let mut copy = super::template::fork_definition(mstore, id_store, identity_store, source_id, &label)?;
    copy.provider = to.id.to_string();
    copy.provider_flags = String::new();
    copy.model_vendor_base_url = String::new();
    mstore.agent_def_update(&mut copy).map_err(|e| format!("forkagentdefinition: {e}"))?;
    Ok(copy)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::storage::agents::test_agent_def;
    use crate::server::tests::test_state;

    fn user_agent(state: &crate::server::AppState, id: &str, name: &str, provider: &str) {
        let mut def = test_agent_def(id, name, provider, "host", 0, "");
        def.is_seeded = 0;
        def.provider_flags = "--flag-of-the-old-harness".into();
        state.mstore.agent_def_insert(&mut def).unwrap();
    }

    fn switch(state: &crate::server::AppState, id: &str, to: &str) -> Result<AgentDefinition, String> {
        switch_removed_harness(&state.mstore, &state.id_store, &state.identity_store, id, to)
    }

    #[tokio::test]
    async fn an_agent_on_a_removed_harness_is_copied_onto_an_offered_one_and_the_old_one_stays() {
        let state = test_state();
        user_agent(&state, "old-kimi", "Scribe", "kimi");
        let copy = switch(&state, "old-kimi", "claude").unwrap();
        assert_eq!(copy.provider, "claude");
        assert_eq!(copy.name, "Scribe (claude)");
        assert_eq!(copy.provider_flags, "", "the old harness's flags are not carried");
        let stored = state.mstore.agent_def_list().unwrap();
        assert_eq!(stored.iter().find(|a| a.id == copy.id).unwrap().provider, "claude");
        let old = stored.iter().find(|a| a.id == "old-kimi").unwrap();
        assert_eq!(old.provider, "kimi", "the removed-harness agent keeps its provider and its history");
    }

    #[tokio::test]
    async fn an_agent_on_a_replaced_harness_can_move_to_its_replacement_and_keeps_working_where_it_is() {
        let state = test_state();
        user_agent(&state, "old-gemini", "Vexa", "gemini");
        let copy = switch(&state, "old-gemini", "agy").unwrap();
        assert_eq!((copy.provider.as_str(), copy.name.as_str()), ("agy", "Vexa (agy)"));
        let old = state.mstore.agent_def_list().unwrap().into_iter().find(|a| a.id == "old-gemini").unwrap();
        assert_eq!(old.provider, "gemini", "the agent on the replaced harness is untouched, with its history");
    }

    #[tokio::test]
    async fn only_an_agent_on_a_removed_harness_can_move_and_only_to_an_offered_one() {
        let state = test_state();
        user_agent(&state, "live", "Live", "claude");
        user_agent(&state, "old-aider", "Old", "aider");
        assert!(switch(&state, "live", "gemini").unwrap_err().contains("not on a removed or replaced harness"));
        assert!(switch(&state, "old-aider", "goose").unwrap_err().contains("not a harness AgentMux offers"));
        assert!(switch(&state, "old-aider", "nonsense").is_err());
        assert!(switch(&state, "missing", "claude").unwrap_err().contains("source not found"));
        assert_eq!(state.mstore.agent_def_list().unwrap().len(), 2, "nothing was made by a refusal");
    }
}
