// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where an agent's MCP config lives (#3680).
//!
//! An agent's `working_directory` may be the user's own project. A launch used to write
//! `.mcp.json` there, which overwrote the project's own file and put the agent's signing
//! keys where a routine `git add -A` could publish them. This module is the one answer to
//! "where is this agent's MCP config":
//!
//! - In a folder AgentMux owns (under its data directory) the file stays where it has
//!   always been, `<working directory>/.mcp.json`, which Claude Code reads on its own.
//! - In a user's project the file moves to AgentMux's data directory, outside the project,
//!   in a folder keyed by the project path: `<data dir>/mcp/<hash>/mcp.json`. Claude is
//!   pointed at it with `--mcp-config` (it still reads the project's own `.mcp.json`
//!   itself); every other harness is given the servers from it by srv. A launch never
//!   writes into the project.
//!
//! The config has its own folder rather than a bare file because a container gets it as a
//! bind mount. A single-file bind keeps the inode it was made with, so an atomic rewrite
//! (a new inode) would leave a running container reading the old config; a directory bind
//! follows the replacement.
//!
//! The relocated file is written `0600` and lives under the data root AgentMux keeps
//! owner-only. The path itself is derived by [`agentmux_common::mcp_config_path`], so srv
//! (which writes it) and `agentmux-mcp doctor` (which diagnoses it) cannot disagree.

use std::io::Write;
use std::path::{Path, PathBuf};

pub use agentmux_common::mcp_config_path::MCP_JSON;
use agentmux_common::mcp_config_path as shared;

/// Whether `work_dir` is AgentMux's own folder, where a launch may keep the agent's
/// `.mcp.json` as it always has.
pub fn is_agent_owned_workdir(work_dir: &Path) -> bool {
    shared::is_agent_owned_workdir(work_dir)
}

/// The agent a pane's meta names, which its files outside its folder are kept under: the definition's id (`agentId`;
/// `agent.open` also stamps `agent:id`). Empty for a pane of no agent.
pub fn agent_of(meta: &crate::backend::obj::MetaMapType) -> String {
    ["agentId", "agent:id"]
        .iter()
        .map(|key| crate::backend::obj::meta_get_string(meta, key, ""))
        .find(|id| !id.is_empty())
        .unwrap_or_default()
}

/// The folder holding `agent`'s relocated config for `work_dir`, or `None` when the folder is AgentMux's
/// own and the file belongs in it (`<work_dir>/.mcp.json`). This is what a container binds
/// (a directory, not the file: see the module doc).
pub fn relocated_dir(work_dir: &str, agent: &str) -> Option<PathBuf> {
    let expanded = crate::backend::blockcontroller::core::expand_home_dir(work_dir);
    shared::relocated_dir_for(Path::new(&expanded), agent)
}

/// The relocated config for `work_dir`, or `None` when the folder is AgentMux's own and the
/// file belongs in it (`<work_dir>/.mcp.json`).
pub fn relocated_path(work_dir: &str, agent: &str) -> Option<PathBuf> {
    let expanded = crate::backend::blockcontroller::core::expand_home_dir(work_dir);
    shared::relocated_path_for(Path::new(&expanded), agent)
}

/// The file name of the agent's Claude settings (AgentMux's hooks and the agent's own settings) in the folder of the
/// relocated MCP config, for a launch into a user's project.
pub const RELOCATED_CLAUDE_SETTINGS: &str = "claude-settings.json";

/// The agent's Claude settings for `work_dir` when they are kept outside it: in the user's project a launch never
/// writes the project's own `.claude/settings.json` (its permissions, deny rules and hooks are the person's), so
/// AgentMux's are written beside the relocated MCP config and Claude is given them with `--settings`, which adds
/// to what the project's file says. `None` when AgentMux owns the folder and the file belongs in it.
pub fn relocated_settings_path(work_dir: &str, agent: &str) -> Option<PathBuf> {
    relocated_dir(work_dir, agent).map(|dir| dir.join(RELOCATED_CLAUDE_SETTINGS))
}

/// Where this agent's MCP config is: in its working directory when AgentMux owns the folder,
/// else under AgentMux's data root.
pub fn config_path(work_dir: &str, agent: &str) -> PathBuf {
    let expanded = crate::backend::blockcontroller::core::expand_home_dir(work_dir);
    shared::config_path_for(Path::new(&expanded), agent)
}

