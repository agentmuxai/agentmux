// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The spend watcher's half for the DeepSeek Harness. Nothing counts that harness's calls as they are made, so once a
//! minute each of its agents' day is read from the harness's session logs (`backend::dsh_spend`) and then handled as a
//! route agent's is: the figure on its panes, a note at 50% of its cap, a warning at 80%, and at 100% a stop card, the
//! turn in flight interrupted and the leader told. What it cannot do is refuse the harness's next request, which the
//! gateway does for a route agent: the stop card says so.

use std::path::{Path, PathBuf};

use crate::backend::{dsh_balance, dsh_spend};
use crate::backend::model_gateway::cap::{self, Hit, Scope};
use crate::backend::model_gateway::spend;
use crate::backend::model_gateway::token::Grant;
use crate::backend::obj;
use crate::server::spend_watch::{self, STOPPED_META_KEY, WARNING_META_KEY};
use crate::server::AppState;

/// Where an agent's harness keeps the logs of its sessions.
#[derive(Debug, PartialEq)]
enum Logs {
    /// On this computer: the harness's home and the folder the agent runs in.
    Host { home: String, folder: String },
    /// In the volume of the named container.
    Container(String),
}

/// Where the agent's harness keeps its sessions, from one of its blocks: an open pane or a parked one.
fn logs_of(state: &AppState, def_id: &str) -> Option<Logs> {
    spend_watch::blocks_of(state, def_id).into_iter().find_map(|block_id| {
        let block = state.mstore.get::<obj::Block>(&block_id).ok().flatten()?;
        // A container agent's sessions are in its container's volume, not under the host's DSH_HOME its block's environment names.
        if let Some(container) = crate::backend::container::container_of_meta(&block.meta) {
            return Some(Logs::Container(container));
        }
        let home = block.meta.get("cmd:env")?.get("DSH_HOME")?.as_str()?.to_string();
        let folder = folder_of(&obj::meta_get_string(&block.meta, "cmd:cwd", ""))?;
        (!home.is_empty()).then_some(Logs::Host { home, folder })
    })
}

/// Where `def_id`'s day is read from: a harness home, the folder the agent's sessions ran in, and, when the home is a copy of
/// a container's logs, the guard that removes the copy once it has been read.
struct Readable {
    home: PathBuf,
    folder: String,
    _copy: Option<Removed>,
}

/// A folder removed when this is dropped. A copy of a container's session logs holds the agent's conversation, so it does
/// not stay on this computer: what was read of it is kept in memory by path, time and size.
struct Removed(PathBuf);

impl Drop for Removed {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The harness home and folder to read `def_id`'s day from: its own on this computer, or a copy of its container's logs.
fn home_and_folder(state: &AppState, def_id: &str) -> Option<Readable> {
    match logs_of(state, def_id)? {
        Logs::Host { home, folder } => Some(Readable { home: PathBuf::from(home), folder, _copy: None }),
        Logs::Container(container) => {
            let home = copy_of(def_id, &container)?;
            Some(Readable { _copy: Some(Removed(home.clone())), home, folder: crate::backend::container::CONTAINER_WORKSPACE_DIR.to_string() })
        }
    }
}

/// Where the copies of containers' logs are made.
fn copies_dir() -> PathBuf {
    #[cfg(test)]
    return std::env::temp_dir().join(format!("am-dsh-log-copies-{}", std::process::id()));
    #[cfg(not(test))]
    crate::backend::base::get_mux_data_dir().join("cache").join("dsh-logs")
}

/// Removes the copies a server that was stopped mid-read may have left.
pub(super) fn remove_copies() {
    let _ = std::fs::remove_dir_all(copies_dir());
}

/// The container's session logs of the last day, copied under srv's data folder, where they are read like a host agent's.
/// The same folder each time, so a log read before is read again only when it has changed. `None` when they can't be read
/// now (the container is not running): the day already counted stands.
fn copy_of(def_id: &str, container: &str) -> Option<PathBuf> {
    if def_id.is_empty() || !def_id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
        return None;
    }
    let archive = match container_logs(container) {
        Ok(archive) => archive,
        // Past the size that is read, the day stops rising and the cap no longer sees new calls: that is said aloud.
        Err(why) if why.contains("more than can be read") => {
            tracing::warn!(def_id, container, "spend watch: a container agent's session logs are too large to read, so its day is no longer counted");
            return None;
        }
        Err(why) => {
            tracing::debug!(def_id, container, %why, "spend watch: a container agent's session logs were not read");
            return None;
        }
    };
    let dir = copies_dir().join(def_id);
    let _ = std::fs::remove_dir_all(&dir);
    // `extract` refuses a link, a special file and a name outside `sessions/`: the files are the agent's own.
    let written = std::fs::create_dir_all(&dir)
        .map_err(|e| e.to_string())
        .and_then(|()| crate::backend::container::session_files::extract(archive.as_slice(), "sessions", &dir));
    if let Err(why) = written {
        tracing::warn!(def_id, container, %why, "spend watch: a container agent's session logs were not copied");
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }
    Some(dir)
}

