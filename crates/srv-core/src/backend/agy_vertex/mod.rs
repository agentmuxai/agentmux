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
//! keeps for themselves (`person-only`, `master`) is not used. The endpoint
//! lives as long as the agent's process: it ends when the agent stops, exits, fails to start or starts again. A key that cannot be
//! used stops the launch with the reason: the agent never quietly runs on another sign-in. A raw `GOOGLE_APPLICATION_CREDENTIALS`
//! line stays refused (`agent_env`), and the launch replaces any that srv itself holds.
//!
//! The Vault's grant is asked again at every token, cached or not: close the Vault to the agent, archive or delete the entry, or
//! tag it for the person only, and the endpoint stops giving tokens at once (a token already given lives out its hour). A
//! container agent is refused at launch, since its credentials are brokered and not served from this computer. The limit: the
//! credentials file is readable by the user's other processes, so a process of the same OS user is inside the boundary, as it is
//! for the Vault key itself.

mod account;
mod server;
pub mod spend;
pub mod usage;

use std::collections::HashMap;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::{Arc, OnceLock};

use crate::backend::storage::store::Store;
use account::{ServiceAccount, TOKEN_URI};
pub use server::Running;

/// How long after a line for Google's refusing the key the next one may be written: a key that stays refused is one line, not one per
/// request.
const REFUSAL_NOTE_SECONDS: i64 = 900;

/// The variable a person writes the entry in.
pub const ENTRY_VAR: &str = "AGY_VERTEX_CREDENTIALS_ENTRY";
pub const SETTING_PROJECT: &str = "agy:vertex:project";
/// The service account the connected Vertex account authenticates as (its credential's `client_email`):
/// the authentication principal, not the project's billing owner, which this machine does not know.
pub const SETTING_SERVICE_ACCOUNT: &str = "agy:vertex:service_account";
pub const SETTING_OWNER_CONFIRMED: &str = "agy:vertex:owner_confirmed";
pub const SETTING_CONFIRMED_PROJECT: &str = "agy:vertex:confirmed_project";

static CONFIG: OnceLock<Arc<crate::backend::wconfig::ConfigState>> = OnceLock::new();
static EVENT_BUS: OnceLock<Arc<crate::backend::eventbus::EventBus>> = OnceLock::new();

pub fn install_config(config: Arc<crate::backend::wconfig::ConfigState>) {
    let _ = CONFIG.set(config);
}

pub fn install_event_bus(event_bus: Arc<crate::backend::eventbus::EventBus>) {
    let _ = EVENT_BUS.set(event_bus);
}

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
    let (account, who) = account_of(&entry, block_id, env, mstore, identity_store.as_deref()).map_err(|why| not_started(&why))?;
    let (project, service_account) = (account.project_id.clone(), account.client_email.clone());
    // Resolved from the person's own lines, before point_env fills the defaults: a defaulted quota
    // project must not shadow a cloud project the person set (see effective_project).
    let billing = effective_project(env, &project);
    // The project the person is asked to confirm is the one that is billed.
    publish_account_details(&billing, &service_account);
    let store = identity_store.ok_or_else(|| not_started("there is no Vault to read it from"))?;
    let (audit, gate) = (recorder(store.clone(), entry.clone(), who.slug), grant_gate(store, entry, who.id));
    let minter = server::Minter::new(account, TOKEN_URI, audit, gate, &format!("agy-vertex:{block_id}"));
    let mut running = server::start(minter).map_err(|why| not_started(&why))?;
    let (folder, file) = write_credentials_file(&running, block_id).map_err(|why| not_started(&why))?;
    running.remove_on_drop(folder);
    running.set_billing_project(billing.clone());
    point_env(env, &project, &billing, &file);
    tracing::info!(block_id, account = %service_account, "agy: Vertex tokens are served to this agent from a Vault service account key");
    Ok(Some(running))
}