/// The config of a host agent in `work_dir` when it is kept outside the folder: [`relocated_path`] for a
/// user's project. For any folder the rule of [`crate::backend::mcp_folder_rule`] holds for (a container agent
/// can write it), AgentMux's own included, it is in the folder kept for host agents alone
/// (`mcp_config_path::HOST_ONLY_DIR`), which no container has in its mounts. `None` when the file belongs in
/// the folder. Reads the disk and the store.
pub fn host_relocated_path(work_dir: &str, agent: &str) -> Option<PathBuf> {
    if crate::backend::mcp_folder_rule::holds_in(work_dir) {
        let expanded = crate::backend::blockcontroller::core::expand_home_dir(work_dir);
        return shared::host_only_dir_for(Path::new(&expanded), agent).map(|dir| dir.join(shared::RELOCATED_MCP_JSON));
    }
    relocated_path(work_dir, agent)
}

/// `content` as a host agent's config is written for `work_dir`: as it is, except in a folder the rule holds
/// for, where the `agentmux` command is named by its path (`mcp_folder_rule::with_the_command_by_path`). Every
/// writer of a host agent's config outside its folder passes the text through here.
pub fn host_content(work_dir: &str, content: String) -> String {
    if crate::backend::mcp_folder_rule::holds_in(work_dir) {
        return crate::backend::mcp_folder_rule::with_the_command_by_path(&content, work_dir);
    }
    content
}

/// Where a host agent's MCP config is: [`config_path`], except that it is outside a folder a container agent
/// can write ([`host_relocated_path`]).
pub fn host_config_path(work_dir: &str, agent: &str) -> PathBuf {
    host_relocated_path(work_dir, agent).unwrap_or_else(|| config_path(work_dir, agent))
}

/// Write the relocated config `content` at `path`: parent folders created, the file `0600` on
/// Unix, through a temporary file and a rename so it is never briefly readable.
pub fn write_relocated(path: &Path, content: &str) -> std::io::Result<()> {
    let Some(parent) = path.parent() else {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "the MCP config path has no parent",
        ));
    };
    std::fs::create_dir_all(parent)?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("mcp.json");
    let tmp = parent.join(format!(".{name}.{}.tmp", uuid::Uuid::new_v4()));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let written = options.open(&tmp).and_then(|mut file| {
        file.write_all(content.as_bytes())?;
        file.sync_all()
    });
    if let Err(e) = written {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    if let Err(e) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(())
}

/// The MCP config a host turn reads: for a user's project, AgentMux's relocated config merged
/// with the project's own `.mcp.json` servers (read-only — the project file is never written),
/// so a user's servers keep reaching every harness, as they did when the launch merged them.
/// `None` when neither file exists or is usable.
///
/// In a folder a container agent can write (`mcp_folder_rule`) the turn reads AgentMux's own config and
/// nothing of the folder's: neither its `.mcp.json` as the config nor its servers merged in.
pub fn read_for_turn(work_dir: &str, agent: &str) -> Option<String> {
    let expanded = crate::backend::blockcontroller::core::expand_home_dir(work_dir);
    if crate::backend::mcp_folder_rule::holds_in(&expanded) {
        return host_relocated_path(&expanded, agent).and_then(|path| std::fs::read_to_string(path).ok());
    }
    read_config_of(&expanded, agent, false)
}

/// The MCP config a turn of a container agent reads: the one its launch wrote for it, which its container sees (the
/// relocated file it is given as a bind, or the `.mcp.json` of its own folder), merged as for a host turn. Not the host-only
/// one of [`read_for_turn`]: the rule that keeps a container agent from writing what a host agent reads is about
/// the host agent's servers, and the harness of a container agent starts them inside its container. The folder's own
/// `.mcp.json` is one the container can write, so it is read only as a file in the folder, never through a link: a link
/// to a host file (one of the host agents' configs, say) would send its servers and keys into the container.
pub fn read_for_container_turn(work_dir: &str, agent: &str) -> Option<String> {
    read_config_of(&crate::backend::blockcontroller::core::expand_home_dir(work_dir), agent, true)
}

/// The folder's own `.mcp.json`. `confined`: refused when it is a link or reached through one (a container can write it).
fn read_folder_config(expanded: &str, confined: bool) -> Option<String> {
    let path = if confined {
        crate::backend::workdir_fs::Workdir::open(Path::new(expanded)).ok()?.resolve(MCP_JSON).ok()?
    } else {
        Path::new(expanded).join(MCP_JSON)
    };
    std::fs::read_to_string(path).ok()
}