/// Stands in for the container runtime in a test: the archive each named container answers.
#[cfg(test)]
static TEST_CONTAINER_LOGS: std::sync::Mutex<Vec<(String, Vec<u8>)>> = std::sync::Mutex::new(Vec::new());

/// Blocking: the watcher reads each agent's day off the async workers.
fn container_logs(container: &str) -> Result<Vec<u8>, String> {
    #[cfg(test)]
    if let Some((_, archive)) = TEST_CONTAINER_LOGS.lock().unwrap().iter().find(|(name, _)| name == container) {
        return Ok(archive.clone());
    }
    let runtime = tokio::runtime::Handle::try_current().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        let manager = crate::backend::container::mounts::read_exec::installed_manager().await?;
        manager.dsh_session_logs(container).await
    })
}

/// The folder the harness's session runs in, which its log names: the pane's working directory as the launch resolves it
/// (`~` expanded, a relative one taken from the server's own). `None` when the pane has none, since the launch's fallback
/// folder is not one the pane names.
pub(super) fn folder_of(cmd_cwd: &str) -> Option<String> {
    (!cmd_cwd.is_empty()).then(|| crate::backend::blockcontroller::acp::session_cwd(cmd_cwd))
}

/// Brings the agent's day up to what its logs say, then acts on where that stands against its cap.
pub(super) fn refresh(state: &AppState, def: &crate::backend::storage::AgentDefinition, now: i64) {
    let Some(Readable { home, folder, _copy }) = home_and_folder(state, &def.id) else { return };
    let read = dsh_spend::today(&home, &folder, now);
    // The same logs, call by call, for the Kanban's per-task token tally. Nothing counts this harness's calls as they pass
    // through the transcript, so this is where they enter it; a call read twice is counted once.
    // Read only once the ledger's store is open, so that no call is handed out and lost.
    let found = if crate::backend::work_store_handle::get().is_some() { dsh_spend::found_today(&home, &folder, now) } else { Vec::new() };
    if !found.is_empty() {
        crate::backend::token_ledger::note_found(&crate::backend::agent_session::agent_current_zone(&def.id), &found);
    }
    // A log that has since been removed must not take a day the store already holds back to less. Only the harness's own
    // row is compared: the same agent's earlier calls through a gateway route today are another row.
    if read.requests >= spend::today_on(&def.slug, dsh_spend::ROUTE, now).requests && read.requests > 0 {
        spend::set_day(&def.slug, dsh_spend::ROUTE, &read, now);
    }
    let spent = spend::today(&def.slug, now).cost_usd;
    let settings = state.config_watcher.get_settings().extra;
    let cap = cap::agent_cap(&state.mstore, &settings, &def.id);
    spend_watch::publish_today(state, &def.id, &def.slug, cap, spent, now, true);
    let level = cap.map_or(0, |c| cap::level(spent, c));
    let sent = spend::alerted(&def.slug, now);
    if level < 100 {
        spend_watch::clear(state, &def.id, STOPPED_META_KEY);
    }
    if level < 80 {
        spend_watch::clear(state, &def.id, WARNING_META_KEY);
    }
    if level < sent {
        spend::set_alerted(&def.slug, level, now);
    }
    let Some(cap) = cap.filter(|_| level > sent) else { return };
    spend::set_alerted(&def.slug, level, now);
    let grant = Grant { agent: def.slug.clone(), def_id: def.id.clone(), route: dsh_spend::ROUTE.to_string(), account: String::new(), peer: None };
    spend_watch::alert(state, &grant, level, &Hit { scope: Scope::Agent, cap, spent }, now);
}

/// How often the account's balance is read.
const BALANCE_EVERY: std::time::Duration = std::time::Duration::from_secs(300);

/// Reads the DeepSeek account's balance every few minutes while an agent runs on the harness and the Vault holds the
/// account's key. The key is opened for each request, sent in one header and dropped; nothing of it is kept or logged.
pub(super) async fn poll_balance(state: AppState) {
    tokio::time::sleep(std::time::Duration::from_secs(20)).await;
    loop {
        let (store, mstore) = (state.identity_store.clone(), state.mstore.clone());
        let wanted = tokio::task::spawn_blocking(move || {
            mstore.agent_def_list().is_ok_and(|defs| defs.iter().any(|d| spend_watch::on_harness_log(&mstore, &d.id)))
                && crate::backend::vault::route_key::present(&store, dsh_balance::KEY_LABEL)
        })
        .await
        .unwrap_or(false);
        if wanted {
            read_balance(&state).await;
        } else {
            dsh_balance::forget();
        }
        tokio::time::sleep(BALANCE_EVERY).await;
    }
}

