// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What the relay's delivery path asks of the server layer.
//!
//! A message pulled from the relay is checked, its files fetched and the message held or injected,
//! and a few of those steps (the holds, the files, the transcript-request tier rules) live in
//! `server/` because they read the server's state and handlers. This module is the seam: muxbus
//! names the [`ServerHooks`] it needs, and the server registers them once at startup
//! ([`install`]), the way `server::jekt_cold::install` hands the cold hold its state. The steps that
//! read or write this instance's records use the server's own store: the relay's side has none to give. It is also
//! the one place `muxbus` stops naming `server`, which the srv core split needs (Atrium #1350).

use std::future::Future;
use std::pin::Pin;
use std::sync::OnceLock;

use agentmux_common::jekt_files::CloudFile;

use crate::backend::reactive::handler::ReactiveHandler;
use crate::backend::reactive::types::InjectionRequest;

pub type BoxFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The server-side steps of delivering a relayed message.
pub trait ServerHooks: Send + Sync {
    /// Verified and its agent can't work now: keep it here until it can. `true` when it is kept.
    fn hold_wan_for_unavailable(&self, handler: &ReactiveHandler, req: &InjectionRequest) -> bool;

    /// Not held, and its agent can't work now (out of quota, signed out): injecting it would start a turn that
    /// ends in an error. `true` when the caller gives the claim back to the relay instead.
    fn give_back_for_unavailable(&self, handler: &ReactiveHandler, req: &InjectionRequest) -> bool;

    /// Nothing is wrong with the agent here that `req` is for: it waits to be started, and `req` is no reason to start it.
    fn waits_for_a_start(&self, handler: &ReactiveHandler, req: &InjectionRequest) -> bool;

    /// The agent here that `target` names can't work now (out of quota, signed out).
    fn agent_unavailable(&self, handler: &ReactiveHandler, target: &str) -> bool;

    /// A routine message to a session gone cold waits for its next activity. `true` when it is kept.
    fn hold_relayed<'a>(&'a self, req: &'a InjectionRequest) -> BoxFuture<'a, bool>;

    /// The message `id` went to its agent only as far as the queue, and its copy on disk waits for the write.
    fn waits_in_a_queue(&self, id: &str) -> bool;

    /// The message `id` went to its agent: the kept copies it replaced go, and their senders are told it arrived.
    fn resend_landed(&self, id: Option<&str>);

    /// `req` arrived for an agent here: remembered, so a bare "got it" back to its sender is refused.
    fn remember_arrival(&self, req: &InjectionRequest);

    /// A message's inline files are charged until it is delivered; give the charge back when it was not.
    fn settle_files(&self, req: &InjectionRequest, delivered: bool);

    /// The two tier fields a transcript request carries, from the responding agent's own definition.
    fn resolve_transcript_request_tier_fields(&self, req: &mut InjectionRequest);

    /// Check a cloud manifest, then fetch, decrypt and store each file. `Err` when the relay could
    /// not be reached, so the caller releases the claim.
    #[allow(clippy::too_many_arguments)]
    fn fetch_files<'a>(
        &'a self,
        base: &'a str,
        http: &'a reqwest::Client,
        token: &'a str,
        agent_id: &'a str,
        req: &'a mut InjectionRequest,
        files: Vec<CloudFile>,
        wan_msg_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), String>>;

    /// List the fetched files in the message the agent reads.
    fn prepare_files<'a>(&'a self, req: &'a mut InjectionRequest) -> BoxFuture<'a, ()>;

    /// Send `req`, a Jekt v2 receipt made here, as a message. Never waits and never fails the delivery it answers.
    fn send_receipt(&self, req: InjectionRequest);

    /// The relay delivered, or held for its agent, the message `msg` from `source` to `target`: remember it as delivered, so a copy
    /// that comes over the network later is not delivered again.
    fn taken_from_relay(&self, source: &str, target: &str, msg: &str);

    /// UIDs of the agents here that AgentMux stopped by itself (idle, or to make room) and that aren't running. Nobody chose
    /// that stop, so their names stay subscribed. `None` when the blocks could not be read.
    fn sleeping_agents(&self) -> Option<Vec<String>>;

    /// A relayed message for one of [`Self::sleeping_agents`]: start it. `true` when the caller gives the claim back to the
    /// relay, which offers the message again once the agent is up.
    fn wake_for_relayed(&self, req: &InjectionRequest) -> bool;
}

