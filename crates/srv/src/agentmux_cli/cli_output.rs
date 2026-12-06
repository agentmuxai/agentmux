// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The command-line output every subcommand shares: the program's own name, a line for the person
//! under that name, and the one-line failure. Split out of `main.rs` so the dispatcher stays under
//! the file-size ratchet.

use std::path::{Path, PathBuf};

/// What this command is called where the person runs it: `agentmux`, or `agentmux-headless`, the name
/// the install always links and the one to use on a machine whose `agentmux` is the desktop app's.
/// (`agentmux-server` is the name of an install from before the rename, kept as it was typed.)
pub(crate) fn invoked_name() -> &'static str {
    static NAME: std::sync::OnceLock<&'static str> = std::sync::OnceLock::new();
    NAME.get_or_init(|| {
        let argv0 = std::env::args_os().next().map(PathBuf::from);
        let name = argv0.as_deref().and_then(Path::file_stem).map(|n| n.to_string_lossy().into_owned());
        match name.as_deref() {
            Some("agentmux-headless") => "agentmux-headless",
            Some("agentmux-server") => "agentmux-server",
            _ => "agentmux",
        }
    })
}

/// A text for the person, with every command of this program named the way they ran it.
pub(crate) fn say_as(text: &str) -> String {
    match invoked_name() {
        "agentmux" => text.to_string(),
        name => text.replace("`agentmux ", &format!("`{name} ")),
    }
}

pub(crate) fn fail(message: &str) -> i32 {
    warn!("{message}");
    3
}