pub fn publish_account_details(project: &str, service_account: &str) {
    #[cfg(test)]
    PUBLISHED.with(|last| *last.borrow_mut() = Some(project.to_string()));
    let Some(config) = CONFIG.get() else { return };
    let mut keys = serde_json::Map::new();
    keys.insert(SETTING_PROJECT.to_string(), serde_json::json!(project));
    keys.insert(SETTING_SERVICE_ACCOUNT.to_string(), serde_json::json!(service_account));
    if let Err(error) = crate::backend::config_watcher_fs::merge_settings_to_disk(keys.clone()) {
        tracing::warn!(project, error = %error, "could not persist connected Vertex account details");
        return;
    }
    let merged = crate::backend::config_watcher_fs::merge_settings_into_current(config, keys);
    config.update_settings(merged);
    if let Some(event_bus) = EVENT_BUS.get() {
        crate::backend::config_watcher_fs::broadcast_full_config(config, event_bus);
    }
}

/// A prompt billed to `project` was refused. When it waits for the owner's confirmation, Settings is told of the
/// project, so it can be confirmed there without starting the agent again.
pub fn offer_confirmation(project: &str, server: Option<&Running>) {
    if spend::confirmation_error(project).is_some() {
        publish_account_details(project, server.map_or("", |s| s.account().client_email.as_str()));
    }
}

