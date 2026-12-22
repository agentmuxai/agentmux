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
    /// Whose sign-in a CLI judge runs on, for the logs: [`OWN_SIGN_IN`], or the donor agent's id. Empty for a model
    /// route or a local model.
    pub account: String,
}

/// [`JudgeTarget::account`] for a Claude pane judged on its own sign-in.
pub const OWN_SIGN_IN: &str = "its own sign-in";

/// The runner to judge `block`'s turn with, as `supervisor:judge` says; `None` when there is none: the Supervisor then has
/// no judge and does nothing.
pub async fn target_for(mstore: &Store, block: &Block) -> Option<JudgeTarget> {
    let chosen = JudgeSettings::current();
    match chosen.choice {
        JudgeChoice::Claude => claude_target(mstore, block).await,
        JudgeChoice::Route => route_target(&chosen),
        JudgeChoice::Local => local_target(&chosen, false).await,
        JudgeChoice::Auto => {
            // A pane on a model server of its own is not judged through the Claude CLI under `auto`: its own CLI would only
            // refuse (`ambient_env`), and a Claude sign-in is not its conversation's place. The route model or the local
            // model the settings name still can judge it. `supervisor:judge` set to `claude` keeps the own target, whose
            // call says why it cannot run.
            if !kept_off_anthropic(block) {
                if let Some(target) = claude_target(mstore, block).await {
                    return Some(target);
                }
            }
            match route_target(&chosen) {
                Some(target) => Some(target),
                None => local_target(&chosen, true).await,
            }
        }
    }
}

/// Claude's small model through the CLI: the pane's own when it is a Claude agent on a Claude account that can run, else a
/// signed-in Claude agent's on this computer.
async fn claude_target(mstore: &Store, block: &Block) -> Option<JudgeTarget> {
    let own = obj::meta_get_string(&block.meta, "agentProvider", "") == "claude";
    // A pane pointed at a model server of its own is never judged on a Claude sign-in instead (its conversation was kept off
    // Anthropic on purpose): its own target stands, and its call says why it cannot run.
    if own && crate::ambient::cli::has_own_model_server(&block.meta) {
        return Some(cli_target(CliTarget::from_meta(&block.meta)?, OWN_SIGN_IN.to_string()));
    }
    // A pane on a model route has no live Claude account of its own: what its config folder still holds is the sign-in it had
    // before it moved, which is expired or another person's, and a call on it only fails. A donor's account judges it, else
    // the route model the settings name.
    // Nor does a pane in a container run its own CLI on this computer, as a donor never is one (`pick_donor`).
    let in_container = crate::backend::container::container_of_meta(&block.meta).is_some();
    if own && !crate::ambient::cli::on_model_route(&block.meta) && !in_container && !own_account_unavailable(mstore, block) {
        let cli = CliTarget::from_meta(&block.meta)?;
        return Some(cli_target(cli, OWN_SIGN_IN.to_string()));
    }
    donor_target(mstore, Some(&block.oid)).await
}

/// Whether the pane is a Claude agent pointed at a model server of its own: its conversation was kept off Anthropic on
/// purpose, so no Claude sign-in judges it, and its own CLI cannot make the call.
fn kept_off_anthropic(block: &Block) -> bool {
    obj::meta_get_string(&block.meta, "agentProvider", "") == "claude" && crate::ambient::cli::has_own_model_server(&block.meta)
}

/// Whether the pane's own Claude account is out of quota or signed out, so a call on it would only be refused.
fn own_account_unavailable(mstore: &Store, block: &Block) -> bool {
    crate::backend::agent_state::unavailable_of_block(mstore, None, &block.oid, agentmux_common::time::now_ms_u64()).is_some()
}

fn cli_target(cli: CliTarget, account: String) -> JudgeTarget {
    JudgeTarget { ask: Ask::Cli(cli), runner: CLAUDE_HAIKU, model: crate::ambient::cli::AMBIENT_MODEL.to_string(), account }
}

