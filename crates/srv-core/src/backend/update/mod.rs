// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The in-app updater: the check for a newer release, its download and signature, and the install, unpack and restart.

pub mod auto;
pub mod check;
pub mod behind;
pub mod desktop_notice;
pub mod download;
pub mod handover;
pub mod install;
pub mod offline;
pub mod plan;
pub mod prune;
pub mod release_urls;
pub mod replaced;
pub mod restart;
pub mod restart_acp;
pub mod rollback;
pub mod signature;
pub mod signed_source;
mod terminal_work;
pub mod unpack;
pub mod unsaved_files;

/// Get the updater ready and start its background check (`check::init`, `auto::spawn`).
pub fn init(event_bus: std::sync::Arc<crate::backend::eventbus::EventBus>, config: std::sync::Arc<crate::backend::wconfig::ConfigState>) {
    check::init(event_bus);
    handover::recover_at_start();
    desktop_notice::recover_at_start();
    prune::spawn_at_start();
    auto::spawn(config);
}
