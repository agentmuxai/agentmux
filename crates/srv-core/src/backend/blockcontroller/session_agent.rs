// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The controllers that keep one agent process and a protocol session in it:
//! ACP agents (`acp`) and Muse Code over MSP (`msp`). The message paths
//! (`agentinput`, `agent.send`, reactive delivery) treat them alike: start the
//! agent again if it exited, then hand it the message.

use super::acp::AcpController;
use crate::backend::message_origin::RecordOrigin;
use super::msp::MspController;
use super::{Controller, SendOutcome};

pub trait SessionAgent {
    /// Its process is running.
    fn is_running(&self) -> bool;
    /// Start it again from the pane's meta if its process exited.
    fn ensure_started(&self, block_meta: crate::backend::obj::MetaMapType) -> Result<(), String>;
    /// Send a user message as a prompt (a turn). `record` says where it came from, for the transcript
    /// record of it where the agent's protocol leaves none ([`AcpController::send_message_from`]). `Deferred`: the
    /// agent has not seen it yet (no session yet, or a turn in flight that it must end first).
    fn send_message(&self, message: String, message_id: Option<&str>, record: Option<&RecordOrigin>) -> Result<SendOutcome, String>;
}

impl SessionAgent for AcpController {
    fn is_running(&self) -> bool {
        AcpController::is_running(self)
    }
    fn ensure_started(&self, block_meta: crate::backend::obj::MetaMapType) -> Result<(), String> {
        before_a_start(self, &block_meta);
        AcpController::ensure_started(self, block_meta)
    }
    fn send_message(&self, message: String, message_id: Option<&str>, record: Option<&RecordOrigin>) -> Result<SendOutcome, String> {
        AcpController::send_message_from(self, message, message_id, record)
    }
}

impl SessionAgent for MspController {
    fn is_running(&self) -> bool {
        MspController::is_running(self)
    }
    fn ensure_started(&self, block_meta: crate::backend::obj::MetaMapType) -> Result<(), String> {
        before_a_start(self, &block_meta);
        MspController::ensure_started(self, block_meta)
    }
    // Muse Code's own frames carry the user's message (`msp-translator.ts`): there is no record to add, and `record` is
    // signed onto that frame when it comes.
    fn send_message(&self, message: String, message_id: Option<&str>, record: Option<&RecordOrigin>) -> Result<SendOutcome, String> {
        MspController::send_message(self, message, message_id, record)?;
        Ok(SendOutcome::Sent)
    }
}

/// A message starts an agent that is not running with no resync, so its files are renewed here too.
fn before_a_start(agent: &dyn SessionAgent, block_meta: &crate::backend::obj::MetaMapType) {
    if !agent.is_running() {
        crate::backend::agent_outside_files::before_a_start(block_meta);
    }
}

/// `ctrl` as a session agent, when it is one.
pub fn session_agent(ctrl: &dyn Controller) -> Option<&dyn SessionAgent> {
    let any = ctrl.as_any();
    if let Some(acp) = any.downcast_ref::<AcpController>() {
        return Some(acp);
    }
    any.downcast_ref::<MspController>().map(|msp| msp as &dyn SessionAgent)
}

/// Whether `controller_type` names a session agent's controller.
pub fn is_session_agent_type(controller_type: &str) -> bool {
    controller_type == super::BLOCK_CONTROLLER_ACP || controller_type == super::BLOCK_CONTROLLER_MSP
}
