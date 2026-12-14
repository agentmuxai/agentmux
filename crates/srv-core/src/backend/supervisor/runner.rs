// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who runs the judge. Today one runner exists: Claude's small model through the Claude CLI. It does not need the
//! supervised agent to be a Claude agent: for any other harness the call runs on the sign-in of a Claude agent that is
//! signed in on this computer, as an ambient call does (`ambient::cli`). Further runners (a route model, a local one)
//! are chosen here later (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 4).

use crate::ambient::call::CliTarget;
use crate::backend::obj::{self, Block, MetaMapType};
use crate::backend::storage::store::Store;

/// The runner's name in the decision log.
pub const CLAUDE_HAIKU: &str = "claude-haiku";

/// What runs one judgement.
pub struct JudgeTarget {
    pub cli: CliTarget,
    pub runner: &'static str,
    pub model: &'static str,
}

/// The CLI to judge `block`'s turn with: its own when it is a Claude agent, else a signed-in Claude agent's on this
/// computer. `None` when there is none: the Supervisor then has no judge and does nothing.
pub async fn target_for(mstore: &Store, block: &Block) -> Option<JudgeTarget> {
    let own = obj::meta_get_string(&block.meta, "agentProvider", "") == "claude";
    let cli = if own {
        CliTarget::from_meta(&block.meta)?
    } else {
        let blocks = mstore.get_all::<Block>().ok()?;
        let now_ms = agentmux_common::time::now_ms_u64();
        let donor = pick_donor(blocks.iter().map(|b| (b.oid.as_str(), &b.meta)), |id| {
            crate::backend::agent_state::unavailable_of_block(mstore, None, id, now_ms).is_some()
        })?;
        let mut target = CliTarget::from_meta(donor)?;
        // The CLI the host would launch, when it is known; the donor's own path otherwise.
        if let Some(path) = crate::ambient::cli_locator::locate("claude").await {
            target.cli_path = path;
        }
        target
    };
    Some(JudgeTarget { cli, runner: CLAUDE_HAIKU, model: crate::ambient::cli::AMBIENT_MODEL })
}

/// The Claude agent whose sign-in a judgement of another harness's agent runs on: a native Claude agent on its own
/// sign-in (not on a model server or a model route, which an ambient call never uses), whose account is not out of quota or
/// signed out. The first by pane id, so the same one is used while it stays eligible.
pub(crate) fn pick_donor<'a>(
    blocks: impl Iterator<Item = (&'a str, &'a MetaMapType)>,
    unavailable: impl Fn(&str) -> bool,
) -> Option<&'a MetaMapType> {
    let mut eligible: Vec<(&str, &MetaMapType)> = blocks
        .filter(|(_, meta)| obj::meta_get_string(meta, "agentProvider", "") == "claude")
        .filter(|(_, meta)| !obj::meta_get_string(meta, "cmd", "").is_empty())
        .filter(|(_, meta)| crate::backend::container::container_of_meta(meta).is_none())
        .filter(|(_, meta)| !crate::ambient::cli::recovery_skips(meta))
        .filter(|(id, _)| !unavailable(id))
        .collect();
    eligible.sort_by(|a, b| a.0.cmp(b.0));
    eligible.first().map(|(_, meta)| *meta)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(provider: &str, cmd: &str) -> MetaMapType {
        let mut m = MetaMapType::new();
        m.insert("agentProvider".into(), json!(provider));
        m.insert("cmd".into(), json!(cmd));
        m
    }

    #[test]
    fn the_donor_is_a_native_claude_agent_on_its_own_sign_in_that_can_run() {
        let own_server = {
            let mut m = meta("claude", "claude");
            m.insert("cmd:env".into(), json!({ "ANTHROPIC_BASE_URL": "http://192.0.2.68:11434" }));
            m
        };
        let codex = meta("codex", "codex");
        let no_cli = meta("claude", "");
        let limited = meta("claude", "claude-limited");
        let good_b = meta("claude", "claude-b");
        let good_a = meta("claude", "claude-a");
        let blocks = [("p1", &own_server), ("p2", &codex), ("p3", &no_cli), ("p4", &limited), ("p6", &good_b), ("p5", &good_a)];
        let donor = pick_donor(blocks.iter().copied(), |id| id == "p4").expect("a donor");
        assert_eq!(obj::meta_get_string(donor, "cmd", ""), "claude-a", "the first eligible by pane id");
        assert!(pick_donor(blocks.iter().copied(), |_| true).is_none(), "none can run");
        assert!(pick_donor([("p2", &codex)].into_iter(), |_| false).is_none(), "no Claude agent");
    }
}
