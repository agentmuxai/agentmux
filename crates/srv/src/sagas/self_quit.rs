// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Self-quit — end ONE agent gracefully and close its own tab
// (docs/specs/SPEC_AGENT_SELF_QUIT_2026_09_24.md §3, §4.3; Phase 1).
//
// Order (§4.3):
// 1. Resolve who the agent is while it is still registered — shutdown
//    unregisters the block, and a later lookup falls back to the bare id.
// 2–4. `delete_block::run_with_policy(Policy::quit())`: the one teardown
//    (`sagas::agent_teardown`, SPEC_AGENT_TEARDOWN_SINGLE_PATH_2026_10_01.md)
//    releases its work claims, stops the `Shell()` children it spawned and
//    shuts it down gracefully; then a stack-aware layout prune that keeps
//    sibling tabs, and the frontend update for an already-loaded tree (§12.4).
// 5. Audit, success or failure.
//
// A Shut down the person asked for can keep the agent's programs (`run_shutdown`): the agent is stopped as Stop does,
// and its block, which holds what tracks them, is put away without a pane instead of being deleted. Fleet lists it.
//
// Crons that target the agent are kept (decided Q2: a cron is a deliberate
// schedule that resumes when the agent is reopened) and reported, so the
// user can pause or delete them if they meant "stop everything".

use serde::Serialize;

use crate::server::AppState;

/// Who asked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QuitOrigin {
    /// The user typed `/shutdown` (or its aliases `/quit`, `/exit`) in the agent's composer.
    UserSlash,
    /// The user chose Shut down on the agent's row in My agents, or in its pane's menu.
    UserMenu,
    /// The agent's own `QuitSelf` tool, in a turn the user started (§6).
    AgentTool,
    /// Another agent's `Stop agents`, after the user's window ran out
    /// (docs/specs/SPEC_STOP_AN_AGENT_ONE_WAY_AND_SHUTDOWN_TOAST_2026_10_23.md).
    ExternalStop,
}

impl QuitOrigin {
    pub fn as_str(self) -> &'static str {
        match self {
            QuitOrigin::UserSlash => "user_slash",
            QuitOrigin::UserMenu => "user_menu",
            QuitOrigin::AgentTool => "agent_tool",
            QuitOrigin::ExternalStop => "external_stop",
        }
    }
}

/// Why `QuitSelf` doesn't proceed at once (§6.3). Until Phase 2b's override
/// window exists, every one of these is a refusal (spec §9: the non-user path
/// ships with 2b).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GateRefusal {
    /// The controller can't say what started the turn (not a Claude
    /// persistent agent, or a start nothing labelled).
    Unknown,
    /// The turn was started by something other than the user.
    NotUserTurn,
    /// The user started it, but other input got in since.
    Tainted,
    /// The quoted instruction isn't in the message that started the turn.
    InstructionMismatch,
    /// A Swarm broadcast started the turn. It is the user's word to quit, not
    /// to upgrade AgentMux, which is once per machine (`gate_upgrade`).
    BroadcastTurn,
    /// The person's message from their Chat pane started the turn: their words for the work, not for quitting or
    /// upgrading, which stay with the agent's own pane.
    ChatTurn,
}

impl GateRefusal {
    pub fn as_str(self) -> &'static str {
        match self {
            GateRefusal::Unknown => "turn_origin_unknown",
            GateRefusal::NotUserTurn => "not_user_turn",
            GateRefusal::Tainted => "turn_tainted",
            GateRefusal::InstructionMismatch => "user_instruction_mismatch",
            GateRefusal::BroadcastTurn => "broadcast_turn",
            GateRefusal::ChatTurn => "chat_turn",
        }
    }
}

