// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Remote operations: an agent does on another proven machine what it can do on its own
//! (`docs/specs/SPEC_AGENTS_OPERATE_OTHER_MACHINES_2026_10_30.md`).
//!
//! The transport (this module's `receive` and `send`) owns the signature, the audience,
//! the clock window, the nonce, the machine's proof, the off switch and both audit rows.
//! An operation is a handler that gets a [`RemoteCaller`] and its `params` and never sees
//! the envelope: it runs the same code a local call runs, with [`RemoteCaller::actor`] as
//! the actor, and anything that is sensitive locally files the same sensitive request.
//!
//! To add an operation: write `async fn` in a file of its own, and add one arm to [`lookup`].

pub(crate) mod agent_ops;
pub(crate) mod app_ops;
pub(crate) mod audit_ops;
mod disk_ops;
mod drone_ops;
pub(crate) mod fleet_sync;
mod google_ops;
pub(crate) mod identity_ops;
mod live_facts_ops;
pub(crate) mod memory;
pub(crate) mod move_audit;
pub(crate) mod move_consent;
mod move_capacity;
mod move_harness;
mod move_key_request;
mod move_ops;
mod moved_ops;
pub(crate) mod op;
pub(crate) mod peer_agents;
pub(crate) mod peer_tasks;
mod disk_cleanup_op;
pub(crate) mod log_ops;
pub(crate) mod receive;
mod reclaim_op;
mod upgrade_op;
mod upgrade_watch;
pub(crate) mod send;
pub(crate) mod signin_ops;
pub(crate) mod sync_loop;
mod sync_rejoin;
mod sync_rewind;
pub(crate) mod vault_share;

/// An op that is read, from both sides, with no audit row: a read of the Audit, which asks again every few seconds while it
/// is shown; the tasks of a machine's agents (`tasks.by_agent`), which the Atlas map asks for as often while it is open; and
/// the question of what Vaults a machine offers (`sync.offers`), which a machine asks of each of the person's
/// others every few minutes and which changes nothing. The joins, membership changes and record pushes it leads to are audited.
pub(super) fn leaves_no_audit_row(op: &str) -> bool {
    op == crate::backend::audit_query::peers::QUERY_OP || op == peer_tasks::OP || op == "sync.offers"
}

/// [`leaves_no_audit_row`] on the machine that asks. The tasks of a machine's agents are left out only when the map asks: an agent
/// that reads them itself leaves its row, as with any other read of a board (`tasks.list`).
fn sent_with_no_audit_row(op: &str, by_agent: bool) -> bool {
    leaves_no_audit_row(op) && !(by_agent && op == peer_tasks::OP)
}
mod sync_ops;
pub(crate) mod tasks;
mod zoom_ops;

use futures_util::future::BoxFuture;
use serde_json::Value;

use super::AppState;

/// How the requesting machine was proven.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verification {
    /// A LAN peer whose agent key this machine pinned, signing a request meant for it.
    Lan,
    /// An approved install of the same account, over the relay.
    #[allow(dead_code)] // the relay kind follows the LAN transport
    Wan,
}

impl Verification {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Verification::Lan => "lan-verified",
            Verification::Wan => "wan-verified",
        }
    }
}

/// Who asks, as the receiving machine proved it.
///
/// The identity is the **slug**: the key this machine pinned for that name signed the request.
/// `agent_uid` and `reason` are signed too, but nothing ties the uid to the key, so a handler
/// uses them to describe the caller and never to authorize it. `instance_id` is the install
/// whose certificate vouches for the agent's key; it is empty when no valid certificate is held.
/// `install_trusted` says this machine also trusts that install (pinned here, or live in the
/// account's directory, and not revoked): it is looked into only for an operation that changes
/// state, so it is `false` for a read, and always `true` inside a write's handler.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteCaller {
    pub agent_uid: String,
    pub slug: String,
    /// The requesting machine's name.
    pub machine: String,
    /// The requesting install's id, from the agent's certificate; empty when none was shown.
    pub instance_id: String,
    pub install_trusted: bool,
    pub verification: Verification,
    /// The requester's own words, to show as theirs. Never acted on, never given to an agent.
    pub reason: String,
}

impl RemoteCaller {
    /// `slug@machine`: the actor for audit rows, cards and history. Never the operator.
    pub(crate) fn actor(&self) -> String {
        format!("{}@{}", self.slug, self.machine)
    }
}