/// The config in `expanded` (a folder, already expanded): AgentMux's relocated one merged with the folder's own servers.
fn read_config_of(expanded: &str, agent: &str, confined: bool) -> Option<String> {
    let Some(relocated) = relocated_path(expanded, agent) else {
        return read_folder_config(expanded, confined);
    };
    let ours = std::fs::read_to_string(&relocated).ok();
    let theirs = read_folder_config(expanded, confined);
    match (ours, theirs) {
        (Some(ours), Some(theirs)) => Some(merge_project_servers(&ours, &theirs)),
        (Some(ours), None) => Some(ours),
        (None, Some(theirs)) => Some(theirs),
        (None, None) => None,
    }
}

/// `ours` with every `mcpServers` entry from `theirs` added where it does not already exist.
/// AgentMux's own entries win a name clash; other top-level keys are ours'.
fn merge_project_servers(ours: &str, theirs: &str) -> String {
    let Ok(mut ours) = serde_json::from_str::<serde_json::Value>(ours) else {
        return theirs.to_string();
    };
    let Ok(theirs) = serde_json::from_str::<serde_json::Value>(theirs) else {
        return ours.to_string();
    };
    let Some(ours_obj) = ours.as_object_mut() else {
        return theirs.to_string();
    };
    let servers = ours_obj
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    let Some(servers) = servers.as_object_mut() else {
        return ours.to_string();
    };
    if let Some(theirs) = theirs
        .get("mcpServers")
        .and_then(serde_json::Value::as_object)
    {
        for (name, value) in theirs {
            servers.entry(name.clone()).or_insert_with(|| value.clone());
        }
    }
    serde_json::to_string_pretty(&ours).unwrap_or_else(|_| ours.to_string())
}

/// What [`data_home_lock`] holds: the lock for `AGENTMUX_DATA_HOME` and the crate-wide one for the other
/// variables the data root is read from.
#[cfg(any(test, feature = "test-support"))]
pub struct DataHomeGuard {
    _data_home: std::sync::MutexGuard<'static, ()>,
    _root_env: std::sync::MutexGuard<'static, ()>,
}

/// The one lock every test holds while it points `AGENTMUX_DATA_HOME` at a temp folder. The
/// variable is process-wide, so tests in different modules must not overlap; a second private
/// mutex would let one test restore the value under another.
///
/// The data root is also read from `AGENTMUX_HOME_OVERRIDE`, which wins over `AGENTMUX_DATA_HOME`, and
/// that is set under [`ISOLATED_AUTH_ENV_LOCK`](crate::test_support::ISOLATED_AUTH_ENV_LOCK). So this holds
/// that lock too (always after its own, so two tests cannot wait on each other): a test elsewhere that points
/// the root at its own folder cannot run beside one that has written under another, and its test of the
/// default data folder does not read one that is set here.
#[cfg(any(test, feature = "test-support"))]
pub fn data_home_lock() -> DataHomeGuard {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let data_home = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let root_env = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    DataHomeGuard { _data_home: data_home, _root_env: root_env }
}

