// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The spend watcher's half for the DeepSeek Harness. Nothing counts that harness's calls as they are made, so once a
//! minute each of its agents' day is read from the harness's session logs (`backend::dsh_spend`) and then handled as a
//! route agent's is: the figure on its panes, a note at 50% of its cap, a warning at 80%, and at 100% a stop card, the
//! turn in flight interrupted and the leader told. What it cannot do is refuse the harness's next request, which the
//! gateway does for a route agent: the stop card says so.

use std::collections::HashSet;
use std::path::Path;

use crate::backend::{dsh_balance, dsh_spend};
use crate::backend::model_gateway::cap::{self, Hit, Scope};
use crate::backend::model_gateway::spend;
use crate::backend::model_gateway::token::Grant;
use crate::backend::obj;
use crate::backend::token_ledger::FoundCall;
use crate::server::spend_watch::{self, STOPPED_META_KEY, WARNING_META_KEY};
use crate::server::AppState;

/// Where an agent's harness keeps the logs of its sessions: every place one of its blocks, an open pane or a parked one, names.
#[derive(Debug, Default, PartialEq)]
struct Logs {
    /// On this computer: the harness's home and a folder the agent runs in.
    host: Vec<(String, String)>,
    /// In the volumes of the named containers.
    containers: Vec<String>,
}

fn logs_of(state: &AppState, def_id: &str) -> Logs {
    let mut logs = Logs::default();
    for block_id in spend_watch::blocks_of(state, def_id) {
        let Some(block) = state.mstore.get::<obj::Block>(&block_id).ok().flatten() else { continue };
        // A container agent's sessions are in its container's volume, not under the host's DSH_HOME its block's environment names.
        if let Some(container) = crate::backend::container::container_of_meta(&block.meta) {
            if !logs.containers.contains(&container) {
                logs.containers.push(container);
            }
            continue;
        }
        let Some(home) = block.meta.get("cmd:env").and_then(|env| env.get("DSH_HOME")).and_then(|home| home.as_str()).filter(|h| !h.is_empty()) else { continue };
        let Some(folder) = folder_of(&obj::meta_get_string(&block.meta, "cmd:cwd", "")) else { continue };
        if !logs.host.iter().any(|(h, f)| h == home && dsh_spend::same_folder(f, &folder)) {
            logs.host.push((home.to_string(), folder));
        }
    }
    logs
}

/// The sessions recorded as the agent's: the one each of its blocks holds now, and every one its record kept.
fn sessions_of(state: &AppState, def_id: &str) -> HashSet<String> {
    let held = spend_watch::blocks_of(state, def_id).into_iter().filter_map(|block_id| {
        let block = state.mstore.get::<obj::Block>(&block_id).ok().flatten()?;
        Some(obj::meta_get_string(&block.meta, "agent:sessionid", ""))
    });
    let mut ids: HashSet<String> = held.filter(|id| !id.is_empty()).collect();
    if let Some(fs) = state.global_transcript_store.as_deref() {
        ids.extend(crate::backend::continuity_segments::segments(fs, def_id).into_iter().filter_map(|s| s.start.provider_session_id));
    }
    ids
}

/// Which logs of each host folder in `logs` are the agent's, against what every other agent on the harness holds.
fn owners_of(state: &AppState, def_id: &str, logs: &Logs) -> Vec<dsh_spend::Sessions> {
    if logs.host.is_empty() {
        return Vec::new();
    }
    let own = sessions_of(state, def_id);
    let (mut folders, mut others) = (Vec::new(), HashSet::new());
    for other in state.mstore.agent_def_list().unwrap_or_default() {
        if other.id != def_id && spend_watch::on_harness_log(&state.mstore, &other.id) {
            folders.extend(logs_of(state, &other.id).host);
            others.extend(sessions_of(state, &other.id));
        }
    }
    logs.host
        .iter()
        .map(|(home, folder)| dsh_spend::Sessions {
            own: own.clone(),
            others: others.clone(),
            shared_folder: folders.iter().any(|(h, f)| h == home && dsh_spend::same_folder(f, folder)),
        })
        .collect()
}