/// An operation that did not run, and why. `code` is snake_case and goes to the requester as
/// `refused_reason`; `message` is for the requester's agent to read. A plain failure uses `failed`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RemoteRefusal {
    pub code: &'static str,
    pub message: String,
}

impl RemoteRefusal {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self { code, message: message.into() }
    }

    pub(crate) fn failed(message: impl Into<String>) -> Self {
        Self::new("failed", message)
    }
}

/// `Ok` is the operation's `result` (status `done`).
pub(crate) type RemoteResult = Result<Value, RemoteRefusal>;

pub(crate) type OpFn = for<'a> fn(&'a AppState, &'a RemoteCaller, Value) -> BoxFuture<'a, RemoteResult>;

/// One operation: its handler, and whether it changes anything on this machine.
#[derive(Clone, Copy)]
pub(crate) struct Op {
    pub run: OpFn,
    /// A state-changing operation needs a caller backed by a certificate from the install that
    /// hosts the agent, an install this machine trusts (`needs_certificate`, `install_not_trusted`
    /// otherwise). A read can go on the first-seen pin alone:
    /// that pin comes from unauthenticated discovery, which is enough to read a version and too
    /// thin to stop an agent or move an account.
    pub changes_state: bool,
    /// A read of personal data (an account's email) takes the same proof as a write: a certificate
    /// from an install this machine has approved. A first-seen pin proves only that the peer stayed
    /// the same, not that anyone approved it. Always `true` for a write.
    pub needs_approved_install: bool,
    /// The most bytes of params this operation takes. The default is the transport's
    /// `MAX_PARAMS_BYTES`; one that carries text raises it with [`Op::with_max_params`]. The sender
    /// and the receiver both read it from here, the receiver before it verifies anything, so the
    /// unsigned op name only bounds the work.
    pub max_params: usize,
    /// Running it a second time changes nothing, so no answer is kept for a repeat: it takes no room in the receiver's
    /// table of answers. A move's chunk is one, stored by its index.
    pub safe_to_repeat: bool,
}

impl Op {
    pub(crate) const fn read(run: OpFn) -> Self {
        Self { run, changes_state: false, needs_approved_install: false, max_params: crate::server::remote_ops::op::MAX_PARAMS_BYTES, safe_to_repeat: false }
    }

    /// A read that returns personal data: refused (`needs_certificate`, `install_not_trusted`) to
    /// a peer that is only first-seen, as a write is.
    pub(crate) const fn read_personal(run: OpFn) -> Self {
        Self { run, changes_state: false, needs_approved_install: true, max_params: crate::server::remote_ops::op::MAX_PARAMS_BYTES, safe_to_repeat: false }
    }

    pub(crate) const fn write(run: OpFn) -> Self {
        Self { run, changes_state: true, needs_approved_install: true, max_params: crate::server::remote_ops::op::MAX_PARAMS_BYTES, safe_to_repeat: false }
    }

    pub(crate) const fn with_max_params(mut self, max_params: usize) -> Self {
        self.max_params = max_params;
        self
    }

    pub(crate) const fn safe_to_repeat(mut self) -> Self {
        self.safe_to_repeat = true;
        self
    }
}

/// The params limit of `op`: its own, or the default for one this build does not know.
pub(crate) fn max_params_of(op: &str) -> usize {
    lookup(op).map_or(crate::server::remote_ops::op::MAX_PARAMS_BYTES, |o| o.max_params)
}