fn normalized(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// §6.3: the quote must appear in the user's message, whitespace- and
/// case-insensitively. An empty quote never matches.
pub fn quote_matches(user_text: &str, quote: &str) -> bool {
    let q = normalized(quote);
    !q.is_empty() && normalized(user_text).contains(&q)
}

/// The §6.3 gate: may `QuitSelf` proceed without asking the user?
pub fn gate(
    provenance: Option<&crate::backend::blockcontroller::health::TurnProvenance>,
    user_instruction: &str,
) -> Result<(), GateRefusal> {
    use crate::backend::blockcontroller::health::TurnOrigin;
    let p = provenance.ok_or(GateRefusal::Unknown)?;
    if p.origin != TurnOrigin::User {
        return Err(GateRefusal::NotUserTurn);
    }
    if p.is_chat() {
        return Err(GateRefusal::ChatTurn);
    }
    if p.tainted {
        return Err(GateRefusal::Tainted);
    }
    match p.user_text.as_deref() {
        Some(text) if quote_matches(text, user_instruction) => Ok(()),
        _ => Err(GateRefusal::InstructionMismatch),
    }
}

/// The gate for `App` `upgrade`: `gate`, except a Swarm broadcast doesn't count
/// as the user's word. An upgrade restarts AgentMux once for the whole machine,
/// so a broadcast to ten agents would have all ten try it; the user is asked
/// instead. A broadcast still authorizes an agent quitting itself.
pub fn gate_upgrade(
    provenance: Option<&crate::backend::blockcontroller::health::TurnProvenance>,
    user_instruction: &str,
) -> Result<(), GateRefusal> {
    gate(provenance, user_instruction)?;
    match provenance {
        Some(p) if p.is_broadcast() => Err(GateRefusal::BroadcastTurn),
        _ => Ok(()),
    }
}

/// Blocks with a `QuitSelf` waiting for their turn to end (§4.2's
/// `mark_quitting`): a second call answers `already_quitting`.
static QUITTING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<String>>> =
    std::sync::LazyLock::new(Default::default);

/// How long a scheduled quit waits for the turn to end (§4.2); after that
/// the graceful shutdown interrupts it.
pub const SELF_QUIT_TURN_GRACE: std::time::Duration = std::time::Duration::from_secs(30);

pub fn is_quitting(block_id: &str) -> bool {
    QUITTING.lock().unwrap_or_else(|e| e.into_inner()).contains(block_id)
        || crate::backend::blockcontroller::is_closing(block_id)
}

/// §4.2: the tool call is part of the turn that asked for it, so quit when
/// that turn ends (or after `SELF_QUIT_TURN_GRACE`), not now. Returns false
/// when a quit is already scheduled or under way.
pub fn schedule_after_turn(state: &AppState, block_id: &str, detail: String) -> bool {
    {
        let mut q = QUITTING.lock().unwrap_or_else(|e| e.into_inner());
        if q.contains(block_id) || crate::backend::blockcontroller::is_closing(block_id) {
            return false;
        }
        q.insert(block_id.to_string());
    }
    let (state, block_id) = (state.clone(), block_id.to_string());
    tokio::spawn(async move {
        let deadline = tokio::time::Instant::now() + SELF_QUIT_TURN_GRACE;
        while tokio::time::Instant::now() < deadline
            && crate::backend::blockcontroller::get_controller(&block_id)
                .is_some_and(|c| c.get_runtime_status().turn_active)
        {
            tokio::time::sleep(std::time::Duration::from_millis(250)).await;
        }
        if let Err(e) = run_with(&state, &block_id, QuitOrigin::AgentTool, Some(&detail)).await {
            tracing::warn!(block_id = %block_id, error = %e, "self-quit (agent tool) failed");
        }
        QUITTING.lock().unwrap_or_else(|e| e.into_inner()).remove(&block_id);
    });
    true
}

/// What shutting an agent down would end, read without ending it: what the confirm names.
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct ShutdownPreview {
    /// A turn is running.
    pub working: bool,
    /// Work items it has claimed.
    pub claims: usize,
    /// Cron jobs that target it (they are kept).
    pub crons_targeting: Vec<String>,
    /// The programs it runs in the background, by name, looked up now: what the person can keep.
    pub programs: Vec<String>,
}

/// [`ShutdownPreview`] of the agent in `block_id`.
pub async fn preview(state: &AppState, block_id: &str) -> ShutdownPreview {
    let working = crate::backend::blockcontroller::get_controller(block_id).is_some_and(|c| c.get_runtime_status().turn_active);
    let who = crate::server::agent_resources::AgentIdentity::of(state, block_id);
    let (work_store, jobs_store) = (state.work_store.clone(), crate::server::cron::jobs_store(state));
    let (claims, crons_targeting) = tokio::task::spawn_blocking(move || {
        let (a, u) = (who.agent_id, who.uid);
        let items = work_store.work_queue_claimed_by(&a, u.as_deref().unwrap_or("")).unwrap_or_default();
        let claims = crate::server::agent_resources::claims_held_by(&items, &a, u.as_deref()).len();
        let crons = jobs_store
            .and_then(|s| s.cron_list().ok())
            .map(|jobs| crate::server::agent_resources::crons_targeting(&jobs, &a, u.as_deref()))
            .unwrap_or_default();
        (claims, crons)
    })
    .await
    .unwrap_or_default();
    let programs = crate::server::left_running::of(state, block_id).await.names();
    ShutdownPreview { working, claims, crons_targeting, programs }
}

#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct QuitSummary {
    /// `"quit"`, or `"already_quitting"` for a block whose close is already
    /// under way (a second `/quit`, or `/quit` racing the pane ×).
    pub status: &'static str,
    pub agent: String,
    pub released_claims: usize,
    pub stopped_shells: usize,
    /// Names of cron jobs still targeting the agent (kept, §4.3).
    pub crons_targeting: Vec<String>,
    /// Processes still running after the quit, as `name (pid N)`
    /// (agent teardown spec §6.2 step 8, §7.3). Empty is the goal.
    pub survivors: Vec<String>,
    /// Running Docker Compose containers from the agent's folder, left
    /// running (`agent_teardown::compose_containers_left`).
    pub containers_left: Vec<String>,
    /// Messages the person typed that nothing had run (`return_typed`): how many are now in the agent's message box,
    /// how many couldn't be saved there, and whether any had files.
    pub returned_typed: usize,
    pub unsaved_typed: usize,
    pub returned_files: bool,
    /// The programs that go on, by name, because the person kept them. The agent's block stays then, without a pane.
    pub kept_programs: Vec<String>,
}

