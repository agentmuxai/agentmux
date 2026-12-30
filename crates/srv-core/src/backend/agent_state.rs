// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether each agent is working, waiting on the user, idle, stopped or
//! failed, and since when: the `agent_status` the LAN fleet feed,
//! `GET /agentmux/reactive/agent-names` and (through the feed's snapshot) the
//! cloud presence record carry (agentmux-mobile's
//! SPEC_AGENT_STATUS_AND_LIVE_PANE_FEED_2026_10_07 §3, §13.1).
//!
//! [`decide`] is the rule, pure; [`current_state`] reads its inputs from the
//! block's controller and the block's meta; a [`SinceTracker`] remembers when
//! each block's state began. Every caller goes through
//! [`agent_status_of_block`] or a [`SinceTracker`] of its own, so the feed
//! and the names route agree on `since_ms`.
//!
//! `limited` and `signed_out` are an agent that is alive but can't work: its
//! last run ended on the plan's usage limit or a refused sign-in
//! (`docs/specs/SPEC_UNRESPONSIVE_AGENTS_2026_10_23.md` §3). Read them through
//! [`unavailable_of_block`], so no caller re-derives the rule.

use std::collections::HashMap;
use std::sync::LazyLock;

use serde::{Deserialize, Serialize};

use crate::agents::failure::FailureClass;
use crate::backend::blockcontroller;
use crate::backend::obj::Block;
use crate::backend::storage::store::Store;

/// Block meta the agent pane sets while a question waits for the user.
pub const META_AWAITING_USER: &str = "term:awaiting_user";

pub use crate::backend::blockcontroller::core::{DESIRED_STOPPED, META_DESIRED};

/// Whether the agent in `block` was stopped and nothing has started it since.
pub fn wanted_stopped(block: &Block) -> bool {
    crate::backend::obj::meta_get_string(&block.meta, META_DESIRED, "") == DESIRED_STOPPED
}

/// The account a pane's run launched on, written at spawn
/// (`build_persistent_spawn_env`), so a failure that run records counts
/// against that account even after the agent is linked to another
/// ([`run_accounts_of_block`]).
pub const RUN_ACCOUNT_META_KEY: &str = "agent:run_account";

/// The sign-in route an Antigravity pane's run was launched on when the person chose it by hand (`key`, or
/// `cloud:<project>`); absent for the agent's own Google account. A launch on another route drops the last route's
/// limit (`spawn_env::run_account::note_run_route`).
pub const RUN_ROUTE_META_KEY: &str = "agent:run_route";

/// Written by the agent pane's launch when it stops at "needs sign-in", and
/// cleared once the pane registers its controller, or a turn succeeds
/// ([`clear_launch_mark`]). Nothing else may say why such a pane can't work, so
/// a message to it is held for the sign-in by this mark while it has no
/// controller, no process, or only a process older than the mark
/// ([`current_state_at`], [`unavailable_of_block`]).
pub const LAUNCH_BLOCKED_META_KEY: &str = "agent:launch_blocked";

/// When (unix ms) the launch stopped there.
pub const LAUNCH_BLOCKED_AT_META_KEY: &str = "agent:launch_blocked_at_ms";

/// The [`LAUNCH_BLOCKED_META_KEY`] value for a launch waiting on a sign-in.
pub const LAUNCH_BLOCKED_SIGN_IN: &str = "sign_in";

/// The pane's launch stopped at "needs sign-in" and has not registered since.
pub fn launch_blocked_on_sign_in(block: &Block) -> bool {
    crate::backend::obj::meta_get_string(&block.meta, LAUNCH_BLOCKED_META_KEY, "") == LAUNCH_BLOCKED_SIGN_IN
}

/// The pane's mark says more than its controller does: no process has run, or the one that runs was started before the
/// launch stopped at sign-in (`agent.open` can start it before the check). A process started since answers for itself.
fn launch_mark_holds(block: &Block, status: &blockcontroller::BlockControllerRuntimeStatus) -> bool {
    launch_blocked_on_sign_in(block)
        && match status.spawn_ts_ms {
            None => status.shellprocstatus == blockcontroller::STATUS_INIT,
            Some(spawned) => block
                .meta
                .get(LAUNCH_BLOCKED_AT_META_KEY)
                .and_then(|at| at.as_i64())
                .is_some_and(|at| at >= spawned),
        }
}

/// A turn on `block_id` succeeded, so its launch is past any sign-in: drop a mark left behind. Writes only when there is one.
/// BLOCKING.
pub fn clear_launch_mark(block_id: &str, mstore: &Option<std::sync::Arc<Store>>, event_bus: &Option<std::sync::Arc<crate::backend::eventbus::EventBus>>) {
    crate::backend::reactive::start_wait::end(block_id);
    let Some(store) = mstore else { return };
    if !store.get::<Block>(block_id).ok().flatten().is_some_and(|b| launch_blocked_on_sign_in(&b)) {
        return;
    }
    let meta: crate::backend::obj::MetaMapType =
        [LAUNCH_BLOCKED_META_KEY, LAUNCH_BLOCKED_AT_META_KEY].into_iter().map(|k| (k.to_string(), serde_json::Value::Null)).collect();
    if let Err(e) = crate::backend::wcore::object_meta::update_object_meta(store, &format!("block:{block_id}"), &meta) {
        tracing::warn!(block_id = %block_id, error = %e, "failed to clear the sign-in mark after a clean turn");
        return;
    }
    crate::backend::reactive::held_jekt_wake().notify_one();
    if let Some(bus) = event_bus {
        blockcontroller::core::broadcast_block_update(store, bus, block_id);
    }
}

/// An agent's state as the wire reports it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Working,
    /// A turn is running and a question waits for the user.
    Waiting,
    Idle,
    /// The process exited cleanly.
    Stopped,
    /// The process exited with an error.
    Error,
    /// Its last run ended on the plan's usage limit, which hasn't reset.
    Limited,
    /// Its last run ended on refused credentials, or no account to run on.
    #[serde(rename = "signed_out")]
    SignedOut,
}

impl AgentState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Working => "working",
            Self::Waiting => "waiting",
            Self::Idle => "idle",
            Self::Stopped => "stopped",
            Self::Error => "error",
            Self::Limited => "limited",
            Self::SignedOut => "signed_out",
        }
    }
}

/// A state and when it began (unix ms, this machine's clock).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct AgentStatus {
    pub state: AgentState,
    pub since_ms: u64,
}

/// What [`decide`] looks at, as read from the controller and the block.
#[derive(Debug, Clone, Copy, Default)]
pub struct StateInputs<'a> {
    pub controller_type: &'a str,
    /// `BlockControllerRuntimeStatus::turn_active`; an absent field is false.
    pub turn_active: bool,
    /// `shellprocstatus`: `init`, `running` or `done`.
    pub process_status: &'a str,
    pub exit_code: i32,
    pub awaiting_user: bool,
    /// The class and reset (unix ms) of the block's `agent:last_failure`.
    pub failure: Option<(FailureClass, Option<u64>)>,
    /// This machine's clock, unix ms, for the reset.
    pub now_ms: u64,
}

