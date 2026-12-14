// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An Antigravity CLI (`agy`) agent on Google Cloud's Vertex AI, billed to a Google Cloud project's credit, with a
//! service account whose key the agent never holds.
//!
//! The person writes one line in My Agents, `AGY_VERTEX_CREDENTIALS_ENTRY=vault:<entry id>`: an api-key entry whose
//! value is a service account key file (JSON, `type` `service_account`). At launch AgentMux reads the key itself,
//! mints one-hour access tokens from it, and serves them from a metadata-server look-alike on a loopback port of
//! the agent's own (`server.rs`), named to the harness by `GCE_METADATA_HOST`. agy's credential chain asks the metadata
//! server for the project and a token, so the agent holds the token for an hour at a time and never the key: not in its
//! environment, a file, a transcript or an error. An agent whose own tools call Google read the same metadata server,
//! so they have the account's role and nothing more (the role is Agent Platform User and no other).
//!
//! The key is the Vault's, and a use of it is recorded under the agent's name. The look-alike lives as long as the
//! agent's process: it ends when the agent stops or starts again. A key that cannot be used stops the launch with the
//! reason: the agent never quietly runs on another sign-in. A raw `GOOGLE_APPLICATION_CREDENTIALS` line stays refused
//! (`agent_env`), and the launch empties it, so the child has none, not even srv's own.

mod account;
mod server;

use std::collections::HashMap;

use crate::backend::storage::store::Store;
use account::{ServiceAccount, TOKEN_URI};
pub use server::Running;

/// The variable a person writes the entry in.
pub const ENTRY_VAR: &str = "AGY_VERTEX_CREDENTIALS_ENTRY";

/// Keys another route runs on: one of them next to a Vertex service account is two routes, and the launch asks for one.
const OTHER_ROUTES: &[&str] = &["GEMINI_API_KEY", "GOOGLE_API_KEY", "GOOGLE_CLOUD_API_KEY"];

/// The Vertex route of an agy launch: when `env` names a service account entry, serves tokens from it and points
/// `env` at them, and returns the server, which ends when it is dropped. `None` for any other harness, and for an agent
/// that names none. An error stops the launch.
pub fn at_launch(
    provider: &str,
    env: &mut HashMap<String, String>,
    block_id: &str,
    mstore: Option<&Store>,
    identity_store: Option<&Store>,
) -> Result<Option<Running>, String> {
    let Some(entry) = wanted(provider, env)? else { return Ok(None) };
    let account = account_of(&entry, block_id, env, mstore, identity_store).map_err(|why| not_started(&why))?;
    let (project, email) = (account.project_id.clone(), account.client_email.clone());
    let running = server::start(server::Minter::new(account, TOKEN_URI)).map_err(|why| not_started(&why))?;
    point_env(env, running.addr, &project);
    tracing::info!(block_id, account = %email, "agy: Vertex tokens are served to this agent from a Vault service account key");
    Ok(Some(running))
}

fn not_started(why: &str) -> String {
    format!("This agent's Vertex service account ({ENTRY_VAR}) could not be used, so it was not started: {why}. Fix it in the agent's Environment, or remove it.")
}

/// The entry id `env` names, taken out of it (the child has no use for it), when this launch is an agy one that names one.
fn wanted(provider: &str, env: &mut HashMap<String, String>) -> Result<Option<String>, String> {
    let given = env.remove(ENTRY_VAR);
    let given = given.as_deref().map(str::trim).filter(|v| !v.is_empty());
    let Some(given) = given.filter(|_| provider == "agy") else { return Ok(None) };
    let id = crate::backend::agent_env::vault_ref(given).ok_or_else(|| not_started("it is not a Vault reference (vault:<entry id>)"))?;
    if OTHER_ROUTES.iter().any(|k| env.get(*k).is_some_and(|v| !v.trim().is_empty())) {
        return Err(not_started("the agent also has a Google API key, and one route is enough: remove one of them"));
    }
    Ok(Some(id.to_string()))
}

/// The service account the Vault entry `entry` holds, for the agent behind `block_id`.
fn account_of(entry: &str, block_id: &str, env: &HashMap<String, String>, mstore: Option<&Store>, identity_store: Option<&Store>) -> Result<ServiceAccount, String> {
    let (Some(mstore), Some(identity_store)) = (mstore, identity_store) else { return Err("there is no Vault to read it from".to_string()) };
    let who = crate::backend::spawn_env::endpoint::who_of(mstore, block_id, env).ok_or("no agent is behind this launch")?;
    let json = crate::backend::vault::endpoint_key::for_launch_as(identity_store, entry, &who.id, &who.slug, crate::backend::vault::endpoint_key::USED_TO_SIGN).map_err(|why| {
        tracing::warn!(agent = %who.slug, error = %why, "spawn env: the Vertex service account entry was not available");
        "its Vault entry is missing, is not an api-key entry, or is not shared with this agent".to_string()
    })?;
    crate::backend::transcript::withhold::register(&json);
    ServiceAccount::parse(&json).map_err(|why| format!("the entry's key file is not usable: {why}"))
}

