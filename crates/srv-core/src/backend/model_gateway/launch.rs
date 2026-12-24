// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent's route and model, and the environment that points its harness at the gateway.
//!
//! The choice is kept on the agent's definition as a content blob, so it follows the agent's id and
//! needs no column. The environment is built at every spawn and never persisted: the token in it lives
//! for this srv launch.

use super::catalog::{self, Model, Route};
use super::{token, PATH_PREFIX};
use crate::backend::storage::content::AgentContent;
use crate::backend::storage::store::Store;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// The definition content type that holds the [`Choice`].
pub const CONTENT_TYPE: &str = "agent:model_route";
/// The definition content type that marks a route the agent has left but whose harness may still be running a turn on it:
/// the gateway keeps answering that route's token until the harness is relaunched ([`super::switch::finish_leaving`]).
pub const LEAVING_TYPE: &str = "agent:model_route_leaving";
/// A model with a context of this many tokens or more gets Claude Code's `[1m]` mark, so it does not compact early.
const LONG_CONTEXT: u32 = 1_000_000;
/// The variable Claude Code reads for the window it auto-compacts in.
const COMPACT_WINDOW_VAR: &str = "CLAUDE_CODE_AUTO_COMPACT_WINDOW";
/// What a harness's own config file is written from at spawn, for one that takes its endpoint from a file and not from
/// its environment (Grok Build, `blockcontroller::grok_route`). The token stays in its variable, which the file names.
pub(crate) const ROUTE_URL_VAR: &str = "AGENTMUX_ROUTE_BASE_URL";
pub(crate) const ROUTE_TOKEN_VAR: &str = "AGENTMUX_ROUTE_TOKEN";
pub(crate) const ROUTE_MODEL_VAR: &str = "AGENTMUX_ROUTE_MODEL";
pub(crate) const ROUTE_NAME_VAR: &str = "AGENTMUX_ROUTE_MODEL_NAME";
pub(crate) const ROUTE_CONTEXT_VAR: &str = "AGENTMUX_ROUTE_CONTEXT";
/// The variable OpenCode takes a whole config from, and the id of the provider the route is given in it.
pub(crate) const OPENCODE_CONFIG_VAR: &str = "OPENCODE_CONFIG_CONTENT";
const OPENCODE_PROVIDER: &str = "agentmux";
/// The most output OpenCode and Pi are told a route model gives in one answer.
const ROUTE_MAX_OUTPUT: u32 = 32_000;
/// A whole config file a harness takes its route from, written into its folder at spawn (Pi's `models.json`,
/// `blockcontroller::pi_route`), and the id of the provider in it.
pub(crate) const ROUTE_FILE_VAR: &str = "AGENTMUX_ROUTE_CONFIG";
pub(crate) const PI_PROVIDER: &str = "agentmux";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    pub route: String,
    pub model: String,
}

/// The route and model of the agent definition `def_id`, if it has chosen one.
pub fn choice_of(mstore: &Store, def_id: &str) -> Option<Choice> {
    saved_choice(mstore, def_id).ok().flatten()
}

/// [`choice_of`], telling a choice that is saved and can't be read (`Err`, saying why) from none (`Ok(None)`): a start
/// refuses the first, as it must not go on without a route the person chose.
pub fn saved_choice(mstore: &Store, def_id: &str) -> Result<Option<Choice>, String> {
    let Some(content) = mstore.agent_content_get(def_id, CONTENT_TYPE).map_err(|e| e.to_string())? else { return Ok(None) };
    serde_json::from_str(&content.content).map(Some).map_err(|e| e.to_string())
}

/// What a Codex agent that runs in a container is told when it is on a model route: its `-c` options carry the route's
/// address, which is this computer's loopback, and a container doesn't reach it.
pub const CODEX_CONTAINER_ROUTE: &str = "A Codex agent that runs in a container can't use a model route yet. Run it on the host, or take it off the route.";

/// [`CODEX_CONTAINER_ROUTE`] when an agent of `harness` that runs in a container (`in_container`) is, or is about to be,
/// on a model route (`on_route`); `None` for every other agent. Asked before anything starts, so the combination is
/// refused where it is made or sent to, not found by a turn that was already accepted.
pub fn container_route_refusal(harness: &str, in_container: bool, on_route: bool) -> Option<&'static str> {
    (harness == "codex" && in_container && on_route).then_some(CODEX_CONTAINER_ROUTE)
}

/// The routes (each with the model it was on) the agent has left but may still be running a turn on, oldest first.
/// More than one when it changed route twice before its harness was relaunched.
pub fn leaving(mstore: &Store, def_id: &str) -> Vec<Choice> {
    let Some(content) = mstore.agent_content_get(def_id, LEAVING_TYPE).ok().flatten() else {
        return Vec::new();
    };
    // A mark written by an earlier version holds one choice, not a list.
    serde_json::from_str::<Vec<Choice>>(&content.content)
        .or_else(|_| serde_json::from_str::<Choice>(&content.content).map(|one| vec![one]))
        .unwrap_or_default()
}