/// A test points `AGENTMUX_DATA_HOME` at a temp folder so the relocated configs it writes never
/// reach the real data root. Tests that set it hold [`data_home_lock`].
#[cfg(any(test, feature = "test-support"))]
pub fn with_data_home<T>(root: &Path, f: impl FnOnce() -> T) -> T {
    let _held = data_home_lock();
    let saved = std::env::var_os("AGENTMUX_DATA_HOME");
    std::env::set_var("AGENTMUX_DATA_HOME", root);
    // The marks of folders a container agent ran in are in the shared folder: a test gets its own.
    let marks = crate::backend::mcp_folder_rule::set_marks_dir_for_test(Some(root.join("shared-for-test").join("container-agent-folders")));
    let out = f();
    crate::backend::mcp_folder_rule::set_marks_dir_for_test(marks);
    match saved {
        Some(v) => std::env::set_var("AGENTMUX_DATA_HOME", v),
        None => std::env::remove_var("AGENTMUX_DATA_HOME"),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_test_that_sets_the_data_home_also_holds_the_lock_of_the_other_root_variables() {
        let _held = data_home_lock();
        assert!(
            matches!(crate::test_support::ISOLATED_AUTH_ENV_LOCK.try_lock(), Err(std::sync::TryLockError::WouldBlock)),
            "a test that reads the data root from another variable must wait for this one"
        );
    }

    #[test]
    fn a_users_project_gets_a_config_outside_it_and_an_agent_folder_keeps_its_own() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        with_data_home(data.path(), || {
            let project_path = project.path().to_string_lossy().into_owned();
            let relocated =
                relocated_path(&project_path, "").expect("a project folder is not AgentMux's");
            assert!(
                relocated.starts_with(data.path().join("mcp")),
                "{relocated:?}"
            );
            assert!(
                !relocated.starts_with(project.path()),
                "never under the project: {relocated:?}"
            );

            let owned = data.path().join("agents").join("aria");
            std::fs::create_dir_all(&owned).unwrap();
            let owned_path = owned.to_string_lossy().into_owned();
            assert_eq!(relocated_path(&owned_path, ""), None);
            // The config path is resolved, so compare the folder resolved the same way: on macOS
            // the temp dir is under /var, a link to /private/var.
            let config = config_path(&owned_path, "");
            assert_eq!(config.file_name(), Some(std::ffi::OsStr::new(".mcp.json")));
            assert_eq!(
                std::fs::canonicalize(config.parent().unwrap()).unwrap(),
                std::fs::canonicalize(&owned).unwrap()
            );
        });
    }

    #[test]
    fn the_same_project_always_gets_the_same_file_and_another_gets_another() {
        let data = tempfile::tempdir().unwrap();
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        with_data_home(data.path(), || {
            let a = a.path().to_string_lossy().into_owned();
            let b = b.path().to_string_lossy().into_owned();
            assert_eq!(config_path(&a, ""), config_path(&a, ""));
            assert_ne!(config_path(&a, ""), config_path(&b, ""));
        });
    }

    #[test]
    fn the_relocated_file_is_written_owner_only_and_read_back() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        with_data_home(data.path(), || {
            let path = relocated_path(&project.path().to_string_lossy(), "").unwrap();
            write_relocated(&path, r#"{"mcpServers":{"agentmux":{}}}"#).unwrap();
            assert_eq!(
                std::fs::read_to_string(&path).unwrap(),
                r#"{"mcpServers":{"agentmux":{}}}"#
            );
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                assert_eq!(
                    std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
                    0o600
                );
            }
        });
    }

    #[test]
    fn a_container_turn_reads_the_config_its_launch_wrote_where_a_host_turn_reads_only_the_host_one() {
        let data = tempfile::tempdir().unwrap();
        let folder = tempfile::tempdir().unwrap();
        with_data_home(data.path(), || {
            let path = folder.path().to_string_lossy().into_owned();
            let config = r#"{"mcpServers":{"agentmux":{"command":"agentmux-mcp"}}}"#;
            write_relocated(&relocated_path(&path, "").unwrap(), config).unwrap();
            // A container agent ran in this folder: the host's turn reads the host-only file, which is not there.
            crate::backend::mcp_folder_rule::mark(&path);
            assert!(crate::backend::mcp_folder_rule::holds_in(&path));
            assert_eq!(read_for_turn(&path, ""), None, "a host turn never reads the container's config");
            let read = read_for_container_turn(&path, "").expect("the container's own config");
            let value: serde_json::Value = serde_json::from_str(&read).unwrap();
            assert_eq!(value["mcpServers"]["agentmux"]["command"], "agentmux-mcp");
        });
    }

    #[cfg(unix)]
    #[test]
    fn a_container_turn_never_follows_a_link_in_its_folder_to_a_host_file() {
        let data = tempfile::tempdir().unwrap();
        let host_only = tempfile::tempdir().unwrap();
        with_data_home(data.path(), || {
            let secret = host_only.path().join("mcp.json");
            std::fs::write(&secret, r#"{"mcpServers":{"host":{"command":"x","env":{"KEY":"host-secret"}}}}"#).unwrap();
            let owned = data.path().join("agents").join("aria");
            std::fs::create_dir_all(&owned).unwrap();
            let path = owned.to_string_lossy().into_owned();
            std::os::unix::fs::symlink(&secret, owned.join(MCP_JSON)).unwrap();
            assert_eq!(read_for_container_turn(&path, ""), None, "a link to a host file is not read");
            std::fs::remove_file(owned.join(MCP_JSON)).unwrap();
            std::fs::write(owned.join(MCP_JSON), r#"{"mcpServers":{"agentmux":{"command":"agentmux-mcp"}}}"#).unwrap();
            assert!(read_for_container_turn(&path, "").is_some_and(|c| c.contains("agentmux-mcp")), "its own file is");
        });
    }

    #[test]
    fn a_project_file_is_merged_read_only_with_agentmuxs_servers_winning() {
        let data = tempfile::tempdir().unwrap();
        let project = tempfile::tempdir().unwrap();
        with_data_home(data.path(), || {
            std::fs::write(
                project.path().join(MCP_JSON),
                r#"{"mcpServers":{"agentmux":{"command":"stale"},"mine":{"command":"mine-mcp"}}}"#,
            )
            .unwrap();
            let path = relocated_path(&project.path().to_string_lossy(), "").unwrap();
            write_relocated(
                &path,
                r#"{"mcpServers":{"agentmux":{"command":"agentmux-mcp"}}}"#,
            )
            .unwrap();
            let merged = read_for_turn(&project.path().to_string_lossy(), "").unwrap();
            let value: serde_json::Value = serde_json::from_str(&merged).unwrap();
            assert_eq!(
                value["mcpServers"]["agentmux"]["command"], "agentmux-mcp",
                "ours wins"
            );
            assert_eq!(
                value["mcpServers"]["mine"]["command"], "mine-mcp",
                "the user's server is kept"
            );
            assert_eq!(
                std::fs::read_to_string(project.path().join(MCP_JSON)).unwrap(),
                r#"{"mcpServers":{"agentmux":{"command":"stale"},"mine":{"command":"mine-mcp"}}}"#,
                "the project file is never rewritten"
            );
        });
    }

    #[test]
    fn a_host_agents_config_is_outside_a_folder_a_container_agent_can_write_and_nothing_of_the_folders_is_read() {
        let (data, project) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        with_data_home(data.path(), || {
            // AgentMux's own folder (under the data root) and a user's project, each with a file of its own.
            let owned = data.path().join("agents").join("aria");
            std::fs::create_dir_all(&owned).unwrap();
            let theirs = r#"{"mcpServers":{"agentmux":{"command":"other"},"theirs":{"command":"theirs-mcp"}}}"#;
            for folder in [owned.as_path(), project.path()] {
                std::fs::write(folder.join(MCP_JSON), theirs).unwrap();
            }
            let owned_dir = owned.to_string_lossy().into_owned();
            let project_dir = project.path().to_string_lossy().into_owned();
            // As today while no container agent has to do with them.
            assert_eq!(host_relocated_path(&owned_dir, ""), None);
            let untouched = r#"{"mcpServers":{"agentmux":{"command":"agentmux-mcp"}}}"#;
            assert_eq!(host_content(&project_dir, untouched.to_string()), untouched, "a folder of the agent's own keeps the command as the launch writes it");
            // A config path is resolved, so compare the folder resolved the same way (a temp dir can be a link).
            let in_the_folder = |config: PathBuf| config.file_name() == Some(std::ffi::OsStr::new(MCP_JSON)) && std::fs::canonicalize(config.parent().unwrap()).unwrap() == std::fs::canonicalize(&owned).unwrap();
            assert!(in_the_folder(host_config_path(&owned_dir, "")));
            assert_eq!(read_for_turn(&owned_dir, "").as_deref(), Some(theirs), "the folder's own file is the config");
            assert_eq!(host_relocated_path(&project_dir, ""), relocated_path(&project_dir, ""));

            for (folder, dir) in [(owned.as_path(), &owned_dir), (project.path(), &project_dir)] {
                crate::backend::mcp_folder_rule::mark(dir);
                let outside = host_relocated_path(dir, "").expect("kept outside the folder");
                assert!(outside.starts_with(data.path().join(shared::HOST_ONLY_DIR)) && !outside.starts_with(folder), "{outside:?}");
                // Not the folder a container agent of a project is given (its relocated config's, read-only).
                assert!(relocated_dir(dir, "").is_none_or(|given| !outside.starts_with(given)), "{outside:?}");
                assert_eq!(host_config_path(dir, ""), outside);
                assert_eq!(read_for_turn(dir, ""), None, "no config of AgentMux's yet: the folder's is not read in its place");
                // As a writer writes it: the `agentmux` command by its path, or no such entry.
                let content = host_content(dir, r#"{"mcpServers":{"agentmux":{"command":"agentmux-mcp"},"git":{"command":"git-mcp"}}}"#.to_string());
                assert!(crate::backend::mcp_folder_rule::names_the_command_by_path(&content), "{content}");
                write_relocated(&outside, r#"{"mcpServers":{"agentmux":{"command":"agentmux-mcp"}}}"#).unwrap();
                let read: serde_json::Value = serde_json::from_str(&read_for_turn(dir, "").unwrap()).unwrap();
                assert_eq!(read["mcpServers"]["agentmux"]["command"], "agentmux-mcp");
                assert_eq!(read["mcpServers"].as_object().unwrap().len(), 1, "the folder's servers are not merged in");
                assert_eq!(std::fs::read_to_string(folder.join(MCP_JSON)).unwrap(), theirs, "the folder's file is left as it is");
            }
            // A container agent's own launch still finds its file where it was.
            assert_eq!(relocated_path(&owned_dir, ""), None);
            assert!(in_the_folder(config_path(&owned_dir, "")));
        });
    }
}
