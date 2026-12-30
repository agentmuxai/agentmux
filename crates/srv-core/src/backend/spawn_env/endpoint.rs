// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A Claude Code agent pointed at a server of its own: `ANTHROPIC_BASE_URL` in its environment names
//! something other than Anthropic (a local model, a LAN server, a proxy; set by an agent through
//! `Agents env_set` or by the person in My Agents).
//!
//! The rule, applied to every spawn after the account's credentials were put in the environment:
//! **the person's Claude sign-in goes only to Anthropic.** Whatever the account injected (its
//! config directory with the OAuth login, an OAuth token variable, an API key) is taken out, the
//! CLI is given a private config directory with no sign-in in it, and its credentials are only what
//! the agent's own environment gave it: a Vault entry the person opened to that agent, a
//! placeholder for a server that ignores the key, or nothing (then a placeholder, so the CLI does
//! not fall back to asking for a sign-in). Otherwise the sign-in would go to the other server, over
//! plain HTTP for a LAN one.
//!
//! An agent on a model route (`model_gateway`) is not touched here: the route's own variables are put
//! in after this step and name srv's gateway, which holds the key.

use crate::backend::agent_env;
use std::collections::HashMap;

/// The key the CLI is given when the agent's environment gave none: a value, so it never asks for a
/// sign-in, and one that is no credential.
pub const NO_KEY_PLACEHOLDER: &str = "agentmux-no-key";

/// The environment variables that carry a Claude login or key that the account puts in.
const ACCOUNT_VARIABLES: &[&str] = &["CLAUDE_CODE_OAUTH_TOKEN", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_API_KEY"];

/// Whether `name` is one of the variables that carry the person's Claude login. The endpoint step leaves
/// these empty, and `apply_working_dir` removes an empty one from the child command.
pub(crate) fn is_account_variable(name: &str) -> bool {
    ACCOUNT_VARIABLES.iter().any(|n| n.eq_ignore_ascii_case(name))
}

/// For an agent on a linked account: empties each login variable the agent's own environment (`env`) doesn't
/// set, so that one inherited from srv's environment is not used in place of the account. Not where the base URL
/// is another server's: the inherited variable is then that server's key, and without it the account's own
/// login would be sent there.
pub(crate) fn empty_inherited_logins(env: &mut HashMap<String, String>, inherited_base_url: Option<&str>) {
    let base_url = nonempty(env, "ANTHROPIC_BASE_URL").or_else(|| inherited_base_url.map(str::to_string));
    if base_url.is_some_and(|url| !url.trim().is_empty() && !agent_env::is_anthropic_url(&url)) {
        return;
    }
    empty_unset(env, ACCOUNT_VARIABLES);
}

/// Sets each of `names` empty that `env` doesn't hold in any spelling.
pub(crate) fn empty_unset(env: &mut HashMap<String, String>, names: &[&str]) {
    for name in names {
        if !env.keys().any(|k| k.eq_ignore_ascii_case(name)) {
            env.insert(name.to_string(), String::new());
        }
    }
}

/// What the agent's own environment (`cmd:env`, before the account's variables) asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Endpoint {
    pub base_url: String,
    /// `ANTHROPIC_AUTH_TOKEN` as written: a `vault:<id>` reference or a placeholder.
    pub auth_token: Option<String>,
    /// `ANTHROPIC_API_KEY` as written.
    pub api_key: Option<String>,
}

/// Every non-empty value written for `name`, in any spelling (a launch on Windows reads names without
/// regard to case, so `anthropic_base_url` is the same setting), ordered by spelling so the choice is stable.
fn values_of(env: &HashMap<String, String>, name: &str) -> Vec<String> {
    let mut spellings: Vec<(&String, &String)> = env.iter().filter(|(k, _)| k.eq_ignore_ascii_case(name)).collect();
    spellings.sort();
    spellings.into_iter().map(|(_, v)| v.trim()).filter(|v| !v.is_empty()).map(str::to_string).collect()
}

fn nonempty(env: &HashMap<String, String>, name: &str) -> Option<String> {
    values_of(env, name).into_iter().next()
}

/// The custom endpoint `own` (the agent's own environment) asks for, or `None` where it names
/// none or names Anthropic's own API.
pub fn requested(own: &HashMap<String, String>) -> Option<Endpoint> {
    // Two spellings that disagree: the one that is not Anthropic's decides, so the sign-in stays home.
    let base_url = values_of(own, "ANTHROPIC_BASE_URL").into_iter().find(|u| !agent_env::is_anthropic_url(u))?;
    Some(Endpoint { base_url, auth_token: nonempty(own, "ANTHROPIC_AUTH_TOKEN"), api_key: nonempty(own, "ANTHROPIC_API_KEY") })
}