/// The state, or `None` when nothing tracks this agent's turns (a terminal
/// pane: `shell` / `cmd`, or any controller that isn't an agent's) or its
/// process state is unknown. Saying nothing beats a wrong `idle`.
///
/// A turn wins over everything, as in the process broker's `lifecycle_from`:
/// a turn that runs is evidence the agent can work. Then a usage limit that
/// hasn't reset (or whose reset isn't known) is `limited`, and a refused
/// sign-in `signed_out`, whatever the process state: anything started on that
/// account fails the same way. So does an account the provider refused (no
/// license, not eligible): `limited`, with no reset, that an account move ends
/// (it is no sign-out: signing in again changes nothing). Other failure classes
/// are transient and don't change the state (a rate limit with a reset still ahead is the one exception: a provider that stayed
/// busy through every wait). The `subprocess` controller runs one process per turn, so
/// its process exiting cleanly between turns is `idle`, not `stopped`.
pub fn decide(inputs: &StateInputs) -> Option<AgentState> {
    let per_turn_process = match inputs.controller_type {
        blockcontroller::BLOCK_CONTROLLER_SUBPROCESS => true,
        blockcontroller::BLOCK_CONTROLLER_PERSISTENT
        | blockcontroller::BLOCK_CONTROLLER_ACP
        | blockcontroller::BLOCK_CONTROLLER_MSP
        | blockcontroller::BLOCK_CONTROLLER_APP_SERVER => false,
        _ => return None,
    };
    if inputs.turn_active {
        return Some(if inputs.awaiting_user { AgentState::Waiting } else { AgentState::Working });
    }
    match inputs.failure {
        Some((FailureClass::UsageLimit, resets)) if resets.is_none_or(|r| r > inputs.now_ms) => {
            return Some(AgentState::Limited);
        }
        Some((FailureClass::Auth, _)) => return Some(AgentState::SignedOut),
        Some((FailureClass::AccountRefused, _)) => return Some(AgentState::Limited),
        // A busy provider that outlasted every wait (`acp_busy`) is the one rate limit stored with a reset: held until it passes.
        Some((FailureClass::RateLimited, Some(resets))) if resets > inputs.now_ms => return Some(AgentState::Limited),
        _ => {}
    }
    match inputs.process_status {
        blockcontroller::STATUS_RUNNING | blockcontroller::STATUS_INIT => Some(AgentState::Idle),
        blockcontroller::STATUS_DONE if inputs.exit_code != 0 => Some(AgentState::Error),
        blockcontroller::STATUS_DONE if per_turn_process => Some(AgentState::Idle),
        blockcontroller::STATUS_DONE => Some(AgentState::Stopped),
        _ => None,
    }
}

/// The block's state now: its controller's runtime status and the block's
/// `term:awaiting_user` and `agent:last_failure`. `None` without a controller
/// (unless its launch stopped at "needs sign-in": `signed_out`, which also holds
/// for a controller that has run no process, or only one older than the mark),
/// or when the block can't be read.
pub fn current_state(mstore: &Store, block_id: &str) -> Option<AgentState> {
    current_state_at(mstore, block_id, agentmux_common::time::now_ms_u64())
}

/// [`current_state`] as people are shown it. An agent that runs one process per turn has no process between turns,
/// stopped or not, so only the record of its stop tells the two apart. For display only: a message to it is still taken
/// by its controller, which runs a turn, so whatever decides about a message reads [`current_state`].
pub fn shown_state(mstore: &Store, block_id: &str) -> Option<AgentState> {
    let state = current_state(mstore, block_id)?;
    let per_turn = blockcontroller::get_controller(block_id)
        .is_some_and(|c| c.controller_type() == blockcontroller::BLOCK_CONTROLLER_SUBPROCESS);
    let stopped = state == AgentState::Idle
        && per_turn
        && mstore.get::<Block>(block_id).ok().flatten().is_some_and(|block| wanted_stopped(&block));
    Some(if stopped { AgentState::Stopped } else { state })
}

/// Whether the agent in `block_id` is in a turn: working, or waiting on a question. The one definition
/// of "not between turns", for everything that waits for a turn to end before it restarts a pane
/// (an account move, a prepared change).
pub fn in_turn(mstore: &Store, block_id: &str) -> bool {
    matches!(current_state(mstore, block_id), Some(AgentState::Working | AgentState::Waiting))
}

/// [`current_state`] at `now_ms`.
pub fn current_state_at(mstore: &Store, block_id: &str, now_ms: u64) -> Option<AgentState> {
    let Some(controller) = blockcontroller::get_controller(block_id) else {
        let block = mstore.get::<Block>(block_id).ok()??;
        return launch_blocked_on_sign_in(&block).then_some(AgentState::SignedOut);
    };
    let status = controller.get_runtime_status();
    let block = mstore.get::<Block>(block_id).ok()??;
    // The launch can stop at sign-in after `agent.open` made the controller and started the CLI: the pane's mark holds then too.
    if !status.turn_active && launch_mark_holds(&block, &status) {
        return Some(AgentState::SignedOut);
    }
    // An exit that was asked for is a normal end, whatever code the kill left.
    let asked = blockcontroller::asked_exit::exit_was_asked_for(controller.as_ref());
    decide(&StateInputs {
        controller_type: controller.controller_type(),
        turn_active: status.turn_active,
        process_status: &status.shellprocstatus,
        exit_code: if asked { 0 } else { status.shellprocexitcode },
        // The pane's flag, or srv's own record of a request parked for the user: the second holds
        // with no window showing the agent (a headless or parked one).
        awaiting_user: crate::backend::obj::meta_get_bool(&block.meta, META_AWAITING_USER, false) || controller.awaiting_user_reply(),
        failure: failure_of_block(&block).map(|f| (f.code, f.resets_at_ms)),
        now_ms,
    })
}

/// The parts of a block's `agent:last_failure` the states read. Only these
/// fields: the stored failure leaves out empty ones that reading the whole
/// `AgentFailure` back would require.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredFailure {
    pub code: FailureClass,
    pub title: String,
    pub resets_at_ms: Option<u64>,
    /// When it was recorded (unix ms); absent on one stored before this field.
    pub at_ms: Option<u64>,
    /// When it was last hit (unix ms): later than `at_ms` when the same failure came again.
    pub last_at_ms: Option<u64>,
    /// The provider's name for a usage limit's window, such as `seven_day`, when it said.
    pub limit_window: Option<String>,
}

