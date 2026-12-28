// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where AgentMux compacts an agent it compacts itself, which is an agent on an ACP harness: the agent's own
//! `compact_at`, else its harness's `agent:compactat:<harness>`, else `agent:compactat`. Claude Code agents are not
//! covered: `agent:compactat` goes into their own settings (`providers::seed_auto_compact_window`).
//!
//! The point is used three ways: the `/compact` AgentMux sends after a turn, DeepSeek Harness's `thresholdRatio`
//! (`acp_prelaunch`) and, when the agent or its harness names one, Antigravity's own point ([`carry_env`]).

use std::collections::HashMap;

use super::obj::{Block, MetaMapType};
use super::providers::{self, ControllerType};
use super::storage::store::Store;

/// The agent definition's content that holds one agent's own point, in tokens.
pub const CONTENT_TYPE: &str = "agent:compact_at";

/// The lowest point but 0: under this a harness would compact again before it got anywhere.
pub const MIN_COMPACT_AT: u64 = 50_000;

/// Antigravity's own compaction point (`agy acp` 1.5.32 and later).
const AGY_ENV: &str = "AGY_CLI_AUTO_COMPACT_OVERRIDE";

/// Who named a point.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointSource {
    Agent,
    Harness,
    Default,
}

impl PointSource {
    pub fn as_str(self) -> &'static str {
        match self {
            PointSource::Agent => "agent",
            PointSource::Harness => "harness",
            PointSource::Default => "default",
        }
    }
}

/// `at` tokens; 0 leaves the harness's own point, and AgentMux compacts nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompactPoint {
    pub at: u64,
    pub from: PointSource,
}

/// Whether AgentMux compacts agents of `harness`.
pub fn takes(harness: &str) -> bool {
    providers::get_provider(providers::resolve_provider_alias(harness)).is_some_and(|p| p.controller_type == ControllerType::Acp)
}

/// Whether `value` can be a point.
pub fn valid(value: u64) -> bool {
    value == 0 || value >= MIN_COMPACT_AT
}

/// The agent `uid`'s own point, when it has one.
pub fn own(store: &Store, uid: &str) -> Option<u64> {
    store.agent_content_get(uid, CONTENT_TYPE).ok().flatten()?.content.parse::<u64>().ok().filter(|v| valid(*v))
}

/// Set the agent `uid`'s own point, or with `None` take it away.
pub fn set(store: &Store, uid: &str, at: Option<u64>) -> Result<(), String> {
    let Some(at) = at else {
        return store.agent_content_delete(uid, CONTENT_TYPE).map(|_| ()).map_err(|e| e.to_string());
    };
    let content = super::storage::AgentContent {
        agent_id: uid.to_string(),
        content_type: CONTENT_TYPE.to_string(),
        content: at.to_string(),
        updated_at: agentmux_common::time::now_ms(),
    };
    store.agent_content_set(&content).map_err(|e| e.to_string())
}

/// The agent's own over its harness's over the default. A harness value that can't be a point is passed over.
fn resolve(own: Option<u64>, harness: Option<u64>, default: u64) -> CompactPoint {
    if let Some(at) = own {
        return CompactPoint { at, from: PointSource::Agent };
    }
    match harness.filter(|v| valid(*v)) {
        Some(at) => CompactPoint { at, from: PointSource::Harness },
        None => CompactPoint { at: default, from: PointSource::Default },
    }
}

/// The point now for the agent `uid` on `harness`.
pub fn point(store: Option<&Store>, uid: Option<&str>, harness: &str) -> CompactPoint {
    let key = format!("{}:{}", providers::SETTING_COMPACT_AT, providers::resolve_provider_alias(harness));
    let own = store.zip(uid).and_then(|(store, uid)| own(store, uid));
    resolve(own, providers::live_setting_u64(&key), providers::compact_at_setting())
}

/// [`point`] for the agent a pane's meta names.
pub fn point_for_meta(store: Option<&Store>, meta: &MetaMapType) -> CompactPoint {
    let harness = super::obj::meta_get_string(meta, "agentProvider", "");
    let uid = super::obj::block_meta_agent_id(meta).map(str::trim).filter(|s| !s.is_empty());
    point(store, uid, &harness)
}

/// [`point_for_meta`] of the pane `block_id`.
pub fn point_for_block(store: Option<&Store>, block_id: &str) -> CompactPoint {
    let block = store.and_then(|s| s.get::<Block>(block_id).ok().flatten());
    point_for_meta(store, &block.map(|b| b.meta).unwrap_or_default())
}

/// Antigravity compacts by itself, also in the middle of a turn: a point the agent or its harness names becomes its
/// own. The default is left to AgentMux's `/compact`, and a value the agent's environment already has stays.
pub fn carry_env(env: &mut HashMap<String, String>, harness: &str, point: CompactPoint) {
    if providers::resolve_provider_alias(harness) != "agy" || point.from == PointSource::Default || point.at == 0 {
        return;
    }
    env.entry(AGY_ENV.to_string()).or_insert_with(|| point.at.to_string());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_agents_own_point_is_over_its_harnesss_which_is_over_the_default() {
        let of = |own, harness| {
            let p = resolve(own, harness, 600_000);
            (p.at, p.from.as_str())
        };
        assert_eq!(of(None, None), (600_000, "default"));
        assert_eq!(of(None, Some(150_000)), (150_000, "harness"));
        assert_eq!(of(Some(120_000), Some(150_000)), (120_000, "agent"));
        assert_eq!(of(Some(0), Some(150_000)), (0, "agent"), "0 is the harness's own");
        assert_eq!(of(None, Some(20_000)), (600_000, "default"), "a setting under the least is passed over");
    }

    #[test]
    fn only_acp_harnesses_are_compacted_by_agentmux() {
        for harness in ["agy", "dsh", "grok", "opencode"] {
            assert!(takes(harness), "{harness}");
        }
        for harness in ["claude", "codex", "muse", "", "nothing"] {
            assert!(!takes(harness), "{harness:?}");
        }
    }

    #[test]
    fn antigravity_is_given_a_named_point_and_keeps_one_it_already_has() {
        let env_of = |harness: &str, at, from, had: Option<&str>| {
            let mut env: HashMap<String, String> = had.map(|v| (AGY_ENV.to_string(), v.to_string())).into_iter().collect();
            carry_env(&mut env, harness, CompactPoint { at, from });
            env.get(AGY_ENV).cloned()
        };
        assert_eq!(env_of("agy", 150_000, PointSource::Agent, None).as_deref(), Some("150000"));
        assert_eq!(env_of("agy", 150_000, PointSource::Harness, None).as_deref(), Some("150000"));
        assert_eq!(env_of("agy", 150_000, PointSource::Agent, Some("200K")).as_deref(), Some("200K"));
        assert_eq!(env_of("agy", 600_000, PointSource::Default, None), None);
        assert_eq!(env_of("agy", 0, PointSource::Agent, None), None);
        assert_eq!(env_of("grok", 150_000, PointSource::Agent, None), None);
    }
}
