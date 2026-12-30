// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an agent's last process or turn ended because it was asked to: a Stop, an interrupt, a close. Such an end is
//! no failure, whatever exit code the kill left, so the agent's state does not call it `error`
//! (`agent_state::current_state_at`).

use super::acp::AcpController;
use super::app_server_controller::AppServerController;
use super::msp::MspController;
use super::persistent::PersistentSubprocessController;
use super::subprocess::SubprocessController;
use super::Controller;

/// False again once another process or turn runs, and for a controller that runs no agent.
pub fn exit_was_asked_for(controller: &dyn Controller) -> bool {
    let any = controller.as_any();
    if let Some(c) = any.downcast_ref::<PersistentSubprocessController>() {
        c.exit_was_asked_for()
    } else if let Some(c) = any.downcast_ref::<SubprocessController>() {
        c.exit_was_asked_for()
    } else if let Some(c) = any.downcast_ref::<AcpController>() {
        c.exit_was_asked_for()
    } else if let Some(c) = any.downcast_ref::<MspController>() {
        c.exit_was_asked_for()
    } else {
        any.downcast_ref::<AppServerController>().is_some_and(AppServerController::exit_was_asked_for)
    }
}