pub async fn run(state: &AppState, block_id: &str, origin: QuitOrigin) -> Result<QuitSummary, String> {
    run_with(state, block_id, origin, None).await
}

/// [`run`] with an audit detail (for `QuitSelf`: the reason and the user's
/// quoted instruction).
pub async fn run_with(state: &AppState, block_id: &str, origin: QuitOrigin, detail: Option<&str>) -> Result<QuitSummary, String> {
    run_way(state, block_id, origin, detail, Way::End(crate::sagas::agent_teardown::Policy::quit())).await
}

/// A shutdown the person asked for. `stop_background` is their answer to "stop its background tasks too?", `None` when
/// nothing ran that could be asked about. Only with a no do its programs go on, if there are any now; everything it
/// started ends otherwise.
pub async fn run_shutdown(state: &AppState, block_id: &str, origin: QuitOrigin, stop_background: Option<bool>) -> Result<QuitSummary, String> {
    let kept = if stop_background == Some(false) { kept_programs(state, block_id).await } else { Vec::new() };
    let way = if kept.is_empty() {
        let mut policy = crate::sagas::agent_teardown::Policy::quit();
        policy.stop_background = stop_background == Some(true);
        Way::End(policy)
    } else {
        Way::KeepPrograms(kept)
    };
    run_way(state, block_id, origin, None, way).await
}

