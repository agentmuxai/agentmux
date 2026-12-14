// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Who runs the judge (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 4). Three runners exist: Claude's
//! small model through the Claude CLI, a model on a route the person set up (`remote::RouteJudges`), and a model server on
//! this computer or the person's network. `supervisor:judge` chooses; `auto` takes the first that is there, in that order.
//!
//! The Claude runner does not need the supervised agent to be a Claude agent: for any other harness the call runs on the
//! sign-in of a Claude agent that is signed in on this computer, as an ambient call does (`ambient::cli`).

use crate::ambient::call::CliTarget;
use crate::backend::local_models::LocalModel;
use crate::backend::obj::{self, Block, MetaMapType};
use crate::backend::storage::store::Store;

use super::remote;
use super::settings::{JudgeChoice, JudgeSettings};

/// The runners' names in the decision log.
pub const CLAUDE_HAIKU: &str = "claude-haiku";
pub const ROUTE_MODEL: &str = "route-model";
pub const LOCAL_MODEL: &str = "local-model";

/// What the pane says when no runner can judge it.
pub const NO_JUDGE: &str = "No judge is available: sign in a Claude agent, or name a route model or a local model in the Supervisor's settings (supervisor:judge).";

/// What one judgement asks.
pub enum Ask {
    Cli(CliTarget),
    Route { route: String, model: String },
    Local { base: String, model: String },
}

/// What runs one judgement.
pub struct JudgeTarget {
    pub ask: Ask,
    pub runner: &'static str,
    pub model: String,
}

/// The runner to judge `block`'s turn with, as `supervisor:judge` says; `None` when there is none: the Supervisor then has
/// no judge and does nothing.
pub async fn target_for(mstore: &Store, block: &Block) -> Option<JudgeTarget> {
    let chosen = JudgeSettings::current();
    match chosen.choice {
        JudgeChoice::Claude => claude_target(mstore, block).await,
        JudgeChoice::Route => route_target(&chosen),
        JudgeChoice::Local => local_target(&chosen, false).await,
        JudgeChoice::Auto => {
            if let Some(target) = claude_target(mstore, block).await {
                return Some(target);
            }
            match route_target(&chosen) {
                Some(target) => Some(target),
                None => local_target(&chosen, true).await,
            }
        }
    }
}

/// Claude's small model through the CLI: the pane's own when it is a Claude agent, else a signed-in Claude agent's on this
/// computer.
async fn claude_target(mstore: &Store, block: &Block) -> Option<JudgeTarget> {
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
    Some(JudgeTarget { ask: Ask::Cli(cli), runner: CLAUDE_HAIKU, model: crate::ambient::cli::AMBIENT_MODEL.to_string() })
}

/// The route model the settings name, when the route can be asked it now.
fn route_target(chosen: &JudgeSettings) -> Option<JudgeTarget> {
    let routes = remote::route_judges()?;
    route_target_with(chosen, |route, model| routes.ready(route, model))
}

fn route_target_with(chosen: &JudgeSettings, ready: impl Fn(&str, &str) -> bool) -> Option<JudgeTarget> {
    let (route, model) = (chosen.route.as_str(), chosen.model.as_str());
    if route.is_empty() || model.is_empty() || !ready(route, model) {
        return None;
    }
    Some(JudgeTarget { ask: Ask::Route { route: route.to_string(), model: model.to_string() }, runner: ROUTE_MODEL, model: format!("{route}/{model}") })
}

/// The model server the settings name, else (not under `auto`, which uses only one the person named) the first model found
/// on this computer, or the one `supervisor:judge:model` names among them.
async fn local_target(chosen: &JudgeSettings, named_only: bool) -> Option<JudgeTarget> {
    let found = if chosen.local.is_empty() && !named_only { crate::backend::local_models::discover().await } else { Vec::new() };
    local_target_with(chosen, &found, &crate::backend::model_gateway::own_endpoint::srv_addresses())
}

fn local_target_with(chosen: &JudgeSettings, found: &[LocalModel], own: &[String]) -> Option<JudgeTarget> {
    let (base, model) = if !chosen.local.is_empty() {
        if chosen.model.is_empty() || remote::local_problem(&chosen.local, own).is_some() {
            return None;
        }
        (chosen.local.clone(), chosen.model.clone())
    } else {
        let pick = found.iter().find(|m| chosen.model.is_empty() || m.id == chosen.model)?;
        (pick.base_url.clone(), pick.id.clone())
    };
    Some(JudgeTarget { ask: Ask::Local { base, model: model.clone() }, runner: LOCAL_MODEL, model })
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

    fn settings(choice: JudgeChoice, route: &str, model: &str, local: &str) -> JudgeSettings {
        JudgeSettings { choice, route: route.into(), model: model.into(), local: local.into() }
    }

    fn found(id: &str, base: &str) -> LocalModel {
        LocalModel { source: "ollama".into(), id: id.into(), base_url: base.into() }
    }

    #[test]
    fn a_route_model_is_used_only_when_it_is_named_and_the_route_can_be_asked() {
        let ready = |route: &str, model: &str| route == "openrouter" && model == "small";
        let named = settings(JudgeChoice::Route, "openrouter", "small", "");
        let target = route_target_with(&named, ready).expect("ready");
        assert_eq!((target.runner, target.model.as_str()), (ROUTE_MODEL, "openrouter/small"));
        assert!(matches!(target.ask, Ask::Route { .. }));
        assert!(route_target_with(&settings(JudgeChoice::Route, "openrouter", "other", ""), ready).is_none(), "a model the route does not serve");
        assert!(route_target_with(&settings(JudgeChoice::Route, "", "small", ""), ready).is_none(), "no route named");
        assert!(route_target_with(&settings(JudgeChoice::Route, "openrouter", "", ""), ready).is_none(), "no model named");
    }

    #[test]
    fn a_local_model_is_the_server_the_person_named_else_one_found_on_this_computer() {
        let own = vec!["http://127.0.0.1:4000".to_string()];
        let on_this_computer = [found("llama3.2:1b", "http://127.0.0.1:11434"), found("qwen3:4b", "http://127.0.0.1:11434")];
        let first = local_target_with(&settings(JudgeChoice::Local, "", "", ""), &on_this_computer, &own).unwrap();
        assert_eq!((first.runner, first.model.as_str()), (LOCAL_MODEL, "llama3.2:1b"), "the first found");
        let named = local_target_with(&settings(JudgeChoice::Local, "", "qwen3:4b", ""), &on_this_computer, &own).unwrap();
        assert_eq!(named.model, "qwen3:4b");
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "gone", ""), &on_this_computer, &own).is_none());
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "", ""), &[], &own).is_none(), "none found");
        // A server the person named needs its model named too, and an address the conversation may go to.
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "", "http://127.0.0.1:1234"), &[], &own).is_none(), "no model named");
        let near = local_target_with(&settings(JudgeChoice::Local, "", "m", "http://127.0.0.1:1234"), &[], &own).unwrap();
        assert!(matches!(&near.ask, Ask::Local { base, .. } if base == "http://127.0.0.1:1234"));
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "m", "http://203.0.113.9:1234"), &[], &own).is_none(), "a public address");
        assert!(local_target_with(&settings(JudgeChoice::Local, "", "m", "http://127.0.0.1:4000"), &[], &own).is_none(), "srv itself");
    }
}
