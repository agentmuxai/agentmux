// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What AgentMux's own start leaves in its environment that a program it starts must not inherit, and the edits that take
//! it out. Shared by srv's pane and external spawns (`backend/pane_env.rs`) and by the browser opens (`open_url.rs`).

/// What AppRun's start sets for this AgentMux's own files, which nothing a pane
/// starts should inherit: `APPIMAGE`, `APPDIR`, `OWD` and `ARGV0` name this
/// AppImage (another build started from the pane would think it is it, and
/// `update::install` would take it for this AppImage), and `LD_LIBRARY_PATH`
/// carries this version's `usr/bin`, whose `libcef.so` any program started
/// there would load. Both AppRun and the tarball's `agentmux.sh` only *prepend*
/// to the user's own `LD_LIBRARY_PATH`, so only that entry is removed.
const APPIMAGE_ENV: &[&str] = &["APPIMAGE", "APPDIR", "OWD", "ARGV0"];

/// The environment changes that take AgentMux's own launch settings out of a
/// child's: `(key, new value)`, `None` removing the variable. `var` reads this
/// process's environment; `own_bin` is where its binaries are (`usr/bin`).
pub fn launch_env_edits_for(var: &dyn Fn(&str) -> Option<String>, own_bin: &[std::path::PathBuf]) -> Vec<(String, Option<String>)> {
    let mut edits = Vec::new();
    if var("APPIMAGE").is_some_and(|v| !v.is_empty()) {
        edits.extend(APPIMAGE_ENV.iter().map(|k| (k.to_string(), None)));
    }
    if let Some(paths) = var("LD_LIBRARY_PATH") {
        let own: Vec<String> = own_bin.iter().map(|p| p.to_string_lossy().trim_end_matches('/').to_string()).collect();
        let kept: Vec<&str> = paths.split(':').filter(|e| !own.iter().any(|o| e.trim_end_matches('/') == o)).collect();
        if kept.len() != paths.split(':').count() {
            let kept: Vec<&str> = kept.into_iter().filter(|e| !e.is_empty()).collect();
            edits.push(("LD_LIBRARY_PATH".to_string(), (!kept.is_empty()).then(|| kept.join(":"))));
        }
    }
    edits
}

/// [`launch_env_edits_for`] for this process: its binaries are in its own
/// folder, and in `$APPDIR` or AppRun's extraction under `usr/bin`.
pub fn launch_env_edits() -> Vec<(String, Option<String>)> {
    let mut own_bin: Vec<std::path::PathBuf> = std::env::current_exe().ok().and_then(|e| e.parent().map(std::path::Path::to_path_buf)).into_iter().collect();
    for root in ["APPDIR", "AGENTMUX_EXTRACTED_RUN"] {
        own_bin.extend(std::env::var_os(root).filter(|r| !r.is_empty()).map(|r| std::path::PathBuf::from(r).join("usr/bin")));
    }
    let mut edits = launch_env_edits_for(&|k| std::env::var(k).ok(), &own_bin);
    // What a read of the login shell's PATH found after start (a tool the person installed since): what every program srv
    // starts gets, so an agent CLI installs and runs without a restart. A pane that set its own PATH keeps it.
    edits.extend(crate::refreshed_path().map(|path| ("PATH".to_string(), Some(path))));
    edits
}