/// The operation `op`, if this build has one. One arm per operation: say whether it reads or writes.
pub(crate) fn lookup(op: &str) -> Option<Op> {
    Some(match op {
        "app.version" => Op::read(|state, caller, params| Box::pin(app_ops::version(state, caller, params))),
        "app.activity" => Op::read(|state, caller, params| Box::pin(app_ops::activity(state, caller, params))),
        "app.health" => Op::read(|state, caller, params| Box::pin(app_ops::health(state, caller, params))),
        // Filing a task changes the board, so it needs a certified caller from an approved install.
        // So does reading it: a task's text and result are the workspace's own, and a first-seen pin is thin.
        "tasks.enqueue" => Op::write(|state, caller, params| Box::pin(tasks::enqueue(state, caller, params))),
        "tasks.list" => Op::read_personal(|state, caller, params| Box::pin(tasks::list(state, caller, params))),
        // The same trust for the few words of each task the Atlas map shows (`peer_tasks::OP`).
        "tasks.by_agent" => Op::read_personal(|state, caller, params| Box::pin(peer_tasks::by_agent(state, caller, params))),
        // The signed-in accounts here with quota, and moving an agent to one. The listing has account
        // emails and a switch changes state: both need a certificate from an approved install.
        "identity.accounts" => Op::read_personal(|state, caller, params| Box::pin(identity_ops::accounts(state, caller, params))),
        "identity.switch" => Op::write(|state, caller, params| Box::pin(identity_ops::switch(state, caller, params))),
        "identity.signin.start" => Op::write(|state, caller, params| Box::pin(signin_ops::start(state, caller, params))),
        "identity.signin.notice" => Op::write(|state, caller, params| Box::pin(signin_ops::notice(state, caller, params))),
        "identity.signin.finish" => Op::write(|state, caller, params| Box::pin(signin_ops::finish(state, caller, params))),
        // The Google accounts connected here and who holds what (emails: personal data), and turning a
        // service on or off for an agent here. `connect` has no remote form: the sign-in is the person's.
        "google.status" => Op::read_personal(|state, caller, params| Box::pin(google_ops::status(state, caller, params))),
        "google.grant" => Op::write(|state, caller, params| Box::pin(google_ops::grant(state, caller, params))),
        // Which agents run on what, and in what state, with no message text, prompt or account email: a read for an
        // approved install, like the account listing.
        "agents.status" => Op::read_personal(|state, caller, params| Box::pin(live_facts_ops::status(state, caller, params))),
        "agents.start" => Op::write(|state, caller, params| Box::pin(agent_ops::start(state, caller, params))),
        "agents.open" => Op::write(|state, caller, params| Box::pin(agent_ops::open(state, caller, params))),
        "agents.stop" => Op::write(|state, caller, params| Box::pin(agent_ops::stop(state, caller, params))),
        "agents.set_seat" => Op::write(|state, caller, params| Box::pin(agent_ops::set_seat(state, caller, params))),
        "agents.rename" => Op::write(|state, caller, params| Box::pin(agent_ops::rename(state, caller, params))),
        "agents.update" => Op::write(|state, caller, params| Box::pin(agent_ops::update(state, caller, params))),
        // A write too: an environment holds the operator's own lines, and a read can go on a first-seen pin.
        "agents.env_get" => Op::write(|state, caller, params| Box::pin(agent_ops::env_get(state, caller, params))),
        "agents.env_set" => Op::write(|state, caller, params| Box::pin(agent_ops::env_set(state, caller, params))),
        // A Global Memory entry is up to 1 MiB of text (the cap `globalmemory.write` has), so this one
        // takes 1.2 MB of params; every other operation keeps the default.
        "memory.global.put" => Op::write(|state, caller, params| Box::pin(memory::put(state, caller, params))).with_max_params(memory::MAX_PUT_PARAMS),
        "memory.global.remove" => Op::write(|state, caller, params| Box::pin(memory::remove(state, caller, params))),
        // The listing is the ids and content hashes of the person's private instructions: a peer
        // known only by its first-seen pin does not see it.
        "memory.global.list" => Op::read_personal(|state, caller, params| Box::pin(memory::list(state, caller, params))),
        // A collection's membership and records, between a person's own machines: write ops (a certificate from an
        // approved install), answered only by the install that holds the computer's sync lock and only to a member of the
        // collection named. A push and a membership offer carry a batch, so they take more params than the default.
        "agent.move.preflight" => Op::write(|state, caller, params| Box::pin(move_ops::preflight(state, caller, params))),
        "agent.move.offer" => Op::write(|state, caller, params| Box::pin(move_ops::offer(state, caller, params))),
        "agent.move.chunk" => Op::write(|state, caller, params| Box::pin(move_ops::chunk(state, caller, params))).with_max_params(move_ops::MAX_CHUNK_PARAMS).safe_to_repeat(),
        "agent.moved" => Op::write(|state, caller, params| Box::pin(moved_ops::moved(state, caller, params))),
        "agent.move.commit" => Op::write(|state, caller, params| Box::pin(move_ops::commit(state, caller, params))),
        "agent.move.status" => Op::write(|state, caller, params| Box::pin(move_ops::status(state, caller, params))),
        "agent.move.abort" => Op::write(|state, caller, params| Box::pin(move_ops::abort(state, caller, params))),
        "sync.hello" => Op::write(|state, caller, params| Box::pin(sync_ops::hello(state, caller, params))),
        "sync.offers" => Op::write(|state, caller, params| Box::pin(sync_ops::offers(state, caller, params))),
        "sync.pull" => Op::write(|state, caller, params| Box::pin(sync_ops::pull(state, caller, params))),
        "sync.push" => Op::write(|state, caller, params| Box::pin(sync_ops::push(state, caller, params))).with_max_params(crate::backend::user_sync::ops::MAX_WIRE_BYTES),
        "sync.members" => Op::write(|state, caller, params| Box::pin(sync_ops::members(state, caller, params))).with_max_params(crate::backend::user_sync::ops::MAX_WIRE_BYTES),
        "sync.join" => Op::write(|state, caller, params| Box::pin(sync_ops::join(state, caller, params))),
        "sync.keys" => Op::write(|state, caller, params| Box::pin(sync_ops::keys(state, caller, params))),
        #[cfg(test)]
        "test.big" => Op::read(|_, _, params| Box::pin(async move { Ok(serde_json::json!({ "bytes": params.to_string().len() })) })).with_max_params(1_200_000),
        // Sizes of build folders and older versions, with a time budget: a read that deletes nothing.
        // The report names every agent's clone folder, so it takes a certificate from an approved install like the logs do.
        "app.disk.report" => Op::read_personal(|state, caller, params| Box::pin(disk_ops::disk_report(state, caller, params))),
        "app.logs.tail" => Op::read_personal(|state, caller, params| Box::pin(log_ops::logs_tail(state, caller, params))),
        // The Audit's rows (agents and what they did, no message text): answered only when the owner shares it
        // (`audit:sharewithpaired`), and only to an approved install, like the logs.
        "audit.query" => Op::read_personal(|state, caller, params| Box::pin(audit_ops::query(state, caller, params))),
        "app.history_reclaim" => Op::write(|state, caller, params| Box::pin(reclaim_op::history_reclaim(state, caller, params))),
        // Files the same sensitive request a local agent's App upgrade files: this machine's super agent and the person's veto.
        "app.upgrade" => Op::write(|state, caller, params| Box::pin(upgrade_op::upgrade(state, caller, params))),
        // Files the `disk_cleanup` sensitive request here: its super agent decides and the person can veto the countdown.
        "app.disk.cleanup" => Op::write(|state, caller, params| Box::pin(disk_cleanup_op::disk_cleanup(state, caller, params))),
        // Zoom on the window the person last used. A `get` and a `check` return which panes are open and text from the
        // screen (labels), so they take a certificate from an approved install like the logs do; a change needs it too.
        "zoom.get" => Op::read_personal(|state, caller, params| Box::pin(zoom_ops::get(state, caller, params))),
        "zoom.check" => Op::read_personal(|state, caller, params| Box::pin(zoom_ops::check(state, caller, params))),
        "zoom.set" => Op::write(|state, caller, params| Box::pin(zoom_ops::set(state, caller, params))),
        "zoom.fit" => Op::write(|state, caller, params| Box::pin(zoom_ops::fit(state, caller, params))),
        "zoom.reset" => Op::write(|state, caller, params| Box::pin(zoom_ops::reset(state, caller, params))),
        "zoom.undo" => Op::write(|state, caller, params| Box::pin(zoom_ops::undo(state, caller, params))),
        // A peer fires one of this machine's drones (the Drone spec's `peer_event`). It runs as `slug@machine`, who owns no drone
        // here, so the owner is asked first and this machine's own check and caps apply: a certified caller, like any change.
        "drone.fire" => Op::write(|state, caller, params| Box::pin(drone_ops::fire(state, caller, params))),
        // Where a run stands, for the machine that started it (`run_on` follows it): status and times, no output.
        "drone.run_status" => Op::read_personal(|state, caller, params| Box::pin(drone_ops::run_status(state, caller, params))),
        #[cfg(test)]
        "test.change" => Op::write(|_, caller, _| Box::pin(async move { Ok(serde_json::json!({ "changed_by": caller.actor() })) })),
        _ => return None,
    })
}

/// Whether this machine takes remote operations: on unless `network:remote_ops` is `false`.
pub(crate) fn enabled(state: &AppState) -> bool {
    state.config_watcher.get_settings().network_remote_ops != Some(false)
}

#[cfg(test)]
mod receive_limits_tests;
#[cfg(test)]
mod tests;