/// What the agent's sessions have logged today.
struct Day {
    read: spend::Spend,
    /// The same, call by call, for the Kanban's per-task token tally.
    found: Vec<FoundCall>,
}

/// Reads the agent's day from everywhere its blocks name. `tally`: the calls are wanted too. Blocking.
fn read_day(def_id: &str, logs: &Logs, owners: &[dsh_spend::Sessions], now: i64, tally: bool) -> Day {
    let mut day = Day { read: Default::default(), found: Vec::new() };
    for ((home, folder), sessions) in logs.host.iter().zip(owners) {
        dsh_spend::add(&mut day.read, &dsh_spend::today_of(Path::new(home), folder, now, sessions));
        if tally {
            day.found.extend(dsh_spend::found_today_of(Path::new(home), folder, now, sessions));
        }
    }
    if !logs.containers.is_empty() {
        for container in &logs.containers {
            sync_container(def_id, container, now);
        }
        dsh_spend::add(&mut day.read, &dsh_spend::container::today(def_id, now));
        if tally {
            day.found.extend(dsh_spend::container::found_today(def_id, now));
        }
    }
    day
}

/// Reads what `container` has logged since the last read. One that is not running keeps what was last known of it, and
/// whether some of the day in it is not counted is kept with what was read. Blocking: the watcher is off the async workers.
fn sync_container(def_id: &str, container: &str, now: i64) {
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    runtime.block_on(dsh_spend::container::sync(def_id, container, now));
}

