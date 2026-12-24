// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The spend watcher's half for the DeepSeek Harness. Nothing counts that harness's calls as they are made, so once a
//! minute each of its agents' day is read from the harness's session logs (`backend::dsh_spend`) and then handled as a
//! route agent's is: the figure on its panes, a note at 50% of its cap, a warning at 80%, and at 100% a stop card, the
//! turn in flight interrupted and the leader told. What it cannot do is refuse the harness's next request, which the
//! gateway does for a route agent: the stop card says so.

use std::path::Path;

use crate::backend::{dsh_balance, dsh_spend};
use crate::backend::container::mounts::read_exec;
use crate::backend::model_gateway::cap::{self, Hit, Scope};
use crate::backend::model_gateway::spend::{self, Spend};
use crate::backend::model_gateway::token::Grant;
use crate::backend::obj;
use crate::backend::token_ledger::FoundCall;
use crate::server::spend_watch::{self, STOPPED_META_KEY, WARNING_META_KEY};
use crate::server::AppState;

/// Where one of the agent's session logs are: a folder of this computer's, or its own container.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Logs {
    Host { home: String, folder: String },
    Container(String),
}

/// Where the agent's harness keeps its sessions, from its blocks, open and parked: one host folder at most, and each of
/// its containers once.
fn logs_of(state: &AppState, def_id: &str) -> Vec<Logs> {
    let mut found: Vec<Logs> = Vec::new();
    for block_id in spend_watch::blocks_of(state, def_id) {
        let Some(block) = state.mstore.get::<obj::Block>(&block_id).ok().flatten() else { continue };
        // A container agent's sessions are in its container's volume, not under the host's DSH_HOME its block's environment names.
        let logs = match crate::backend::container::container_of_meta(&block.meta) {
            Some(container) => Logs::Container(container),
            None => {
                let home = block.meta.get("cmd:env").and_then(|env| env.get("DSH_HOME")).and_then(|h| h.as_str()).unwrap_or_default();
                let Some(folder) = folder_of(&obj::meta_get_string(&block.meta, "cmd:cwd", "")) else { continue };
                if home.is_empty() || found.iter().any(|l| matches!(l, Logs::Host { .. })) {
                    continue;
                }
                Logs::Host { home: home.to_string(), folder }
            }
        };
        if !found.contains(&logs) {
            found.push(logs);
        }
    }
    found
}

/// The day those logs give, and (with `tally`) the calls they have gained for the Kanban's per-task token count.
fn read_logs(logs: &[Logs], tally: bool, now: i64) -> (Spend, Vec<FoundCall>) {
    let (mut day, mut found) = (Spend::default(), Vec::new());
    for source in logs {
        match source {
            Logs::Host { home, folder } => {
                dsh_spend::add(&mut day, &dsh_spend::today(Path::new(home), folder, now));
                if tally {
                    found.extend(dsh_spend::found_today(Path::new(home), folder, now));
                }
            }
            Logs::Container(name) => {
                dsh_spend::add(&mut day, &dsh_spend::container::today(name, now));
                if tally {
                    found.extend(dsh_spend::container::found_today(name, now));
                }
            }
        }
    }
    (day, found)
}

/// How often a running container's session logs are read, so that the day `refresh` counts is current.
const CONTAINER_LOGS_EVERY: std::time::Duration = std::time::Duration::from_secs(60);

/// Reads, every minute, the harness logs of each agent that runs in a container. `refresh` counts what was read.
pub(super) async fn poll_containers(state: AppState) {
    loop {
        tokio::time::sleep(CONTAINER_LOGS_EVERY).await;
        let asked = state.clone();
        let names = tokio::task::spawn_blocking(move || containers(&asked)).await.unwrap_or_default();
        for name in names {
            match dsh_spend::container::sync(&name, agentmux_common::time::now_ms()).await {
                Ok(()) => {}
                Err(why) if why == read_exec::NOT_RUNNING => {}
                Err(why) => tracing::warn!(container = %name, %why, "a container agent's session logs were not read: its spend today may be short"),
            }
        }
    }
}

