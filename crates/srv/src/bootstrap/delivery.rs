// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Split out of the single-file bootstrap module unchanged (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §4.3).

use super::*;

/// Deliver cron fires in process, through the server's shared inject path
/// (`server::reactive::deliver`) on the instance-key tier — identity M4c-3
/// (SPEC_AGENT_IDENTITY_CARRIED_NOT_DERIVED_2026_09_23.md §6.5.9). The fire
/// keeps every tier the route has (this instance, cross-instance,
/// cross-channel, LAN, cloud) and audits the job's creator UID here only.
///
/// Must run AFTER `build_app_state` and BEFORE `cron_scheduler.start()`, so
/// no fire takes the HTTP fallback. A fire to a stopped agent starts it with `agents:always_available`
/// on (`server::jekt_start`).
pub fn install_cron_delivery(state: &AppState) {
    let st = state.clone();
    state.cron_scheduler.install_delivery(Arc::new(move |req, creator_uid| {
        let st = st.clone();
        Box::pin(async move {
            crate::server::jekt_start::deliver_cron(&st, &creator_uid, req).await
        })
    }));
    // A pending fire (catch-up `latest`) waits until its agent is back,
    // here or in another channel on this computer (the inject path reaches
    // both).
    let handler = state.reactive_handler;
    state.cron_scheduler.install_presence(Arc::new(move |uid: &str| {
        handler.has_uid_registration(uid)
            || crate::registry::resolve_shared_reactive_dir().is_some_and(|dir| {
                crate::backend::jobs::registered_in_another_channel(
                    &dir,
                    uid,
                    &crate::backend::reactive::registry::local_channel_id(),
                )
            })
    }));
}

/// Where a message for an agent block goes, and the routing of one, live in the core (`backend/agent_route.rs`).
pub(crate) use crate::backend::agent_route::AgentRoute;

/// [`crate::backend::agent_route::route_agent_message_from`], unless the agent is leaving that pane: then the message goes with it.
pub(crate) fn route_agent_message_from(
    block_id: &str,
    message: &str,
    origin: Option<backend::blockcontroller::health::TurnInput>,
    from: backend::message_origin::MessageOrigin,
    inline: &[serde_json::Value],
    expires_at_ms: Option<i64>,
) -> Result<AgentRoute, String> {
    let waits = crate::server::leaving_pane::is_leaving(block_id) || turn_in_flight(block_id);
    crate::backend::worker_failure_note::refuse_waiting_held_try(waits)?;
    // `inline` is not kept: each picture is a file the list in the text names as well.
    if crate::server::leaving_pane::keep(block_id, message, &from, &[], expires_at_ms, false) {
        return Ok(AgentRoute::Sent(reactive::SenderDelivery::Deferred));
    }
    crate::backend::agent_route::route_agent_message_from(block_id, message, origin, from, inline, expires_at_ms)
}

// Live delivery passes inline blocks (`route_agent_message_from`); the tests
// route text alone.
#[cfg(test)]
pub(crate) fn route_agent_message(block_id: &str, message: &str) -> Result<AgentRoute, String> {
    route_agent_message_from(block_id, message, None, backend::message_origin::MessageOrigin::system(), &[], None)
}

/// Whether `block_id` is a subprocess agent in the middle of a turn: a message for it queues.
fn turn_in_flight(block_id: &str) -> bool {
    backend::blockcontroller::get_controller(block_id)
        .and_then(|ctrl| {
            ctrl.as_any()
                .downcast_ref::<backend::blockcontroller::subprocess::SubprocessController>()
                .map(|s| s.turn_in_flight())
        })
        .unwrap_or(false)
}