/// Removes the copies of containers' logs an earlier version made on this computer, where one was stopped mid-read.
pub(super) fn remove_copies() {
    #[cfg(not(test))]
    let _ = std::fs::remove_dir_all(crate::backend::base::get_mux_data_dir().join("cache").join("dsh-logs"));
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
    if logs == Logs::default() {
        return;
    }
    // Nothing counts this harness's calls as they pass through the transcript, so this is where they enter the token tally;
    // a call read twice is counted once. Read only once the ledger's store is open, so that no call is handed out and lost.
    let owners = owners_of(state, &def.id, &logs);
    let Day { read, found } = read_day(&def.id, &logs, &owners, now, crate::backend::work_store_handle::get().is_some());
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

    /// An agent started by a schedule or a message, or whose pane was closed, has a parked block and no pane: its spend is
    /// still read. One with several is read from each place they name, once.
    #[tokio::test]
    async fn every_block_of_an_agent_says_where_its_sessions_are() {
        let state = crate::server::tests::test_state();
        for (oid, cwd) in [("parked-dsh-1", "/work/agent"), ("parked-dsh-2", "/work/agent/"), ("parked-dsh-3", "/work/other")] {
            let mut meta = obj::MetaMapType::new();
            meta.insert("agentId".into(), serde_json::json!("dsh-parked"));
            meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
            meta.insert("cmd:env".into(), serde_json::json!({ "DSH_HOME": "/home/x/.dsh" }));
            meta.insert("cmd:cwd".into(), serde_json::json!(cwd));
            let mut block = obj::Block { oid: oid.into(), meta, ..Default::default() };
            state.mstore.insert(&mut block).unwrap();
        }
        let logs = logs_of(&state, "dsh-parked");
        assert_eq!(logs.host.len(), 2, "one folder written two ways is one: {logs:?}");
        assert!(logs.host.iter().all(|(home, _)| home == "/home/x/.dsh"));
        assert_eq!(logs_of(&state, "someone-else"), Logs::default());
    }

    /// Two agents on the harness in one folder: each is charged for its own session, not for the other's.
    #[tokio::test]
    async fn an_agent_is_not_charged_for_another_agents_session_in_its_folder() {
        let state = crate::server::tests::test_state();
        let home = tempfile::tempdir().unwrap();
        let now = agentmux_common::time::now_ms();
        for (id, slug, session) in [("dsh-pair-a", "pair-a", "sess-a"), ("dsh-pair-b", "pair-b", "sess-b")] {
            let mut def = crate::backend::storage::agents::test_agent_def(id, slug, "dsh", "host", 1, "");
            def.slug = slug.into();
            state.mstore.agent_def_insert(&mut def).unwrap();
            let mut meta = obj::MetaMapType::new();
            meta.insert("agentId".into(), serde_json::json!(id));
            meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
            meta.insert("cmd:env".into(), serde_json::json!({ "DSH_HOME": home.path().to_string_lossy() }));
            meta.insert("cmd:cwd".into(), serde_json::json!("/work/pair"));
            meta.insert("agent:sessionid".into(), serde_json::json!(session));
            let mut block = obj::Block { oid: format!("{id}-block"), meta, ..Default::default() };
            state.mstore.insert(&mut block).unwrap();
        }
        // Only A's session has called the model. The log names the folder as the pane's resolves.
        let cwd = serde_json::Value::String(folder_of("/work/pair").unwrap());
        let log = format!(
            "{{\"type\":\"session\",\"cwd\":{cwd}}}\n{{\"type\":\"assistant/message\",\"time\":{now},\"data\":{{\"usage\":{{\"inputTokens\":1000,\"outputTokens\":10}},\"message\":{{\"source\":{{\"model\":\"deepseek-v4-flash\"}}}}}}}}\n"
        );
        let dir = home.path().join("sessions").join("--pair--").join("sess-a");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("session.v4.jsonl.zstd"), zstd::encode_all(log.as_bytes(), 3).unwrap()).unwrap();

        let defs = state.mstore.agent_def_list().unwrap();
        tokio::task::spawn_blocking(move || {
            for def in defs.iter().filter(|d| d.id.starts_with("dsh-pair-")) {
                refresh(&state, def, now);
            }
        })
        .await
        .unwrap();

        assert_eq!(spend::today_on("pair-a", dsh_spend::ROUTE, now).tokens.input, 1000);
        assert_eq!(spend::today_on("pair-b", dsh_spend::ROUTE, now).requests, 0);
    }

    /// A container agent's sessions are in its container's volume: what was read of them is counted like a host agent's,
    /// so its cap holds, and stands while the container can't be read.
    #[tokio::test]
    async fn a_container_agents_day_is_what_was_read_from_its_containers() {
        let state = crate::server::tests::test_state();
        let mut def = crate::backend::storage::agents::test_agent_def("dsh-boxed", "Boxed", "dsh", "container", 1, "");
        def.slug = "boxed-dsh".into();
        state.mstore.agent_def_insert(&mut def).unwrap();
        let mut meta = obj::MetaMapType::new();
        meta.insert("agentId".into(), serde_json::json!("dsh-boxed"));
        meta.insert("agentMode".into(), serde_json::json!("container"));
        meta.insert(crate::persist_subscriber::parked::PARKED_META_KEY.into(), serde_json::json!(true));
        assert!(crate::backend::container::container_of_meta(&meta).is_some(), "a container pane");
        let mut block = obj::Block { oid: "boxed-dsh-block".into(), meta, ..Default::default() };
        state.mstore.insert(&mut block).unwrap();

        let now = agentmux_common::time::now_ms();
        let log = format!(
            "{{\"type\":\"session\",\"cwd\":\"/tmp\"}}\n{{\"type\":\"assistant/message\",\"time\":{now},\"data\":{{\"usage\":{{\"inputTokens\":1000000,\"outputTokens\":1000}},\"message\":{{\"source\":{{\"model\":\"deepseek-v4-flash\"}}}}}}}}\n"
        );
        dsh_spend::container::keep_for_test("dsh-boxed", "w/s1/session.v4.jsonl.zstd", &log, now);

        tokio::task::spawn_blocking(move || refresh(&state, &def, now)).await.unwrap();

        let day = spend::today_on("boxed-dsh", dsh_spend::ROUTE, now);
        assert_eq!((day.requests, day.tokens.input), (1, 1_000_000), "{day:?}");
        assert!(day.cost_usd > 0.0);
        assert!(!dsh_spend::container::is_partial("dsh-boxed", now));
    }
}
