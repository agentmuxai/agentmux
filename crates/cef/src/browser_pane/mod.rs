// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Browser-pane module.
//!
//! Phase H.1.d/e (PR #5) deleted the in-memory `PaneStateMachine`; pane
//! lifecycle now lives only in the host reducer (`HostState.browser_panes`).
//! `RegisterResult` moved to `crate::reducer`.

/// What a page with no background of its own is painted on, as in any browser. Left to the app's transparent default,
/// its black text lands on a black pane.
pub(crate) const PAGE_BASE_COLOR: u32 = 0xFFFF_FFFF;

pub mod agent_input;
pub mod auth;
pub mod callbacks;
pub mod creation;
pub mod label;
pub(crate) mod load_wait;
pub mod window_label;
pub mod leaving;
pub mod open_timing;
pub mod page_close;
pub mod identity;
pub mod profile_carry;
pub mod size_badge;
pub mod trace;
#[cfg(target_os = "windows")]
pub mod hwnd;
#[cfg(target_os = "windows")]
pub mod wrapper;
pub mod creation_views;
pub mod client_hints;
pub mod side_button_cdp;
pub mod signin_list;
pub mod signin_notice;

pub use creation::CreateBrowserPaneTask;
