// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which judge may read an agent's conversation (`SPEC_SWARM_SUPERVISOR_REFINED_2026_12_22.md` D7a). The judge is given the
//! end of that conversation, so where it goes is the person's choice:
//!
//! - An agent on a local model or a model server of its own, whatever its harness and however the server is set, is read
//!   only by a local judge, unless the person has chosen the judge in `supervisor:judge`.
//! - An agent on a vendor other than Anthropic is read by Claude only once the person has allowed it
//!   (`supervisor:judge:othervendors`).
//! - The judge is never trusted less than the agent (`crate::privacy`).
//!
//! [`check`] is the one place these are decided: `runner` asks it for the first try and for the retry.

use std::collections::HashMap;

use serde_json::Value;

use crate::backend::agent_env::is_anthropic_url;
use crate::backend::model_gateway::{launch::BLOCK_META_KEY as ROUTE_META_KEY, own_endpoint::ROUTE_ID as OWN_ROUTE};
use crate::backend::obj::{self, Block, MetaMapType};
use crate::backend::storage::store::Store;
use crate::privacy::{privacy_of, Privacy, Subject};

use super::settings::JudgeChoice;

/// What the rules need to know about the agent a judge would read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Judged {
    /// On a local model or a model server of its own.
    pub own_server: bool,
    /// Its vendor is Anthropic. Never on a model server of its own, whatever harness it runs.
    pub anthropic: bool,
    pub level: Privacy,
}

/// The judge being considered.
#[derive(Clone, Copy, Debug)]
pub enum Judge<'a> {
    Claude,
    /// A model route, by its id.
    Route(&'a str),
    /// A model server on this computer or the person's network.
    Local,
}

/// Why a judge may not read an agent's conversation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Barred {
    /// The agent is on a server of its own and the person has chosen no judge.
    OwnServer,
    /// The agent is not on Anthropic and the person has not yet allowed Claude to read such agents.
    NotAllowedYet,
    /// The judge is trusted less than the agent.
    LessTrusted,
}

/// Whether `judge` may read `agent`'s conversation. `chosen` is `supervisor:judge`; `others_allowed` is
/// `supervisor:judge:othervendors`; `levels` holds the person's privacy levels.
pub fn check(agent: &Judged, judge: Judge<'_>, chosen: JudgeChoice, others_allowed: bool, levels: &HashMap<String, Value>) -> Result<(), Barred> {
    if agent.own_server && chosen == JudgeChoice::Auto && !matches!(judge, Judge::Local) {
        return Err(Barred::OwnServer);
    }
    if matches!(judge, Judge::Claude) && !agent.anthropic && !others_allowed {
        return Err(Barred::NotAllowedYet);
    }
    let judge_level = match judge {
        Judge::Claude => privacy_of(levels, Subject::Provider("claude")),
        Judge::Route(id) => privacy_of(levels, Subject::Route(id)),
        Judge::Local => privacy_of(levels, Subject::Route(OWN_ROUTE)),
    };
    if judge_level < agent.level {
        return Err(Barred::LessTrusted);
    }
    Ok(())
}

/// What the rules know about the agent in `block`.
pub fn judged_of(mstore: &Store, block: &Block, levels: &HashMap<String, Value>) -> Judged {
    let provider = obj::meta_get_string(&block.meta, "agentProvider", "");
    let route = block.meta.get(ROUTE_META_KEY).and_then(|r| r.get("route")).and_then(Value::as_str);
    let env = crate::backend::blockcontroller::cmd_env_of(&block.meta);
    let own_server = crate::ambient::cli::has_own_model_server(&block.meta)
        || route == Some(OWN_ROUTE)
        || names_model_server(&env)
        || names_local_model(&block.meta)
        || definition_names_server(mstore, &block.oid);
    let anthropic = !own_server && match route {
        Some(route) => route == "anthropic",
        // The Claude CLI can be pointed at another company's cloud by a flag, with no route.
        None => provider == "claude" && !["CLAUDE_CODE_USE_BEDROCK", "CLAUDE_CODE_USE_VERTEX"].iter().any(|flag| switched_on(&env, flag)),
    };
    let level = privacy_of(levels, Subject::Agent { provider: &provider, route });
    Judged { own_server, anthropic, level }
}

fn switched_on(env: &HashMap<String, String>, name: &str) -> bool {
    env.iter().any(|(k, v)| k.eq_ignore_ascii_case(name) && !matches!(v.trim(), "" | "0" | "false"))
}

/// Whether the environment points a harness at a model server of its own: a base address that is not the vendor's own.
/// Proxies and the addresses of other services (a database, telemetry) are not model servers.
fn names_model_server(env: &HashMap<String, String>) -> bool {
    env.iter().any(|(name, value)| {
        let name = name.to_ascii_uppercase();
        let value = value.trim();
        let names_one = name.ends_with("_BASE_URL") || name.ends_with("_API_BASE") || name == "OLLAMA_HOST" || name == "AZURE_OPENAI_ENDPOINT";
        names_one && !value.is_empty() && !is_vendor_address(&name, value)
    })
}

fn is_vendor_address(name: &str, url: &str) -> bool {
    match name {
        "ANTHROPIC_BASE_URL" => is_anthropic_url(url),
        "OPENAI_BASE_URL" | "OPENAI_API_BASE" => url.strip_prefix("https://api.openai.com").is_some_and(|rest| rest.is_empty() || rest.starts_with('/')),
        _ => false,
    }
}

/// Whether the model the pane asks for is a local one: by its name's prefix or an address in it, or the CLI's own switch
/// for local models.
fn names_local_model(meta: &MetaMapType) -> bool {
    use crate::backend::local_models::model_is_local;
    if model_is_local(&obj::meta_get_string(meta, "agent:model", "")) {
        return true;
    }
    let args: Vec<&str> = meta.get("cmd:args").and_then(Value::as_array).map(|a| a.iter().filter_map(Value::as_str).collect()).unwrap_or_default();
    args.contains(&"--oss") || args.windows(2).any(|w| matches!(w[0], "--model" | "-m") && model_is_local(w[1]))
}

/// Whether the agent's definition gives its vendor an address of its own. A store that can't be read answers yes: the
/// stricter rule then applies.
fn definition_names_server(mstore: &Store, block_id: &str) -> bool {
    let instance = match mstore.instance_get_active_for_block(block_id) {
        Ok(Some(instance)) => instance,
        Ok(None) => return false,
        Err(_) => return true,
    };
    match mstore.agent_def_get(&instance.definition_id) {
        Ok(definition) => definition.is_some_and(|def| {
            let url = def.model_vendor_base_url.trim();
            !url.is_empty() && !is_anthropic_url(url)
        }),
        Err(_) => true,
    }
}

#[cfg(test)]
#[path = "judge_rules_tests.rs"]
mod tests;