/// Give the reactive handler a delivery route to `SubprocessController` agents.
///
/// `spawn_background_subsystems` installs a message sender that can only reach
/// the two controller kinds `deliver_agent_message` knows about — persistent
/// (stream-json stdin) and ACP (`session/prompt`). Everything else it reports as
/// [`AgentDelivery::Pty`], so the caller falls back to keystroke injection.
///
/// That fallback is wrong for a `SubprocessController`, which has no PTY and
/// rejects raw input outright ("subprocess controller does not accept raw input;
/// use AgentInputCommand"). The result was that EVERY inter-agent message to
/// such an agent was dropped: 6 of 10 providers as host agents (codex, gemini,
/// qwen, kimi, muxcode) and every container agent of any provider,
/// since `agent_open.rs` forces `controller_type = "subprocess"` for container
/// mode. The swarm pane still listed them as present, because registration and
/// delivery are separate paths. See
/// `docs/reports/REPORT_JEKT_DELIVERY_DROPS_SUBPROCESS_AGENTS_2026_09_02.md`.
///
/// This re-installs the sender with the missing branch: a subprocess target gets
/// a real turn via `run_agent_turn` — the same thing `AgentInputCommand` does
/// when the operator types into the pane — instead of keystrokes it will refuse.
///
/// Must run AFTER `build_app_state`: unlike the early sender, the turn needs
/// `AppState` (stores, identity, broker, container manager) and is async.
pub fn install_agent_turn_delivery(state: &AppState) {
    let deps = crate::server::agent_handlers::AgentTurnDeps::from_state(state);
    install_supervisor(state, deps.clone());
    state
        .reactive_handler
        .set_message_sender(Arc::new(move |block_id: &str, message: &str, inline: &[serde_json::Value], from: &backend::message_origin::MessageOrigin, expires_at_ms: Option<i64>| {
            // Which controller kinds take a structured message and which need a turn
            // started is `route_agent_message`, shared with the Swarm broadcast so
            // the two cannot drift.
            // Inline blocks reach a running persistent Claude only; a turn
            // started below gets the text, whose list still names every file.
            let is_subprocess = match route_agent_message_from(block_id, message, None, from.clone(), inline, expires_at_ms)? {
                AgentRoute::Sent(outcome) => return Ok(outcome),
                AgentRoute::StartTurn { subprocess } => subprocess,
            };

            // `MessageSender` is synchronous but starting a turn is not, so this
            // waits for the turn to START and reports what actually happened.
            //
            // It must NOT spawn-and-return-`Ok(true)` optimistically (codex P1 on
            // PR #2930). `success` is not advisory: `cloud_subscriber` treats a
            // successful delivery as final and releases the claim back to pending
            // for retry ONLY when `!delivery.success`
            // (`muxbus/cloud_subscriber.rs`). Reporting success before the
            // fallible work ran would therefore turn every transient failure —
            // stale block meta, an oauth spawn-gate refusal, Docker down,
            // `ensure_running` failing — into a WAN message that is marked
            // delivered, never retried, and permanently lost. An honest `Err` here
            // is what lets that message come back.
            //
            // `block_in_place` yields this worker thread back to the runtime for
            // the duration, so other tasks keep running. The cost is real and
            // worth naming: `inject_message_inner` calls this while holding the
            // reactive `Handler` mutex, so a slow start (first-time container
            // image pull is the pathological case — everything else is a block
            // read plus an already-running `docker exec`) serializes other
            // injections behind it. Bounded stalling beats silent loss.
            //
            // `run_agent_turn` returns once the turn has been STARTED, not once
            // the agent has answered, so this is not waiting on model latency.
            //
            // `TurnRegistration::Skip` is LOAD-BEARING, not a tidy-up. We are
            // running under that same non-reentrant `Mutex<Handler>`, so the
            // registration tail's `get_global_handler().register_agent(...)`
            // would try to re-lock a mutex this very thread already holds and
            // wedge the reactive handler process-wide (reagent P0 on PR #2930).
            // It is also simply redundant here: this block was resolved BY a
            // `resolve_target` lookup in that handler's registry, so the agent
            // is registered by construction. Do not "simplify" this to Register.
            //
            // It also never waits for another spawn's sign-in renewal
            // (`token_warmup::without_waiting`): under this lock that wait
            // stopped every delivery and registration.
            let Ok(handle) = tokio::runtime::Handle::try_current() else {
                return Err(
                    "no tokio runtime available to start an agent turn".to_string(),
                );
            };
            // `block_in_place` panics on a current-thread runtime. Production is
            // multi-thread (`#[tokio::main]`); refusing loudly on the other flavor
            // is correct, since the alternative is the optimistic lie above.
            if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::CurrentThread {
                return Err(
                    "cannot start an agent turn from a current-thread runtime"
                        .to_string(),
                );
            }
            // One turn at a time: a message sent mid-turn queues, and the answer says so.
            let queued_behind_turn = turn_in_flight(block_id);
            let deps = deps.clone();
            let block_id_owned = block_id.to_string();
            let message = message.to_string();
            let from = from.clone();
            tracing::info!(
                block_id = %block_id_owned,
                kind = if is_subprocess { "subprocess" } else { "persistent (not yet spawned)" },
                "reactive delivery: starting agent turn (no PTY fallback)"
            );
            let started = tokio::task::block_in_place(|| {
                handle.block_on(crate::identity::token_warmup::without_waiting(crate::server::agent_handlers::run_agent_turn(
                    &deps,
                    block_id_owned.clone(),
                    message.clone(),
                    None,
                    crate::server::agent_handlers::TurnRegistration::Skip,
                    // Reactive delivery: a jekt, cron, nudge, loop, or AgentMux's own note.
                    from.clone(),
                    Vec::new(),
                )))
            });
            answer_for_start(started, queued_behind_turn, &handle, deps, block_id_owned, message, from)
        }));
}

