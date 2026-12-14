// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An Antigravity CLI (`agy`) agent on Google Cloud's Vertex AI, billed to a Google Cloud project's credit, with a
//! service account whose key the agent never holds.
//!
//! The person writes one line in My Agents, `AGY_VERTEX_CREDENTIALS_ENTRY=vault:<entry id>`: an api-key entry whose
//! value is a service account key file (JSON, `type` `service_account`). At launch AgentMux reads the key itself, mints
//! one-hour access tokens from it, and serves them on a loopback port of the agent's own (`server.rs`), as the token address of a
//! credentials file made for the launch (`GOOGLE_APPLICATION_CREDENTIALS`). The file has the account's email and project and a
//! throwaway key that belongs to no account (`account::stub_key_pem`). Google's libraries read that variable first, then the
//! file `gcloud auth application-default login` left in the person's own folder, and only then a metadata server, so the file is
//! what keeps the agent from quietly running as the person. The agent holds a token for an hour at a time and never the key:
//! not in its environment, a file, a transcript or an error. An agent whose own tools call Google get the same tokens, so they
//! have the account's role and nothing more (the role is Agent Platform User and no other).
//!
//! The endpoint answers only a POST to the random path the file names (`server.rs`). The key is the Vault's: each exchange of it
//! for a token, and each refusal by Google, leaves a line in the Vault's record under the agent's name, and an entry the person
//! keeps for themselves (`person-only`, `master`) or a value an agent set and the person has not seen is not used. The endpoint
//! lives as long as the agent's process: it ends when the agent stops, exits, fails to start or starts again. A key that cannot be
//! used stops the launch with the reason: the agent never quietly runs on another sign-in. A raw `GOOGLE_APPLICATION_CREDENTIALS`
//! line stays refused (`agent_env`), and the launch replaces any that srv itself holds.

mod account;
mod server;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use crate::backend::storage::store::Store;
use account::{ServiceAccount, TOKEN_URI};
pub use server::Running;

