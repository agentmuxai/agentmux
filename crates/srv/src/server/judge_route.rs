// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The route model the Supervisor's judge asks (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 4):
//! the Supervisor lives in the core and cannot name the stores or the Vault, so the server layer registers this caller. A call
//! is one of srv's own one-shot calls ([`super::model_oneshot`]): the route's key from the Vault, its region, its daily caps
//! and day's spend, counted to the agent the judgement is about.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use super::model_oneshot::{ask_once, OneShot};
use super::AppState;
use crate::backend::model_gateway::catalog;
use crate::backend::supervisor::remote::{self, Answered, RouteJudges};
use crate::backend::supervisor::runner;

/// What the model is told it is, besides the prompt: the prompt carries the rules and the reply format.
const SYSTEM: &str = "You review the work of an AI coding agent and answer only in the format you are asked for.";

pub(crate) struct GatewayJudges {
    state: AppState,
}

impl GatewayJudges {
    pub(crate) fn new(state: &AppState) -> Self {
        Self { state: state.clone() }
    }
}

impl RouteJudges for GatewayJudges {
    fn ready(&self, route: &str, model: &str) -> bool {
        catalog::route(route).is_some_and(|r| r.call_model(model).is_some() && crate::backend::vault::route_key::present(&self.state.identity_store, r.key_label))
    }

    fn ask<'a>(&'a self, agent: &'a str, route: &'a str, model: &'a str, prompt: &'a str) -> Pin<Box<dyn Future<Output = Answered> + Send + 'a>> {
        Box::pin(async move {
            let asked = OneShot { route, model, system: SYSTEM, prompt, max_tokens: remote::MAX_ANSWER_TOKENS, agent, key_label: None };
            let answer = ask_once(&self.state, asked).await?;
            Ok((answer.text, Some(answer.tokens)))
        })
    }
}

/// Register the route caller with the Supervisor, and what it calls an account in its decision log.
pub(crate) fn install(state: &AppState) {
    let accounts = state.identity_store.clone();
    runner::set_account_namer(Arc::new(move |id: &str| {
        let all = accounts.identity_list(None).ok()?;
        all.iter().find(|a| a.id == id).map(|a| crate::server::app_api::agent_spawn::account_label_in(a, &all))
    }));
    remote::set_route_judges(Arc::new(GatewayJudges::new(state)));
}