/// What a delivery answers for the turn it started, or could not start. AgentMux's own note refused for a sign-in
/// renewal is kept here, as most of its senders do not send it again.
fn answer_for_start(
    started: Result<(), String>,
    queued_behind_turn: bool,
    handle: &tokio::runtime::Handle,
    deps: crate::server::agent_handlers::AgentTurnDeps,
    block_id: String,
    message: String,
    from: backend::message_origin::MessageOrigin,
) -> Result<reactive::SenderDelivery, String> {
    match started {
        Ok(()) if queued_behind_turn => Ok(reactive::SenderDelivery::Deferred),
        Ok(()) => Ok(reactive::SenderDelivery::Delivered),
        Err(e) if reactive::is_sign_in_renewing(&e) && from.kind == backend::blockcontroller::health::TriggerKind::System => {
            // A message already held for the agent was there first, so the note goes behind it rather than starting
            // ahead of it.
            if message_held_for(&deps, &block_id) {
                reactive::held_notes::hold(&block_id, &format!("sign-in-wait:{}", uuid::Uuid::new_v4()), &message);
            } else {
                start_after_sign_in(handle, deps, block_id, message, from);
            }
            Ok(reactive::SenderDelivery::Deferred)
        }
        Err(e) if reactive::is_sign_in_renewing(&e) => {
            tracing::info!(block_id = %block_id, "reactive delivery: not started yet: {e}");
            Err(e)
        }
        Err(e) => {
            tracing::error!(
                block_id = %block_id,
                error = %e,
                "reactive delivery: agent turn failed to start"
            );
            Err(e)
        }
    }
}

/// Whether a message waits, held, for the agent of `block_id`, that the replay will send by itself. One held for a cold
/// session or by quota mode waits for a turn, so a note put behind it would wait too.
fn message_held_for(deps: &crate::server::agent_handlers::AgentTurnDeps, block_id: &str) -> bool {
    let Ok(Some(block)) = deps.mstore.get::<backend::obj::Block>(block_id) else {
        return false;
    };
    let uid = backend::obj::meta_get_string(&block.meta, "agentId", "");
    if uid.is_empty() {
        return false;
    }
    let now = agentmux_common::time::now_ms();
    let by_itself = backend::storage::jekt_held::ReplayGate { now_ms: now, warm: false, quota_open: false, active_at_ms: 0, digest_open: false };
    let held = deps.mstore.jekt_held_ready_for(&uid, backend::storage::jekt_held::HELD_PER_TARGET as usize, &by_itself);
    held.is_ok_and(|rows| rows.iter().any(|row| row.sender_expires_at_ms.is_none_or(|at| at > now)))
}