/// The model the gateway sends the agent's requests for `route` to: its chosen one, or, on a route it has just left, the
/// one it was on, so a turn in flight finishes (see [`super::switch::finish_leaving`]). None: the agent is not set to it.
pub fn model_on_route(mstore: &Store, def_id: &str, route: &'static Route) -> Option<&'static Model> {
    let chosen = choice_of(mstore, def_id).filter(|c| c.route == route.id).and_then(|c| route.model(&c.model));
    // The model it was running, so what the rest of the turn costs is counted at that model's prices.
    chosen.or_else(|| leaving(mstore, def_id).into_iter().find(|c| c.route == route.id).and_then(|c| route.model(&c.model)))
}

/// Saves the agent's route and model after the shared validation, with the model made explicit.
pub fn set_choice(mstore: &Store, def_id: &str, harness: &str, route: &str, model: &str) -> Result<Choice, String> {
    let (route, model) = catalog::validate(harness, route, model)?;
    let choice = Choice { route: route.id.to_string(), model: model.id.to_string() };
    let content = serde_json::to_string(&choice).map_err(|e| e.to_string())?;
    mstore
        .agent_content_set(&AgentContent { agent_id: def_id.to_string(), content_type: CONTENT_TYPE.to_string(), content, updated_at: agentmux_common::time::now_ms() })
        .map_err(|e| e.to_string())?;
    Ok(choice)
}

/// The variables that point Claude Code at the gateway on `route`. The key is not among them: the
/// token is the harness's whole credential, and `ANTHROPIC_API_KEY` is emptied so no other key is used.
pub fn env_for(route: &Route, model: &Model, token: &str, local_url: &str) -> Vec<(String, String)> {
    let marked = if model.context >= LONG_CONTEXT { format!("{}[1m]", model.id) } else { model.id.to_string() };
    let var = |k: &str, v: String| (k.to_string(), v);
    let mut env = vec![
        var("ANTHROPIC_BASE_URL", format!("{}{PATH_PREFIX}{}", local_url.trim_end_matches('/'), route.id)),
        var("ANTHROPIC_AUTH_TOKEN", token.to_string()),
        var("ANTHROPIC_API_KEY", String::new()),
        var("ANTHROPIC_DEFAULT_OPUS_MODEL", marked.clone()),
        var("ANTHROPIC_DEFAULT_SONNET_MODEL", marked.clone()),
        var("ANTHROPIC_DEFAULT_HAIKU_MODEL", marked),
        var("CLAUDE_CODE_SUBAGENT_MODEL", model.id.to_string()),
    ];
    // The `[1m]` mark above makes the CLI take a 1M window and compact near its end; on a route that is a
    // million tokens re-read every turn. The CLI compacts at this budget instead (`autoCompactThreshold`).
    if let Some(budget) = model.compact_budget() {
        env.push(var(COMPACT_WINDOW_VAR, budget.to_string()));
    }
    // Bedrock may refuse the beta flags Claude Code adds for features it does not know; this turns them off on the client, so
    // the gateway forwards no flag Bedrock has not heard of.
    if route.id == super::bedrock::ROUTE_ID {
        env.push(var(super::bedrock::BETAS_OFF_VAR, "1".to_string()));
    }
    env
}

/// The variables that point Hermes Agent at the gateway on `route`: its address as an OpenAI-compatible endpoint (written
/// into the agent's own `config.yaml` at spawn, `blockcontroller::hermes_model_block`), the token as that endpoint's key,
/// and the model. `OPENROUTER_API_KEY` is emptied so no other key is used.
fn env_for_hermes(route: &Route, model: &Model, token: &str, local_url: &str) -> Vec<(String, String)> {
    let var = |k: &str, v: String| (k.to_string(), v);
    vec![
        var("OPENAI_BASE_URL", format!("{}{PATH_PREFIX}{}/v1", local_url.trim_end_matches('/'), route.id)),
        var("OPENAI_API_KEY", token.to_string()),
        var("HERMES_MODEL", model.id.to_string()),
        var("OPENROUTER_API_KEY", String::new()),
    ]
}

/// The route as variables, for a harness whose setup is made from them at spawn (Grok Build's `config.toml`, Codex's
/// command-line options). The context is the one the harness compacts in. `own_key` is the variable its own provider's
/// key would come from, emptied so no other key is used.
fn env_for_setup(route: &Route, model: &Model, token: &str, local_url: &str, own_key: &str) -> Vec<(String, String)> {
    let var = |k: &str, v: String| (k.to_string(), v);
    vec![
        var(ROUTE_URL_VAR, format!("{}{PATH_PREFIX}{}/v1", local_url.trim_end_matches('/'), route.id)),
        var(ROUTE_TOKEN_VAR, token.to_string()),
        var(ROUTE_MODEL_VAR, model.id.to_string()),
        var(ROUTE_NAME_VAR, format!("{} ({})", model.label, route.label)),
        var(ROUTE_CONTEXT_VAR, model.compact_budget().unwrap_or(model.context).to_string()),
        var(own_key, String::new()),
    ]
}

/// The variables that point OpenCode at the gateway on `route`. OpenCode takes a config from `OPENCODE_CONFIG_CONTENT`,
/// over the person's global and project files, so nothing is written to disk: a provider of its own that speaks Messages,
/// with the route's model, and the only provider enabled. The token is named there, not written. `own` is the content the
/// agent's own environment carried; its other settings are kept. Checked on 1.19.6 over ACP against a local stand-in.
fn env_for_opencode(route: &Route, model: &Model, token: &str, local_url: &str, own: Option<&str>) -> Vec<(String, String)> {
    use serde_json::{json, Value};
    let mut config = own.and_then(|text| serde_json::from_str::<Value>(text).ok()).filter(Value::is_object).unwrap_or_else(|| json!({}));
    let context = model.compact_budget().unwrap_or(model.context);
    let mut entry = json!({
        "name": model.label,
        "tool_call": model.tools,
        "reasoning": model.thinking,
        "attachment": model.images,
        "limit": { "context": context, "output": context.min(ROUTE_MAX_OUTPUT) },
    });
    if model.images {
        entry["modalities"] = json!({ "input": ["text", "image"], "output": ["text"] });
    }
    let picked = format!("{OPENCODE_PROVIDER}/{}", model.id);
    config["model"] = json!(picked);
    config["small_model"] = json!(picked);
    config["enabled_providers"] = json!([OPENCODE_PROVIDER]);
    if !config["provider"].is_object() {
        config["provider"] = json!({});
    }
    config["provider"][OPENCODE_PROVIDER] = json!({
        "npm": "@ai-sdk/anthropic",
        "name": route.label,
        "options": {
            "baseURL": format!("{}{PATH_PREFIX}{}/v1", local_url.trim_end_matches('/'), route.id),
            "apiKey": format!("{{env:{ROUTE_TOKEN_VAR}}}"),
        },
        "models": { (model.id): entry },
    });
    vec![(OPENCODE_CONFIG_VAR.to_string(), config.to_string()), (ROUTE_TOKEN_VAR.to_string(), token.to_string())]
}

/// The variables that point Pi at the gateway on `route`: its `models.json` (a provider speaking Messages, with the
/// route's model; Pi adds `/v1/messages` to the address itself), the token that file names, and the model. The keys Pi
/// would read for its own providers are emptied.
fn env_for_pi(route: &Route, model: &Model, token: &str, local_url: &str) -> Vec<(String, String)> {
    let context = model.compact_budget().unwrap_or(model.context);
    let input: &[&str] = if model.images { &["text", "image"] } else { &["text"] };
    let provider = serde_json::json!({
        "baseUrl": format!("{}{PATH_PREFIX}{}", local_url.trim_end_matches('/'), route.id),
        "api": "anthropic-messages",
        "apiKey": format!("${ROUTE_TOKEN_VAR}"),
        "models": [{
            "id": model.id,
            "name": format!("{} ({})", model.label, route.label),
            "reasoning": model.thinking,
            "input": input,
            "contextWindow": context,
            "maxTokens": context.min(ROUTE_MAX_OUTPUT),
        }],
    });
    let file = serde_json::json!({ "providers": { (PI_PROVIDER): provider } });
    let var = |k: &str, v: String| (k.to_string(), v);
    vec![
        var(ROUTE_FILE_VAR, file.to_string()),
        var(ROUTE_TOKEN_VAR, token.to_string()),
        var(ROUTE_MODEL_VAR, model.id.to_string()),
        var("ANTHROPIC_API_KEY", String::new()),
        var("ANTHROPIC_OAUTH_TOKEN", String::new()),
        var("OPENAI_API_KEY", String::new()),
        var("OPENROUTER_API_KEY", String::new()),
    ]
}

/// The variables that point Claude Code at the gateway's key route: its address and the agent's token. No model is
/// named (the harness asks for the models it always does and the key's account answers), and `ANTHROPIC_API_KEY` is
/// emptied so no other key is used. The key is not among them: it stays in the keychain.
pub fn env_for_key_route(token: &str, local_url: &str) -> Vec<(String, String)> {
    vec![
        ("ANTHROPIC_BASE_URL".to_string(), format!("{}{PATH_PREFIX}{}", local_url.trim_end_matches('/'), catalog::KEY_ROUTE_ID)),
        ("ANTHROPIC_AUTH_TOKEN".to_string(), token.to_string()),
        ("ANTHROPIC_API_KEY".to_string(), String::new()),
    ]
}

/// The model of the route as the harness lists it in its own menu, for a harness that keeps the model a session began with
/// and does not take the route's from its config on resuming it: Pi lists the route's provider as `agentmux/<model>`. A
/// session that began before the agent was on the route is moved to it with this (`acp_spawn::move_to_choice`). `None` for a
/// harness whose route model is its only one.
pub(crate) fn route_model_in_menu(provider: &str, model: &str) -> Option<String> {
    (provider == "pi").then(|| format!("{PI_PROVIDER}/{model}"))
}

/// The block meta key the pane, its footer and its header read for the model the agent really runs: the route's
/// and the model's names, or absent on the harness's own sign-in. Without it they show the harness's nominal model
/// (the alias the pane was configured with), which on a route is not what answers.
pub const BLOCK_META_KEY: &str = "agent:route_model";

/// What the pane shows for a route and model.
pub fn pane_meta(route: &Route, model: &Model) -> serde_json::Value {
    serde_json::json!({ "route": route.id, "route_label": route.label, "model": model.id, "label": model.label })
}

/// Whether the pane's agent was launched on a route.
pub(crate) fn pane_on_route(meta: &crate::backend::obj::MetaMapType) -> bool {
    meta.get(BLOCK_META_KEY).is_some_and(|v| !v.is_null())
}

/// Whether `env` sends a Claude process's calls through the gateway: on a model route, or on an API key.
pub(crate) fn through_the_gateway(env: &HashMap<String, String>) -> bool {
    env.get("ANTHROPIC_BASE_URL").is_some_and(|url| url.contains(PATH_PREFIX))
}

/// Keeps the pane's `agent:route_model` as the launch has it. The next block update the start sends carries it.
fn publish_to_block(mstore: &Store, block_id: &str, shown: Option<(&Route, &Model)>) {
    let mut update = crate::backend::obj::MetaMapType::new();
    update.insert(BLOCK_META_KEY.to_string(), shown.map_or(serde_json::Value::Null, |(r, m)| pane_meta(r, m)));
    if let Err(e) = crate::backend::wcore::object_meta::update_object_meta(mstore, &format!("block:{block_id}"), &update) {
        tracing::warn!(block_id, error = %e, "model route: the pane's model name was not stored");
    }
}

/// Adds the gateway environment to the spawn of the agent on `block_id` when its definition has a route, and
/// records the real model on the pane. Over whatever a persisted `cmd:env` carried: these are reserved names, set by
/// srv at every spawn.
/// `id_store` names the harness of an agent that has none of its own (`resolve_effective_provider_id`).
pub fn carry_for_block(mstore: &Store, id_store: &Store, block_id: &str, env_vars: &mut HashMap<String, String>) {
    let Ok(Some(instance)) = mstore.instance_get_active_for_block(block_id) else { return };
    let Ok(Some(def)) = mstore.agent_def_get(&instance.definition_id) else { return };
    // A relaunch is the end of a turn on a route the agent has left: its token stops working now.
    super::switch::finish_leaving_after_relaunch(mstore, &def.id, block_id, |b| super::switch::pane_in_a_turn(mstore, b));
    let saved = saved_choice(mstore, &def.id);
    let none_saved = matches!(saved, Ok(None));
    let choice = saved.ok().flatten();
    let harness = id_store.resolve_effective_provider_id(&def);
    let validated = choice.as_ref().and_then(|c| catalog::validate(&harness, &c.route, &c.model).ok());
    publish_to_block(mstore, block_id, validated);
    let Some((route, model)) = validated else {
        if none_saved {
            // Taken off its route (the own sign-in picked after a refusal, say): the route's refusal goes with it.
            clear_failure(mstore, block_id, &[crate::agents::failure::FailureClass::RouteRefused]);
        }
        if let Some(c) = choice {
            // The spawn gate has refused this agent's turns (`inject_steps::on_model_route`): no message reaches the process.
            tracing::warn!(agent = %def.slug, route = %c.route, "model route: the agent's saved route no longer validates; no route environment is set");
        }
        return;
    };
    let Ok(local_url) = std::env::var("AGENTMUX_LOCAL_URL") else {
        tracing::warn!(agent = %def.slug, "model route: srv's own address is not known; launching without the route");
        return;
    };
    let token = token::token_for(&def.slug, &def.id, route.id);
    match harness.as_str() {
        "hermes" => env_vars.extend(env_for_hermes(route, model, &token, &local_url)),
        "grok" => env_vars.extend(env_for_setup(route, model, &token, &local_url, "XAI_API_KEY")),
        "codex" => env_vars.extend(env_for_setup(route, model, &token, &local_url, "OPENAI_API_KEY")),
        "pi" => env_vars.extend(env_for_pi(route, model, &token, &local_url)),
        "opencode" => {
            let own = env_vars.get(OPENCODE_CONFIG_VAR).cloned();
            env_vars.extend(env_for_opencode(route, model, &token, &local_url, own.as_deref()));
        }
        _ => merge_route_env(env_vars, route, model, &token, &local_url),
    }
    clear_refusal_on_launch(mstore, block_id);
}

/// A route agent that starts again starts without a refusal it was left with: a provider's refusal (a model with no access) is
/// the model's to answer, and it answers again on the first request. A sign-in failure stored on a route agent (one a build
/// before `RouteRefused` filed a 403 under) is dropped too: the agent has no sign-in, so nothing could ever clear it.
fn clear_refusal_on_launch(mstore: &Store, block_id: &str) {
    use crate::agents::failure::FailureClass;
    clear_failure(mstore, block_id, &[FailureClass::RouteRefused, FailureClass::Auth]);
}

/// Takes the pane's stored failure off when it is one of `codes`.
fn clear_failure(mstore: &Store, block_id: &str, codes: &[crate::agents::failure::FailureClass]) {
    let Ok(Some(block)) = mstore.get::<crate::backend::obj::Block>(block_id) else { return };
    if !crate::backend::agent_state::failure_of_block(&block).is_some_and(|f| codes.contains(&f.code)) {
        return;
    }
    let mut update = crate::backend::obj::MetaMapType::new();
    update.insert(crate::backend::blockcontroller::core::META_LAST_FAILURE.to_string(), serde_json::Value::Null);
    if let Err(e) = crate::backend::wcore::object_meta::update_object_meta(mstore, &format!("block:{block_id}"), &update) {
        tracing::warn!(block_id, error = %e, "model route: a refusal the agent was left with was not cleared");
    }
}

/// srv's route environment over the agent's own, except a compaction window the agent's own environment set below the
/// budget (`Agents env_set`, My Agents): that one is the person's choice, not srv's.
fn merge_route_env(env_vars: &mut HashMap<String, String>, route: &Route, model: &Model, token: &str, local_url: &str) {
    let own_window = env_vars.get(COMPACT_WINDOW_VAR).and_then(|v| v.trim().parse::<u32>().ok());
    env_vars.extend(env_for(route, model, token, local_url));
    if let (Some(own), Some(budget)) = (own_window, model.compact_budget()) {
        if own < budget {
            env_vars.insert(COMPACT_WINDOW_VAR.to_string(), own.to_string());
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_route_and_an_api_key_go_through_the_gateway_and_a_plan_does_not() {
        let key: HashMap<_, _> = env_for_key_route("t", "http://127.0.0.1:4000/").into_iter().collect();
        assert!(through_the_gateway(&key));
        let at = |url: &str| HashMap::from([("ANTHROPIC_BASE_URL".to_string(), url.to_string())]);
        assert!(through_the_gateway(&at(&format!("http://127.0.0.1:4000{PATH_PREFIX}openrouter"))));
        assert!(!through_the_gateway(&at("https://api.anthropic.com")) && !through_the_gateway(&HashMap::new()));
    }

    #[test]
    fn pi_lists_the_routes_model_under_the_routes_provider_and_no_other_harness_needs_a_switch() {
        assert_eq!(route_model_in_menu("pi", "a/model").as_deref(), Some("agentmux/a/model"));
        for other in ["claude", "codex", "grok", "hermes", "opencode"] {
            assert_eq!(route_model_in_menu(other, "a/model"), None, "{other}");
        }
    }

    #[test]
    fn only_a_codex_agent_in_a_container_on_a_route_is_refused() {
        assert_eq!(container_route_refusal("codex", true, true), Some(CODEX_CONTAINER_ROUTE));
        assert_eq!(container_route_refusal("codex", false, true), None);
        assert_eq!(container_route_refusal("codex", true, false), None);
        assert_eq!(container_route_refusal("claude", true, true), None);
        assert!(CODEX_CONTAINER_ROUTE.contains("Run it on the host"));
    }

    #[test]
    fn opencode_is_given_one_provider_with_the_routes_model_and_no_key() {
        let route = catalog::route("openrouter").unwrap();
        let model = route.model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let own = r#"{"theme":"mine","model":"anthropic/x","provider":{"other":{"name":"kept"}}}"#;
        let env: HashMap<_, _> = env_for_opencode(route, model, "amxg_tok", "http://127.0.0.1:4000/", Some(own)).into_iter().collect();
        let text = &env[OPENCODE_CONFIG_VAR];
        let config: serde_json::Value = serde_json::from_str(text).unwrap();
        assert_eq!(config["model"], format!("agentmux/{}", model.id));
        assert_eq!(config["small_model"], config["model"]);
        assert_eq!(config["enabled_providers"], serde_json::json!(["agentmux"]));
        assert_eq!(config["provider"]["agentmux"]["options"]["baseURL"], "http://127.0.0.1:4000/api/v1/model/openrouter/v1");
        assert_eq!(config["provider"]["agentmux"]["options"]["apiKey"], "{env:AGENTMUX_ROUTE_TOKEN}");
        assert_eq!(config["provider"]["agentmux"]["models"][model.id]["limit"]["context"], model.compact_budget().unwrap_or(model.context));
        assert_eq!((config["theme"].as_str(), config["provider"]["other"]["name"].as_str()), (Some("mine"), Some("kept")), "the agent's own settings stay");
        assert!(!text.contains("amxg_tok"), "the token stays in its variable");
        assert_eq!(env[ROUTE_TOKEN_VAR], "amxg_tok");
        let from_nothing: HashMap<_, _> = env_for_opencode(route, model, "t", "http://h", Some("not json")).into_iter().collect();
        assert!(from_nothing[OPENCODE_CONFIG_VAR].contains("agentmux"));
    }

    #[test]
    fn pi_is_given_its_models_file_with_the_routes_model_and_no_key() {
        let route = catalog::route("openrouter").unwrap();
        let model = route.model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let env: HashMap<_, _> = env_for_pi(route, model, "amxg_tok", "http://127.0.0.1:4000/").into_iter().collect();
        let file: serde_json::Value = serde_json::from_str(&env[ROUTE_FILE_VAR]).unwrap();
        let provider = &file["providers"][PI_PROVIDER];
        assert_eq!(provider["baseUrl"], "http://127.0.0.1:4000/api/v1/model/openrouter");
        assert_eq!((provider["api"].as_str(), provider["apiKey"].as_str()), (Some("anthropic-messages"), Some("$AGENTMUX_ROUTE_TOKEN")));
        assert_eq!(provider["models"][0]["id"], model.id);
        assert!(!env[ROUTE_FILE_VAR].contains("amxg_tok"), "the token stays in its variable");
        assert_eq!((env[ROUTE_TOKEN_VAR].as_str(), env["ANTHROPIC_API_KEY"].as_str()), ("amxg_tok", ""));
    }

    #[test]
    fn a_harness_set_up_from_variables_is_given_them_and_never_a_key() {
        let route = catalog::route("openrouter").unwrap();
        let model = route.model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let env: HashMap<_, _> = env_for_setup(route, model, "amxg_tok", "http://127.0.0.1:4000/", "XAI_API_KEY").into_iter().collect();
        assert_eq!(env[ROUTE_URL_VAR], "http://127.0.0.1:4000/api/v1/model/openrouter/v1");
        assert_eq!(env[ROUTE_TOKEN_VAR], "amxg_tok");
        assert_eq!(env[ROUTE_MODEL_VAR], model.id);
        assert_eq!(env[ROUTE_CONTEXT_VAR], model.compact_budget().unwrap_or(model.context).to_string());
        assert_eq!(env["XAI_API_KEY"], "");
        assert!(!env.contains_key("ANTHROPIC_BASE_URL"));
    }

    #[test]
    fn the_harness_is_given_the_gateway_and_never_a_key() {
        let route = catalog::route("openrouter").unwrap();
        let model = route.model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let env: HashMap<_, _> = env_for(route, model, "amxg_tok", "http://127.0.0.1:4000/").into_iter().collect();
        assert_eq!(env["ANTHROPIC_BASE_URL"], "http://127.0.0.1:4000/api/v1/model/openrouter");
        assert_eq!(env["ANTHROPIC_AUTH_TOKEN"], "amxg_tok");
        assert_eq!(env["ANTHROPIC_API_KEY"], "");
        assert_eq!(env["ANTHROPIC_DEFAULT_SONNET_MODEL"], "deepseek/deepseek-v4.1-flash-1017[1m]");
        assert_eq!(env["CLAUDE_CODE_SUBAGENT_MODEL"], "deepseek/deepseek-v4.1-flash-1017");
        assert!(!env.values().any(|v| v.contains("openrouter.ai")), "the upstream address stays in srv");
    }

    #[test]
    fn a_model_with_a_long_window_compacts_at_the_budget_not_at_the_end_of_its_window() {
        let route = catalog::route("openrouter").unwrap();
        let long = route.model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        assert!(long.context >= LONG_CONTEXT, "the window the CLI is told is 1M");
        let env: HashMap<_, _> = env_for(route, long, "t", "http://127.0.0.1:4000").into_iter().collect();
        assert_eq!(env["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "300000");
        assert!(env["ANTHROPIC_DEFAULT_SONNET_MODEL"].ends_with("[1m]"), "the mark stays: the model does read 1M");
        let mid = Model { context: 256_000, ..*long };
        assert_eq!(mid.compact_budget(), None);
        let env: HashMap<_, _> = env_for(route, &mid, "t", "http://127.0.0.1:4000").into_iter().collect();
        assert!(!env.contains_key("CLAUDE_CODE_AUTO_COMPACT_WINDOW"), "a window the harness already assumes or exceeds needs no override");
    }

    #[test]
    fn a_model_with_a_window_under_the_harnesss_assumed_200k_is_told_its_own() {
        let route = catalog::route("bedrock").unwrap();
        let deepseek = route.model("deepseek.v3.2").unwrap();
        assert_eq!(deepseek.context, 164_000);
        let env: HashMap<_, _> = env_for(route, deepseek, "t", "http://127.0.0.1:4000").into_iter().collect();
        assert_eq!(env["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "164000", "the harness would otherwise compact against 200K, past what the model takes");
        let ergo = route.model("amazon.ergo-1.0").unwrap();
        let env: HashMap<_, _> = env_for(route, ergo, "t", "http://127.0.0.1:4000").into_iter().collect();
        assert_eq!(env["CLAUDE_CODE_AUTO_COMPACT_WINDOW"], "300000", "a long window still compacts at the budget");
        assert_eq!((catalog::window_of_model("deepseek.v3.2"), catalog::window_of_model("deepseek.v3.2[1m]"), catalog::window_of_model("opus")), (Some(164_000), Some(164_000), None));
    }

    #[test]
    fn a_window_the_agent_set_lower_than_the_budget_is_kept_and_a_higher_one_is_not() {
        let route = catalog::route("openrouter").unwrap();
        let model = route.model("deepseek/deepseek-v4.1-flash-1017").unwrap();
        let merged = |own: Option<&str>| {
            let mut env: HashMap<String, String> = own.map(|v| (COMPACT_WINDOW_VAR.to_string(), v.to_string())).into_iter().collect();
            merge_route_env(&mut env, route, model, "t", "http://127.0.0.1:4000");
            env[COMPACT_WINDOW_VAR].clone()
        };
        assert_eq!(merged(None), "300000");
        assert_eq!(merged(Some("150000")), "150000", "the person asked for earlier");
        assert_eq!(merged(Some("900000")), "300000", "a window above the budget is what the budget is for");
        assert_eq!(merged(Some("auto")), "300000", "not a number");
    }

    #[test]
    fn a_route_agent_starts_again_without_the_refusal_or_sign_in_failure_it_was_left_with() {
        use crate::agents::failure::FailureClass;
        let store = Store::open_in_memory().unwrap();
        let block_with = |id: &str, code: FailureClass| {
            let mut meta = crate::backend::obj::MetaMapType::new();
            meta.insert(crate::backend::blockcontroller::core::META_LAST_FAILURE.to_string(), serde_json::json!({ "code": code, "title": "t", "detail": "", "retryable": true }));
            let mut block = crate::backend::obj::Block { oid: id.to_string(), parentoref: String::new(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
            store.insert(&mut block).unwrap();
        };
        let failure_of = |id: &str| crate::backend::agent_state::failure_of_block(&store.get::<crate::backend::obj::Block>(id).unwrap().unwrap()).map(|f| f.code);
        for (id, code) in [("11111111-1111-1111-1111-111111111111", FailureClass::RouteRefused), ("22222222-2222-2222-2222-222222222222", FailureClass::Auth)] {
            block_with(id, code);
            clear_refusal_on_launch(&store, id);
            assert_eq!(failure_of(id), None, "{code:?} is cleared at the launch");
        }
        let limited = "33333333-3333-3333-3333-333333333333";
        block_with(limited, FailureClass::UsageLimit);
        clear_refusal_on_launch(&store, limited);
        assert_eq!(failure_of(limited), Some(FailureClass::UsageLimit), "another failure is not the launch's to clear");
    }

    #[test]
    fn an_agent_taken_off_its_route_starts_without_the_refusal_the_route_left() {
        use crate::agents::failure::FailureClass;
        use crate::backend::obj::{Block, MetaMapType};
        const BLOCK: &str = "44444444-4444-4444-4444-444444444444";
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("def-off", "Off", "claude", "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        let failed = |code: FailureClass| {
            let mut meta = MetaMapType::new();
            meta.insert(crate::backend::blockcontroller::core::META_LAST_FAILURE.to_string(), serde_json::json!({ "code": code, "title": "t", "detail": "", "retryable": true }));
            meta
        };
        let mut block = Block { oid: BLOCK.to_string(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta: failed(FailureClass::RouteRefused), subblockids: None };
        store.insert(&mut block).unwrap();
        let instance = crate::backend::storage::agents::test_agent_instance("inst-off", "def-off", BLOCK, 0);
        store.instance_create(&instance).unwrap();

        carry_for_block(&store, &store, BLOCK, &mut HashMap::new());

        let left = crate::backend::agent_state::failure_of_block(&store.get::<Block>(BLOCK).unwrap().unwrap());
        assert!(left.is_none(), "{left:?}");
    }

    #[test]
    fn hermes_is_pointed_at_the_gateways_chat_completions_with_the_token_and_no_other_key() {
        let (route, model) = catalog::validate("hermes", "openrouter", "").unwrap();
        let env: HashMap<_, _> = env_for_hermes(route, model, "amxg_t", "http://127.0.0.1:1234/").into_iter().collect();
        assert_eq!(env["OPENAI_BASE_URL"], format!("http://127.0.0.1:1234{PATH_PREFIX}openrouter/v1"));
        assert_eq!((env["OPENAI_API_KEY"].as_str(), env["HERMES_MODEL"].as_str()), ("amxg_t", model.id));
        assert_eq!(env["OPENROUTER_API_KEY"], "");
        let (bedrock, ergo) = catalog::validate("hermes", "bedrock", "").unwrap();
        let env: HashMap<_, _> = env_for_hermes(bedrock, ergo, "amxg_t", "http://127.0.0.1:1234/").into_iter().collect();
        assert_eq!(env["OPENAI_BASE_URL"], "http://127.0.0.1:1234/api/v1/model/bedrock/v1");
        assert_eq!((env["HERMES_MODEL"].as_str(), env["OPENAI_API_KEY"].as_str()), ("amazon.ergo-1.0", "amxg_t"));
    }

    #[test]
    fn a_route_just_left_keeps_answering_until_the_harness_is_relaunched() {
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("def-leave", "Leaver", "claude", "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        let route = catalog::route("openrouter").unwrap();
        assert!(model_on_route(&store, "def-leave", route).is_none(), "never on the route");
        set_choice(&store, "def-leave", "claude", "openrouter", "deepseek/deepseek-v4-pro-0813").unwrap();
        assert_eq!(model_on_route(&store, "def-leave", route).unwrap().id, "deepseek/deepseek-v4-pro-0813");
        super::super::switch::move_to(&store, "def-leave", "claude", super::super::switch::Target::OwnLogin, |_| true).unwrap();
        assert_eq!(model_on_route(&store, "def-leave", route).unwrap().id, "deepseek/deepseek-v4-pro-0813", "a turn in flight finishes, and is counted at the model it runs");
        super::super::switch::finish_leaving(&store, "def-leave");
        assert!(model_on_route(&store, "def-leave", route).is_none(), "after the relaunch it is refused");
    }

    #[test]
    fn the_pane_is_told_the_model_that_really_answers_and_forgets_it_off_the_route() {
        use crate::backend::obj::{Block, MetaMapType};
        const BLOCK: &str = "5b1a3c52-7d0e-4d43-9a43-2f6a0f4f3c11";
        let store = Store::open_in_memory().unwrap();
        let mut def = crate::backend::storage::agents::test_agent_def("def-pane", "Paned", "claude", "host", 1, "");
        store.agent_def_insert(&mut def).unwrap();
        let mut meta = MetaMapType::new();
        meta.insert("view".to_string(), serde_json::json!("agent"));
        let mut block = Block { oid: BLOCK.to_string(), parentoref: String::new(), version: 0, runtimeopts: None, stickers: None, meta, subblockids: None };
        store.insert(&mut block).unwrap();
        let instance = crate::backend::storage::agents::test_agent_instance("inst-pane", "def-pane", BLOCK, 0);
        store.instance_create(&instance).unwrap();
        let shown = |store: &Store| store.get::<Block>(BLOCK).unwrap().unwrap().meta.get(BLOCK_META_KEY).cloned().unwrap_or(serde_json::Value::Null);

        set_choice(&store, "def-pane", "claude", "openrouter", "deepseek/deepseek-v4-pro-0813").unwrap();
        carry_for_block(&store, &store, BLOCK, &mut HashMap::new());
        assert_eq!(shown(&store), serde_json::json!({ "route": "openrouter", "route_label": "OpenRouter", "model": "deepseek/deepseek-v4-pro-0813", "label": "DeepSeek V4 Pro" }));

        store.agent_content_delete("def-pane", CONTENT_TYPE).unwrap();
        carry_for_block(&store, &store, BLOCK, &mut HashMap::new());
        assert_eq!(shown(&store), serde_json::Value::Null, "back on the harness's own sign-in the pane shows its own model again");
    }
}