/// Where the CLI's private config directory is for this agent on the server at `base_url`: beside the shared
/// one, never in it, so no sign-in is ever visible there. The address is part of the name, so a conversation
/// belongs to the server it was held with: pointing the agent at another server (or back) gives the CLI a
/// directory that does not hold it, and the next launch cannot resume it there (`--resume` is a lookup in
/// this directory), where one folder per agent would send A's history to B.
pub fn private_config_dir(shared_auth_dir: &str, agent_slug: &str, base_url: &str) -> String {
    let safe: String = agent_slug.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    let shared = std::path::Path::new(shared_auth_dir);
    let base = shared.parent().unwrap_or(shared);
    let name = if safe.is_empty() { "agent".to_string() } else { safe };
    base.join("claude-endpoint").join(format!("{name}-{}", address_key(base_url))).to_string_lossy().into_owned()
}

/// [`private_config_dir`] beside this computer's shared Claude directory, for the agent `who`.
fn private_dir_for(who: Option<&Who>, base_url: &str) -> String {
    let shared = crate::backend::providers::get_provider("claude").and_then(|p| crate::backend::providers::default_auth_dir(p).ok());
    private_config_dir(&shared.unwrap_or_default(), who.map(|w| w.slug.as_str()).unwrap_or_default(), base_url)
}

/// The private config directory of the pane `block_id`, when its agent has its own model server: its spawn points the
/// CLI there ([`guard`]) whatever account is bound, so that is where its session files are. `None` for any other pane.
pub fn private_config_dir_of_block(
    mstore: &crate::backend::storage::store::Store,
    block_id: &str,
    block_meta: &crate::backend::obj::MetaMapType,
) -> Option<std::path::PathBuf> {
    let own = crate::backend::blockcontroller::cmd_env_of(block_meta);
    let endpoint = requested(&own).filter(|_| is_claude(block_meta))?;
    Some(private_dir_for(who_of(mstore, block_id, &own).as_ref(), &endpoint.base_url).into())
}

/// A short, stable key for a server address: the same server written with a different case or a trailing
/// slash is the same key.
fn address_key(base_url: &str) -> String {
    let normal = base_url.trim().trim_end_matches('/').to_ascii_lowercase();
    crate::backend::memory::record::sha256_hex(normal.as_bytes()).chars().take(8).collect()
}

/// Takes the account's login out of `env` and gives the CLI the endpoint and the keys the agent's
/// own environment asked for. `resolve_vault` turns an entry id into its value, or `None` when the
/// agent may not have it (the key is then left out: never a fallback to another key).
pub fn apply(env: &mut HashMap<String, String>, endpoint: &Endpoint, config_dir: &str, resolve_vault: &dyn Fn(&str) -> Option<String>) {
    // Every spelling of the names set below goes first, so the child never sees one name twice.
    env.retain(|k, _| {
        !ACCOUNT_VARIABLES.iter().chain(&["CLAUDE_CONFIG_DIR", "ANTHROPIC_BASE_URL"]).any(|n| n.eq_ignore_ascii_case(k))
    });
    env.insert("CLAUDE_CONFIG_DIR".to_string(), config_dir.to_string());
    env.insert("ANTHROPIC_BASE_URL".to_string(), endpoint.base_url.clone());
    // Left empty, not absent: the child inherits srv's own environment, which may hold the person's token, and
    // `apply_working_dir` removes an emptied login variable from the child command.
    env.insert("CLAUDE_CODE_OAUTH_TOKEN".to_string(), String::new());
    let value_of = |written: &Option<String>| {
        written.as_deref().and_then(|w| match agent_env::vault_ref(w) {
            Some(id) => {
                let value = resolve_vault(id);
                // A Vault value handed to the agent's process is never written into its transcript.
                if let Some(value) = &value {
                    crate::backend::transcript::withhold::register(value);
                }
                value
            }
            None => Some(w.to_string()),
        })
    };
    let (token, key) = (value_of(&endpoint.auth_token), value_of(&endpoint.api_key));
    match (token, &key) {
        (Some(token), _) => {
            env.insert("ANTHROPIC_AUTH_TOKEN".to_string(), token);
        }
        // A key and no token: the CLI sends the key; a token would take its place, so it is emptied.
        (None, Some(_)) => {
            env.insert("ANTHROPIC_AUTH_TOKEN".to_string(), String::new());
        }
        (None, None) => {
            env.insert("ANTHROPIC_AUTH_TOKEN".to_string(), NO_KEY_PLACEHOLDER.to_string());
        }
    }
    // Always set, empty when the agent gave none, so no other key the account held is used.
    env.insert("ANTHROPIC_API_KEY".to_string(), key.unwrap_or_default());
}