/// Starts a note's turn from a task of its own, where it can wait for the sign-in without the handler's lock. A start
/// that fails then keeps the note for the agent's next turn.
fn start_after_sign_in(
    handle: &tokio::runtime::Handle,
    deps: crate::server::agent_handlers::AgentTurnDeps,
    block_id: String,
    note: String,
    from: backend::message_origin::MessageOrigin,
) {
    handle.spawn(async move {
        let started = crate::server::agent_handlers::run_agent_turn(
            &deps,
            block_id.clone(),
            note.clone(),
            None,
            crate::server::agent_handlers::TurnRegistration::Skip,
            from,
            Vec::new(),
        )
        .await;
        if let Err(e) = started {
            tracing::warn!(block_id = %block_id, error = %e, "reactive delivery: note not started after the sign-in wait, kept for the next turn");
            reactive::held_notes::hold(&block_id, &format!("sign-in-wait:{}", uuid::Uuid::new_v4()), &note);
        }
    });
}

/// What the Supervisor, which lives in the core, needs from the server layer: a route model for its judge, and the start of
/// a turn for an agent whose controller takes one per message.
fn install_supervisor(state: &AppState, deps: crate::server::agent_handlers::AgentTurnDeps) {
    crate::server::judge_route::install(state);
    backend::supervisor::send_gate::set_leaving(crate::server::leaving_pane::is_leaving);
    install_supervisor_turn_starter(deps);
}

/// How the Supervisor starts the next turn of an agent whose controller takes a turn per message: the same start a typed
/// message gets, labelled as the Supervisor's own. Not under the reactive handler's lock, but the agent is registered by
/// construction (it is supervised), so the turn skips registering, as the delivery above does.
fn install_supervisor_turn_starter(deps: crate::server::agent_handlers::AgentTurnDeps) {
    backend::supervisor::send_gate::set_turn_starter(Arc::new(move |block_id: String, text: String| {
        let deps = deps.clone();
        Box::pin(async move {
            crate::server::agent_handlers::run_agent_turn(
                &deps,
                block_id,
                text,
                None,
                crate::server::agent_handlers::TurnRegistration::Skip,
                backend::message_origin::MessageOrigin::supervisor(),
                Vec::new(),
            )
            .await
        })
    }));
}

/// Wires `blockcontroller::close_on_exit` (see that function's own doc
/// comment) up to the real close action, now that `AppState` exists.
/// Mirrors `install_agent_turn_delivery` just above — same "backend code
/// needs a capability only available once `AppState` is built" shape,
/// solved the same way (a process-wide callback set once at boot).
///
/// The callback itself is deliberately synchronous (`Fn(String, String)`,
/// not `async fn`) — `shell/lifecycle.rs`'s wait/cleanup task calls it from
/// a plain (non-async) decision point after its own cleanup, and trait
/// objects can't hold an `async fn` without extra boxing machinery this
/// doesn't need. `tokio::spawn` here is what actually runs the (necessarily
/// async) `sagas::delete_block::run` call; the callback returns
/// immediately, fire-and-forget, matching `close_on_exit`'s own contract.
///
/// See `docs/specs/SPEC_TERM_EXIT_RESPAWN_LOOP_2026_09_15.md` §10 for why
/// this exists: a shell pane's controller has no code path today that
/// closes it when the shell process exits, which (combined with §7-9's
/// fix for the OTHER half of that bug) leaves an exited pane sitting inert
/// — technically correct, but indistinguishable from "hung" to a user.
pub fn install_close_on_exit_handler(state: &AppState) {
    let state = state.clone();
    backend::blockcontroller::set_close_on_exit_handler(Arc::new(move |tab_id: String, block_id: String| {
        let state = state.clone();
        tokio::spawn(async move {
            // An agent's process ending makes it stopped; its block stays (always-available agents).
            if crate::sagas::park_agents::keeps_block(&state, &block_id) {
                return;
            }
            if let Err(e) = crate::sagas::delete_block::run(&state, tab_id.clone(), block_id.clone()).await {
                // Best-effort, same posture as every other close-on-exit
                // failure mode: the shell already exited and its PTY is
                // already gone either way, so there is nothing left to roll
                // back — a failed close just leaves the pane sitting inert,
                // the same as if close-on-exit weren't enabled for it at
                // all, not a lost or corrupted state.
                tracing::warn!(
                    tab_id = %tab_id,
                    block_id = %block_id,
                    error = %e,
                    "close-on-exit: delete_block saga failed"
                );
            }
        });
    }));
}