/// The block's stored failure, or `None` when it has none (or one this build
/// can't read).
pub fn failure_of_block(block: &Block) -> Option<StoredFailure> {
    let f = block.meta.get(blockcontroller::core::META_LAST_FAILURE)?;
    let at = |field: &str| f.get(field).and_then(|r| r.as_u64());
    Some(StoredFailure {
        code: serde_json::from_value(f.get("code")?.clone()).ok()?,
        title: f.get("title").and_then(|t| t.as_str()).unwrap_or_default().to_string(),
        resets_at_ms: f.get("resetsAtMs").and_then(|r| r.as_u64()),
        at_ms: at(blockcontroller::core::META_FAILURE_AT_MS),
        last_at_ms: at(blockcontroller::core::META_FAILURE_LAST_AT_MS).or_else(|| at(blockcontroller::core::META_FAILURE_AT_MS)),
        limit_window: f.get("limitWindow").and_then(|w| w.as_str()).map(str::to_string),
    })
}

/// Whether `failure` of `block` is a mark against the account its run was linked to. A container agent signs in on its own
/// (`backend::container::own_login`), never with the host account's login, so its refused sign-in says nothing of that
/// account: it must not put the account's other panes in an episode, block a spawn on it, hold their messages or start a
/// failover. A usage limit is the plan's, whoever hit it, and still counts.
pub fn counts_against_account(block: &Block, failure: &StoredFailure) -> bool {
    !(failure.code == FailureClass::Auth && crate::backend::container::container_of_meta(&block.meta).is_some())
}

/// An agent that is alive but can't work, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unavailable {
    /// `limited` or `signed_out`.
    pub state: AgentState,
    pub code: FailureClass,
    pub title: String,
    /// When its usage limit lifts (unix ms), when the provider said.
    pub resets_at_ms: Option<u64>,
    /// Since when it has been in this state (unix ms).
    pub since_ms: u64,
    /// The account its run launched on. Never put in an answer another host
    /// may receive (MuxAPI, the fleet feed).
    #[serde(skip)]
    pub account_id: Option<String>,
}

impl Unavailable {
    /// "Out of quota until Sun 7:00 PM", "Out of quota", "Route out of credits" or
    /// "Needs sign-in", in the person's time zone. A route out of credits is not a plan's
    /// quota, and its time is only when a message may try the route again (#47477).
    pub fn reason(&self) -> String {
        if self.state == AgentState::Limited && self.title == crate::agents::failure::ROUTE_CREDITS_TITLE {
            return "Route out of credits".to_string();
        }
        if self.state == AgentState::Limited && self.title == crate::agents::failure::PROVIDER_BUSY_TITLE {
            return "Provider busy".to_string();
        }
        match (self.state, self.resets_at_ms.and_then(|ms| crate::backend::person_zone::format(ms as i64, "%a %-I:%M %p"))) {
            _ if self.code == FailureClass::AccountRefused => "Account refused".to_string(),
            (AgentState::SignedOut, _) => "Needs sign-in".to_string(),
            (_, Some(at)) => format!("Out of quota until {at}"),
            (_, None) => "Out of quota".to_string(),
        }
    }
}

/// `Some` when the agent on `block_id` is `limited` or `signed_out` at
/// `now_ms`. With `identity`, a pane from before `agent:run_account` gets its
/// agent's current account link.
pub fn unavailable_of_block(mstore: &Store, identity: Option<&Store>, block_id: &str, now_ms: u64) -> Option<Unavailable> {
    let state = current_state_at(mstore, block_id, now_ms)?;
    if !matches!(state, AgentState::Limited | AgentState::SignedOut) {
        return None;
    }
    let block = mstore.get::<Block>(block_id).ok()??;
    let failure = match failure_of_block(&block) {
        Some(failure) => failure,
        // A pane that stopped at "needs sign-in" has run nothing, so no failure of its own.
        None if state == AgentState::SignedOut && launch_blocked_on_sign_in(&block) => StoredFailure {
            code: FailureClass::Auth,
            title: "Needs sign-in".to_string(),
            resets_at_ms: None,
            at_ms: block.meta.get(LAUNCH_BLOCKED_AT_META_KEY).and_then(|at| at.as_u64()),
            last_at_ms: None,
            limit_window: None,
        },
        None => return None,
    };
    // The failure's own time when it has one: the tracker starts over at every srv start.
    let tracked = TRACKER.record(block_id, Some(state), now_ms).map_or(now_ms, |s| s.since_ms);
    let since_ms = failure.at_ms.map_or(tracked, |at| at.min(now_ms));
    let account_id = match identity {
        _ if !counts_against_account(&block, &failure) => None,
        Some(identity) => run_accounts_of_block(identity, &block).into_iter().next(),
        None => block.meta.get(RUN_ACCOUNT_META_KEY).and_then(|a| a.as_str()).map(str::to_string),
    };
    Some(Unavailable { state, code: failure.code, title: failure.title, resets_at_ms: failure.resets_at_ms, since_ms, account_id })
}

/// Why the agent on `block_id` could not work since `since_ms` (unix ms): a turn of its ended then or later on its sign-in, its
/// account or its quota, and it is in none now. An older failure says nothing of its next turn, a fault that passes (the network,
/// a busy provider) is no reason, and nor is a limit that is over at `now_ms`. It needs no controller. BLOCKING.
pub fn could_not_work_since(mstore: &Store, block_id: &str, since_ms: u64, now_ms: u64) -> Option<String> {
    let failure = failure_of_block(&mstore.get::<Block>(block_id).ok()??).filter(|f| f.last_at_ms.is_some_and(|at| at >= since_ms))?;
    let state = match failure.code {
        FailureClass::Auth => AgentState::SignedOut,
        FailureClass::AccountRefused => AgentState::Limited,
        FailureClass::UsageLimit if failure.resets_at_ms.is_none_or(|at| at > now_ms) => AgentState::Limited,
        _ => return None,
    };
    if in_turn(mstore, block_id) {
        return None;
    }
    let since_ms = failure.at_ms.unwrap_or(now_ms);
    Some(Unavailable { state, code: failure.code, title: failure.title, resets_at_ms: failure.resets_at_ms, since_ms, account_id: None }.reason())
}

/// The block's state now and, while it is `limited` or `signed_out`, why.
pub fn state_and_unavailable(mstore: &Store, block_id: &str) -> (Option<AgentState>, Option<Unavailable>) {
    let state = agent_status_of_block(mstore, block_id).map(|s| s.state);
    (state, unavailable_of_block(mstore, None, block_id, agentmux_common::time::now_ms_u64()))
}

/// The accounts a pane's run counts against: `agent:run_account`, the account
/// it launched on; a pane from before that key falls back to its agent's
/// current links. One rule for the spawn gate's `account_blocks`,
/// [`unavailable_of_block`] and the account episodes.
pub fn run_accounts_of_block(identity: &Store, block: &Block) -> Vec<String> {
    match block.meta.get(RUN_ACCOUNT_META_KEY).and_then(|a| a.as_str()) {
        Some(account) => vec![account.to_string()],
        None => {
            let agent = crate::backend::obj::meta_get_string(&block.meta, "agentId", "");
            identity.agent_identity_list_for_agent(&agent).unwrap_or_default().into_iter().map(|l| l.account_id).collect()
        }
    }
}