#[cfg(test)]
thread_local! {
    static PUBLISHED: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// The project this test's thread last published for Settings.
#[cfg(test)]
pub fn last_published_project() -> Option<String> {
    PUBLISHED.with(|last| last.borrow().clone())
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
/// at most one of those in [`REFUSAL_NOTE_SECONDS`]; and one when the grant ended and the endpoint stopped.
fn recorder(store: Arc<Store>, entry: String, agent: String) -> server::Audit {
    use crate::backend::vault::endpoint_key::{record_exchange, Signed};
    let last_refusal = AtomicI64::new(0);
    Arc::new(move |exchange| match exchange {
        server::Exchange::Minted => record_exchange(&store, &entry, &agent, Signed::Token),
        server::Exchange::Revoked => record_exchange(&store, &entry, &agent, Signed::Revoked),
        server::Exchange::Refused => {
            if may_note_refusal(&last_refusal, agentmux_common::time::now_secs()) {
                record_exchange(&store, &entry, &agent, Signed::Refused);
            }
        }
    })
}

/// The Vault's say, asked at every token and again after Google has answered: whether the entry is still one this agent may use (the
/// grant, the kind, the tags). A Vault that could not be read is not a refusal (`server::Grant::CouldNotCheck`).
fn grant_gate(store: Arc<Store>, entry: String, agent_id: String) -> server::Gate {
    use crate::backend::vault::endpoint_key::{check, Check};
    Arc::new(move || match check(&store, &entry, &agent_id) {
        Check::Allowed => server::Grant::Allowed,
        Check::Denied(why) => server::Grant::Denied(why),
        Check::CouldNotCheck(why) => server::Grant::CouldNotCheck(why),
    })
}

/// Removes what a launch left in the data folder (the credentials files of endpoints that were running when srv ended): a file
/// there names a port nothing listens on any more. Called once, when srv starts. It assumes one srv per data home: a second srv
/// started on the same data folder would remove the folders of the first one's running endpoints.
pub fn sweep() {
    let dir = crate::backend::base::get_mux_data_dir().join("agy-vertex");
    if dir.exists() {
        if let Err(e) = std::fs::remove_dir_all(&dir) {
            tracing::warn!(error = %e, "agy: the credentials files of the last run could not be removed");
        }
    }
}

/// Whether a refusal at `now` is written, given when the last one was: and if it is, this is the last one.
fn may_note_refusal(last: &AtomicI64, now: i64) -> bool {
    let before = last.load(Ordering::SeqCst);
    now - before >= REFUSAL_NOTE_SECONDS && last.compare_exchange(before, now, Ordering::SeqCst, Ordering::SeqCst).is_ok()
}

/// The service account the Vault entry `entry` holds, for the agent behind `block_id`, and the agent.
fn account_of(entry: &str, block_id: &str, env: &HashMap<String, String>, mstore: Option<&Store>, identity_store: Option<&Store>) -> Result<(ServiceAccount, crate::backend::spawn_env::endpoint::Who), String> {
    let (Some(mstore), Some(identity_store)) = (mstore, identity_store) else { return Err("there is no Vault to read it from".to_string()) };
    let who = crate::backend::spawn_env::endpoint::who_of(mstore, block_id, env).ok_or("no agent is behind this launch")?;
    if who.container {
        return Err("it runs in a container, and its credentials are brokered to it per use, never served from this computer".to_string());
    }
    let json = crate::backend::vault::endpoint_key::for_launch_as(identity_store, entry, &who.id, &who.slug, crate::backend::vault::endpoint_key::USED_TO_SIGN).map_err(|why| {
        tracing::warn!(agent = %who.slug, error = %why, "spawn env: the Vertex service account entry was not available");
        "its Vault entry is missing, is not an api-key entry, is kept for the person only, or is not shared with this agent".to_string()
    })?;
    crate::backend::transcript::withhold::register(&json);
    let account = ServiceAccount::parse(&json).map_err(|why| format!("the entry's key file is not usable: {why}"))?;
    Ok((account, who))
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

/// Writes [`credentials_json`] under AgentMux's data folder, in a folder of this launch alone (named by the agent's block and the
/// launch), so a restart's new file is never the old one's to remove. Returns the folder and the file.
fn write_credentials_file(running: &server::Running, block_id: &str) -> Result<(std::path::PathBuf, std::path::PathBuf), String> {
    let name: String = block_id.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_')).take(64).collect();
    if name.is_empty() {
        return Err("no agent id to name its credentials folder by".to_string());
    }
    let dir = crate::backend::base::get_mux_data_dir().join("agy-vertex").join(format!("{name}-{}", running.id()));
    std::fs::create_dir_all(&dir).map_err(|e| format!("its credentials folder could not be made ({e})"))?;
    let file = dir.join("credentials.json");
    write_private(&file, &credentials_json(running)).map_err(|e| format!("its credentials file could not be written ({e})"))?;
    Ok((dir, file))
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
/// The project a launch's Vertex spend is billed to, from the person's own env lines: the quota
/// project when they set one (where Google bills), else the cloud project, else the service account's
/// own. A blank value names nothing and falls through. Read before `point_env` fills its defaults, so
/// a defaulted quota project (the account's) never shadows a cloud project the person set.
fn effective_project(env: &HashMap<String, String>, account_project: &str) -> String {
    named_project(env).unwrap_or_else(|| account_project.to_string())
}

/// The billing project `env` names itself: the quota project, else the cloud project; a blank value names nothing.
pub fn named_project(env: &HashMap<String, String>) -> Option<String> {
    let named = |name: &str| env.get(name).map(|v| v.trim()).filter(|v| !v.is_empty()).map(str::to_string);
    named("GOOGLE_CLOUD_QUOTA_PROJECT").or_else(|| named("GOOGLE_CLOUD_PROJECT"))
}

fn point_env(env: &mut HashMap<String, String>, project: &str, quota_project: &str, credentials: &std::path::Path) {
    // The file ahead of the person's own: Google's libraries read `GOOGLE_APPLICATION_CREDENTIALS` first, then the file `gcloud auth
    // application-default login` left in the person's own folder, then a metadata server. Naming the agent's file here is what
    // keeps the agent from quietly running as someone else (whatever srv's own environment holds is replaced).
    env.insert("GOOGLE_APPLICATION_CREDENTIALS".to_string(), credentials.to_string_lossy().into_owned());
    // The quota project's default is the resolved billing project (see effective_project), so the env the
    // child runs with names the same project spend is counted against; the cloud project's default stays
    // the account's own. A line the person set is never overwritten.
    for (name, value) in [("AGY_ADC_AUTH", "true"), ("GOOGLE_CLOUD_PROJECT", project), ("GOOGLE_CLOUD_QUOTA_PROJECT", quota_project), ("GOOGLE_CLOUD_LOCATION", "global")] {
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
        let (audit, gate): (server::Audit, server::Gate) = (Arc::new(|_| {}), Arc::new(|| server::Grant::Allowed));
        let running = server::start(server::Minter::new(account, TOKEN_URI, audit, gate, "agy-vertex:test")).unwrap();
        let text = credentials_json(&running);
        let file: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(file["type"], "service_account");
        assert_eq!(file["token_uri"], running.token_uri().as_str());
        assert_eq!((file["project_id"].as_str(), file["client_email"].as_str()), (Some("proj-1"), Some("agy-vertex@proj-1.iam.gserviceaccount.com")));
        assert_eq!(file["private_key_id"], "agentmux-local", "not the account's key id");
        assert!(!text.contains("kid-1"), "no id of the account's key");
        // It is written readable by the user alone, and is gone when the endpoint ends.
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("launch-1");
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join("credentials.json");
        write_private(&path, &text).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&std::fs::metadata(&path).unwrap().permissions()) & 0o777, 0o600);
        let mut running = running;
        running.remove_on_drop(folder.clone());
        drop(running);
        assert!(!path.exists() && !folder.exists(), "the launch's folder goes with it");
    }

    #[test]
    fn spend_is_billed_to_the_project_the_launch_env_names() {
        let file = std::path::Path::new("/agy/credentials.json");
        // As at launch: resolve from the person's lines first, then point the env, defaulting the quota
        // project from the resolved billing project.
        let pointed = |mut env: HashMap<String, String>| {
            let billing = effective_project(&env, "acct-proj");
            point_env(&mut env, "acct-proj", &billing, file);
            (billing, env)
        };
        // No override: the account's project, as before.
        let (billing, env) = pointed(HashMap::new());
        assert_eq!(billing, "acct-proj");
        assert_eq!(env["GOOGLE_CLOUD_QUOTA_PROJECT"], "acct-proj");
        // Both lines the person's: kept, and spend follows the quota project (where Google bills).
        let (billing, env) = pointed(env_of(&[("GOOGLE_CLOUD_PROJECT", "proj-x"), ("GOOGLE_CLOUD_QUOTA_PROJECT", "quota-proj")]));
        assert_eq!(billing, "quota-proj");
        assert_eq!((env["GOOGLE_CLOUD_PROJECT"].as_str(), env["GOOGLE_CLOUD_QUOTA_PROJECT"].as_str()), ("proj-x", "quota-proj"));
        // Only a cloud project: it is the billing project, and the defaulted quota project agrees with it
        // instead of shadowing it with the account's.
        let (billing, env) = pointed(env_of(&[("GOOGLE_CLOUD_PROJECT", "proj-x")]));
        assert_eq!(billing, "proj-x");
        assert_eq!(env["GOOGLE_CLOUD_QUOTA_PROJECT"], "proj-x", "the child's env names the billed project");
        // A blank override names nothing and falls through.
        let blank = env_of(&[("GOOGLE_CLOUD_QUOTA_PROJECT", " "), ("GOOGLE_CLOUD_PROJECT", "proj-x")]);
        assert_eq!(effective_project(&blank, "acct-proj"), "proj-x");
    }

    #[test]
    fn the_launch_is_pointed_at_the_agents_own_credentials_file() {
        let mut env = env_of(&[("GOOGLE_APPLICATION_CREDENTIALS", "/some/file.json"), ("GOOGLE_CLOUD_LOCATION", "us-central1")]);
        let file = std::path::Path::new("/agy/credentials.json");
        point_env(&mut env, "proj-1", "proj-1", file);
        assert_eq!(env["GOOGLE_APPLICATION_CREDENTIALS"], file.to_string_lossy(), "the agent's own file, ahead of the person's gcloud one and of srv's");
        assert!(!env.keys().any(|k| k.starts_with("GCE_METADATA")), "no metadata server is named: nothing but the credentials file answers");
        let mut bare = HashMap::new();
        point_env(&mut bare, "proj-1", "proj-1", file);
        assert_eq!(bare.get("GOOGLE_APPLICATION_CREDENTIALS").map(String::as_str), file.to_str(), "also when the agent had none");
        assert_eq!((env["AGY_ADC_AUTH"].as_str(), env["GOOGLE_CLOUD_PROJECT"].as_str(), env["GOOGLE_CLOUD_QUOTA_PROJECT"].as_str()), ("true", "proj-1", "proj-1"));
        assert_eq!(env["GOOGLE_CLOUD_LOCATION"], "us-central1", "a region the person chose is kept");
    }
}