async fn read_balance(state: &AppState) {
    let store = state.identity_store.clone();
    let key = tokio::task::spawn_blocking(move || crate::backend::vault::route_key::for_route(&store, dsh_balance::KEY_LABEL, "agentmux", "deepseek balance")).await;
    let Ok(Ok(key)) = key else { return };
    match dsh_balance::fetch(&key.value, agentmux_common::time::now_ms()).await {
        Ok(reading) => dsh_balance::observe(reading, &dsh_balance::identity_of(&key.value)),
        Err(why) => tracing::warn!(%why, "the DeepSeek account's balance was not read"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_panes_home_relative_folder_is_the_absolute_one_its_sessions_are_logged_under() {
        let folder = folder_of("~/.agentmux/agents/a-1").expect("the pane names a folder");
        assert!(!folder.starts_with('~') && std::path::Path::new(&folder).is_absolute(), "{folder}");
        assert!(folder.replace('\\', "/").ends_with("/.agentmux/agents/a-1"));
        assert_eq!(folder_of(&folder).as_deref(), Some(folder.as_str()), "an absolute folder stays as it is");
        assert_eq!(folder_of(""), None);
    }

    /// An agent started by a schedule or a message, or whose pane was closed, has a parked block and no pane: its spend is still read.
    #[tokio::test]
    async fn a_parked_agents_sessions_are_found_so_its_day_is_counted() {
        let state = crate::server::tests::test_state();
        let mut meta = obj::MetaMapType::new();
        meta.insert("agentId".into(), serde_json::json!("dsh-parked"));
        meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
        meta.insert("cmd:env".into(), serde_json::json!({ "DSH_HOME": "/home/x/.dsh" }));
        meta.insert("cmd:cwd".into(), serde_json::json!("/work/agent"));
        let mut block = obj::Block { oid: "parked-dsh".into(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();
        let Readable { home, folder, .. } = home_and_folder(&state, "dsh-parked").expect("a parked block is looked at too");
        assert_eq!(home, Path::new("/home/x/.dsh"));
        assert!(folder.ends_with("agent"), "{folder}");
        assert_eq!(spend_watch::blocks_of(&state, "dsh-parked"), vec!["parked-dsh".to_string()]);
        assert!(home_and_folder(&state, "someone-else").is_none());
    }

    /// A container agent's sessions are in its container's volume: they are copied out and counted like a host agent's, so
    /// its cap holds.
    #[tokio::test]
    async fn a_container_agents_day_is_read_from_its_containers_session_logs() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("dsh-boxed", "Boxed", "dsh", "container", 1, "");
        def.slug = "boxed-dsh".into();
        state.mstore.agent_def_insert(&mut def).unwrap();
        let mut meta = obj::MetaMapType::new();
        meta.insert("agentId".into(), serde_json::json!("dsh-boxed"));
        meta.insert("agentMode".into(), serde_json::json!("container"));
        meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
        meta.insert("cmd:env".into(), serde_json::json!({ "DSH_HOME": "/home/agent/.claude/dsh" }));
        let container = crate::backend::container::container_of_meta(&meta).expect("a container pane");
        let mut block = obj::Block { oid: "boxed-dsh-block".into(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();

        let now = agentmux_common::time::now_ms();
        let log = format!(
            "{{\"type\":\"session\",\"cwd\":\"/workspace\"}}\n{{\"type\":\"assistant/message\",\"time\":{now},\"data\":{{\"usage\":{{\"inputTokens\":1000000,\"outputTokens\":1000}},\"message\":{{\"source\":{{\"model\":\"deepseek-v4-flash\"}}}}}}}}\n"
        );
        let packed = zstd::encode_all(log.as_bytes(), 0).unwrap();
        let mut archive = tar::Builder::new(Vec::new());
        let mut header = tar::Header::new_gnu();
        header.set_size(packed.len() as u64);
        header.set_mode(0o600);
        header.set_mtime((now / 1000) as u64);
        header.set_cksum();
        archive.append_data(&mut header, "sessions/w/s1/session.v4.jsonl.zstd", packed.as_slice()).unwrap();
        TEST_CONTAINER_LOGS.lock().unwrap().push((container, archive.into_inner().unwrap()));

        refresh(&state, &def, now);

        let day = spend::today_on("boxed-dsh", dsh_spend::ROUTE, now);
        assert_eq!((day.requests, day.tokens.input), (1, 1_000_000), "{day:?}");
        assert!(day.cost_usd > 0.0);
        assert!(!copies_dir().join("dsh-boxed").exists(), "the copy holds the conversation, so it goes once read");
    }
}