static HOOKS: OnceLock<&'static dyn ServerHooks> = OnceLock::new();

/// Register the server's steps. Later calls change nothing.
pub fn install(hooks: &'static dyn ServerHooks) {
    let _ = HOOKS.set(hooks);
}

/// The registered steps, or `None` before the server has registered them. A delivery round that finds `None`
/// claims nothing, so the relay offers the same messages again on the next pull. Under test, steps that leave
/// every message alone stand in until something registers (the server's own are tested in the server layer).
pub(crate) fn installed() -> Option<&'static dyn ServerHooks> {
    #[cfg(any(test, feature = "test-support"))]
    {
        Some(HOOKS.get().copied().unwrap_or(&PlainSteps))
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        HOOKS.get().copied()
    }
}

/// The registered steps, or ones that do nothing and report the relay as unreachable. A delivery
/// round checks [`installed`] before it claims anything, so this is only what a step reads if the
/// server's registration is somehow lost mid-round.
pub(crate) fn hooks() -> &'static dyn ServerHooks {
    installed().unwrap_or(&NotReady)
}

struct NotReady;

impl ServerHooks for NotReady {
    fn waits_in_a_queue(&self, _: &str) -> bool {
        false
    }
    fn hold_wan_for_unavailable(&self, _: &ReactiveHandler, _: &InjectionRequest) -> bool {
        false
    }
    fn give_back_for_unavailable(&self, _: &ReactiveHandler, _: &InjectionRequest) -> bool {
        false
    }
    fn waits_for_a_start(&self, _: &ReactiveHandler, _: &InjectionRequest) -> bool {
        false
    }
    fn agent_unavailable(&self, _: &ReactiveHandler, _: &str) -> bool {
        false
    }
    fn hold_relayed<'a>(&'a self, _: &'a InjectionRequest) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }
    fn settle_files(&self, _: &InjectionRequest, _: bool) {}
    fn resolve_transcript_request_tier_fields(&self, _: &mut InjectionRequest) {}
    fn resend_landed(&self, _: Option<&str>) {}
    fn remember_arrival(&self, _: &InjectionRequest) {}
    fn fetch_files<'a>(
        &'a self,
        _: &'a str,
        _: &'a reqwest::Client,
        _: &'a str,
        _: &'a str,
        _: &'a mut InjectionRequest,
        _: Vec<CloudFile>,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Err("AgentMux isn't ready to fetch files yet".to_string()) })
    }
    fn prepare_files<'a>(&'a self, _: &'a mut InjectionRequest) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
    fn send_receipt(&self, _: InjectionRequest) {}
    fn taken_from_relay(&self, _: &str, _: &str, _: &str) {}
    fn sleeping_agents(&self) -> Option<Vec<String>> {
        Some(Vec::new())
    }
    fn wake_for_relayed(&self, _: &InjectionRequest) -> bool {
        false
    }
}

/// The agents a delivery test declares stopped by AgentMux, by the name it sends to: their messages start them.
#[cfg(any(test, feature = "test-support"))]
pub(crate) static TEST_SLEEPING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The agents a delivery test declares out of quota: the plain steps give their messages back to the relay.
#[cfg(any(test, feature = "test-support"))]
pub(crate) static TEST_LIMITED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The agents a delivery test declares stopped, so their messages wait for a start: given back to the relay as well.
#[cfg(any(test, feature = "test-support"))]
pub(crate) static TEST_WAITING: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// The message ids a test says wait in a queue.
#[cfg(any(test, feature = "test-support"))]
pub(crate) static TEST_QUEUED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// What a delivery test gets when nothing registered: no hold, no files, no transcript request, and no agent
/// out of quota unless the test says so ([`TEST_LIMITED`]).
#[cfg(any(test, feature = "test-support"))]
struct PlainSteps;