/// `line`, a `result` frame from an agent on its own model server, with the CLI's cost figures taken out: it
/// prices the tokens as a Claude model's, which says nothing about a local model (free) or another vendor's
/// (an unknown price), so no figure is better than that one. `None` for any other frame, and for one with none.
pub(crate) fn without_cost_estimate(line: &str) -> Option<String> {
    let mut frame: serde_json::Value = serde_json::from_str(line).ok()?;
    if frame.get("type").and_then(serde_json::Value::as_str) != Some("result") {
        return None;
    }
    let object = frame.as_object_mut()?;
    let mut removed = object.remove("total_cost_usd").is_some();
    removed |= object.remove("cost_usd").is_some();
    if let Some(usage) = object.get_mut("modelUsage").and_then(serde_json::Value::as_object_mut) {
        for entry in usage.values_mut().filter_map(serde_json::Value::as_object_mut) {
            removed |= entry.remove("costUSD").is_some();
        }
    }
    removed.then(|| frame.to_string())
}

/// The agent a spawn is for, as the endpoint step needs it.
pub(crate) struct Who {
    pub(crate) id: String,
    pub(crate) slug: String,
    /// The agent runs in a container.
    pub(crate) container: bool,
}

pub(crate) fn who_of(mstore: &crate::backend::storage::store::Store, block_id: &str, env: &HashMap<String, String>) -> Option<Who> {
    let instance = mstore.instance_get_active_for_block(block_id).ok().flatten()?;
    let def = mstore.agent_def_get(&instance.definition_id).ok().flatten()?;
    let container = def.runtime().is_container();
    let slug = if def.slug.is_empty() { env.get("AGENTMUX_AGENT_SLUG").cloned().unwrap_or_default() } else { def.slug };
    Some(Who { id: def.id, slug, container })
}

/// Whether the pane runs the Claude Code CLI. `agentProvider` is written from the definition verbatim, so it can
/// be a legacy alias (`claude-code`, `claude_code`): it is resolved, as the model rule does, or a Claude agent on
/// an alias would keep the person's sign-in on a custom server. Nothing written (or only blanks) is Claude, the
/// default a launch assumes; any other provider is not.
pub(super) fn is_claude(block_meta: &crate::backend::obj::MetaMapType) -> bool {
    let written = crate::backend::obj::meta_get_string(block_meta, "agentProvider", "");
    written.trim().is_empty() || crate::backend::providers::resolve_provider_alias(written.trim()) == "claude"
}

/// Whether a spawn brings its own Claude endpoint: the pane runs Claude Code and `own` (its own environment,
/// `cmd:env`) names a model server other than Anthropic's. The spawn and the quiet recheck of a held message's
/// gate (`server/jekt_held.rs`) both ask this, so a held message is released exactly when the spawn would pass.
pub fn own_claude_endpoint(block_meta: &crate::backend::obj::MetaMapType, own: &HashMap<String, String>) -> bool {
    is_claude(block_meta) && requested(own).is_some()
}

/// [`own_claude_endpoint`] for a block's own `cmd:env`, as a spawn reads it.
pub fn own_claude_endpoint_of(block_meta: &crate::backend::obj::MetaMapType) -> bool {
    own_claude_endpoint(block_meta, &crate::backend::blockcontroller::cmd_env_of(block_meta))
}

/// The identity step of a spawn (the account's variables over the agent's own), then this step, then the
/// note of which account the run uses. `base_env_vars` is the agent's own environment.
pub(crate) async fn inject_identity(
    mstore: std::sync::Arc<crate::backend::storage::store::Store>,
    id_store: std::sync::Arc<crate::backend::storage::store::Store>,
    identity_store: std::sync::Arc<crate::backend::storage::store::Store>,
    broker: Option<std::sync::Arc<crate::backend::mps::Broker>>,
    block_meta: &crate::backend::obj::MetaMapType,
    block_id: &str,
    base_env_vars: HashMap<String, String>,
) -> Result<HashMap<String, String>, crate::identity::resolver::SpawnGateError> {
    let (own, mstore_after) = (base_env_vars.clone(), mstore.clone());
    // The account's login is discarded for this agent below, so the identity step neither injects nor requires it.
    let own_claude_endpoint = own_claude_endpoint(block_meta, &own);
    let mut env_vars = crate::identity::token_warmup::inject_after_warmup(
        mstore,
        id_store,
        identity_store.clone(),
        broker,
        block_id.to_string(),
        base_env_vars,
        own_claude_endpoint,
    )
    .await?;
    guard(&mut env_vars, &own, block_meta, block_id, mstore_after.clone(), identity_store.clone()).await;
    super::vault_refs::resolve(&mut env_vars, block_meta, block_id, mstore_after.clone(), identity_store.clone()).await;
    super::run_account::note_run_account(&mstore_after, &identity_store, block_id);
    super::run_account::note_run_route(&mstore_after, block_id, &own);
    Ok(env_vars)
}