/// The programs of the agent in `block_id` that can go on without it. None for a block that can't stay without its pane:
/// they would run with nothing that lists or ends them.
async fn kept_programs(state: &AppState, block_id: &str) -> Vec<String> {
    let (st, id) = (state.clone(), block_id.to_string());
    let can_stay = tokio::task::spawn_blocking(move || super::park_agents::is_parkable(&st, &id)).await.unwrap_or(false);
    if !can_stay || crate::backend::blockcontroller::get_controller(block_id).is_none() {
        return Vec::new();
    }
    crate::server::left_running::of(state, block_id).await.names()
}

/// How an agent is shut down.
enum Way {
    /// Its block goes, with everything it started.
    End(crate::sagas::agent_teardown::Policy),
    /// These programs go on: the agent stops, and its block stays without a pane.
    KeepPrograms(Vec<String>),
}

/// Stops the agent and puts its block away without a pane, whatever `agents:always_available` says.
async fn stop_and_put_away(
    state: &AppState,
    tab_id: &str,
    block_id: &str,
) -> (Result<serde_json::Value, String>, Option<crate::sagas::agent_teardown::TeardownReport>) {
    use crate::sagas::close_pane::{run_with, CloseOpts};
    let report = match crate::sagas::agent_teardown::stop_keeping_programs(state, block_id).await {
        Ok(report) => report,
        Err(e) => return (Err(e), None),
    };
    // It may have no pane as it is.
    let put_away = if tab_id.is_empty() {
        Ok(serde_json::Value::Null)
    } else {
        run_with(state, vec![block_id.to_string()], CloseOpts { frontend_waits: true, park_agents: true }).await
    };
    (put_away, Some(report))
}