/// How long after a line for Google's refusing the key the next one may be written: a key that stays refused is one line, not one per
/// request.
const REFUSAL_NOTE_SECONDS: i64 = 900;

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
    identity_store: Option<Arc<Store>>,
) -> Result<Option<Running>, String> {
    let Some(entry) = wanted(provider, env)? else { return Ok(None) };
    let (account, slug) = account_of(&entry, block_id, env, mstore, identity_store.as_deref()).map_err(|why| not_started(&why))?;
    let (project, email) = (account.project_id.clone(), account.client_email.clone());
    let audit = recorder(identity_store.ok_or_else(|| not_started("there is no Vault to read it from"))?, entry, slug);
    let minter = server::Minter::new(account, TOKEN_URI, audit, &format!("agy-vertex:{block_id}"));
    let mut running = server::start(minter).map_err(|why| not_started(&why))?;
    let file = write_credentials_file(&running, block_id).map_err(|why| not_started(&why))?;
    running.remove_on_drop(file.clone());
    point_env(env, &project, &file);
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

/// What each exchange with Google writes in the Vault's record: a line when Google gave a token, and one when it refused the key,
/// at most one of those in [`REFUSAL_NOTE_SECONDS`].
fn recorder(store: Arc<Store>, entry: String, agent: String) -> server::Audit {
    let last_refusal = AtomicI64::new(0);
    Arc::new(move |exchange| {
        let ok = exchange == server::Exchange::Minted;
        if ok || may_note_refusal(&last_refusal, agentmux_common::time::now_secs()) {
            crate::backend::vault::endpoint_key::record_exchange(&store, &entry, &agent, ok);
        }
    })
}

/// Whether a refusal at `now` is written, given when the last one was: and if it is, this is the last one.
fn may_note_refusal(last: &AtomicI64, now: i64) -> bool {
    let before = last.load(Ordering::SeqCst);
    now - before >= REFUSAL_NOTE_SECONDS && last.compare_exchange(before, now, Ordering::SeqCst, Ordering::SeqCst).is_ok()
}

/// The service account the Vault entry `entry` holds, for the agent behind `block_id`, and the agent's name.
fn account_of(entry: &str, block_id: &str, env: &HashMap<String, String>, mstore: Option<&Store>, identity_store: Option<&Store>) -> Result<(ServiceAccount, String), String> {
    let (Some(mstore), Some(identity_store)) = (mstore, identity_store) else { return Err("there is no Vault to read it from".to_string()) };
    let who = crate::backend::spawn_env::endpoint::who_of(mstore, block_id, env).ok_or("no agent is behind this launch")?;
    let json = crate::backend::vault::endpoint_key::for_launch_as(identity_store, entry, &who.id, &who.slug, crate::backend::vault::endpoint_key::USED_TO_SIGN).map_err(|why| {
        tracing::warn!(agent = %who.slug, error = %why, "spawn env: the Vertex service account entry was not available");
        "its Vault entry is missing, is not an api-key entry, is kept for the person only, holds a value an agent set that the person has not seen, or is not shared with this agent".to_string()
    })?;
    crate::backend::transcript::withhold::register(&json);
    let account = ServiceAccount::parse(&json).map_err(|why| format!("the entry's key file is not usable: {why}"))?;
    Ok((account, who.slug))
}

/// The credentials file of this launch: a service account file (the account's own email and project) whose key is the throwaway of
/// `account::stub_key_pem` and whose token address is the endpoint serving this agent. It holds no secret of the account, and is
/// readable by the user alone; it is removed when the endpoint ends.
fn credentials_json(running: &server::Running) -> String {
    let account = running.account();
    serde_json::json!({
        "type": "service_account",
        "project_id": account.project_id,
        "private_key_id": "agentmux-local",
        "private_key": account::stub_key_pem(),
        "client_email": account.client_email,
        "client_id": "0",
        "auth_uri": "https://accounts.google.com/o/oauth2/auth",
        "token_uri": running.token_uri(),
        "universe_domain": "googleapis.com",
    })
    .to_string()
}

/// Writes [`credentials_json`] under AgentMux's data folder, in a folder named by the agent's block.
fn write_credentials_file(running: &server::Running, block_id: &str) -> Result<std::path::PathBuf, String> {
    let name: String = block_id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    if name.is_empty() {
        return Err("no agent id to name its credentials folder by".to_string());
    }
    let dir = crate::backend::base::get_mux_data_dir().join("agy-vertex").join(name);
    std::fs::create_dir_all(&dir).map_err(|e| format!("its credentials folder could not be made ({e})"))?;
    let file = dir.join("credentials.json");
    write_private(&file, &credentials_json(running)).map_err(|e| format!("its credentials file could not be written ({e})"))?;
    Ok(file)
}

/// `text` in `file`, readable by the user alone where the system has such a thing.
fn write_private(file: &std::path::Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(file)?.write_all(text.as_bytes())
}

/// Points the launch at the agent's credentials file, and at Vertex in the account's project (the lines of a hand-chosen route are
/// kept as the person wrote them).
fn point_env(env: &mut HashMap<String, String>, project: &str, credentials: &std::path::Path) {
    // The file ahead of the person's own: Google's libraries read `GOOGLE_APPLICATION_CREDENTIALS` first, then the file `gcloud auth
    // application-default login` left in the person's own folder, then a metadata server. Naming the agent's file here is what
    // keeps the agent from quietly running as someone else (whatever srv's own environment holds is replaced).
    env.insert("GOOGLE_APPLICATION_CREDENTIALS".to_string(), credentials.to_string_lossy().into_owned());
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
        assert!(!env.contains_key("GOOGLE_APPLICATION_CREDENTIALS"), "no route is half set up");
    }

    #[test]
    fn a_refused_key_is_noted_once_in_a_while_and_not_once_per_request() {
        let last = AtomicI64::new(0);
        assert!(may_note_refusal(&last, 10_000));
        assert!(!may_note_refusal(&last, 10_000 + REFUSAL_NOTE_SECONDS - 1));
        assert!(may_note_refusal(&last, 10_000 + REFUSAL_NOTE_SECONDS));
    }

    #[tokio::test]
    async fn the_credentials_file_names_the_endpoint_and_holds_nothing_of_the_account() {
        let account = ServiceAccount::parse(&account::tests::key_file("service_account", "proj-1")).unwrap();
        let audit: server::Audit = Arc::new(|_| {});
        let running = server::start(server::Minter::new(account, TOKEN_URI, audit, "agy-vertex:test")).unwrap();
        let text = credentials_json(&running);
        let file: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["type"], "service_account");
        assert_eq!(file["token_uri"], running.token_uri().as_str());
        assert_eq!((file["project_id"].as_str(), file["client_email"].as_str()), (Some("proj-1"), Some("agy-vertex@proj-1.iam.gserviceaccount.com")));
        assert_eq!(file["private_key_id"], "agentmux-local", "not the account's key id");
        assert!(!text.contains("kid-1"), "no id of the account's key");
        // It is written readable by the user alone, and is gone when the endpoint ends.
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("credentials.json");
        write_private(&path, &text).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        let mut running = running;
        running.remove_on_drop(path.clone());
        drop(running);
        assert!(!path.exists());
    }

    #[test]
    fn the_launch_is_pointed_at_the_look_alike_and_the_agents_own_credentials_file() {
        let mut env = env_of(&[("GOOGLE_APPLICATION_CREDENTIALS", "/some/file.json"), ("GOOGLE_CLOUD_LOCATION", "us-central1")]);
        let file = std::path::Path::new("/agy/credentials.json");
        point_env(&mut env, "proj-1", file);
        assert_eq!(env["GOOGLE_APPLICATION_CREDENTIALS"], file.to_string_lossy(), "the agent's own file, ahead of the person's gcloud one and of srv's");
        assert!(!env.keys().any(|k| k.starts_with("GCE_METADATA")), "no metadata server is named: nothing but the credentials file answers");
        let mut bare = HashMap::new();
        point_env(&mut bare, "proj-1", file);
        assert_eq!(bare.get("GOOGLE_APPLICATION_CREDENTIALS").map(String::as_str), file.to_str(), "also when the agent had none");
        assert_eq!((env["AGY_ADC_AUTH"].as_str(), env["GOOGLE_CLOUD_PROJECT"].as_str(), env["GOOGLE_CLOUD_QUOTA_PROJECT"].as_str()), ("true", "proj-1", "proj-1"));
        assert_eq!(env["GOOGLE_CLOUD_LOCATION"], "us-central1", "a region the person chose is kept");
    }
}