/// The endpoint step of a spawn (`build::build_persistent_spawn_env`): `own` is what the agent's own
/// environment asked for, `env_vars` the spawn environment after the account's variables went in. A
/// Claude Code agent that asked for a custom server has the account's login taken out and its own
/// keys put in (`apply`). Does nothing for another harness or for Anthropic's own address.
pub(crate) async fn guard(
    env_vars: &mut HashMap<String, String>,
    own: &HashMap<String, String>,
    block_meta: &crate::backend::obj::MetaMapType,
    block_id: &str,
    mstore: std::sync::Arc<crate::backend::storage::store::Store>,
    identity_store: std::sync::Arc<crate::backend::storage::store::Store>,
) {
    if !is_claude(block_meta) {
        return;
    }
    let Some(endpoint) = requested(own) else {
        // A container agent that no longer asks for a server of its own keeps no record of it and no token for it.
        if let Some(who) = who_of(&mstore, block_id, env_vars).filter(|w| w.container) {
            crate::backend::model_gateway::own_endpoint::forget(&who.id);
        }
        return;
    };
    let Some(provider) = crate::backend::providers::get_provider("claude") else { return };
    let (spawn_env, block) = (env_vars.clone(), block_id.to_string());
    let done = tokio::task::spawn_blocking(move || {
        let mut env = spawn_env;
        let who = who_of(&mstore, &block, &env);
        let dir = private_dir_for(who.as_ref(), &endpoint.base_url);
        if let Err(e) = crate::backend::providers::prepare_provider_auth_dir(provider, &dir) {
            tracing::warn!(block_id = %block, dir = %dir, error = %e, "endpoint: could not prepare the agent's private config directory");
        }
        if let Some(who) = who.as_ref().filter(|w| w.container) {
            apply_container(&mut env, &endpoint, &dir, who, std::env::var("AGENTMUX_LOCAL_URL").ok().as_deref());
            return env;
        }
        let resolve = |entry_id: &str| -> Option<String> {
            let who = who.as_ref()?;
            match crate::backend::vault::endpoint_key::for_launch(&identity_store, entry_id, &who.id, &who.slug) {
                Ok(value) => Some(value.to_string()),
                Err(why) => {
                    tracing::warn!(agent = %who.slug, error = %why, "endpoint: a Vault key named in the agent's environment was not put in");
                    None
                }
            }
        };
        apply(&mut env, &endpoint, &dir, &resolve);
        env
    })
    .await;
    match done {
        Ok(env) => *env_vars = env,
        // The step died: the agent starts with no login at all rather than with the person's.
        Err(e) => {
            tracing::error!(block_id = %block_id, error = %e, "endpoint: the step failed; the agent is started without a login");
            no_login(env_vars);
        }
    }
}

/// [`apply`] for a container agent. The container is given neither the server's address nor a key: it is pointed at the
/// gateway's route of an agent's own server (`model_gateway::own_endpoint`) with a token of its own, and what the agent asked
/// for stays in srv, which makes the call and reads the key from the Vault for each request. `config_dir` is on the host only
/// (it names the agent's Personal Memory folder and the server its conversations belong to). The account's login is not
/// mounted: the route is no login (`container::mounts`).
fn apply_container(env: &mut HashMap<String, String>, endpoint: &Endpoint, config_dir: &str, who: &Who, local_url: Option<&str>) {
    use crate::backend::model_gateway::{own_endpoint, token};
    env.retain(|k, _| !ACCOUNT_VARIABLES.iter().chain(&["CLAUDE_CONFIG_DIR", "ANTHROPIC_BASE_URL"]).any(|n| n.eq_ignore_ascii_case(k)));
    let Some(local_url) = local_url else {
        tracing::warn!(agent = %who.slug, "endpoint: srv's own address is not known; the container agent is started without a login");
        no_login(env);
        return;
    };
    env.insert("CLAUDE_CONFIG_DIR".to_string(), config_dir.to_string());
    own_endpoint::set(&who.id, endpoint.clone());
    let token = token::token_for(&who.slug, &who.id, own_endpoint::ROUTE_ID);
    env.extend(own_endpoint::env_for(&token, local_url));
}

