// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent start-up could not start because the keyring was locked (its pane's environment is sealed with the Vault
//! key, which was not read) is noted here, and started once when an unlock brings the key. One stopped or started by
//! somebody in the meantime is left as it is, as restart resume and the backstop leave it.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard};

use crate::server::AppState;

/// What start-up was starting.
#[derive(Clone, Debug, PartialEq)]
pub(in crate::server) enum Waiting {
    /// No pane: started as restart resume starts it.
    Parked { uid: String, block_id: String, was_running: bool },
    /// In a tab no window showed: its controller is registered as the backstop registers it.
    InTab { block_id: String },
    /// No block of this channel brings it back: `handed_over` to this start, or an auto start agent.
    Extra { uid: String, handed_over: bool },
}

impl Waiting {
    /// Which agent (or, in a tab, which pane) this is: it waits once, however many start-up paths came to it.
    fn whose(&self) -> &str {
        match self {
            Waiting::Parked { uid, .. } | Waiting::Extra { uid, .. } => uid,
            Waiting::InTab { block_id } => block_id,
        }
    }
}

static WAITING: Mutex<Vec<Waiting>> = Mutex::new(Vec::new());

/// One unlock's starts at a time: one unlock can be told twice (the pane's button and the status tick), and the list is
/// started one agent after the other.
static ONE_PASS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

fn waiting() -> MutexGuard<'static, Vec<Waiting>> {
    WAITING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A start just failed. When the locked keyring is why the Vault key is missing, it is noted for the unlock.
pub(in crate::server) fn note_if_locked(left: Waiting) {
    // The look also notes the lock, and the status is told: its tick is what sees the unlock.
    if crate::identity::linux_keyring::refuse_while_locked().is_ok() || crate::backend::vault::seal::cached().is_some() {
        return;
    }
    crate::muxbus::delivery_status::keyring_refused_a_call();
    let mut list = waiting();
    if !list.iter().any(|w| w.whose() == left.whose()) {
        list.push(left);
    }
}

/// The waiting agents that have no pane, for the list an exit leaves to the next start. Not the auto start ones noted by
/// [`super::start_extra`]: on that list they would be resumed although auto start had been turned off.
pub(super) fn parked_uids() -> Vec<String> {
    waiting()
        .iter()
        .filter_map(|w| match w {
            Waiting::Parked { uid, .. } | Waiting::Extra { uid, handed_over: true } => Some(uid.clone()),
            Waiting::Extra { handed_over: false, .. } | Waiting::InTab { .. } => None,
        })
        .collect()
}

/// Of those, the handed-over ones: an exit has to name them for the next start, which reads the auto start ones from
/// their definitions.
pub(super) fn handed_over_uids() -> Vec<String> {
    waiting()
        .iter()
        .filter_map(|w| match w {
            Waiting::Extra { uid, handed_over: true } => Some(uid.clone()),
            _ => None,
        })
        .collect()
}

/// From now on an unlock that brings the Vault key starts what is waiting.
pub(super) fn install(state: &AppState) {
    let state = state.clone();
    let runtime = tokio::runtime::Handle::current();
    crate::muxbus::delivery_status::on_vault_key_back(move || {
        let state = state.clone();
        runtime.spawn(async move { start_waiting(&state).await });
    });
}

/// Starts what is waiting, each once, in the order start-up came to them.
pub(super) async fn start_waiting(state: &AppState) {
    let _one_pass = ONE_PASS.lock().await;
    let all = waiting().clone();
    let in_tabs: HashSet<String> = all
        .iter()
        .filter_map(|w| match w {
            Waiting::InTab { block_id } => Some(block_id.clone()),
            _ => None,
        })
        .collect();
    let mut first = true;
    for left in all {
        let (uid, block_id, was_running) = match &left {
            Waiting::InTab { .. } => continue,
            Waiting::Parked { uid, block_id, was_running } => (uid.clone(), Some(block_id.clone()), *was_running),
            Waiting::Extra { uid, .. } => (uid.clone(), None, false),
        };
        if !std::mem::take(&mut first) {
            tokio::time::sleep(super::GAP).await;
        }
        // Off the list only at its turn: until then an exit still carries it to the next start.
        waiting().retain(|w| *w != left);
        match block_id {
            Some(block_id) if crate::sagas::park_agents::enabled(state) => super::resume_one(state, &uid, &block_id, was_running, "the keyring was unlocked").await,
            Some(_) => {}
            None => super::start_extra_one(state, &uid).await,
        }
    }
    if !in_tabs.is_empty() {
        waiting().retain(|w| !matches!(w, Waiting::InTab { block_id } if in_tabs.contains(block_id)));
        let n = crate::server::controller_backstop::run_for(state, &in_tabs).await;
        tracing::info!(registered = n, "the keyring was unlocked: registered the controllers the lock held back");
    }
}
