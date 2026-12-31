// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The server's side of `muxbus::server_hooks`: the relay's delivery path calls these through the
//! hook, so `muxbus` does not name the jekt modules or `reactive` here.

use agentmux_common::jekt_files::CloudFile;

use crate::backend::reactive::handler::ReactiveHandler;
use crate::backend::reactive::types::InjectionRequest;
use crate::muxbus::server_hooks::{BoxFuture, ServerHooks};

use super::AppState;

/// The steps, with the server's own state: this instance's records are read and written in its own store.
pub(super) struct Hooks {
    pub(super) state: AppState,
}

/// Register them. Called once at startup, after `jekt_cold::install`: until then the relay subscriber claims nothing.
pub(crate) fn install(state: &AppState) {
    crate::muxbus::server_hooks::install(Box::leak(Box::new(Hooks { state: state.clone() })));
}

impl ServerHooks for Hooks {
    fn hold_wan_for_unavailable(&self, handler: &ReactiveHandler, req: &InjectionRequest) -> bool {
        super::jekt_hold::hold_wan_for_unavailable(&self.state.mstore, handler, req)
    }

    fn give_back_for_unavailable(&self, handler: &ReactiveHandler, req: &InjectionRequest) -> bool {
        super::jekt_hold::give_back_for_unavailable(&self.state.mstore, handler, req)
    }

    fn waits_for_a_start(&self, handler: &ReactiveHandler, req: &InjectionRequest) -> bool {
        super::jekt_hold::waits_here(&self.state.mstore, handler, req)
    }

    fn agent_unavailable(&self, handler: &ReactiveHandler, target: &str) -> bool {
        super::jekt_hold::agent_unavailable(&self.state.mstore, handler, target)
    }

    fn hold_relayed<'a>(&'a self, req: &'a InjectionRequest) -> BoxFuture<'a, bool> {
        Box::pin(async move {
            // First: a message that may not start a stopped agent is kept for it, not given back.
            super::jekt_start::keep_for_sleeping(&self.state, req) || super::jekt_cold::hold_relayed(req).await
        })
    }

    fn waits_in_a_queue(&self, id: &str) -> bool {
        super::jekt_queued::is_waiting(&self.state.mstore, id)
    }

    fn resend_landed(&self, id: Option<&str>) {
        crate::backend::jekt_receipts::resend_landed(&self.state.mstore, id);
    }

    fn remember_arrival(&self, req: &InjectionRequest) {
        crate::backend::ack_policy::remember_arrival(&self.state.mstore, req);
    }

    fn settle_files(&self, req: &InjectionRequest, delivered: bool) {
        super::jekt_files::settle(req, delivered);
    }

    fn resolve_transcript_request_tier_fields(&self, req: &mut InjectionRequest) {
        super::reactive::resolve_transcript_request_tier_fields(&self.state.mstore, req);
    }

    fn fetch_files<'a>(
        &'a self,
        base: &'a str,
        http: &'a reqwest::Client,
        token: &'a str,
        agent_id: &'a str,
        req: &'a mut InjectionRequest,
        files: Vec<CloudFile>,
        wan_msg_id: Option<&'a str>,
    ) -> BoxFuture<'a, Result<(), String>> {
        Box::pin(super::jekt_cloud::fetch(base, http, token, agent_id, req, files, wan_msg_id))
    }

    fn prepare_files<'a>(&'a self, req: &'a mut InjectionRequest) -> BoxFuture<'a, ()> {
        Box::pin(super::jekt_files::prepare(req))
    }

    fn taken_from_relay(&self, source: &str, target: &str, msg: &str) {
        super::reactive::replay::note_relay_taken(source, target, msg);
    }

    fn send_receipt(&self, req: InjectionRequest) {
        super::jekt_receipt_out::send_relayed(req);
    }

    fn sleeping_agents(&self) -> Option<Vec<String>> {
        super::jekt_start::sleeping_agents(&self.state)
    }

    fn wake_for_relayed(&self, req: &InjectionRequest) -> bool {
        super::jekt_start::wake_for_relayed(&self.state, req)
    }
}

#[cfg(test)]
#[path = "muxbus_hooks_tests.rs"]
pub(super) mod tests;
