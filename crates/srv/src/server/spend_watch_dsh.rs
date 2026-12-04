// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The spend watcher's half for the DeepSeek Harness. Nothing counts that harness's calls as they are made, so once a
//! minute each of its agents' day is read from the harness's session logs (`backend::dsh_spend`) and then handled as a
//! route agent's is: the figure on its panes, a note at 50% of its cap, a warning at 80%, and at 100% a stop card, the
//! turn in flight interrupted and the leader told. What it cannot do is refuse the harness's next request, which the
//! gateway does for a route agent: the stop card says so.

use std::path::Path;

use crate::backend::dsh_spend;
use crate::backend::model_gateway::cap::{self, Hit, Scope};
use crate::backend::model_gateway::spend;
use crate::backend::model_gateway::token::Grant;
use crate::backend::{obj, worker_notes};
use crate::server::spend_watch::{self, STOPPED_META_KEY, WARNING_META_KEY};
use crate::server::AppState;

/// Where the agent's harness keeps its sessions and which folder it runs in, from one of its open panes.
fn home_and_folder(state: &AppState, def_id: &str) -> Option<(String, String)> {
    worker_notes::live_panes_of(&state.mstore, def_id).into_iter().find_map(|block_id| {
        let block = state.mstore.get::<obj::Block>(&block_id).ok().flatten()?;
        let home = block.meta.get("cmd:env")?.get("DSH_HOME")?.as_str()?.to_string();
        let folder = folder_of(&obj::meta_get_string(&block.meta, "cmd:cwd", ""))?;
        (!home.is_empty()).then_some((home, folder))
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
    let Some((home, folder)) = home_and_folder(state, &def.id) else { return };
    let read = dsh_spend::today(Path::new(&home), &folder, now);
    // A log that has since been removed must not take a day the store already holds back to less.
    if read.requests >= spend::today(&def.slug, now).requests && read.requests > 0 {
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
}