#[cfg(any(test, feature = "test-support"))]
impl ServerHooks for PlainSteps {
    fn waits_in_a_queue(&self, id: &str) -> bool {
        TEST_QUEUED.lock().unwrap().iter().any(|queued| queued == id)
    }
    fn hold_wan_for_unavailable(&self, _: &ReactiveHandler, _: &InjectionRequest) -> bool {
        false
    }
    fn give_back_for_unavailable(&self, _: &ReactiveHandler, req: &InjectionRequest) -> bool {
        TEST_LIMITED.lock().unwrap().contains(&req.target_agent) || TEST_WAITING.lock().unwrap().contains(&req.target_agent)
    }
    fn waits_for_a_start(&self, _: &ReactiveHandler, req: &InjectionRequest) -> bool {
        TEST_WAITING.lock().unwrap().contains(&req.target_agent)
    }
    fn agent_unavailable(&self, _: &ReactiveHandler, target: &str) -> bool {
        TEST_LIMITED.lock().unwrap().iter().any(|a| a == target)
    }
    fn hold_relayed<'a>(&'a self, _: &'a InjectionRequest) -> BoxFuture<'a, bool> {
        Box::pin(async { false })
    }
    fn settle_files(&self, _: &InjectionRequest, _: bool) {}
    fn resolve_transcript_request_tier_fields(&self, _: &mut InjectionRequest) {}
    fn resend_landed(&self, _: Option<&str>) {}
    fn remember_arrival(&self, _: &InjectionRequest) {}
    fn fetch_files<'a>(
        &'a self,
        _: &'a str,
        _: &'a reqwest::Client,
        _: &'a str,
        _: &'a str,
        _: &'a mut InjectionRequest,
        _: Vec<CloudFile>,
        _: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(async { Ok(()) })
    }
    fn prepare_files<'a>(&'a self, _: &'a mut InjectionRequest) -> BoxFuture<'a, ()> {
        Box::pin(async {})
    }
    fn send_receipt(&self, _: InjectionRequest) {}
    fn taken_from_relay(&self, _: &str, _: &str, _: &str) {}
    // Empty, so one test's entry never shows in another's live agents; `with_sleeping` is tested by itself.
    fn sleeping_agents(&self) -> Option<Vec<String>> {
        Some(Vec::new())
    }
    fn wake_for_relayed(&self, req: &InjectionRequest) -> bool {
        TEST_SLEEPING.lock().unwrap().contains(&req.target_agent)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req() -> InjectionRequest {
        InjectionRequest { target_agent: "hook-target".into(), request_id: Some("hook-msg".into()), ..Default::default() }
    }

    #[tokio::test]
    async fn the_steps_a_lost_registration_falls_back_to_hold_nothing_and_fetch_nothing() {
        let not_ready: &dyn ServerHooks = &NotReady;
        let mut r = req();
        assert!(!not_ready.hold_relayed(&r).await);
        not_ready.settle_files(&r, false);
        not_ready.resolve_transcript_request_tier_fields(&mut r);
        not_ready.prepare_files(&mut r).await;
        assert!(!r.is_transcript_request && r.files.is_none() && r.files_delivery.is_none());
        let http = reqwest::Client::new();
        let err = not_ready.fetch_files("http://127.0.0.1:1", &http, "t", "a", &mut r, Vec::new(), None).await;
        assert!(err.is_err(), "a fetch with no registered steps gives the claim back");
    }

    #[test]
    fn under_test_plain_steps_stand_in_until_something_registers() {
        assert!(installed().is_some());
    }

    #[tokio::test]
    async fn the_steps_leave_a_message_with_no_files_and_no_transcript_request_alone() {
        let steps = installed().unwrap();
        let mut r = req();
        r.message = "plain words".into();
        steps.resolve_transcript_request_tier_fields(&mut r);
        steps.settle_files(&r, false);
        steps.prepare_files(&mut r).await;
        assert!(!r.is_transcript_request);
        assert!(r.files.is_none() && r.files_delivery.is_none());
    }
}