#[cfg(test)]
mod route_agent_message_tests {
    use super::*;
    use backend::blockcontroller::{delete_controller, register_controller};

    #[test]
    fn a_block_with_no_controller_is_an_error() {
        let Err(e) = route_agent_message("route-test-no-such-block", "hi") else {
            panic!("an unregistered block has nowhere to go");
        };
        assert!(e.contains("no controller for block"), "{e}");
    }

    #[test]
    fn a_held_message_waits_on_disk_while_the_agent_is_leaving_its_pane() {
        let block = "route-test-held-leaving";
        let _leaving = crate::server::leaving_pane::Leaving::start("held-leaving-agent", block, "route-test-held-to");
        let from = backend::message_origin::MessageOrigin::from_sender("an-agent");
        let routed = crate::backend::worker_failure_note::as_held_try("held-1", || route_agent_message_from(block, "hi", None, from, &[], None));
        let Err(e) = routed else {
            panic!("the held message was taken");
        };
        assert!(e.contains("try again shortly"), "{e}");
    }

    #[test]
    fn a_subprocess_agent_gets_a_turn_not_keystrokes() {
        let block_id = "route-test-subprocess";
        register_controller(
            block_id,
            Arc::new(backend::blockcontroller::subprocess::SubprocessController::new(
                "tab-route".to_string(),
                block_id.to_string(),
                None,
                None,
                None,
                None,
                None,
                Arc::from("test-boot"),
            )),
        );
        assert!(matches!(
            route_agent_message(block_id, "hi"),
            Ok(AgentRoute::StartTurn { subprocess: true })
        ));
        delete_controller(block_id);
    }

    #[test]
    fn a_delivered_message_ends_the_hidden_reinjection_window() {
        let block_id = "route-test-window";
        register_controller(
            block_id,
            Arc::new(backend::blockcontroller::subprocess::SubprocessController::new(
                "tab-route".to_string(),
                block_id.to_string(),
                None,
                None,
                None,
                None,
                None,
                Arc::from("test-boot"),
            )),
        );
        crate::ambient::digest::set_hidden_reinjection_active(block_id, true);
        let _ = route_agent_message(block_id, "hi");
        assert!(!crate::ambient::digest::is_hidden_reinjection_active(block_id));
        delete_controller(block_id);
    }

    #[test]
    fn an_app_server_agent_is_routed_to_its_own_channel_never_to_a_turn_or_keystrokes() {
        let block_id = "route-test-app-server";
        register_controller(
            block_id,
            Arc::new(backend::blockcontroller::app_server_controller::AppServerController::new(
                block_id.to_string(),
                None,
                None,
                None,
                None,
            )),
        );
        // No process yet, so its own `send_message` refuses: reaching that refusal
        // is the proof the structured route was taken (not StartTurn, not Pty).
        let Err(e) = route_agent_message(block_id, "hi") else {
            panic!("an App Server controller with no process cannot take a message");
        };
        assert!(e.contains("not initialized"), "{e}");
        delete_controller(block_id);
    }

    /// A message for an ACP agent whose process has exited is a turn to
    /// start (which starts the agent again), not a refusal that leaves the
    /// message stashed with nothing to run it.
    #[test]
    fn a_stopped_acp_agent_is_routed_to_a_turn_that_restarts_it() {
        let block_id = "route-test-acp-stopped";
        register_controller(
            block_id,
            Arc::new(backend::blockcontroller::acp::AcpController::new(
                "tab-route".to_string(),
                block_id.to_string(),
                None,
                None,
                None,
                None,
            )),
        );
        assert!(matches!(
            route_agent_message(block_id, "hi"),
            Ok(AgentRoute::StartTurn { subprocess: false })
        ));
        delete_controller(block_id);
    }
}