/// When each block's current state began. A state seen for the first time
/// (srv start, a new agent) begins when it is seen; a state that changes
/// begins again; `None` forgets the block, so a stopped and restarted agent
/// does not inherit an old start.
#[derive(Default)]
pub struct SinceTracker {
    by_block: parking_lot::Mutex<HashMap<String, AgentStatus>>,
}

/// Whether a change from `from` to `to` can make a held message deliverable: the agent left a state
/// that held messages (out of quota, signed out, not running), or a session that had gone quiet took
/// a turn (a cold session warming). The one place a state change wakes the held-message replay, so a
/// path that forgets its own wake is still covered.
pub fn change_wakes_held(from: AgentState, to: AgentState) -> bool {
    match from {
        AgentState::Limited | AgentState::SignedOut | AgentState::Stopped | AgentState::Error => from != to,
        AgentState::Idle => matches!(to, AgentState::Working | AgentState::Waiting),
        AgentState::Working | AgentState::Waiting => false,
    }
}

impl SinceTracker {
    /// Record `state` for `block_id` as seen at `now_ms`; returns it with the
    /// time it began. A change that can make a held message deliverable wakes the replay
    /// ([`change_wakes_held`]).
    pub fn record(&self, block_id: &str, state: Option<AgentState>, now_ms: u64) -> Option<AgentStatus> {
        let mut by_block = self.by_block.lock();
        let Some(state) = state else {
            by_block.remove(block_id);
            return None;
        };
        match by_block.get(block_id) {
            Some(known) if known.state == state => Some(*known),
            previous => {
                let wake = previous.is_some_and(|known| change_wakes_held(known.state, state));
                let status = AgentStatus { state, since_ms: now_ms };
                by_block.insert(block_id.to_string(), status);
                if wake {
                    crate::backend::reactive::held_jekt_wake().notify_one();
                }
                Some(status)
            }
        }
    }

    /// Drop every block `keep` rejects (no longer listed).
    pub fn retain(&self, keep: impl Fn(&str) -> bool) {
        self.by_block.lock().retain(|block_id, _| keep(block_id));
    }

    #[cfg(test)]
    pub fn len(&self) -> usize {
        self.by_block.lock().len()
    }
}

static TRACKER: LazyLock<SinceTracker> = LazyLock::new(SinceTracker::default);

/// The tracker the live fleet source and the names route share.
pub fn global_tracker() -> &'static SinceTracker {
    &TRACKER
}

