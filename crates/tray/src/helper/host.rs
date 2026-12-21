// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Headless helper's `TrayHost`: the shared menu, tooltip, icon and actions.

use std::sync::Arc;

use crate::{IconSource, MenuEntry, Tooltip, TrayHost};

use super::menu::OPEN_BROWSER;
use super::state::Shared;

pub struct HeadlessHost {
    pub shared: Arc<Shared>,
}

impl TrayHost for HeadlessHost {
    fn menu(&self, _running: bool) -> Vec<MenuEntry> {
        self.shared.menu_entries()
    }

    fn tooltip(&self, _running: bool) -> Tooltip {
        self.shared.tooltip()
    }

    fn icon(&self) -> IconSource {
        crate::icons::headless_source()
    }

    fn reachable(&self) -> bool {
        self.shared.is_running()
    }

    fn primary_action(&self) -> String {
        OPEN_BROWSER.to_string()
    }

    fn login_start(&self) -> bool {
        self.shared.args.login_start
    }

    fn log(&self, message: &str) {
        eprintln!("agentmux-tray: {message}");
    }
}