/// No login for the child: the account variables emptied (an absent name would be inherited from srv's
/// own environment) and the config directory a folder with nothing in it (an absent one is the person's
/// own `~/.claude`).
fn no_login(env: &mut HashMap<String, String>) {
    for name in ACCOUNT_VARIABLES {
        env.insert((*name).to_string(), String::new());
    }
    env.insert("CLAUDE_CONFIG_DIR".to_string(), std::env::temp_dir().join("agentmux-no-login").to_string_lossy().into_owned());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inherited_logins_are_emptied_except_where_they_belong_to_another_server() {
        let emptied = |own: &[(&str, &str)], inherited_base_url: Option<&str>| {
            let mut env: HashMap<String, String> = own.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
            empty_inherited_logins(&mut env, inherited_base_url);
            ACCOUNT_VARIABLES.iter().all(|n| env.get(*n).is_some_and(String::is_empty))
        };
        assert!(emptied(&[], None));
        assert!(emptied(&[], Some("")));
        assert!(emptied(&[], Some("https://api.anthropic.com")));
        assert!(!emptied(&[], Some("https://llm.example.com")), "that server's key stays");
        assert!(!emptied(&[("ANTHROPIC_BASE_URL", "https://llm.example.com")], Some("https://api.anthropic.com")));
    }

    #[test]
    fn the_clis_cost_estimate_is_taken_out_of_a_result_and_nothing_else_is() {
        let line = r#"{"type":"result","total_cost_usd":0.008,"cost_usd":0.008,"num_turns":1,"usage":{"output_tokens":6},"modelUsage":{"llama3.2:1b":{"costUSD":0.008,"outputTokens":6}}}"#;
        let out: serde_json::Value = serde_json::from_str(&without_cost_estimate(line).unwrap()).unwrap();
        assert_eq!(
            out,
            serde_json::json!({"type":"result","num_turns":1,"usage":{"output_tokens":6},"modelUsage":{"llama3.2:1b":{"outputTokens":6}}})
        );
        assert_eq!(without_cost_estimate(r#"{"type":"assistant","total_cost_usd":1}"#), None, "not a result frame");
        assert_eq!(without_cost_estimate(r#"{"type":"result","num_turns":1}"#), None, "no figure to take out");
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    fn account() -> HashMap<String, String> {
        env(&[
            ("CLAUDE_CONFIG_DIR", "C:/shared/providers/claude"),
            ("CLAUDE_CODE_OAUTH_TOKEN", "sk-ant-oat01-PERSONS-LOGIN"),
            ("ANTHROPIC_API_KEY", "sk-ant-api03-PERSONS-KEY"),
            ("ANTHROPIC_AUTH_TOKEN", "persons-bearer"),
            ("TZ", "UTC"),
        ])
    }

    fn none(_: &str) -> Option<String> {
        None
    }

    #[test]
    fn a_container_agent_is_given_the_gateway_and_a_token_and_neither_the_server_nor_the_key() {
        let endpoint = requested(&env(&[("ANTHROPIC_BASE_URL", "http://192.0.2.64:11434"), ("ANTHROPIC_AUTH_TOKEN", "vault:entry-1"), ("ANTHROPIC_API_KEY", "vault:entry-2")])).unwrap();
        let who = Who { id: "ae-def".to_string(), slug: "ae-slug".to_string(), container: true };
        let mut spawn = account();
        apply_container(&mut spawn, &endpoint, "C:/shared/providers/claude-endpoint/lolly-0a1b2c3d", &who, Some("http://127.0.0.1:4000"));
        assert_eq!(spawn["CLAUDE_CONFIG_DIR"], "C:/shared/providers/claude-endpoint/lolly-0a1b2c3d");
        assert_eq!(spawn["ANTHROPIC_BASE_URL"], format!("http://127.0.0.1:4000{}own", crate::backend::model_gateway::PATH_PREFIX));
        let token = &spawn["ANTHROPIC_AUTH_TOKEN"];
        assert!(token.starts_with(crate::backend::model_gateway::token::TOKEN_PREFIX), "the token is a gateway token");
        assert_eq!(crate::backend::model_gateway::token::grant_for(token).map(|g| (g.def_id, g.route)), Some(("ae-def".to_string(), "own".to_string())));
        assert_eq!((spawn["ANTHROPIC_API_KEY"].as_str(), spawn["CLAUDE_CODE_OAUTH_TOKEN"].as_str()), ("", ""));
        let everything = format!("{spawn:?}");
        assert!(!everything.contains("192.0.2.64") && !everything.contains("PERSONS") && !everything.contains("vault:"), "the environment holds the server, the login or a key reference");
        assert_eq!(spawn["TZ"], "UTC");
        // What it asked for is srv's, as written.
        assert_eq!(crate::backend::model_gateway::own_endpoint::get("ae-def"), Some(endpoint));
        crate::backend::model_gateway::own_endpoint::forget("ae-def");
    }

    #[test]
    fn without_srvs_address_a_container_agent_is_started_with_no_login_at_all() {
        let endpoint = requested(&env(&[("ANTHROPIC_BASE_URL", "http://192.0.2.64:11434")])).unwrap();
        let who = Who { id: "ae-def-2".to_string(), slug: "ae-slug-2".to_string(), container: true };
        let mut spawn = account();
        apply_container(&mut spawn, &endpoint, "C:/x/claude-endpoint/a-0a1b2c3d", &who, None);
        assert_eq!((spawn["CLAUDE_CODE_OAUTH_TOKEN"].as_str(), spawn["ANTHROPIC_API_KEY"].as_str()), ("", ""));
        assert!(!spawn.values().any(|v| v.contains("PERSONS") || v.contains("192.0.2.64")));
        assert_eq!(crate::backend::model_gateway::own_endpoint::get("ae-def-2"), None);
    }

    #[test]
    fn anthropic_and_no_url_are_not_an_endpoint() {
        assert_eq!(requested(&env(&[])), None);
        assert_eq!(requested(&env(&[("ANTHROPIC_BASE_URL", "")])), None);
        assert_eq!(requested(&env(&[("ANTHROPIC_BASE_URL", "https://api.anthropic.com")])), None);
        assert_eq!(requested(&env(&[("ANTHROPIC_BASE_URL", "https://api.anthropic.com/v1")])), None);
    }

    #[test]
    fn a_lan_server_a_proxy_and_a_lookalike_are_endpoints() {
        for url in ["http://192.0.2.64:11434", "https://proxy.example.com", "https://api.anthropic.com.evil.example", "http://api.anthropic.com"] {
            let e = requested(&env(&[("ANTHROPIC_BASE_URL", url), ("ANTHROPIC_AUTH_TOKEN", "ollama")])).unwrap();
            assert_eq!(e.base_url, url);
            assert_eq!(e.auth_token.as_deref(), Some("ollama"));
        }
    }

    #[test]
    fn the_persons_sign_in_is_not_sent_to_a_custom_server() {
        let endpoint = requested(&env(&[("ANTHROPIC_BASE_URL", "http://192.0.2.64:11434"), ("ANTHROPIC_AUTH_TOKEN", "ollama")])).unwrap();
        let mut spawn = account();
        apply(&mut spawn, &endpoint, "C:/shared/providers/claude-endpoint/lolly", &none);
        assert_eq!(spawn["CLAUDE_CONFIG_DIR"], "C:/shared/providers/claude-endpoint/lolly");
        assert_eq!(spawn["ANTHROPIC_BASE_URL"], "http://192.0.2.64:11434");
        assert_eq!(spawn["ANTHROPIC_AUTH_TOKEN"], "ollama");
        assert_eq!(spawn["ANTHROPIC_API_KEY"], "", "the account's key is emptied");
        assert_eq!(spawn["CLAUDE_CODE_OAUTH_TOKEN"], "", "emptied, so a token in srv's own environment does not reach the child");
        assert!(!spawn.values().any(|v| v.contains("PERSONS") || v.contains("persons-bearer")), "{spawn:?}");
        assert_eq!(spawn["TZ"], "UTC", "other variables are left alone");
    }

    #[test]
    fn the_child_command_loses_an_emptied_login_variable_it_would_inherit() {
        let endpoint = requested(&env(&[("ANTHROPIC_BASE_URL", "http://localhost:11434"), ("ANTHROPIC_API_KEY", "local")])).unwrap();
        let mut spawn = account();
        apply(&mut spawn, &endpoint, "/d", &none);
        let mut cmd = tokio::process::Command::new("claude");
        crate::backend::blockcontroller::core::apply_working_dir(&mut cmd, "block-1", "", &spawn);
        let set: HashMap<String, Option<String>> = cmd
            .as_std()
            .get_envs()
            .map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned())))
            .collect();
        // Removed from the child (None), not set to an empty string and not left to be inherited.
        assert_eq!(set.get("CLAUDE_CODE_OAUTH_TOKEN"), Some(&None), "{set:?}");
        assert_eq!(set.get("ANTHROPIC_AUTH_TOKEN"), Some(&None), "{set:?}");
        // The key the endpoint gave is set; the address too.
        assert_eq!(set.get("ANTHROPIC_API_KEY"), Some(&Some("local".to_string())));
        assert_eq!(set.get("ANTHROPIC_BASE_URL"), Some(&Some("http://localhost:11434".to_string())));
    }

    #[test]
    fn a_failed_step_leaves_no_login_and_nothing_to_inherit() {
        let mut spawn = account();
        no_login(&mut spawn);
        for name in ACCOUNT_VARIABLES {
            assert_eq!(spawn[*name], "", "{name}");
        }
        assert!(!spawn["CLAUDE_CONFIG_DIR"].contains("shared"), "{spawn:?}");
        assert_eq!(spawn["TZ"], "UTC");
    }

    #[test]
    fn every_account_variable_is_in_the_overlay_so_none_is_inherited_from_srv() {
        // Whatever the account put in (or did not), the child gets an entry for each, because a name left out
        // is inherited from srv's own environment.
        for endpoint_env in [
            env(&[("ANTHROPIC_BASE_URL", "http://localhost:11434")]),
            env(&[("ANTHROPIC_BASE_URL", "http://localhost:11434"), ("ANTHROPIC_API_KEY", "local")]),
            env(&[("ANTHROPIC_BASE_URL", "http://localhost:11434"), ("ANTHROPIC_AUTH_TOKEN", "ollama")]),
        ] {
            let endpoint = requested(&endpoint_env).unwrap();
            for mut spawn in [env(&[]), account()] {
                apply(&mut spawn, &endpoint, "/d", &none);
                for name in ACCOUNT_VARIABLES {
                    let value = spawn.get(*name).unwrap_or_else(|| panic!("{name} is left to be inherited: {spawn:?}"));
                    assert!(!value.contains("PERSONS") && value != "persons-bearer", "{name}={value}");
                }
            }
        }
    }

    #[test]
    fn with_no_key_given_the_cli_gets_a_placeholder_so_it_does_not_ask_for_a_sign_in() {
        let endpoint = requested(&env(&[("ANTHROPIC_BASE_URL", "http://localhost:11434")])).unwrap();
        let mut spawn = account();
        apply(&mut spawn, &endpoint, "/d", &none);
        assert_eq!(spawn["ANTHROPIC_AUTH_TOKEN"], NO_KEY_PLACEHOLDER);
        assert_eq!(spawn["ANTHROPIC_API_KEY"], "");
    }

    #[test]
    fn a_name_in_any_case_is_the_same_setting_and_leaves_no_second_copy() {
        // An environment saved from My Agents keeps the spelling it was typed in, and a Windows
        // launch reads names without regard to case: the sign-in must stay home either way.
        let own = env(&[("anthropic_base_url", "http://192.0.2.64:11434"), ("Anthropic_Auth_Token", "ollama")]);
        let endpoint = requested(&own).unwrap();
        assert_eq!((endpoint.base_url.as_str(), endpoint.auth_token.as_deref()), ("http://192.0.2.64:11434", Some("ollama")));
        let mut spawn = account();
        spawn.extend(own);
        apply(&mut spawn, &endpoint, "/d", &none);
        let spellings = |name: &str| spawn.keys().filter(|k| k.eq_ignore_ascii_case(name)).count();
        assert_eq!((spellings("ANTHROPIC_BASE_URL"), spellings("ANTHROPIC_AUTH_TOKEN")), (1, 1), "{spawn:?}");
        assert!(!spawn.values().any(|v| v.contains("PERSONS")), "{spawn:?}");
    }

    #[test]
    fn a_claude_agent_is_claude_under_any_name_it_was_written_with() {
        let meta = |provider: Option<&str>| {
            let mut m = crate::backend::obj::MetaMapType::new();
            if let Some(p) = provider {
                m.insert("agentProvider".to_string(), serde_json::json!(p));
            }
            m
        };
        for claude in [None, Some(""), Some("  "), Some("claude"), Some("claude-code"), Some("claude_code")] {
            assert!(is_claude(&meta(claude)), "{claude:?} is Claude");
        }
        for other in ["codex", "codex-cli", "gemini", "no-such-provider"] {
            assert!(!is_claude(&meta(Some(other))), "{other} is not Claude");
        }
    }

    #[test]
    fn two_spellings_that_disagree_never_leave_the_sign_in_going_to_anthropic_by_chance() {
        let own = env(&[("ANTHROPIC_BASE_URL", "https://api.anthropic.com"), ("anthropic_base_url", "http://192.0.2.64:11434")]);
        for _ in 0..8 {
            assert_eq!(requested(&own).unwrap().base_url, "http://192.0.2.64:11434");
        }
    }

    #[test]
    fn an_api_key_alone_is_sent_as_the_key_with_no_token_variable() {
        let endpoint = requested(&env(&[("ANTHROPIC_BASE_URL", "http://localhost:8080"), ("ANTHROPIC_API_KEY", "local")])).unwrap();
        let mut spawn = account();
        apply(&mut spawn, &endpoint, "/d", &none);
        assert_eq!(spawn["ANTHROPIC_API_KEY"], "local");
        assert_eq!(spawn["ANTHROPIC_AUTH_TOKEN"], "", "emptied, not absent: an inherited bearer token must not override the key");
    }

    #[test]
    fn a_vault_reference_is_replaced_by_the_entrys_value_and_a_refused_one_by_nothing() {
        let endpoint = requested(&env(&[("ANTHROPIC_BASE_URL", "https://llm.example.com"), ("ANTHROPIC_AUTH_TOKEN", "vault:k1")])).unwrap();
        let mut spawn = account();
        apply(&mut spawn, &endpoint, "/d", &|id| (id == "k1").then(|| "the-real-key-withhold-canary".to_string()));
        assert_eq!(spawn["ANTHROPIC_AUTH_TOKEN"], "the-real-key-withhold-canary");
        // The value handed to the agent's process is never written into its transcript.
        assert_eq!(crate::backend::transcript::withhold::text("KEY=the-real-key-withhold-canary"), "KEY=[withheld]");
        let mut refused = account();
        apply(&mut refused, &endpoint, "/d", &none);
        assert_eq!(refused["ANTHROPIC_AUTH_TOKEN"], NO_KEY_PLACEHOLDER, "no value, and never the account's");
        assert!(!refused.values().any(|v| v.contains("vault:") || v.contains("PERSONS")), "{refused:?}");
    }

    #[test]
    fn the_private_config_directory_is_beside_the_shared_one_per_agent_and_server() {
        // Windows joins with a backslash; the layout is what matters.
        let dir = |shared: &str, slug: &str, url: &str| private_config_dir(shared, slug, url).replace(std::path::MAIN_SEPARATOR, "/");
        let a = "http://192.0.2.64:11434";
        let key = address_key(a);
        assert_eq!(key.len(), 8);
        assert_eq!(dir("C:/h/shared/providers/claude", "lolly", a), format!("C:/h/shared/providers/claude-endpoint/lolly-{key}"));
        assert_eq!(dir("/h/shared/providers/claude", "../evil/x", a), format!("/h/shared/providers/claude-endpoint/___evil_x-{key}"));
        assert_eq!(dir("/h/shared/providers/claude", "", a), format!("/h/shared/providers/claude-endpoint/agent-{key}"));
        assert!(!dir("/h/shared/providers/claude", "lolly", a).starts_with("/h/shared/providers/claude/"));
    }

    #[test]
    fn a_conversation_belongs_to_the_server_it_was_held_with() {
        let shared = "/h/shared/providers/claude";
        let (a, b) = ("http://192.0.2.64:11434", "https://proxy.example.com");
        let dir = |slug: &str, url: &str| private_config_dir(shared, slug, url);
        assert_ne!(dir("lolly", a), dir("lolly", b), "another server, another directory");
        assert_eq!(dir("lolly", a), dir("lolly", a), "the same server, the same one, back from B as before");
        assert_eq!(dir("lolly", a), dir("lolly", "HTTP://192.0.2.64:11434/"), "case and a trailing slash are not another server");
        assert_ne!(dir("lolly", a), dir("brio", a), "two agents on one server keep their own");
        assert_ne!(dir("lolly", "http://192.0.2.64:11434"), dir("lolly", "http://192.0.2.64:11435"), "a port is part of the address");
    }

    /// The next launch resumes by looking the session up in the spawn's config directory
    /// (`session_backfill::session_is_reachable`): a session taken on A is not there after the agent is pointed at
    /// B, and is not there for B's own session when it is pointed back.
    #[test]
    fn a_session_taken_on_one_server_cannot_be_resumed_on_another() {
        let tmp = tempfile::tempdir().unwrap();
        let shared = tmp.path().join("providers").join("claude");
        let shared = shared.to_string_lossy().into_owned();
        let (a, b) = ("http://192.0.2.64:11434", "https://proxy.example.com");
        let work = "/work/lolly";
        let (dir_a, dir_b) = (private_config_dir(&shared, "lolly", a), private_config_dir(&shared, "lolly", b));
        let take = |dir: &str, sid: &str| {
            let file = crate::backend::session_backfill::session_file_path(dir, work, sid).unwrap();
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, "{\"type\":\"user\"}\n").unwrap();
        };
        let reachable = |dir: &str, sid: &str| crate::backend::session_backfill::session_is_reachable(dir, work, sid);
        take(&dir_a, "sid-a");
        assert!(reachable(&dir_a, "sid-a"), "resumable where it was taken");
        assert!(!reachable(&dir_b, "sid-a"), "pointed at B: the next launch does not find it");
        take(&dir_b, "sid-b");
        assert!(!reachable(&dir_a, "sid-b"), "and what B took is not A's");
        assert!(!reachable(&private_config_dir(&shared, "lolly", "https://api.example.org"), "sid-a"), "a third server finds neither");
    }
}