/// The agent on `block_id`: its state now and since when.
pub fn agent_status_of_block(mstore: &Store, block_id: &str) -> Option<AgentStatus> {
    TRACKER.record(block_id, current_state(mstore, block_id), agentmux_common::time::now_ms_u64())
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_support {
    use std::any::Any;
    use std::sync::Arc;

    use crate::backend::blockcontroller::{BlockControllerRuntimeStatus, BlockInputUnion, Controller};
    use crate::backend::obj::MetaMapType;

    /// A registered controller that reports a fixed runtime status.
    pub struct StubController {
        pub block_id: String,
        pub controller_type: String,
        pub status: BlockControllerRuntimeStatus,
        /// What started the turn in flight, for a test of something gated on it.
        pub provenance: Option<crate::backend::blockcontroller::health::TurnProvenance>,
        /// Its turn tracker, for a test of something that reads when it last wrote output.
        pub tracker: Option<Arc<crate::backend::blockcontroller::health::TurnActivityTracker>>,
        /// A request parked for the user's answer (`Controller::awaiting_user_reply`).
        pub awaiting_reply: bool,
    }

    impl Controller for StubController {
        fn start(&self, _: MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
            Ok(())
        }
        fn stop(&self, _: bool, _: &str) -> Result<(), String> {
            Ok(())
        }
        fn get_runtime_status(&self) -> BlockControllerRuntimeStatus {
            self.status.clone()
        }
        fn send_input(&self, _: BlockInputUnion, _: Option<u64>) -> Result<(), String> {
            Ok(())
        }
        fn controller_type(&self) -> &str {
            &self.controller_type
        }
        fn block_id(&self) -> &str {
            &self.block_id
        }
        fn turn_provenance(&self) -> Option<crate::backend::blockcontroller::health::TurnProvenance> {
            self.provenance.clone()
        }
        fn turn_tracker(&self) -> Option<Arc<crate::backend::blockcontroller::health::TurnActivityTracker>> {
            self.tracker.clone()
        }
        fn awaiting_user_reply(&self) -> bool {
            self.awaiting_reply
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
    }

    /// Register a stub on `block_id`; remove it with
    /// `blockcontroller::delete_controller`.
    pub fn register_stub(block_id: &str, controller_type: &str, process_status: &str, turn_active: bool) {
        crate::backend::blockcontroller::register_controller(
            block_id,
            Arc::new(StubController {
                block_id: block_id.to_string(),
                controller_type: controller_type.to_string(),
                status: BlockControllerRuntimeStatus {
                    blockid: block_id.to_string(),
                    shellprocstatus: process_status.to_string(),
                    turn_active,
                    ..Default::default()
                },
                provenance: None,
                tracker: None,
                awaiting_reply: false,
            }),
        );
    }

    /// [`register_stub`] on a persistent agent whose process was spawned at `spawn_ts_ms`, between turns or in one.
    pub fn register_spawned(block_id: &str, spawn_ts_ms: i64, turn_active: bool) {
        use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
        crate::backend::blockcontroller::register_controller(
            block_id,
            Arc::new(StubController {
                block_id: block_id.to_string(),
                controller_type: BLOCK_CONTROLLER_PERSISTENT.to_string(),
                status: BlockControllerRuntimeStatus {
                    blockid: block_id.to_string(),
                    shellprocstatus: STATUS_RUNNING.to_string(),
                    spawn_ts_ms: Some(spawn_ts_ms),
                    turn_active,
                    ..Default::default()
                },
                provenance: None,
                tracker: None,
                awaiting_reply: false,
            }),
        );
    }

    /// [`register_stub`] on a running persistent agent in a turn that has a request parked for the user.
    pub fn register_awaiting(block_id: &str) {
        use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
        crate::backend::blockcontroller::register_controller(
            block_id,
            Arc::new(StubController {
                block_id: block_id.to_string(),
                controller_type: BLOCK_CONTROLLER_PERSISTENT.to_string(),
                status: BlockControllerRuntimeStatus {
                    blockid: block_id.to_string(),
                    shellprocstatus: STATUS_RUNNING.to_string(),
                    turn_active: true,
                    ..Default::default()
                },
                provenance: None,
                tracker: None,
                awaiting_reply: true,
            }),
        );
    }

    /// [`register_stub`] on a running persistent agent between turns, whose last
    /// output was `quiet_ms` ago.
    pub fn register_quiet(block_id: &str, quiet_ms: u64) {
        use crate::backend::blockcontroller::health::TurnActivityTracker;
        use crate::backend::blockcontroller::{BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING};
        let then = agentmux_common::time::now_ms_u64().saturating_sub(quiet_ms);
        let tracker = TurnActivityTracker::with_clock(block_id.to_string(), Box::new(move || then));
        tracker.note_output();
        crate::backend::blockcontroller::register_controller(
            block_id,
            Arc::new(StubController {
                block_id: block_id.to_string(),
                controller_type: BLOCK_CONTROLLER_PERSISTENT.to_string(),
                status: BlockControllerRuntimeStatus {
                    blockid: block_id.to_string(),
                    shellprocstatus: STATUS_RUNNING.to_string(),
                    turn_active: false,
                    ..Default::default()
                },
                provenance: None,
                tracker: Some(Arc::new(tracker)),
                awaiting_reply: false,
            }),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::blockcontroller::{
        BLOCK_CONTROLLER_ACP, BLOCK_CONTROLLER_APP_SERVER, BLOCK_CONTROLLER_CMD, BLOCK_CONTROLLER_MSP, BLOCK_CONTROLLER_PERSISTENT,
        BLOCK_CONTROLLER_SHELL, BLOCK_CONTROLLER_SUBPROCESS, STATUS_DONE, STATUS_INIT,
        STATUS_RUNNING,
    };

    fn inputs<'a>(controller_type: &'a str, turn_active: bool, process_status: &'a str) -> StateInputs<'a> {
        StateInputs { controller_type, turn_active, process_status, exit_code: 0, awaiting_user: false, failure: None, now_ms: 1_000 }
    }

    #[test]
    fn one_case_per_state() {
        let p = BLOCK_CONTROLLER_PERSISTENT;
        assert_eq!(decide(&inputs(p, true, STATUS_RUNNING)), Some(AgentState::Working));
        assert_eq!(
            decide(&StateInputs { awaiting_user: true, ..inputs(p, true, STATUS_RUNNING) }),
            Some(AgentState::Waiting)
        );
        assert_eq!(decide(&inputs(p, false, STATUS_RUNNING)), Some(AgentState::Idle));
        assert_eq!(decide(&inputs(p, false, STATUS_INIT)), Some(AgentState::Idle));
        assert_eq!(decide(&inputs(p, false, STATUS_DONE)), Some(AgentState::Stopped));
        assert_eq!(
            decide(&StateInputs { exit_code: 1, ..inputs(p, false, STATUS_DONE) }),
            Some(AgentState::Error)
        );
    }

    #[test]
    fn a_question_outside_a_turn_is_not_waiting() {
        let left_over = StateInputs { awaiting_user: true, ..inputs(BLOCK_CONTROLLER_PERSISTENT, false, STATUS_RUNNING) };
        assert_eq!(decide(&left_over), Some(AgentState::Idle));
    }

    #[test]
    fn absent_turn_active_means_no_turn() {
        // A turn that ended is an absent field: it deserializes to false.
        let status: blockcontroller::BlockControllerRuntimeStatus =
            serde_json::from_value(serde_json::json!({"blockid": "b", "shellprocstatus": "running"})).unwrap();
        assert!(!status.turn_active);
        assert_eq!(
            decide(&inputs(BLOCK_CONTROLLER_PERSISTENT, status.turn_active, &status.shellprocstatus)),
            Some(AgentState::Idle)
        );
    }

    #[test]
    fn terminal_panes_and_unknown_controllers_report_nothing() {
        for t in [BLOCK_CONTROLLER_SHELL, BLOCK_CONTROLLER_CMD, "", "future"] {
            assert_eq!(decide(&inputs(t, false, STATUS_RUNNING)), None, "{t}");
            assert_eq!(decide(&inputs(t, true, STATUS_RUNNING)), None, "{t} mid-turn");
        }
    }

    #[test]
    fn every_agent_controller_reports_a_state() {
        for t in [BLOCK_CONTROLLER_PERSISTENT, BLOCK_CONTROLLER_ACP, BLOCK_CONTROLLER_MSP, BLOCK_CONTROLLER_APP_SERVER, BLOCK_CONTROLLER_SUBPROCESS] {
            assert_eq!(decide(&inputs(t, true, STATUS_RUNNING)), Some(AgentState::Working), "{t}");
        }
    }

    #[test]
    fn an_unknown_process_status_reports_nothing() {
        assert_eq!(decide(&inputs(BLOCK_CONTROLLER_PERSISTENT, false, "")), None);
        assert_eq!(decide(&inputs(BLOCK_CONTROLLER_PERSISTENT, false, "weird")), None);
    }

    #[test]
    fn a_per_turn_process_exiting_cleanly_is_idle() {
        let s = BLOCK_CONTROLLER_SUBPROCESS;
        assert_eq!(decide(&inputs(s, false, STATUS_DONE)), Some(AgentState::Idle));
        assert_eq!(decide(&StateInputs { exit_code: 2, ..inputs(s, false, STATUS_DONE) }), Some(AgentState::Error));
    }

    #[test]
    fn states_serialize_lowercase() {
        for s in [
            AgentState::Working,
            AgentState::Waiting,
            AgentState::Idle,
            AgentState::Stopped,
            AgentState::Error,
            AgentState::Limited,
            AgentState::SignedOut,
        ] {
            assert_eq!(serde_json::to_value(s).unwrap(), serde_json::json!(s.as_str()));
        }
        assert_eq!(
            serde_json::to_value(AgentStatus { state: AgentState::Working, since_ms: 7 }).unwrap(),
            serde_json::json!({"state": "working", "since_ms": 7})
        );
    }

    #[test]
    fn since_is_kept_while_the_state_holds_and_reset_on_a_change() {
        let t = SinceTracker::default();
        let working = Some(AgentState::Working);
        assert_eq!(t.record("b", working, 100).unwrap().since_ms, 100, "first seen");
        assert_eq!(t.record("b", working, 200).unwrap().since_ms, 100, "unchanged");
        assert_eq!(
            t.record("b", Some(AgentState::Idle), 300),
            Some(AgentStatus { state: AgentState::Idle, since_ms: 300 })
        );
        assert_eq!(t.record("b", working, 400).unwrap().since_ms, 400, "back to working starts again");
    }

    #[test]
    fn only_a_change_that_can_free_a_held_message_wakes_the_replay() {
        use AgentState::*;
        for from in [Limited, SignedOut, Stopped, Error] {
            for to in [Working, Waiting, Idle, Stopped, Error, Limited, SignedOut] {
                assert_eq!(change_wakes_held(from, to), from != to, "{from:?} -> {to:?}");
            }
        }
        assert!(change_wakes_held(Idle, Working) && change_wakes_held(Idle, Waiting), "a quiet session taking a turn");
        for to in [Idle, Stopped, Error, Limited, SignedOut] {
            assert!(!change_wakes_held(Idle, to), "Idle -> {to:?}");
        }
        for from in [Working, Waiting] {
            for to in [Working, Waiting, Idle, Stopped, Error, Limited, SignedOut] {
                assert!(!change_wakes_held(from, to), "{from:?} -> {to:?}: a running agent was already taking messages");
            }
        }
    }

    #[test]
    fn no_state_forgets_the_block() {
        let t = SinceTracker::default();
        t.record("b", Some(AgentState::Idle), 100);
        assert_eq!(t.record("b", None, 200), None);
        assert_eq!(t.len(), 0);
        assert_eq!(t.record("b", Some(AgentState::Idle), 300).unwrap().since_ms, 300, "not the old start");
    }

    #[test]
    fn retain_drops_unlisted_blocks() {
        let t = SinceTracker::default();
        t.record("a", Some(AgentState::Idle), 1);
        t.record("b", Some(AgentState::Idle), 1);
        t.retain(|b| b == "a");
        assert_eq!(t.len(), 1);
        assert_eq!(t.record("a", Some(AgentState::Idle), 5).unwrap().since_ms, 1);
    }

    /// The full table: turn active × process state × failure class × reset
    /// (spec §3.2, §10).
    #[test]
    fn a_limit_or_a_refused_sign_in_wins_over_the_process_but_not_over_a_turn() {
        let now = 1_000;
        let resets = [None, Some(now - 1), Some(now), Some(now + 1)];
        let classes = [FailureClass::UsageLimit, FailureClass::Auth, FailureClass::AccountRefused, FailureClass::RateLimited, FailureClass::Network];
        for controller in [BLOCK_CONTROLLER_PERSISTENT, BLOCK_CONTROLLER_SUBPROCESS] {
            for process in [STATUS_RUNNING, STATUS_INIT, STATUS_DONE] {
                for exit_code in [0, 1] {
                    let base = StateInputs { exit_code, now_ms: now, ..inputs(controller, false, process) };
                    let plain = decide(&base);
                    for class in classes {
                        for reset in resets {
                            let failed = StateInputs { failure: Some((class, reset)), ..base };
                            let mid_turn = StateInputs { turn_active: true, ..failed };
                            assert_eq!(decide(&mid_turn), Some(AgentState::Working), "a running turn wins: {class:?} {reset:?}");
                            let expected = match (class, reset) {
                                (FailureClass::UsageLimit, None) => Some(AgentState::Limited),
                                (FailureClass::UsageLimit, Some(r)) if r > now => Some(AgentState::Limited),
                                (FailureClass::Auth, _) => Some(AgentState::SignedOut),
                                (FailureClass::AccountRefused, _) => Some(AgentState::Limited),
                                (FailureClass::RateLimited, Some(r)) if r > now => Some(AgentState::Limited),
                                _ => plain,
                            };
                            assert_eq!(decide(&failed), expected, "{controller} {process} exit {exit_code} {class:?} {reset:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_terminal_pane_with_a_failure_still_reports_nothing() {
        let failed = StateInputs { failure: Some((FailureClass::UsageLimit, None)), ..inputs(BLOCK_CONTROLLER_SHELL, false, STATUS_RUNNING) };
        assert_eq!(decide(&failed), None);
    }

    #[test]
    fn signed_out_round_trips_with_its_underscore() {
        assert_eq!(serde_json::to_value(AgentState::SignedOut).unwrap(), serde_json::json!("signed_out"));
        assert_eq!(serde_json::from_value::<AgentState>(serde_json::json!("signed_out")).unwrap(), AgentState::SignedOut);
        assert_eq!(serde_json::from_value::<AgentState>(serde_json::json!("limited")).unwrap(), AgentState::Limited);
    }

    #[test]
    fn the_reason_reads_for_people() {
        let u = |state, resets_at_ms| Unavailable {
            state,
            code: FailureClass::UsageLimit,
            title: String::new(),
            resets_at_ms,
            since_ms: 0,
            account_id: None,
        };
        assert_eq!(u(AgentState::Limited, None).reason(), "Out of quota");
        let mut refused = u(AgentState::Limited, None);
        refused.code = FailureClass::AccountRefused;
        assert_eq!(refused.reason(), "Account refused");
        assert!(u(AgentState::Limited, Some(1_792_886_400_000)).reason().starts_with("Out of quota until "));
        assert_eq!(u(AgentState::SignedOut, None).reason(), "Needs sign-in");
        let mut credits = u(AgentState::Limited, Some(1_792_886_400_000));
        credits.title = crate::agents::failure::ROUTE_CREDITS_TITLE.to_string();
        assert_eq!(credits.reason(), "Route out of credits", "a route's balance is not a plan's quota");
    }

    fn store() -> Store {
        Store::open_in_memory().expect("in-memory store")
    }

    fn failure_meta(code: &str, resets_at_ms: Option<u64>) -> serde_json::Value {
        let mut f = serde_json::json!({"code": code, "title": "Usage limit reached", "detail": "", "retryable": false});
        if let Some(r) = resets_at_ms {
            f["resetsAtMs"] = serde_json::json!(r);
        }
        f
    }

    #[test]
    fn the_state_begins_when_the_failure_was_recorded_not_when_srv_first_saw_it() {
        let store = store();
        let now = agentmux_common::time::now_ms_u64();
        let mut failure = failure_meta("usage_limit", Some(now + 60_000));
        failure["atMs"] = serde_json::json!(now - 3_600_000);
        let stored = insert_block(&store, &[(blockcontroller::core::META_LAST_FAILURE, failure)]);
        test_support::register_stub(&stored, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        let u = unavailable_of_block(&store, None, &stored, now).expect("limited");
        assert_eq!(u.since_ms, now - 3_600_000, "a restart does not move it");
        let old = insert_block(&store, &[(blockcontroller::core::META_LAST_FAILURE, failure_meta("usage_limit", Some(now + 60_000)))]);
        test_support::register_stub(&old, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        assert_eq!(unavailable_of_block(&store, None, &old, now).expect("limited").since_ms, now, "one stored before the field: first seen");
    }

    #[test]
    fn a_stored_failure_carries_the_time_it_was_first_recorded_and_clearing_removes_it() {
        let store = std::sync::Arc::new(store());
        let limit = crate::agents::failure::classify(Some(1), None, "You've hit your weekly limit", None);
        assert_eq!(limit.code, FailureClass::UsageLimit);
        let persist = |id: &str, f: Option<&crate::agents::failure::AgentFailure>| {
            blockcontroller::core::persist_last_failure(id, f, &Some(store.clone()), &None);
        };
        let stored = |id: &str| failure_of_block(&store.get::<Block>(id).unwrap().unwrap());

        let fresh = insert_block(&store, &[]);
        persist(&fresh, Some(&limit));
        assert!(stored(&fresh).expect("stored").at_ms.is_some_and(|at| at > 0), "stamped when first recorded");

        let mut earlier = failure_meta("usage_limit", None);
        earlier["atMs"] = serde_json::json!(1_234);
        let hit_again = insert_block(&store, &[(blockcontroller::core::META_LAST_FAILURE, earlier)]);
        persist(&hit_again, Some(&limit));
        assert_eq!(stored(&hit_again).unwrap().at_ms, Some(1_234), "the same failure hit again keeps the first time");
        assert!(stored(&hit_again).unwrap().last_at_ms.is_some_and(|at| at > 1_234), "and says when it came again");
        let transient = crate::agents::failure::classify(Some(1), None, "HTTP 429 rate_limit", None);
        persist(&hit_again, Some(&transient));
        assert_ne!(stored(&hit_again).unwrap().at_ms, Some(1_234), "another kind of failure starts over");

        persist(&hit_again, None);
        assert!(stored(&hit_again).is_none(), "a clean turn clears it");
    }

    #[test]
    fn unavailable_of_block_reads_the_stored_failure_and_the_run_account() {
        let store = store();
        let now = agentmux_common::time::now_ms_u64();
        let limited = insert_block(
            &store,
            &[
                (blockcontroller::core::META_LAST_FAILURE, failure_meta("usage_limit", Some(now + 60_000))),
                (RUN_ACCOUNT_META_KEY, serde_json::json!("acct-1")),
            ],
        );
        test_support::register_stub(&limited, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        let u = unavailable_of_block(&store, None, &limited, now).expect("limited");
        assert_eq!((u.state, u.code, u.resets_at_ms), (AgentState::Limited, FailureClass::UsageLimit, Some(now + 60_000)));
        assert_eq!(u.title, "Usage limit reached");
        assert_eq!(u.account_id.as_deref(), Some("acct-1"));
        let wire = serde_json::to_value(&u).unwrap();
        assert!(wire.get("account_id").is_none(), "the account never goes on the wire");
        assert_eq!(wire["state"], serde_json::json!("limited"));
        assert_eq!(unavailable_of_block(&store, None, &limited, now + 60_001), None, "the reset passed");

        // A pane from before `agent:run_account` gets its agent's link from the
        // identity store, when one is given; without it, no account.
        let identity = Store::open_in_memory().expect("in-memory identity store");
        let signed_out = insert_block(
            &store,
            &[(blockcontroller::core::META_LAST_FAILURE, failure_meta("auth", None)), ("agentId", serde_json::json!("agent-x"))],
        );
        test_support::register_stub(&signed_out, BLOCK_CONTROLLER_PERSISTENT, STATUS_DONE, false);
        let u = unavailable_of_block(&store, Some(&identity), &signed_out, now).expect("signed out");
        assert_eq!(u.state, AgentState::SignedOut);
        assert_eq!(u.account_id, None, "no link for agent-x");
        assert_eq!(unavailable_of_block(&store, None, &signed_out, now).unwrap().account_id, None);

        let transient = insert_block(&store, &[(blockcontroller::core::META_LAST_FAILURE, failure_meta("rate_limited", None))]);
        test_support::register_stub(&transient, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        assert_eq!(unavailable_of_block(&store, None, &transient, now), None, "a transient failure leaves it idle");
        assert_eq!(current_state_at(&store, &transient, now), Some(AgentState::Idle));

        for b in [&limited, &signed_out, &transient] {
            blockcontroller::delete_controller(b);
        }
    }

    #[test]
    fn a_container_agents_refused_sign_in_is_no_mark_against_the_hosts_account() {
        let store = store();
        let now = agentmux_common::time::now_ms_u64();
        let auth = || failure_meta("auth", None);
        let run = |extra: &[(&str, serde_json::Value)]| {
            let mut meta = vec![(blockcontroller::core::META_LAST_FAILURE, auth()), (RUN_ACCOUNT_META_KEY, serde_json::json!("acct-1"))];
            meta.extend(extra.iter().cloned());
            let id = insert_block(&store, &meta);
            test_support::register_stub(&id, BLOCK_CONTROLLER_PERSISTENT, STATUS_DONE, false);
            id
        };
        let host = run(&[]);
        let container = run(&[("agentMode", serde_json::json!("container")), ("agentId", serde_json::json!("agent-c"))]);
        let block = |id: &str| store.get::<Block>(id).unwrap().unwrap();
        for (id, counts) in [(&host, true), (&container, false)] {
            let b = block(id);
            assert_eq!(counts_against_account(&b, &failure_of_block(&b).unwrap()), counts, "{id}");
        }
        // The pane's own state is still signed out (its messages wait for its own sign-in), but no account is named for it.
        let own = unavailable_of_block(&store, None, &container, now).expect("the container pane is signed out");
        assert_eq!((own.state, own.account_id), (AgentState::SignedOut, None));
        assert_eq!(unavailable_of_block(&store, None, &host, now).and_then(|u| u.account_id).as_deref(), Some("acct-1"));
        // A usage limit is the plan's, whoever hit it: a container agent's still counts.
        let limit = insert_block(
            &store,
            &[
                (blockcontroller::core::META_LAST_FAILURE, failure_meta("usage_limit", Some(now + 60_000))),
                ("agentMode", serde_json::json!("container")),
                ("agentId", serde_json::json!("agent-c")),
            ],
        );
        let b = block(&limit);
        assert!(counts_against_account(&b, &failure_of_block(&b).unwrap()));
        for id in [&host, &container, &limit] {
            blockcontroller::delete_controller(id);
        }
    }

    fn insert_block(store: &Store, meta: &[(&str, serde_json::Value)]) -> String {
        let mut block = crate::backend::obj::Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        for (k, v) in meta {
            block.meta.insert(k.to_string(), v.clone());
        }
        store.insert(&mut block).expect("insert block");
        block.oid
    }

    #[test]
    fn a_pane_stopped_at_sign_in_is_signed_out_though_it_has_no_controller() {
        let store = store();
        let at = 5_000_u64;
        let blocked = insert_block(
            &store,
            &[
                (LAUNCH_BLOCKED_META_KEY, serde_json::json!(LAUNCH_BLOCKED_SIGN_IN)),
                (LAUNCH_BLOCKED_AT_META_KEY, serde_json::json!(at)),
            ],
        );
        assert_eq!(current_state_at(&store, &blocked, 9_000), Some(AgentState::SignedOut));
        let unavailable = unavailable_of_block(&store, None, &blocked, 9_000).expect("unavailable");
        assert_eq!(unavailable.state, AgentState::SignedOut);
        assert_eq!(unavailable.code, FailureClass::Auth);
        assert_eq!(unavailable.since_ms, at);
        assert_eq!(unavailable.reason(), "Needs sign-in");
    }

    #[test]
    fn a_pane_with_no_controller_and_no_blocked_launch_has_no_state() {
        let store = store();
        let plain = insert_block(&store, &[]);
        assert_eq!(current_state_at(&store, &plain, 9_000), None);
        assert!(unavailable_of_block(&store, None, &plain, 9_000).is_none());
        let other = insert_block(&store, &[(LAUNCH_BLOCKED_META_KEY, serde_json::json!("something_else"))]);
        assert_eq!(current_state_at(&store, &other, 9_000), None);
    }

    /// `agent.open` can make the controller before the pane's launch stops at sign-in: no process has run, so the
    /// pane's word still holds. Without this the agent read as idle until the app restarted.
    #[test]
    fn a_pane_stopped_at_sign_in_is_signed_out_while_its_controller_has_run_nothing() {
        let store = store();
        let at = 5_000_u64;
        let blocked = insert_block(
            &store,
            &[
                (LAUNCH_BLOCKED_META_KEY, serde_json::json!(LAUNCH_BLOCKED_SIGN_IN)),
                (LAUNCH_BLOCKED_AT_META_KEY, serde_json::json!(at)),
            ],
        );
        test_support::register_stub(&blocked, BLOCK_CONTROLLER_PERSISTENT, STATUS_INIT, false);
        assert_eq!(current_state_at(&store, &blocked, 9_000), Some(AgentState::SignedOut));
        let unavailable = unavailable_of_block(&store, None, &blocked, 9_000).expect("unavailable");
        assert_eq!((unavailable.code, unavailable.since_ms), (FailureClass::Auth, at));

        let unblocked = insert_block(&store, &[]);
        test_support::register_stub(&unblocked, BLOCK_CONTROLLER_PERSISTENT, STATUS_INIT, false);
        assert_eq!(current_state_at(&store, &unblocked, 9_000), Some(AgentState::Idle));
    }

    /// `agent.open` can start the CLI before the pane's sign-in check: a process older than the mark says nothing against it,
    /// and one started after it does. Without this the agent read as idle and a message started a turn bound to be refused.
    #[test]
    fn a_launch_mark_newer_than_the_running_process_is_signed_out_and_an_older_one_is_not() {
        let store = store();
        let at = 5_000_u64;
        let marked = || {
            insert_block(
                &store,
                &[
                    (LAUNCH_BLOCKED_META_KEY, serde_json::json!(LAUNCH_BLOCKED_SIGN_IN)),
                    (LAUNCH_BLOCKED_AT_META_KEY, serde_json::json!(at)),
                ],
            )
        };
        let older_process = marked();
        test_support::register_spawned(&older_process, 4_000, false);
        assert_eq!(current_state_at(&store, &older_process, 9_000), Some(AgentState::SignedOut));
        let unavailable = unavailable_of_block(&store, None, &older_process, 9_000).expect("unavailable");
        assert_eq!((unavailable.code, unavailable.since_ms), (FailureClass::Auth, at));

        let newer_process = marked();
        test_support::register_spawned(&newer_process, 6_000, false);
        assert_eq!(current_state_at(&store, &newer_process, 9_000), Some(AgentState::Idle));

        let in_a_turn = marked();
        test_support::register_spawned(&in_a_turn, 4_000, true);
        assert_eq!(current_state_at(&store, &in_a_turn, 9_000), Some(AgentState::Working));

        for b in [&older_process, &newer_process, &in_a_turn] {
            blockcontroller::delete_controller(b);
        }
    }

    /// A turn that succeeds is proof of a sign-in: a mark left behind must not make the agent read signed out after it.
    #[test]
    fn a_clean_turn_drops_the_launch_mark() {
        let store = std::sync::Arc::new(store());
        let blocked = insert_block(
            &store,
            &[
                (LAUNCH_BLOCKED_META_KEY, serde_json::json!(LAUNCH_BLOCKED_SIGN_IN)),
                (LAUNCH_BLOCKED_AT_META_KEY, serde_json::json!(5_000_u64)),
            ],
        );
        crate::backend::limit_evidence::clean_turn(&blocked, &Some(store.clone()), &None);
        let block = store.must_get::<crate::backend::obj::Block>(&blocked).expect("block");
        assert!(!launch_blocked_on_sign_in(&block));
        assert!(block.meta.get(LAUNCH_BLOCKED_AT_META_KEY).is_none());
    }

    #[test]
    fn the_blocked_launch_flag_does_not_outlive_a_controller() {
        let store = store();
        let blocked = insert_block(&store, &[(LAUNCH_BLOCKED_META_KEY, serde_json::json!(LAUNCH_BLOCKED_SIGN_IN))]);
        test_support::register_stub(&blocked, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        assert_eq!(current_state_at(&store, &blocked, 9_000), Some(AgentState::Idle));
        assert!(unavailable_of_block(&store, None, &blocked, 9_000).is_none());
    }

    #[test]
    fn current_state_reads_the_controller_and_the_block() {
        let store = store();
        let asking = insert_block(&store, &[(META_AWAITING_USER, serde_json::json!(true))]);
        test_support::register_stub(&asking, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, true);
        assert_eq!(current_state(&store, &asking), Some(AgentState::Waiting));

        let quiet = insert_block(&store, &[]);
        test_support::register_stub(&quiet, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, false);
        assert_eq!(current_state(&store, &quiet), Some(AgentState::Idle));

        let terminal = insert_block(&store, &[]);
        test_support::register_stub(&terminal, BLOCK_CONTROLLER_SHELL, STATUS_RUNNING, false);
        assert_eq!(current_state(&store, &terminal), None);

        let no_controller = insert_block(&store, &[]);
        assert_eq!(current_state(&store, &no_controller), None);

        let unreadable = format!("missing-{}", uuid::Uuid::new_v4());
        test_support::register_stub(&unreadable, BLOCK_CONTROLLER_PERSISTENT, STATUS_RUNNING, true);
        assert_eq!(current_state(&store, &unreadable), None, "the block can't be read");

        for b in [&asking, &quiet, &terminal, &unreadable] {
            blockcontroller::delete_controller(b);
        }
    }

    /// A request parked for the user is srv's own record: the agent reads `waiting` with no pane having
    /// written its flag (a headless or parked agent), and not outside a turn.
    #[test]
    fn a_request_parked_for_the_user_is_waiting_with_no_pane_flag() {
        let store = store();
        let parked = insert_block(&store, &[]);
        test_support::register_awaiting(&parked);
        assert_eq!(current_state(&store, &parked), Some(AgentState::Waiting));
        blockcontroller::delete_controller(&parked);
    }

    /// The rows `frontend/app/store/pane-tab-progress.test.ts` reads too: the pill's rule in the
    /// frontend follows `decide()` only as long as both pass on the same table.
    #[test]
    fn decide_matches_the_shared_fixture() {
        let fixture: serde_json::Value =
            serde_json::from_str(include_str!("../../../../test/fixtures/agent-state-decide.json")).unwrap();
        let rows = fixture["rows"].as_array().unwrap();
        assert!(rows.len() >= 20, "the fixture lost rows");
        for row in rows {
            let name = row["name"].as_str().unwrap();
            let failure = row["failure"].as_object().map(|f| {
                let code: FailureClass = serde_json::from_value(f["code"].clone()).unwrap();
                (code, f["resets_at_ms"].as_u64())
            });
            let got = decide(&StateInputs {
                controller_type: row["controller_type"].as_str().unwrap(),
                turn_active: row["turn_active"].as_bool().unwrap(),
                process_status: row["process_status"].as_str().unwrap(),
                exit_code: row["exit_code"].as_i64().unwrap() as i32,
                awaiting_user: row["awaiting_user"].as_bool().unwrap(),
                failure,
                now_ms: row["now_ms"].as_u64().unwrap(),
            });
            let expected = row["expected"].as_str().unwrap();
            assert_eq!(got.map_or("none", AgentState::as_str), expected, "{name}");
        }
    }
}
