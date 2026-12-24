// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `browser_profiles.list` / `.create` / `.update` / `.delete`: the named
//! browser profiles (docs/specs/SPEC_BROWSER_PANE_PROFILES_MENU_2026_10_09.md
//! §3, §6), a `shared_dir` file like the bookmarks. Deleting a profile closes
//! its open tabs first, then the host drops its jar and its folder on the
//! next owned-pane push. Only the window changes profiles: a connection
//! registered as an agent may list them, never create, change or delete one.

use super::*;
use crate::backend::browser_profiles_store as store;

pub fn register(engine: &Arc<WshRpcEngine>, state: &AppState) {
    let st = state.clone();
    engine.register_typed(COMMAND_BROWSER_PROFILES_LIST, move |_req: CommandBrowserProfilesListData, _ctx| {
        let state = st.clone();
        async move { Ok(result(&state, list()?, None).await) }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_BROWSER_PROFILES_CREATE, move |req: CommandBrowserProfileCreateData, ctx| {
        let state = st.clone();
        async move {
            not_for_agents(&ctx)?;
            let _writing = WRITING.lock().await;
            let path = path()?;
            let mut profiles = store::read_profiles(&path)?;
            let created = store::add(&mut profiles, &req.name, req.color.as_deref(), agentmux_common::time::now_ms())?;
            store::write_profiles(&path, &profiles)?;
            state.broker.publish_event::<crate::backend::mps_events::BrowserProfilesChanged>(&(), vec![], 0);
            Ok(result(&state, profiles, Some(created)).await)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_BROWSER_PROFILES_UPDATE, move |req: CommandBrowserProfileUpdateData, ctx| {
        let state = st.clone();
        async move {
            not_for_agents(&ctx)?;
            let _writing = WRITING.lock().await;
            let path = path()?;
            let mut profiles = store::read_profiles(&path)?;
            store::update(&mut profiles, &req.id, req.name.as_deref(), req.color.as_deref(), req.agents_allowed)?;
            store::write_profiles(&path, &profiles)?;
            state.broker.publish_event::<crate::backend::mps_events::BrowserProfilesChanged>(&(), vec![], 0);
            Ok(result(&state, profiles, None).await)
        }
    });

    let st = state.clone();
    engine.register_typed(COMMAND_BROWSER_PROFILES_DELETE, move |req: CommandBrowserProfileDeleteData, ctx| {
        let state = st.clone();
        async move {
            not_for_agents(&ctx)?;
            let path = path()?;
            let Some((name, owner)) = store::read_profiles(&path)?.into_iter().find(|p| p.id == req.id).map(|p| (p.name, p.owner_agent)) else {
                return Err(format!("no profile {:?}", req.id));
            };
            // Its tabs close first: they must not go on browsing in a jar
            // that is about to be dropped.
            close_tabs_of(&state, &req.id).await;
            // Its saved sign-ins move to Personal, or go with it (Vault spec §9.4),
            // before the profile does: if that fails, nothing is lost.
            let (vault, id, keep) = (state.identity_store.clone(), req.id.clone(), !req.delete_signins.unwrap_or(false));
            tokio::task::spawn_blocking(move || crate::backend::vault::signins::profile_deleted(&vault, &id, &name, keep, owner.as_deref()))
                .await
                .map_err(|e| e.to_string())??;
            crate::server::vault_handlers::publish(&state);
            // Read again: the list may have changed while the tabs closed.
            let profiles = {
                let _writing = WRITING.lock().await;
                let mut profiles = store::read_profiles(&path)?;
                store::remove(&mut profiles, &req.id)?;
                store::write_profiles(&path, &profiles)?;
                profiles
            };
            // The host drops the jar and its folder on this push.
            crate::server::browser_host_sync::push(&state).await;
            state.broker.publish_event::<crate::backend::mps_events::BrowserProfilesChanged>(&(), vec![], 0);
            Ok(result(&state, profiles, None).await)
        }
    });
}

/// The answer to every profiles call: the profiles, and how many saved sign-ins
/// each holds (none when the Vault can't be read).
async fn result(state: &AppState, profiles: Vec<store::BrowserProfile>, created: Option<store::BrowserProfile>) -> BrowserProfilesResult {
    let vault = state.identity_store.clone();
    let signins = match tokio::task::spawn_blocking(move || crate::backend::vault::signins::counts(&vault)).await {
        Ok(Ok(c)) => c,
        Ok(Err(e)) => {
            tracing::warn!(error = %e, "[browser-profiles] couldn't count the profiles' saved sign-ins");
            Default::default()
        }
        Err(e) => {
            tracing::warn!(error = %e, "[browser-profiles] couldn't count the profiles' saved sign-ins");
            Default::default()
        }
    };
    BrowserProfilesResult { profiles, created, signins }
}

/// Held across each read-change-write of the profiles file, so one change
/// can't overwrite another.
static WRITING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Only the operator's window, proven by the host, changes profiles.
fn not_for_agents(ctx: &RpcContext) -> Result<(), String> {
    ctx.operator_only("only the user creates, changes or deletes browser profiles")
}

fn path() -> Result<std::path::PathBuf, String> {
    store::profiles_file_path().ok_or_else(|| "browser profiles: could not resolve the shared data directory".to_string())
}

/// The own profile of the agent `owner` (its uid), made the first time it is needed and named `name`, the agent's. This is the one
/// place an agent makes a profile, and only its own: the calls above stay the user's
/// (docs/specs/SPEC_AGENT_OWN_BROWSER_PROFILE_2026_11_04.md). The host makes its jar on first use.
pub(crate) async fn ensure_agent_profile(state: &AppState, owner: &str, name: &str) -> Result<store::BrowserProfile, String> {
    let (own, changed) = ensure_agent_profile_at(&path()?, owner, name).await?;
    if changed {
        // A pane's profile button follows this event: without it the button keeps the default colour until the
        // person opens its menu.
        state.broker.publish_event::<crate::backend::mps_events::BrowserProfilesChanged>(&(), vec![], 0);
        crate::server::browser_host_sync::push(state).await;
    }
    Ok(own)
}

/// [`ensure_agent_profile`] on the profiles file at `path`; whether the file changed is the second part.
async fn ensure_agent_profile_at(path: &std::path::Path, owner: &str, name: &str) -> Result<(store::BrowserProfile, bool), String> {
    let _writing = WRITING.lock().await;
    let mut profiles = store::read_profiles(path)?;
    let (own, changed) = store::ensure_agent_profile(&mut profiles, owner, name, agentmux_common::time::now_ms());
    if changed {
        store::write_profiles(path, &profiles)?;
    }
    Ok((own, changed))
}

/// The profiles. An error when the shared folder isn't available: "none" would tell the host that every profile it has was
/// deleted, and it would drop their jars and folders.
pub(crate) fn list() -> Result<Vec<store::BrowserProfile>, String> {
    list_at(store::profiles_file_path())
}

fn list_at(path: Option<std::path::PathBuf>) -> Result<Vec<store::BrowserProfile>, String> {
    match path {
        Some(p) => store::read_profiles(&p),
        None => Err("browser profiles: the shared folder isn't available".to_string()),
    }
}

/// Close every tab browsing as profile `id`.
async fn close_tabs_of(state: &AppState, id: &str) {
    let identity = format!("profile:{id}");
    let blocks = state.mstore.get_all::<crate::backend::obj::Block>().unwrap_or_default();
    for b in blocks.iter().filter(|b| {
        b.meta.get(crate::server::browser_identity::IDENTITY_META_KEY).and_then(|v| v.as_str()) == Some(identity.as_str())
    }) {
        let tab = state.srv_state.lock().await.blocks.get(&b.oid).map(|r| r.tab_id.clone());
        if let Some(tab) = tab {
            if let Err(e) = crate::sagas::delete_block::run(state, tab, b.oid.clone()).await {
                tracing::warn!(block = %b.oid, error = %e, "[browser-profiles] couldn't close a tab of a deleted profile");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An agent's connection carries its id (`bus:register`). Only refusals are
    /// exercised: they return before the profiles file is read or written.
    async fn call_as_agent(command: &str, data: serde_json::Value) -> String {
        call_with(command, data, RpcContext { agent_id: "AgentX".to_string(), ..Default::default() }).await
    }

    async fn call_with(command: &str, data: serde_json::Value, ctx: RpcContext) -> String {
        let state = crate::server::tests::test_state();
        let (engine, mut rx) = WshRpcEngine::new();
        register(&engine, &state);
        engine.set_rpc_context(ctx);
        engine.handle_message(RpcMessage {
            command: command.to_string(),
            reqid: "req-1".to_string(),
            data: Some(data),
            ..Default::default()
        });
        let resp = tokio::time::timeout(std::time::Duration::from_secs(20), rx.recv()).await.unwrap().unwrap();
        resp.error
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_agent_may_not_create_change_or_delete_a_profile() {
        for (command, data) in [
            (COMMAND_BROWSER_PROFILES_CREATE, json!({ "name": "Work" })),
            (COMMAND_BROWSER_PROFILES_UPDATE, json!({ "id": "p-0123456789ab", "name": "Mine" })),
            (COMMAND_BROWSER_PROFILES_DELETE, json!({ "id": "p-0123456789ab" })),
        ] {
            let err = call_as_agent(command, data.clone()).await;
            assert!(err.contains("FORBIDDEN"), "{command}: {err}");
            // Nor may a connection the host never proved is the window's.
            let err = call_with(command, data, RpcContext::default()).await;
            assert!(err.contains("FORBIDDEN") && err.contains("isn't the AgentMux window"), "{command}: {err}");
        }
    }

    /// With the shared folder given up (no path), or a file that says nothing, the host is told nothing about profiles, so it
    /// keeps every jar it has.
    #[test]
    fn profiles_that_cannot_be_read_are_never_reported_as_none() {
        assert!(list_at(None).is_err());
        assert!(crate::server::browser_identity::ids_of(list_at(None)).is_none());
        let dir = tempfile::tempdir().unwrap();
        let empty = dir.path().join("browser-profiles.json");
        std::fs::write(&empty, "").unwrap();
        assert!(crate::server::browser_identity::ids_of(list_at(Some(empty))).is_none());
        // No file at all is a user who never made a profile.
        assert!(crate::server::browser_identity::ids_of(list_at(Some(dir.path().join("none.json")))).is_some_and(|ids| ids.is_empty()));
    }

    /// The one profile an agent makes is its own, made once however many panes ask at the same moment, and it is not
    /// the user's to create from this call (the test above): the RPC still refuses an agent.
    #[tokio::test]
    async fn an_agent_makes_its_own_profile_once_even_when_two_panes_ask_together() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("browser-profiles.json");
        let (a, b) = tokio::join!(ensure_agent_profile_at(&path, "uid-1", "camper-2"), ensure_agent_profile_at(&path, "uid-1", "camper-2"));
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!(a.0, b.0);
        assert_eq!([a.1, b.1].iter().filter(|c| **c).count(), 1, "only one of them wrote it");
        let profiles = store::read_profiles(&path).unwrap();
        assert_eq!(profiles.len(), 1);
        assert_eq!((profiles[0].id.clone(), profiles[0].owner_agent.as_deref()), (store::agent_profile_id("uid-1"), Some("uid-1")));
        // A rename of the agent changes the name on the same row; another agent gets a row of its own.
        let (renamed, _) = ensure_agent_profile_at(&path, "uid-1", "camper-9").await.unwrap();
        assert_eq!((renamed.id.as_str(), renamed.name.as_str()), (profiles[0].id.as_str(), "camper-9"));
        ensure_agent_profile_at(&path, "uid-2", "kcont").await.unwrap();
        assert_eq!(store::read_profiles(&path).unwrap().len(), 2);
    }
}