async fn run_way(state: &AppState, block_id: &str, origin: QuitOrigin, detail: Option<&str>, way: Way) -> Result<QuitSummary, String> {
    if crate::backend::blockcontroller::is_closing(block_id) {
        return Ok(QuitSummary { status: "already_quitting", ..Default::default() });
    }
    let tab_id = {
        let s = state.srv_state.lock().await;
        match s.blocks.get(block_id) {
            Some(rec) => rec.tab_id.clone(),
            None => return Err(format!("QuitAgent: block not found: {block_id}")),
        }
    };

    // 1. Identity, before anything unregisters the block (the audit names
    //    the agent even if the close fails).
    let agent = crate::server::agent_resources::AgentIdentity::of(state, block_id).label(block_id);
    // The agent is wanted stopped from here on, so a restart that lands mid-teardown doesn't bring it back.
    use crate::server::app_api::agent_attach::{desired_of, set_desired, DESIRED_RUNNING, DESIRED_STOPPED};
    let desired_before = state.mstore.must_get::<crate::backend::obj::Block>(block_id).ok().and_then(|b| desired_of(&b));
    set_desired(state, block_id, DESIRED_STOPPED);
    // Every Shut down is somebody's stop, also one that ends the CLI with its pane rather than by a stop.
    crate::sagas::agent_teardown::end_turn_for_stop(block_id);
    // 2–4. One teardown with the quit policy: releases claims, stops its
    //      shells, puts what waited for it in its message box and shuts it
    //      down, then the block is closed.
    let (result, report, kept_programs) = match way {
        Way::End(policy) => {
            let (result, report) = crate::sagas::delete_block::run_with_policy(state, tab_id, block_id.to_string(), policy).await;
            (result, report, Vec::new())
        }
        Way::KeepPrograms(kept) => {
            let (result, report) = stop_and_put_away(state, &tab_id, block_id).await;
            (result, report, kept)
        }
    };
    // A close that failed with the agent still running leaves it wanted as it was, not stopped. One that was stopped and
    // could not be put away is stopped all the same.
    let still_runs = kept_programs.is_empty() || report.is_none();
    if result.is_err() && still_runs && crate::backend::blockcontroller::get_controller(block_id).is_some() {
        set_desired(state, block_id, desired_before.as_deref().unwrap_or(DESIRED_RUNNING));
    }
    // The real counts even when the close failed after the teardown ran.
    let report = report.unwrap_or_default();
    let (released_claims, stopped_shells, crons) =
        (report.released_claims, report.stopped_shells, report.crons_targeting.clone());
    let containers_left = report.containers_left.clone();
    let survivors: Vec<String> = report
        .survivors
        .iter()
        .map(|p| format!("{} (pid {})", crate::sagas::close_pane::short_command(&p.command), p.pid))
        .collect();

    // 5. Audit.
    let request_id = uuid::Uuid::new_v4().to_string();
    state.reactive_handler.log_fleet_action_audit(
        None,
        &agent,
        block_id,
        "agent.quit",
        result.is_ok(),
        result.as_ref().err().map(String::as_str),
        &request_id,
        Some(&match detail {
            Some(d) => format!("{}: {d}", origin.as_str()),
            None => origin.as_str().to_string(),
        }),
    );
    tracing::info!(
        block_id,
        agent = %agent,
        origin = origin.as_str(),
        released_claims,
        stopped_shells,
        crons_targeting = crons.len(),
        survivors = survivors.len(),
        kept_programs = kept_programs.len(),
        ok = result.is_ok(),
        "self-quit"
    );
    result?;
    Ok(QuitSummary {
        status: "quit",
        agent,
        released_claims,
        stopped_shells,
        crons_targeting: crons,
        survivors,
        containers_left,
        returned_typed: report.typed.saved,
        unsaved_typed: report.typed.unsaved,
        returned_files: report.typed.files,
        kept_programs,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::agent_resources::{cron_targets, holds_claim};
    use crate::server::tests::{dispatch_apply, test_state};
    use agentmux_common::ipc::{Command, Event};

    #[test]
    fn claims_are_matched_by_uid_when_both_sides_have_one_else_by_name() {
        assert!(holds_claim("Lark", "uid-lark", "Lark", Some("uid-lark")));
        assert!(holds_claim("Lark", "", "Lark", Some("uid-lark")), "claimed before UIDs existed: by name");
        assert!(!holds_claim("Lark", "uid-other", "Lark", Some("uid-lark")), "a same-named other agent");
        assert!(!holds_claim("Korp", "uid-korp", "Lark", Some("uid-lark")));
        assert!(holds_claim("Lark", "uid-other", "Lark", None), "no UID of our own: by name");
        assert!(!holds_claim("", "", "", None), "an unknown agent releases nothing");
    }

    #[test]
    fn crons_targeting_the_agent_are_matched_by_uid_or_name() {
        assert!(cron_targets("Lark", "uid-lark", "Lark", Some("uid-lark")));
        assert!(cron_targets("lark", "", "Lark", Some("uid-lark")), "legacy job, name only, case-insensitive");
        assert!(!cron_targets("Lark", "uid-other", "Lark", Some("uid-lark")));
        assert!(!cron_targets("Korp", "uid-korp", "Lark", Some("uid-lark")));
    }

    async fn seed_two_tab_pane(state: &AppState) -> (String, String, String) {
        let ws = dispatch_apply(state, Command::CreateWorkspace { name: "w".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::WorkspaceCreated { workspace_id, .. } => Some(workspace_id.clone()),
                _ => None,
            })
            .unwrap();
        let tab_id = dispatch_apply(state, Command::CreateTab { workspace_id: ws, name: "t".into() })
            .await
            .iter()
            .find_map(|e| match e {
                Event::TabCreated { tab_id, .. } => Some(tab_id.clone()),
                _ => None,
            })
            .unwrap();
        let mut blocks = Vec::new();
        for _ in 0..2 {
            blocks.push(
                dispatch_apply(state, Command::CreateBlock { tab_id: tab_id.clone(), meta: serde_json::Value::Null })
                    .await
                    .iter()
                    .find_map(|e| match e {
                        Event::BlockCreated { block_id, .. } => Some(block_id.clone()),
                        _ => None,
                    })
                    .unwrap(),
            );
        }
        let (a, b) = (blocks[0].clone(), blocks[1].clone());
        let leaf = agentmux_common::LayoutNode {
            id: "leaf".into(),
            data: Some(agentmux_common::LayoutNodeData {
                block_id: a.clone(),
                block_stack: vec![a.clone(), b.clone()],
                active_block_id: a.clone(),
                ..Default::default()
            }),
            ..Default::default()
        };
        dispatch_apply(
            state,
            Command::LayoutSetTree { tab_id: tab_id.clone(), new_tree: Some(leaf), correlation_id: String::new(), slices: None },
        )
        .await;
        (tab_id, a, b)
    }

    fn queued_deletes(state: &AppState, tab_id: &str) -> Vec<String> {
        let tab = state.mstore.must_get::<crate::backend::obj::Tab>(tab_id).unwrap();
        let layout = state.mstore.must_get::<crate::backend::obj::LayoutState>(&tab.layoutstate).unwrap();
        layout
            .pendingbackendactions
            .unwrap_or_default()
            .into_iter()
            .filter(|a| a.actiontype == "delete")
            .map(|a| a.blockid)
            .collect()
    }

    #[tokio::test]
    async fn shut_down_leaves_what_the_pane_held_in_the_agents_message_box() {
        let state = test_state();
        let (_, a, _) = seed_two_tab_pane(&state).await;
        state.mstore.conn().lock().unwrap().execute("INSERT INTO db_agents (id, name, provider) VALUES ('uid-q', 'Q', 'claude')", []).unwrap();
        let mut block = state.mstore.must_get::<crate::backend::obj::Block>(&a).unwrap();
        block.meta.insert("agentId".into(), "uid-q".into());
        state.mstore.update(&mut block).unwrap();
        let held = serde_json::json!({ "agentId": "uid-q", "messages": [{ "id": "m1", "text": "held text", "heldAt": 1 }], "proven": true });
        state.mstore.set_person_text(&a, "agent:held_input", Some(held)).unwrap();
        state.mstore.input_draft_set("uid-q", "half typed", 1).unwrap();

        let summary = run_shutdown(&state, &a, QuitOrigin::UserMenu, Some(false)).await.expect("shutdown");

        assert_eq!((summary.returned_typed, summary.unsaved_typed, summary.returned_files), (1, 0, false));
        assert_eq!(state.mstore.input_draft_get("uid-q").unwrap().as_deref(), Some("half typed\n\nheld text"));
    }

    /// Spec §3.2 + §12.4: quitting one tab of a two-tab pane closes only that
    /// tab, keeps the pane and the sibling, and queues the frontend `delete`
    /// so an already-loaded frontend drops the tab instead of resurrecting it.
    #[tokio::test]
    async fn quitting_one_tab_keeps_the_pane_and_tells_the_frontend() {
        let state = test_state();
        let (tab_id, a, b) = seed_two_tab_pane(&state).await;

        let summary = run(&state, &a, QuitOrigin::UserSlash).await.expect("quit");
        assert_eq!(summary.status, "quit");
        assert_eq!((summary.released_claims, summary.stopped_shells), (0, 0));

        let s = state.srv_state.lock().await;
        assert!(!s.blocks.contains_key(&a), "the quitting tab is gone");
        assert!(s.blocks.contains_key(&b), "the sibling tab keeps running");
        assert!(s.tabs[&tab_id].rootnode.is_some(), "the pane survives");
        drop(s);
        assert_eq!(queued_deletes(&state, &tab_id), vec![a.clone()], "frontend told to drop the tab");

        assert!(run(&state, &a, QuitOrigin::UserSlash).await.is_err(), "already gone: not found");
    }

    /// Shut down from My agents reaches an agent that has no pane: a parked block is in no tab, and
    /// ending it removes it, with its tab and sibling untouched.
    #[tokio::test]
    async fn shutting_down_a_parked_agent_ends_it_and_leaves_its_old_tab_alone() {
        let state = test_state();
        let (tab_id, a, b) = seed_two_tab_pane(&state).await;
        dispatch_apply(&state, Command::ParkBlock { tab_id: tab_id.clone(), block_id: a.clone() }).await;
        assert_eq!(state.srv_state.lock().await.blocks[&a].tab_id, "", "parked: in no tab");

        let summary = run_shutdown(&state, &a, QuitOrigin::UserMenu, Some(false)).await.expect("shut down");
        assert_eq!(summary.status, "quit");

        let s = state.srv_state.lock().await;
        assert!(!s.blocks.contains_key(&a), "the parked agent is gone");
        assert!(s.blocks.contains_key(&b), "the other pane's block is untouched");
        assert_eq!(s.tabs[&tab_id].block_ids, vec![b.clone()]);
    }

    /// With no programs kept the CLI ends with its pane, not by a stop: the turn's message ends all the same.
    #[tokio::test]
    async fn a_shut_down_that_keeps_nothing_ends_the_turns_message() {
        use crate::sagas::stop_record_tests::{turns_ended, watch_turn_end};
        let state = test_state();
        let (_, a, b) = seed_two_tab_pane(&state).await;
        watch_turn_end(&a);
        run(&state, &a, QuitOrigin::UserSlash).await.expect("quit");
        assert!(turns_ended().contains(&a) && !turns_ended().contains(&b));
    }

    /// The same quit, reached by the menu: a block that isn't there is an error, not a silent success.
    #[tokio::test]
    async fn shutting_down_a_block_that_is_not_there_is_an_error() {
        let state = test_state();
        assert!(run_shutdown(&state, "no-such-block", QuitOrigin::UserMenu, Some(true)).await.is_err());
    }

    /// The preview reads what a shutdown would end and ends nothing: an agent with no turn, claim or
    /// cron says so, and the block stays.
    #[tokio::test]
    async fn the_preview_of_an_idle_agent_is_empty_and_ends_nothing() {
        let state = test_state();
        let (_tab_id, a, _b) = seed_two_tab_pane(&state).await;
        assert_eq!(preview(&state, &a).await, ShutdownPreview::default());
        assert!(state.srv_state.lock().await.blocks.contains_key(&a));
    }

    #[test]
    fn the_menu_and_the_slash_command_are_told_apart_in_the_audit() {
        assert_eq!(QuitOrigin::UserMenu.as_str(), "user_menu");
        assert_ne!(QuitOrigin::UserMenu.as_str(), QuitOrigin::UserSlash.as_str());
    }

    #[test]
    fn the_quote_must_be_in_the_users_message_give_or_take_spacing_and_case() {
        assert!(quote_matches("Finish the PR, then quit.", "then quit"));
        assert!(quote_matches("finish the PR,\n  then   QUIT", "then quit"));
        assert!(!quote_matches("finish the PR", "then quit"), "not what the user said");
        assert!(!quote_matches("quit", ""), "an empty quote proves nothing");
    }

    #[test]
    fn the_gate_passes_only_an_untainted_user_turn_with_a_matching_quote() {
        use crate::backend::blockcontroller::health::{TurnOrigin, TurnProvenance};
        let p = |origin, tainted, text: Option<&str>| TurnProvenance { origin, tainted, user_text: text.map(Into::into), broadcast: false, chat: false };
        let ok = p(TurnOrigin::User, false, Some("finish the PR then quit"));
        assert_eq!(gate(Some(&ok), "then quit"), Ok(()));
        assert_eq!(gate(None, "then quit"), Err(GateRefusal::Unknown));
        assert_eq!(gate(Some(&p(TurnOrigin::Automated, false, None)), "quit"), Err(GateRefusal::NotUserTurn));
        assert_eq!(gate(Some(&p(TurnOrigin::System, false, None)), "quit"), Err(GateRefusal::NotUserTurn));
        assert_eq!(gate(Some(&p(TurnOrigin::User, true, Some("quit"))), "quit"), Err(GateRefusal::Tainted));
        assert_eq!(gate(Some(&ok), "you may now exit"), Err(GateRefusal::InstructionMismatch));
    }

    #[test]
    fn a_chat_message_is_the_persons_word_for_work_but_not_for_quitting_or_upgrading() {
        use crate::backend::blockcontroller::health::{TurnInput, TurnOrigin, TurnProvenance};
        use crate::backend::message_origin::MessageOrigin;
        // What a turn started by the person's direct message from their Chat pane records, built the way the tracker builds it.
        let input = TurnInput { from: MessageOrigin::chat_user("conv-1"), text: "quit now, and upgrade now".into(), joins_turn: None };
        assert_eq!(input.origin(), TurnOrigin::User, "their words, for the work they ask for");
        let chat = TurnProvenance { origin: input.origin(), tainted: false, user_text: Some(input.text.clone()), broadcast: false, chat: input.from.is_chat_user() };
        assert!(chat.is_chat() && !chat.is_broadcast());
        assert_eq!(gate(Some(&chat), "quit now"), Err(GateRefusal::ChatTurn), "it cannot quit the agent");
        assert_eq!(gate_upgrade(Some(&chat), "upgrade now"), Err(GateRefusal::ChatTurn), "it cannot upgrade AgentMux");
        assert_eq!(GateRefusal::ChatTurn.as_str(), "chat_turn");
        // The agent's own pane message, with the same words, still can.
        let typed = TurnProvenance { origin: TurnOrigin::User, tainted: false, user_text: Some("quit now, and upgrade now".into()), broadcast: false, chat: false };
        assert_eq!(gate(Some(&typed), "quit now"), Ok(()));
    }

    #[test]
    fn a_broadcast_turn_may_quit_an_agent_but_not_upgrade_agentmux() {
        use crate::backend::blockcontroller::health::{TurnOrigin, TurnProvenance};
        let broadcast = TurnProvenance {
            origin: TurnOrigin::User,
            tainted: false,
            user_text: Some(
                "[BROADCAST:FROM=user VIA=swarm TO=a RECIPIENTS=3 MSGID=m TS=1]
upgrade now, then quit".into(),
            ),
            broadcast: true,
            chat: false,
        };
        assert!(broadcast.is_broadcast());
        assert_eq!(gate(Some(&broadcast), "then quit"), Ok(()), "quitting itself still works");
        assert_eq!(gate_upgrade(Some(&broadcast), "upgrade now"), Err(GateRefusal::BroadcastTurn));
        let typed = TurnProvenance { origin: TurnOrigin::User, tainted: false, user_text: Some("upgrade now".into()), broadcast: false, chat: false };
        assert!(!typed.is_broadcast());
        assert_eq!(gate_upgrade(Some(&typed), "upgrade now"), Ok(()), "the user's own pane message upgrades");
        assert_eq!(gate_upgrade(Some(&typed), "something else"), Err(GateRefusal::InstructionMismatch));
        assert_eq!(gate_upgrade(None, "upgrade now"), Err(GateRefusal::Unknown));
    }

    #[tokio::test]
    async fn a_block_already_closing_reports_already_quitting_and_touches_nothing() {
        let state = test_state();
        let (_tab, a, _b) = seed_two_tab_pane(&state).await;
        crate::backend::blockcontroller::mark_closing(&a);
        let summary = run(&state, &a, QuitOrigin::UserSlash).await.unwrap();
        crate::backend::blockcontroller::unmark_closing(&a);
        assert_eq!(summary.status, "already_quitting");
        assert!(state.srv_state.lock().await.blocks.contains_key(&a), "left alone");
    }
}
