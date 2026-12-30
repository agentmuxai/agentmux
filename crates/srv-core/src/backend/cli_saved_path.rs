// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The CLI an agent's saved launch path should run now.
//!
//! A pane stores the absolute path of the CLI it was opened with, and every later start of the agent (a resume after srv
//! restarts, a message to a stopped agent, `Agents` start, a model or account change) runs from that path without looking
//! the CLI up again. When an upgrade has moved a provider's pin, the old pin's folder is still on disk, so the agent kept
//! running the old CLI. Every controller asks here just before it starts a process: a path inside AgentMux's own shared
//! install of a provider, on a pin other than the current one, is answered with the current pin's install, installed first
//! when it is missing. Any other path (the person's own copy, a system one, a custom harness) is left as it is. If the
//! current pin cannot be installed, the agent starts on the old one and its pane says so.

use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use agentmux_common::DataPaths;
use serde_json::Value;

use super::cli_install::{find_installed_for_provider, install_key, shared_cli_root, NpmInstallRequest};
use super::cli_notice::{self, InstallState};
use super::providers::ProviderConfig;
use super::storage::filestore::FileStore;
use super::storage::store::Store;

/// How long an agent's start waits for the pinned CLI to be installed. The install goes on after it; the next start finds it.
const INSTALL_WAIT: Duration = Duration::from_secs(120);

/// Where a pane's notices go, when the controller has the stores for them.
#[derive(Clone, Copy)]
pub struct PaneHandles<'a> {
    pub broker: Option<&'a Arc<crate::backend::mps::Broker>>,
    pub filestore: Option<&'a Arc<FileStore>>,
    pub mstore: Option<&'a Arc<Store>>,
    pub block_id: &'a str,
}

impl PaneHandles<'_> {
    fn say(&self, frame: &Value) {
        if let (Some(broker), Some(filestore), Some(mstore)) = (self.broker, self.filestore, self.mstore) {
            cli_notice::append_to_pane(broker, filestore, mstore, self.block_id, frame);
        }
    }
}

/// `path` with `/` separators and in lower case, to compare two paths the way Windows does.
fn comparable(path: &str) -> String {
    path.replace('\\', "/").to_lowercase()
}

/// The provider whose old pin `cmd` runs: `cmd` is inside AgentMux's shared CLI installs (`shared_cli`) under a pin that is not
/// the current one.
fn stale_managed(shared_cli: &Path, cmd: &str) -> Option<&'static ProviderConfig> {
    let root = comparable(&shared_cli.to_string_lossy());
    let saved = comparable(cmd);
    let rest = saved.strip_prefix(&format!("{}/", root.trim_end_matches('/')))?;
    let mut parts = rest.split('/');
    let (provider_id, saved_key) = (parts.next()?, parts.next()?);
    let provider = crate::backend::providers::get_provider(provider_id)?;
    let current_key = install_key(provider.id, provider.pinned_version);
    (!current_key.is_empty() && comparable(&current_key) != saved_key).then_some(provider)
}

/// The current pin's own complete install of `provider`, as `find` reports it: not the legacy folder, which is not a newer CLI.
fn current_install(shared_cli: &Path, provider: &ProviderConfig, find: &impl Fn(&str) -> Option<PathBuf>) -> Option<String> {
    let current = find(provider.id)?;
    let root = comparable(&shared_cli.to_string_lossy());
    let key = comparable(&install_key(provider.id, provider.pinned_version));
    let in_current = comparable(&current.to_string_lossy()).starts_with(&format!("{root}/{}/{key}/", provider.id));
    (in_current && current.is_file()).then(|| current.to_string_lossy().into_owned())
}

