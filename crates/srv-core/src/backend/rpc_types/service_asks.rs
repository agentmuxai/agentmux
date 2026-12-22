// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Wire types for `services.asks` and `services.ask.answer`: an agent's proposal to add a service to this install's registry,
//! and the person's answer to it (`backend::service_asks`). Only the AgentMux window may call either.

use serde::{Deserialize, Serialize};

/// Data for `COMMAND_SERVICES_ASK_ANSWER`: the person's answer to one proposal, by its id. It carries nothing else: what is added
/// is what the card showed, as srv kept it.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct CommandServicesAskAnswerData {
    pub id: String,
    pub allow: bool,
}

/// How an answer came out: `added` (allowed, and the service is in the registry), `declined`, or `gone` (the proposal had ended, or
/// was replaced, so nothing changed).
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ServicesAskAnswerResult {
    pub outcome: String,
}

/// `services.asks`: the proposals waiting for the person, for a window that starts after they were made.
#[derive(Debug, Clone, Serialize, Deserialize, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct ServicesAsksResult {
    pub asks: Vec<crate::backend::service_asks::ServiceAsk>,
}
