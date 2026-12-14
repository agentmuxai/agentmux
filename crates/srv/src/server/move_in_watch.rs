// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The ongoing-mode watcher (§13): while the person has "Keep importing from my old tools" on and the
//! transition period has not ended, it polls the consented stores for new sessions and imports only those
//! the plan's checkpoint does not already hold. Sources are read only.

use std::sync::OnceLock;
use std::time::Duration;

use crate::backend::base::get_mux_data_dir;
use crate::backend::move_in::ongoing;
use crate::backend::move_in::stores::Home;
use crate::backend::move_in::vault_store;

use super::AppState;

fn wake() -> &'static tokio::sync::Notify {
    static WAKE: OnceLock<tokio::sync::Notify> = OnceLock::new();
    WAKE.get_or_init(tokio::sync::Notify::new)
}

/// Ask the watcher to check soon (after the person starts or changes ongoing mode).
pub(crate) fn kick() {
    wake().notify_one();
}

/// Start the watcher loop. It does nothing while ongoing mode is off or expired.
pub(crate) fn start(state: AppState) {
    let notify = wake();
    tokio::spawn(async move {
        loop {
            run_due(state.clone()).await;
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(ongoing::CHECK_EVERY_MS as u64)) => {}
                _ = notify.notified() => {}
            }
        }
    });
}

async fn run_due(state: AppState) {
    let data_dir = get_mux_data_dir();
    let now = agentmux_common::time::now_ms();
    let due = ongoing::read(&data_dir)
        .ok()
        .flatten()
        .is_some_and(|s| ongoing::due(&s, now, ongoing::CHECK_EVERY_MS));
    if !due {
        return;
    }
    let st = state.clone();
    let poll_dir = data_dir.clone();
    let polled = tokio::task::spawn_blocking(move || -> Result<(), String> {
        let _import = crate::server::move_in_handlers::IMPORT_LOCK.blocking_lock();
        let fs = st.global_transcript_store.clone().unwrap_or_else(|| st.filestore.clone());
        ongoing::poll(&fs, &poll_dir, Home::current(), now)?;
        if let Ok(Some(current)) = ongoing::read(&poll_dir) {
            let _ = vault_store::sync_plan(&poll_dir, &current.plan_id);
        }
        Ok(())
    })
    .await;
    let error = match polled {
        Ok(Ok(())) => None,
        Ok(Err(e)) => Some(e),
        Err(e) => Some(format!("the ongoing check failed: {e}")),
    };
    if let Some(error) = error {
        let _state = ongoing::lock_state();
        if let Ok(Some(mut current)) = ongoing::read(&data_dir) {
            if !current.enabled || now >= current.expires_ms {
                return;
            }
            current.last_check_ms = Some(now);
            current.last_error = Some(error);
            let _ = ongoing::write(&data_dir, &current);
        }
    }
}
