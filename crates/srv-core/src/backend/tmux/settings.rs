// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `tmux:path` setting (§3.1): where tmux is, when the connection's login shell does not find
//! it. Global, and per connection (the connection's value wins), both in `settings.json`.

use crate::backend::remote;
use crate::backend::wconfig::FullConfigType;

/// The `tmux:path` override for `connection`: the connection's own value first, then the global
/// one. `None` when neither is set (the probe searches), and when the value is blank.
pub fn path_override(config: Option<&FullConfigType>, connection: &str) -> Option<String> {
    let config = config?;
    let connection = connection.trim();
    let per_connection = config
        .connections
        .iter()
        .find(|(name, _)| remote::conn::same_connection(name, connection))
        .and_then(|(_, keywords)| non_blank(&keywords.tmux_path));
    per_connection.or_else(|| non_blank(&config.settings.tmux_path))
}

fn non_blank(value: &str) -> Option<String> {
    let trimmed = value.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

/// Whether tmux sessions may be mirrored as tabs (`tmux:control`, §5): off unless set to true.
pub fn control_enabled(config: Option<&FullConfigType>) -> bool {
    config.is_some_and(|c| c.settings.tmux_control == Some(true))
}
