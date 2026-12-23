// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Keeps the person's local model servers (`backend::model_gateway::local_server`) up to date: the setting is read again every
//! few seconds, so a server added before this srv started, or while it ran, is a route, and each server's model list is read
//! again when it is older than half a minute. Reading is a few short calls to the server's own model list, only after the
//! address was judged.

use super::*;
use crate::backend::model_gateway::{local_server, local_server_read};
use std::time::Duration;

const EVERY: Duration = Duration::from_secs(15);

/// Starts the loop.
pub(crate) fn start(state: AppState) {
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        loop {
            tick.tick().await;
            local_server::settings_changed(&state.config_watcher.get_settings().extra);
            local_server_read::refresh_stale().await;
        }
    });
}