/// Points the launch at the look-alike on `addr`, and at Vertex in the account's project (the lines of a hand-chosen
/// route are kept as the person wrote them).
fn point_env(env: &mut HashMap<String, String>, addr: std::net::SocketAddr, project: &str) {
    let host = addr.to_string();
    env.insert("GCE_METADATA_HOST".to_string(), host.clone());
    env.insert("GCE_METADATA_IP".to_string(), host);
    // A credentials file would be read before the metadata server: none is left for the agent. Emptied, not absent: the child
    // would inherit srv's own copy of an absent name, and the launch takes an emptied credential out of the child.
    env.insert("GOOGLE_APPLICATION_CREDENTIALS".to_string(), String::new());
    for (name, value) in [("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", project), ("GOOGLE_CLOUD_QUOTA_PROJECT", project), ("GOOGLE_CLOUD_LOCATION", "global")] {
        env.entry(name.to_string()).or_insert_with(|| value.to_string());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn env_of(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn only_an_agy_launch_that_names_an_entry_is_given_the_route() {
        let mut none = env_of(&[("GOOGLE_CLOUD_PROJECT", "p")]);
        assert_eq!(wanted("agy", &mut none), Ok(None));
        let mut other = env_of(&[(ENTRY_VAR, "vault:k1")]);
        assert_eq!(wanted("gemini", &mut other), Ok(None));
        assert!(!other.contains_key(ENTRY_VAR), "the child has no use for the reference");
        let mut named = env_of(&[(ENTRY_VAR, " vault:k1 ")]);
        assert_eq!(wanted("agy", &mut named), Ok(Some("k1".to_string())));
        assert!(!named.contains_key(ENTRY_VAR));
    }

    #[test]
    fn a_literal_is_refused_without_being_quoted_and_two_routes_are_not_one() {
        let mut literal = env_of(&[(ENTRY_VAR, "{\"private_key\":\"super-secret-canary\"}")]);
        let why = wanted("agy", &mut literal).unwrap_err();
        assert!(why.contains("vault:<entry id>") && !why.contains("super-secret-canary"), "{why}");
        let mut both = env_of(&[(ENTRY_VAR, "vault:k1"), ("GEMINI_API_KEY", "a-key")]);
        assert!(wanted("agy", &mut both).unwrap_err().contains("one route is enough"));
        let mut blank_key = env_of(&[(ENTRY_VAR, "vault:k1"), ("GEMINI_API_KEY", " ")]);
        assert!(wanted("agy", &mut blank_key).is_ok(), "a key a reference left empty is no second route");
    }

    #[test]
    fn a_launch_without_a_vault_or_an_agent_is_stopped_with_a_reason() {
        let mut env = env_of(&[(ENTRY_VAR, "vault:k1")]);
        let why = at_launch("agy", &mut env, "block-1", None, None).unwrap_err();
        assert!(why.contains("could not be used, so it was not started") && why.contains("no Vault"), "{why}");
        assert!(!env.contains_key("GCE_METADATA_HOST"), "no route is half set up");
    }

    #[test]
    fn the_launch_is_pointed_at_the_look_alike_and_no_credentials_file() {
        let mut env = env_of(&[("GOOGLE_APPLICATION_CREDENTIALS", "/some/file.json"), ("GOOGLE_CLOUD_LOCATION", "us-central1")]);
        point_env(&mut env, "127.0.0.1:4567".parse().unwrap(), "proj-1");
        assert_eq!(env["GCE_METADATA_HOST"], "127.0.0.1:4567");
        assert_eq!(env["GCE_METADATA_IP"], "127.0.0.1:4567");
        assert_eq!(env["GOOGLE_APPLICATION_CREDENTIALS"], "", "emptied, so the launch takes it out of the child, whatever srv's own environment holds");
        let mut bare = HashMap::new();
        point_env(&mut bare, "127.0.0.1:4567".parse().unwrap(), "proj-1");
        assert_eq!(bare.get("GOOGLE_APPLICATION_CREDENTIALS").map(String::as_str), Some(""), "also when the agent had none");
        assert_eq!((env["AGY_ADC_AUTH"].as_str(), env["GOOGLE_CLOUD_PROJECT"].as_str(), env["GOOGLE_CLOUD_QUOTA_PROJECT"].as_str()), ("true", "proj-1", "proj-1"));
        assert_eq!(env["GOOGLE_CLOUD_LOCATION"], "us-central1", "a region the person chose is kept");
    }
}