/// `cmd` as saved, or the current pin's install in its place, installing it with `install` when it is not there. `say` gets the
/// pane notices of an install. `find` answers the CLI of the provider's current pin, as [`find_installed_for_provider`].
fn pinned_cli(
    shared_cli: &Path,
    cmd: &str,
    find: impl Fn(&str) -> Option<PathBuf>,
    install: impl FnOnce(&'static ProviderConfig) -> Result<(), String>,
    say: impl Fn(&Value),
) -> String {
    let Some(provider) = stale_managed(shared_cli, cmd) else { return cmd.to_string() };
    if let Some(current) = current_install(shared_cli, provider, &find) {
        return current;
    }
    let install_id = uuid::Uuid::new_v4().to_string();
    let notice = |state, error: Option<&str>| {
        say(&cli_notice::install_frame(&install_id, provider.id, provider.pinned_version, state, None, error));
    };
    notice(InstallState::Installing, None);
    let installed = install(provider).and_then(|()| current_install(shared_cli, provider, &find).ok_or_else(|| "the install finished without the CLI".to_string()));
    match installed {
        Ok(current) => {
            notice(InstallState::Installed, None);
            current
        }
        Err(error) => {
            tracing::warn!(provider = provider.id, pinned_version = provider.pinned_version, %error, old = %cmd, "the pinned CLI could not be installed: starting on the old one");
            notice(InstallState::Failed, Some(&format!("{error}. This agent starts on the older copy for now.")));
            cmd.to_string()
        }
    }
}

/// Install `provider`'s pinned CLI and wait for it, at most `wait`. It runs on a thread of its own, so it goes on if the wait
/// runs out.
fn install_and_wait(paths: DataPaths, provider: &'static ProviderConfig, wait: Duration) -> Result<(), String> {
    let (done, finished) = mpsc::channel();
    std::thread::Builder::new()
        .name("cli-pin-at-start".into())
        .spawn(move || {
            let _ = done.send(install_pin(&paths, provider));
        })
        .map_err(|e| format!("the install could not be started: {e}"))?;
    let wait_for = move || finished.recv_timeout(wait).unwrap_or_else(|_| Err("the install is still running".to_string()));
    // A start runs on a runtime worker; give it up while waiting, where the runtime can take it back.
    match tokio::runtime::Handle::try_current() {
        Ok(handle) if handle.runtime_flavor() == tokio::runtime::RuntimeFlavor::MultiThread => tokio::task::block_in_place(wait_for),
        _ => wait_for(),
    }
}

/// The install itself, on the calling thread: an npm package, or a managed download or Python environment.
fn install_pin(paths: &DataPaths, provider: &'static ProviderConfig) -> Result<(), String> {
    if crate::backend::cli_download::is_managed_install(provider.id) {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
        let cancel = std::sync::atomic::AtomicBool::new(false);
        return runtime
            .block_on(crate::backend::cli_download::install_managed_cli(paths, provider.id, &|_, _| {}, &cancel))
            .map(|_| ())
            .map_err(|e| e.to_string());
    }
    let request = NpmInstallRequest {
        provider_id: provider.id.to_string(),
        npm_package: provider.npm_package.to_string(),
        pinned_version: provider.pinned_version.to_string(),
        cli_command: provider.cli_command.to_string(),
        background: false,
    };
    crate::backend::cli_install::install_pinned_cli(paths, &request, &|_, _| {}).map(|_| ()).map_err(|e| e.to_string())
}

/// The CLI to start for an agent whose pane saved `cmd`, in the running srv. Call it just before the process is started.
pub fn cli_for_start(cmd: &str, pane: PaneHandles<'_>) -> String {
    let Some(paths) = DataPaths::from_env() else { return cmd.to_string() };
    let shared_cli = shared_cli_root(&paths);
    pinned_cli(
        &shared_cli,
        cmd,
        |provider_id| find_installed_for_provider(&paths, provider_id),
        |provider| install_and_wait(paths.clone(), provider, INSTALL_WAIT),
        |frame| pane.say(frame),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// Make `<root>/<rel>` an empty file, and return it.
    fn touch(root: &Path, rel: &str) -> PathBuf {
        let path = root.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"").unwrap();
        path
    }

    fn pin() -> &'static str {
        crate::backend::providers::get_provider("claude").unwrap().pinned_version
    }

    fn bin(version: &str) -> String {
        format!("claude/{version}/node_modules/.bin/claude")
    }

    /// The frames' states, in the order they were said.
    fn states(said: &RefCell<Vec<Value>>) -> Vec<String> {
        said.borrow().iter().map(|f| f["state"].as_str().unwrap_or_default().to_string()).collect()
    }

    /// A pane saved the CLI's path under the old pin and the current one is installed: every start runs the current pin, with
    /// no install and no notice.
    #[test]
    fn a_saved_path_in_the_old_pin_s_folder_becomes_the_current_pins_install() {
        let tmp = tempfile::tempdir().unwrap();
        let shared_cli = tmp.path().join("shared").join("cli");
        let old = touch(&shared_cli, &bin("2.1.100"));
        let current = touch(&shared_cli, &bin(pin()));
        let said = RefCell::new(Vec::new());
        let got = pinned_cli(&shared_cli, &old.to_string_lossy(), |_| Some(current.clone()), |_| panic!("nothing to install"), |f| said.borrow_mut().push(f.clone()));
        assert_eq!(got, current.to_string_lossy());
        assert!(said.borrow().is_empty());
    }

    #[test]
    fn a_missing_pin_is_installed_before_the_start() {
        let tmp = tempfile::tempdir().unwrap();
        let shared_cli = tmp.path().join("shared").join("cli");
        let old = touch(&shared_cli, &bin("2.1.100"));
        let current = shared_cli.join(bin(pin()));
        let installed = Cell::new(false);
        let said = RefCell::new(Vec::new());
        let got = pinned_cli(
            &shared_cli,
            &old.to_string_lossy(),
            |_| installed.get().then(|| current.clone()),
            |provider| {
                assert_eq!(provider.id, "claude");
                touch(&shared_cli, &bin(pin()));
                installed.set(true);
                Ok(())
            },
            |f| said.borrow_mut().push(f.clone()),
        );
        assert_eq!(got, current.to_string_lossy());
        assert_eq!(states(&said), ["installing", "installed"]);
    }

    #[test]
    fn a_pin_that_cannot_be_installed_leaves_the_old_copy_running_and_the_pane_says_so() {
        let tmp = tempfile::tempdir().unwrap();
        let shared_cli = tmp.path().join("shared").join("cli");
        let old = touch(&shared_cli, &bin("2.1.100"));
        let said = RefCell::new(Vec::new());
        let got = pinned_cli(&shared_cli, &old.to_string_lossy(), |_| None, |_| Err("no network".to_string()), |f| said.borrow_mut().push(f.clone()));
        assert_eq!(got, old.to_string_lossy(), "the agent still starts");
        assert_eq!(states(&said), ["installing", "failed"]);
        let error = said.borrow()[1]["error"].as_str().unwrap_or_default().to_string();
        assert!(error.contains("no network") && error.contains("older copy"), "{error}");
    }

    #[test]
    fn a_path_of_the_persons_own_or_the_current_pin_is_never_changed_or_installed() {
        let tmp = tempfile::tempdir().unwrap();
        let shared_cli = tmp.path().join("shared").join("cli");
        let current = touch(&shared_cli, &bin(pin()));
        let elsewhere = touch(tmp.path(), "tools/claude");
        for cmd in ["/usr/local/bin/claude".to_string(), "claude".to_string(), elsewhere.to_string_lossy().into_owned(), current.to_string_lossy().into_owned()] {
            let got = pinned_cli(&shared_cli, &cmd, |_| Some(current.clone()), |_| panic!("nothing to install for {cmd}"), |_| panic!("nothing to say for {cmd}"));
            assert_eq!(got, cmd);
        }
    }

    /// The legacy per-version folder is not a newer CLI, so it is not taken for the current pin's install.
    #[test]
    fn the_legacy_folder_is_not_taken_for_the_current_pin() {
        let tmp = tempfile::tempdir().unwrap();
        let shared_cli = tmp.path().join("shared").join("cli");
        let old = touch(&shared_cli, &bin("2.1.100"));
        let legacy = touch(tmp.path(), "home/instances/v1/cli/claude/node_modules/.bin/claude");
        let got = pinned_cli(&shared_cli, &old.to_string_lossy(), |_| Some(legacy.clone()), |_| Ok(()), |_| {});
        assert_eq!(got, old.to_string_lossy());
    }
}
