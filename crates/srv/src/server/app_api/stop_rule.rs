// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who may stop whom, in one place. `Stop agents` (`fleet::fleet_close_agents_with_override`) and the service route's
//! `QuitAgent`/`ShutdownAgent` (`service::stop_requests`) both ask an agent's pane to close behind the person's
//! countdown; both ask this module whether the target is one the asker may ask about.
//!
//! The rule: a target is refused when it is not an agent's pane, or when it is the asker's own. "Own" is by agent, not
//! by tab: the block the asker asked from, and any pane whose agent is the asker (its id or its name), however many tabs
//! are stacked beside it. A tab stacked beside the asker's that holds a different agent is that agent's, so it may be
//! asked about, and only that tab closes.

use crate::server::AppState;

/// Why a target may not be asked about, with the pointer each entry point shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Refusal {
    /// The asker's own pane: ending one's own session is `Stop` with action `self`.
    OwnBlock,
    /// A pane that is not an agent's: closing it is `Stop` with action `pane`.
    NotAnAgentPane,
}

impl Refusal {
    pub(crate) fn pointer(self) -> &'static str {
        match self {
            Refusal::OwnBlock => "your own block: to end your own session use Stop with action \"self\"",
            Refusal::NotAnAgentPane => "not an agent pane: close it with Stop with action \"pane\"",
        }
    }
}

/// The agent asking: the names its panes carry (its id and its slug), and the block it asked from, when known.
pub(crate) struct Asker<'a> {
    names: Vec<String>,
    block: Option<&'a str>,
}

impl<'a> Asker<'a> {
    pub(crate) fn new(names: impl IntoIterator<Item = String>, block: Option<&'a str>) -> Self {
        Self { names: names.into_iter().filter(|n| !n.is_empty()).collect(), block }
    }

    /// The asker `slug` names, as `Stop agents` knows it: by its slug, and by its id when srv has an agent of that slug.
    pub(crate) fn by_slug(state: &AppState, slug: &str, block: Option<&'a str>) -> Self {
        let id = state.mstore.instance_get_by_slug(slug).ok().flatten().map(|inst| inst.id);
        Self::new([slug.to_string()].into_iter().chain(id), block)
    }

    /// Whether the agent in `block_id` is this asker.
    pub(crate) fn owns(&self, state: &AppState, block_id: &str) -> bool {
        agent_of(state, block_id).is_some_and(|owner| self.names.iter().any(|n| *n == owner))
    }
}

/// The agent a pane belongs to.
pub(crate) fn agent_of(state: &AppState, block_id: &str) -> Option<String> {
    use crate::backend::obj::Block;
    let from_meta = || {
        let block = state.mstore.get::<Block>(block_id).ok().flatten()?;
        Some(crate::backend::obj::meta_get_string(&block.meta, "agentId", "")).filter(|id| !id.is_empty())
    };
    state.reactive_handler.get_agent_by_block(block_id).map(|a| a.agent_id).or_else(from_meta)
}

/// Why `target_block`, a pane on this instance, may not be asked about by `asker`; `None` when it may.
pub(crate) fn refusal(state: &AppState, target_block: &str, asker: &Asker) -> Option<Refusal> {
    if asker.block == Some(target_block) {
        return Some(Refusal::OwnBlock);
    }
    if !crate::sagas::orphan_reaper::is_agent_block(state, target_block) {
        return Some(Refusal::NotAnAgentPane);
    }
    asker.owns(state, target_block).then_some(Refusal::OwnBlock)
}