/// The containers of the agents on the harness.
fn containers(state: &AppState) -> Vec<String> {
    let Ok(defs) = state.mstore.agent_def_list() else { return Vec::new() };
    defs.iter()
        .filter(|d| spend_watch::on_harness_log(&state.mstore, &d.id))
        .flat_map(|d| logs_of(state, &d.id))
        .filter_map(|logs| match logs {
            Logs::Container(name) => Some(name),
            Logs::Host { .. } => None,
        })
        .collect()
}

/// The folder the harness's session runs in, which its log names: the pane's working directory as the launch resolves it
/// (`~` expanded, a relative one taken from the server's own). `None` when the pane has none, since the launch's fallback
/// folder is not one the pane names.
pub(super) fn folder_of(cmd_cwd: &str) -> Option<String> {
    (!cmd_cwd.is_empty()).then(|| crate::backend::blockcontroller::acp::session_cwd(cmd_cwd))
}

/// Brings the agent's day up to what its logs say, then acts on where that stands against its cap.
pub(super) fn refresh(state: &AppState, def: &crate::backend::storage::AgentDefinition, now: i64) {
    let logs = logs_of(state, &def.id);
    if logs.is_empty() {
        return;
    }
    // The same logs, call by call, for the Kanban's per-task token tally. Nothing counts this harness's calls as they pass
    // through the transcript, so this is where they enter it; a call read twice is counted once.
    // Read only once the ledger's store is open, so that no call is handed out and lost.
    let (read, found) = read_logs(&logs, crate::backend::work_store_handle::get().is_some(), now);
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
        let logs = logs_of(&state, "dsh-parked");
        assert!(matches!(&logs[..], [Logs::Host { home, folder }] if home == "/home/x/.dsh" && folder.ends_with("agent")), "a parked block is looked at too: {logs:?}");
        assert_eq!(spend_watch::blocks_of(&state, "dsh-parked"), vec!["parked-dsh".to_string()]);
        assert!(logs_of(&state, "someone-else").is_empty());
    }

    #[tokio::test]
    async fn a_container_agent_over_its_cap_is_counted_and_stopped() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("dsh-boxed", "dsh-boxed", "dsh", "container", 1, "");
        def.slug = "dsh-boxed-day".to_string();
        state.mstore.agent_def_insert(&mut def).unwrap();
        cap::set_agent_cap(&state.mstore, "dsh-boxed", Some(0.01)).unwrap();
        let mut meta = obj::MetaMapType::new();
        meta.insert("agentId".into(), serde_json::json!("dsh-boxed"));
        meta.insert("agentMode".into(), serde_json::json!("container"));
        meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
        // The launch names the host's folder in every pane's environment; a container's logs are not in it.
        meta.insert("cmd:env".into(), serde_json::json!({ "DSH_HOME": "/home/x/.dsh" }));
        meta.insert("cmd:cwd".into(), serde_json::json!("/work/agent"));
        // A real block id: the meta update that writes the stop card takes only a UUID.
        let oid = uuid::Uuid::new_v4().to_string();
        let mut block = obj::Block { oid: oid.clone(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();
        assert_eq!(containers(&state), vec!["agentmux-dsh-boxed".to_string()]);

        let now = agentmux_common::time::now_ms();
        let call = serde_json::json!({ "type": "assistant/message", "time": now, "data": { "usage": { "inputTokens": 1_000_000 } } });
        dsh_spend::container::keep_for_test("agentmux-dsh-boxed", "-workspace/s/session.v4.jsonl.zstd", &call.to_string(), now);
        refresh(&state, &def, now);

        assert_eq!(spend::today_on("dsh-boxed-day", dsh_spend::ROUTE, now).requests, 1);
        let block = state.mstore.get::<obj::Block>(&oid).unwrap().unwrap();
        assert!(block.meta.get(STOPPED_META_KEY).is_some_and(|card| !card.is_null()), "{:?}", block.meta);
    }
}
