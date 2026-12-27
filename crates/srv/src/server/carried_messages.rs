// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What others sent an agent that still waited in the pane it left with Move here (`blockcontroller::waiting_others`) is given
//! to it in the pane it is in now: in order, each once, with the marker it came with. What the agent can't take now stays, and
//! is tried again as a message held for an agent that isn't running is.

use std::collections::HashSet;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use super::agent_handlers::{run_agent_turn_joining, AgentTurnDeps, TurnRegistration};
use super::app_api::agent_attach::{DESIRED_STOPPED, META_DESIRED};
use super::{jekt_held, AppState};
use crate::backend::blockcontroller::waiting_others;
use crate::backend::obj::{meta_get_string, Block};
use crate::backend::reactive::held_notes;
use agentmux_common::time::now_ms;

const TRY_AGAIN_EVERY: Duration = Duration::from_secs(30);

/// The agents being given their messages now: one pass each at a time, so none goes twice or ahead of another.
static GIVING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);

struct Giving(String);

impl Giving {
    fn to(uid: &str) -> Option<Self> {
        GIVING.lock().unwrap_or_else(|e| e.into_inner()).insert(uid.to_string()).then(|| Self(uid.to_string()))
    }
}

impl Drop for Giving {
    fn drop(&mut self) {
        GIVING.lock().unwrap_or_else(|e| e.into_inner()).remove(&self.0);
    }
}

/// Give agent `uid`, in pane `block_id`, what is carried for it, up to the first message it can't take.
pub(crate) async fn deliver(state: &AppState, uid: &str, block_id: &str) {
    let Some(_giving) = Giving::to(uid) else { return };
    let deps = AgentTurnDeps::from_state(state);
    while let Some(message) = waiting_others::next_for(uid, now_ms()) {
        held_notes::put_back(block_id, message.notes.clone());
        let (text, origin) = (message.text.clone(), message.origin.clone());
        let sent = run_agent_turn_joining(&deps, block_id.to_string(), text, None, TurnRegistration::Register, origin, Vec::new(), None, message.recorded).await;
        if let Err(error) = sent {
            if jekt_held::waits_for_the_gate(&error) {
                jekt_held::mark_needs_login(uid);
            }
            tracing::info!(uid, block_id, error, "a message that went with the agent waits: it can't take it now");
            return;
        }
        waiting_others::given(uid, &message);
    }
}

/// The pane agent `uid` is in, when it can be given a message there now.
async fn ready_pane(state: &AppState, uid: &str) -> Option<String> {
    let block_id = state.reactive_handler.block_for_uid(uid)?;
    jekt_held::reachable(state, uid, None).await?;
    let (mstore, id) = (state.mstore.clone(), block_id.clone());
    let block = tokio::task::spawn_blocking(move || mstore.get::<Block>(&id).ok().flatten()).await.ok().flatten()?;
    // A stopped agent is not started for these.
    (meta_get_string(&block.meta, META_DESIRED, "") != DESIRED_STOPPED).then_some(block_id)
}

/// Try again what an agent could not take, every 30 s.
pub(crate) fn install(state: &AppState) {
    let state = state.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(TRY_AGAIN_EVERY).await;
            for uid in waiting_others::agents() {
                if let Some(block_id) = ready_pane(&state, &uid).await {
                    deliver(&state, &uid, &block_id).await;
                }
            }
        }
    });
}