/// Another signed-in Claude agent's sign-in on this computer (never `exclude`'s own pane), when there is one.
async fn donor_target(mstore: &Store, exclude: Option<&str>) -> Option<JudgeTarget> {
    let blocks = mstore.get_all::<Block>().ok()?;
    let now_ms = agentmux_common::time::now_ms_u64();
    let donor = pick_donor(blocks.iter().map(|b| (b.oid.as_str(), &b.meta)), |id| {
        exclude == Some(id) || crate::backend::agent_state::unavailable_of_block(mstore, None, id, now_ms).is_some()
    })?;
    let mut target = CliTarget::from_meta(donor)?;
    // The CLI the host would launch, when it is known; the donor's own path otherwise.
    if let Some(path) = crate::ambient::cli_locator::locate("claude").await {
        target.cli_path = path;
    }
    let who = obj::meta_get_string(donor, "agentId", "");
    Some(cli_target(target, if who.is_empty() { "a donor agent".to_string() } else { who }))
}

/// Where the second try of a judgement goes when the first, through the Claude CLI, failed (a sign-in that expired, a stale
/// saved environment, a refused token: it would fail again): on the pane's own sign-in, a donor's; then, as `auto` orders them,
/// the route model or a model server the settings name. `None` when the first try was not through the CLI, the pane is on a
/// model server of its own, or there is no other runner.
pub async fn retry_target(mstore: &Store, block: &Block, failed: &JudgeTarget) -> Option<JudgeTarget> {
    if !matches!(failed.ask, Ask::Cli(_)) || crate::ambient::cli::has_own_model_server(&block.meta) {
        return None;
    }
    if failed.account == OWN_SIGN_IN && !crate::ambient::cli::on_model_route(&block.meta) {
        if let Some(donor) = donor_target(mstore, Some(&block.oid)).await {
            return Some(donor);
        }
    }
    let chosen = JudgeSettings::current();
    if chosen.choice != JudgeChoice::Auto {
        return None;
    }
    match route_target(&chosen) {
        Some(target) => Some(target),
        None => local_target(&chosen, true).await,
    }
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
    Some(JudgeTarget { ask: Ask::Route { route: route.to_string(), model: model.to_string() }, runner: ROUTE_MODEL, model: format!("{route}/{model}"), account: String::new() })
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
    Some(JudgeTarget { ask: Ask::Local { base, model: model.clone() }, runner: LOCAL_MODEL, model, account: String::new() })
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

    fn pane(store: &Store, id: &str, agent: &str, cmd: &str) -> Block {
        let mut m = meta("claude", cmd);
        m.insert("agentId".into(), json!(agent));
        let mut block = Block { oid: id.to_string(), meta: m, ..Default::default() };
        store.insert(&mut block).unwrap();
        block
    }

    /// A call on the pane's own sign-in that failed is tried again on another Claude agent's, never on the pane's own.
    #[tokio::test]
    async fn a_failed_own_sign_in_is_retried_on_another_agents() {
        let store = Store::open_in_memory().unwrap();
        let own = pane(&store, "p-own", "loap", "claude-own");
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        let failed = cli_target(CliTarget::from_meta(&own.meta).unwrap(), OWN_SIGN_IN.to_string());
        let retry = retry_target(&store, &own, &failed).await.expect("another Claude agent can judge");
        assert_eq!(retry.account, "loap-3");
        assert!(matches!(retry.ask, Ask::Cli(_)));
    }

    #[tokio::test]
    async fn a_retry_goes_elsewhere_only_from_a_pane_judged_on_its_own_sign_in() {
        let store = Store::open_in_memory().unwrap();
        let own = pane(&store, "p-own", "loap", "claude-own");
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        // Already on a donor, and no route or local model named: nothing else to ask.
        let on_donor = cli_target(CliTarget::from_meta(&own.meta).unwrap(), "loap-3".to_string());
        assert!(retry_target(&store, &own, &on_donor).await.is_none());
        // A route model or a local model is asked again as it was.
        let route = route_target_with(&settings(JudgeChoice::Route, "openrouter", "small", ""), |_, _| true).unwrap();
        assert!(retry_target(&store, &own, &route).await.is_none());
        // No other Claude agent: nothing to retry on.
        let alone_store = Store::open_in_memory().unwrap();
        let alone = pane(&alone_store, "p-alone", "loap", "claude-own");
        let failed = cli_target(CliTarget::from_meta(&alone.meta).unwrap(), OWN_SIGN_IN.to_string());
        assert!(retry_target(&alone_store, &alone, &failed).await.is_none(), "the pane's own account is never the second try");
    }

    /// A pane on a model route keeps the Claude sign-in it had before it moved, which is dead: it is judged on a donor's, and
    /// is never a donor itself.
    #[tokio::test]
    async fn a_pane_on_a_model_route_is_judged_on_a_donor_and_not_on_its_stale_sign_in() {
        let store = Store::open_in_memory().unwrap();
        let mut routed = pane(&store, "p-routed", "deke", "claude-deke");
        routed.meta.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.into(), json!({ "route": "openrouter" }));
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        let target = claude_target(&store, &routed).await.expect("a donor can judge it");
        assert_eq!(target.account, "loap-3", "never its own sign-in");
        // With no other Claude agent there is no Claude judge for it: `auto` goes on to the route model.
        let alone = Store::open_in_memory().unwrap();
        assert!(claude_target(&alone, &routed).await.is_none());
        // A pane on a Claude account of its own still is judged on it.
        let plain = pane(&store, "p-plain", "kimo", "claude-kimo");
        assert_eq!(claude_target(&store, &plain).await.unwrap().account, OWN_SIGN_IN);
    }

    /// Under `auto`, a Claude pane on a model server of its own (`ANTHROPIC_BASE_URL`) is not judged through its own CLI, which
    /// would only be refused: with no route model or local model named there is no judge, and nothing else is tried on its
    /// conversation. A pane on the person's own sign-in still is judged on it.
    #[tokio::test]
    async fn under_auto_a_pane_on_its_own_model_server_skips_its_own_cli() {
        let store = Store::open_in_memory().unwrap();
        let mut served = pane(&store, "p-served", "deke", "claude-deke");
        served.meta.insert("cmd:env".into(), json!({ "ANTHROPIC_BASE_URL": "http://192.0.2.68:11434" }));
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        assert!(kept_off_anthropic(&served));
        assert!(target_for(&store, &served).await.is_none(), "no donor judges it, and no route or local model is named");
        let plain = pane(&store, "p-plain", "kimo", "claude-kimo");
        assert!(!kept_off_anthropic(&plain));
        assert_eq!(target_for(&store, &plain).await.expect("its own sign-in").account, OWN_SIGN_IN);
    }

    /// A pane in a container does not run its own CLI on this computer for the judge: a donor's sign-in judges it.
    #[tokio::test]
    async fn a_pane_in_a_container_is_judged_on_a_donor_not_its_own_cli() {
        let store = Store::open_in_memory().unwrap();
        let mut boxed = pane(&store, "p-boxed", "deke", "claude-deke");
        boxed.meta.insert("agentMode".into(), json!("container"));
        assert!(crate::backend::container::container_of_meta(&boxed.meta).is_some(), "a container pane");
        let _donor = pane(&store, "p-donor", "loap-3", "claude-donor");
        assert_eq!(claude_target(&store, &boxed).await.expect("a donor").account, "loap-3");
    }

    #[test]
    fn a_pane_on_a_model_route_is_no_donor() {
        let mut routed = meta("claude", "claude-routed");
        routed.insert(crate::backend::model_gateway::launch::BLOCK_META_KEY.into(), json!({ "route": "openrouter" }));
        assert!(pick_donor([("p1", &routed)].into_iter(), |_| false).is_none());
    }

    fn settings(choice: JudgeChoice, route: &str, model: &str, local: &str) -> JudgeSettings {
        JudgeSettings { choice, route: route.into(), model: model.into(), local: local.into() }
    }

    fn found(id: &str, base: &str) -> LocalModel {
        LocalModel { source: "ollama".into(), id: id.into(), base_url: base.into(), context_tokens: None }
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
