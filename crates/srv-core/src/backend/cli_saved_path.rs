// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The CLI a pane's saved launch path should run now: an upgrade that moves a provider's pin must reach the agents srv restarts
//! itself, which resume from the path their pane saved when it was opened.

use std::path::{Path, PathBuf};

use agentmux_common::DataPaths;

use super::cli_install::{find_installed_for_provider, install_key, shared_cli_root};

/// `path` with `/` separators and in lower case, to compare two paths the way Windows does.
fn comparable(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// The CLI a saved launch path should run now. A pane stores the absolute path of the CLI it was opened with, and a restart
/// resumes the agent from that path without looking the CLI up again; when an upgrade has moved the provider's pin, the old
/// pin's folder is still on disk, so the agent kept running the old CLI. A path inside AgentMux's own shared install of a
/// provider, on a pin other than the current one, is answered with the current pin's install, once that is complete. Any
/// other path (the person's own copy, a system one, a custom harness) is left as it is.
///
/// `shared_cli` is the folder of AgentMux's shared CLI installs ([`shared_cli_root`]); `current_for` answers the CLI of the provider's current pin, as [`find_installed_for_provider`].
pub fn refreshed_managed_cli(shared_cli: &Path, cmd: &str, current_for: impl Fn(&str) -> Option<PathBuf>) -> Option<String> {
    let root = comparable(&shared_cli.to_string_lossy());
    let saved = comparable(cmd);
    let rest = saved.strip_prefix(&format!("{}/", root.trim_end_matches('/')))?;
    let mut parts = rest.split('/');
    let (provider_id, saved_key) = (parts.next()?, parts.next()?);
    let provider = crate::backend::providers::get_provider(provider_id)?;
    let current_key = install_key(provider.id, provider.pinned_version);
    if current_key.is_empty() || comparable(&current_key) == saved_key {
        return None;
    }
    let current = current_for(provider.id)?;
    // Only the current pin's own shared install: the legacy fallback of `find_installed` is not a newer CLI.
    let in_current = comparable(&current.to_string_lossy()).starts_with(&format!("{root}/{}/{}/", provider.id, comparable(&current_key)));
    (in_current && current.is_file()).then(|| current.to_string_lossy().into_owned())
}

/// [`refreshed_managed_cli`] for the running srv: `cmd` as saved, or the current pin's install in its place.
pub fn refresh_saved_cli(cmd: &str) -> String {
    let Some(paths) = DataPaths::from_env() else { return cmd.to_string() };
    let shared_cli = shared_cli_root(&paths);
    refreshed_managed_cli(&shared_cli, cmd, |provider_id| find_installed_for_provider(&paths, provider_id)).unwrap_or_else(|| cmd.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Make `<root>/<rel>` an empty file, and return it.
    fn touch(root: &Path, rel: &str) -> PathBuf {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"").unwrap();
        path
    }

    /// A pane saved the CLI's path under the old pin; the upgrade moved the pin and the old folder is still there. The restart
    /// must run the current pin's install, and nothing else is rewritten.
    #[test]
    fn a_saved_path_in_the_old_pin_s_folder_becomes_the_current_pins_install() {
        let tmp = tempfile::tempdir().unwrap();
        let shared_cli = tmp.path().join("shared").join("cli");
        let pin = crate::backend::providers::get_provider("claude").unwrap().pinned_version;
        let bin = |version: &str| format!("claude/{version}/node_modules/.bin/claude");
        let old_bin = touch(&shared_cli, &bin("2.1.100"));
        let current_bin = touch(&shared_cli, &bin(pin));
        let find = |_: &str| Some(current_bin.clone());

        let got = refreshed_managed_cli(&shared_cli, &old_bin.to_string_lossy(), find);
        assert_eq!(got, Some(current_bin.to_string_lossy().into_owned()), "the old pin's path runs the current pin");
        // Already the current pin: nothing to change.
        assert_eq!(refreshed_managed_cli(&shared_cli, &current_bin.to_string_lossy(), find), None);
        // The person's own copy or a system one is never rewritten.
        assert_eq!(refreshed_managed_cli(&shared_cli, "/usr/local/bin/claude", find), None);
        assert_eq!(refreshed_managed_cli(&shared_cli, "claude", find), None);
        // No complete install of the current pin yet (the lookup finds nothing, or only the legacy folder): the saved path stays.
        assert_eq!(refreshed_managed_cli(&shared_cli, &old_bin.to_string_lossy(), |_| None), None);
        let legacy = touch(tmp.path(), "home/instances/v1/cli/claude/node_modules/.bin/claude");
        assert_eq!(refreshed_managed_cli(&shared_cli, &old_bin.to_string_lossy(), |_| Some(legacy.clone())), None, "the legacy folder is not a newer CLI");
    }
}
