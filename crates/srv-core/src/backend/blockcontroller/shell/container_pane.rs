// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//! A container agent's Shell drawer runs in its container, never on the host.
//!
//! The drawer's shell is a sub-block of the agent's pane. When that pane belongs to a container agent
//! (`agentMode` "container"), the shell is `docker exec -it <container> ... bash` in the agent's workspace
//! mount, with the installed CLIs on `PATH`, so what the person types runs where the agent's own commands run. The CLI is pointed at the
//! daemon the container manager found (`DOCKER_HOST`; a Podman socket speaks Docker's API), not at whatever
//! context the CLI would pick. If docker or the container is not there, the exec fails and says so in the
//! terminal: it never falls back to a host shell. An explicit SSH or WSL connection on the shell wins over this.

use std::ffi::OsString;
use std::path::PathBuf;

use portable_pty::CommandBuilder;

use crate::backend::container::acp_start::harness_argv;
use crate::backend::container::{container_of_meta, CONTAINER_WORKSPACE_DIR};
use crate::backend::obj;
use crate::backend::storage::store::Store;

/// The container a shell sub-block belongs in: that of the container agent whose pane is its parent.
pub(super) fn container_for(store: &Store, block_id: &str) -> Option<String> {
    let block = store.get::<obj::Block>(block_id).ok().flatten()?;
    let parent = store.get::<obj::Block>(block.parentoref.strip_prefix("block:")?).ok().flatten()?;
    container_of_meta(&parent.meta)
}

/// The shell's own `cmd:env` (the identity an agent's `PtyShell` child may carry), less the names that are
/// host paths and so mean nothing in a container. Passed by name: the value travels in the `docker` process's
/// environment, never its argv, where `ps` and `docker top` would show it.
fn carried_env(env: &std::collections::HashMap<String, String>) -> Vec<(&str, &str)> {
    let mut out: Vec<_> = env
        .iter()
        .filter(|(k, _)| !crate::backend::agent_env_scope::host_only(k))
        .map(|(k, v)| (k.as_str(), v.as_str()))
        .collect();
    out.sort_unstable();
    out
}

fn exec_args(container: &str, carried: &[(&str, &str)]) -> Vec<String> {
    let mut args: Vec<String> = ["exec", "-it", "-w", CONTAINER_WORKSPACE_DIR, "-e", "TERM=xterm-256color", "-e", "COLORTERM=truecolor"]
        .map(String::from)
        .to_vec();
    for (name, _) in carried {
        args.extend(["-e".to_string(), name.to_string()]);
    }
    args.push(container.to_string());
    // `docker exec` gives the image's own `PATH` alone. The installed CLIs have folders of their own, which a turn
    // appends too: without them `claude auth login` is not found here.
    args.extend(harness_argv("bash", &[]));
    args
}

/// The `docker` to start. Given a bare name on Windows, the terminal library takes the first file on `PATH` called exactly
/// that, and Docker Desktop keeps a shell script named `docker` beside `docker.exe`, which Windows cannot start. So the
/// `.exe` is looked for by its whole name; elsewhere the bare name is right.
fn docker_program(windows: bool, path_var: &str) -> OsString {
    if !windows {
        return "docker".into();
    }
    agentmux_common::find_on_path("docker.exe", path_var).into_iter().next().map_or_else(|| "docker.exe".into(), PathBuf::into_os_string)
}

/// `docker exec` into `container`, run on a PTY like an SSH pane's `ssh`.
pub(super) fn command(container: &str, block_id: &str, env: &std::collections::HashMap<String, String>) -> CommandBuilder {
    tracing::info!(block_id, container, "container shell spawn");
    let carried = carried_env(env);
    let mut c = CommandBuilder::new("docker");
    // Looked for on the `PATH` this command starts with, as the terminal library would.
    let path = c.get_env("PATH").map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    c.get_argv_mut()[0] = docker_program(cfg!(windows), &path);
    c.args(exec_args(container, &carried));
    crate::backend::pane_env::sanitize_pty_command(&mut c);
    for (name, value) in carried {
        c.env(name, value);
    }
    if let Some(host) = crate::backend::container::runtime::docker_host_in_use() {
        // A set context beats DOCKER_HOST, so it goes.
        c.env_remove("DOCKER_CONTEXT");
        c.env("DOCKER_HOST", host);
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::obj::MetaMapType;

    fn meta(pairs: &[(&str, &str)]) -> MetaMapType {
        pairs.iter().map(|(k, v)| (k.to_string(), serde_json::json!(v))).collect()
    }

    #[test]
    fn a_container_agents_pane_names_its_container() {
        let m = meta(&[("agentMode", "container"), ("agentId", "3f2a-agent")]);
        assert_eq!(container_of_meta(&m).as_deref(), Some("agentmux-3f2a-agent"));
    }

    #[test]
    fn a_native_agent_or_a_pane_with_no_agent_gets_no_container() {
        assert_eq!(container_of_meta(&meta(&[("agentMode", "native"), ("agentId", "a")])), None);
        assert_eq!(container_of_meta(&meta(&[("agentId", "a")])), None);
        assert_eq!(container_of_meta(&meta(&[("agentMode", "container")])), None);
    }

    fn block(store: &Store, parent: &str, meta: MetaMapType) -> String {
        let oid = uuid::Uuid::new_v4().to_string();
        let mut b = obj::Block { oid: oid.clone(), parentoref: parent.to_string(), version: 1, runtimeopts: None, stickers: None, meta, subblockids: None };
        store.insert(&mut b).unwrap();
        oid
    }

    /// The drawer's shell is a sub-block of the agent's pane: a container agent's gets the container, a
    /// native agent's and a plain pane's do not.
    #[test]
    fn the_shell_sub_block_of_a_container_agents_pane_runs_in_its_container() {
        let store = Store::open_in_memory().unwrap();
        let container_pane = block(&store, "tab:t1", meta(&[("view", "agent"), ("agentMode", "container"), ("agentId", "a1")]));
        let native_pane = block(&store, "tab:t1", meta(&[("view", "agent"), ("agentMode", "native"), ("agentId", "a2")]));
        let shell_of = |pane: &str| block(&store, &format!("block:{pane}"), meta(&[("view", "term"), ("controller", "shell")]));
        assert_eq!(container_for(&store, &shell_of(&container_pane)).as_deref(), Some("agentmux-a1"));
        assert_eq!(container_for(&store, &shell_of(&native_pane)), None);
        assert_eq!(container_for(&store, &block(&store, "tab:t1", meta(&[("view", "term")]))), None, "a pane in a tab is not a drawer shell");
    }

    /// Docker Desktop puts a shell script named `docker` in the folder that holds `docker.exe`. Windows cannot start the
    /// script ("%1 is not a valid Win32 application"), so the drawer did not open.
    #[test]
    fn on_windows_the_exe_is_started_not_the_script_beside_it() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["docker", "docker.exe"] {
            let file = dir.path().join(name);
            std::fs::write(&file, "").unwrap();
            #[cfg(unix)]
            std::fs::set_permissions(&file, <std::fs::Permissions as std::os::unix::fs::PermissionsExt>::from_mode(0o755)).unwrap();
        }
        let path = dir.path().to_str().unwrap();
        assert_eq!(docker_program(true, path), dir.path().join("docker.exe").into_os_string());
        assert_eq!(docker_program(false, path), OsString::from("docker"), "elsewhere the bare name, as before");
    }

    #[test]
    fn the_shell_is_an_interactive_exec_in_the_workspace_mount() {
        let args = exec_args("agentmux-x", &[]);
        assert_eq!(&args[..4], ["exec", "-it", "-w", "/workspace"]);
        assert_eq!(args.last().map(String::as_str), Some("bash"), "an interactive bash, last");
    }

    /// `docker exec` gives the image's own `PATH` alone, and the CLIs are not on it: `claude auth login`, which the
    /// pane asks for, was not found.
    #[test]
    fn the_shell_finds_the_installed_clis_after_the_images_own_path() {
        let args = exec_args("agentmux-x", &[]);
        let script = format!(r#"PATH="$PATH:{}"; export PATH; exec "$@""#, crate::backend::container::cli::cli_path_dirs());
        let from_container: Vec<&str> = args.iter().map(String::as_str).skip_while(|a| *a != "agentmux-x").collect();
        assert_eq!(from_container, ["agentmux-x", "sh", "-c", script.as_str(), "agentmux-harness", "bash"]);
    }

    #[test]
    fn the_shells_identity_env_goes_in_by_name_never_by_value() {
        let env = std::collections::HashMap::from([("AGENTMUX_AGENT_ID".to_string(), "a1".to_string()), ("AGENTMUX_AGENT_TOKEN".to_string(), "s3cret".to_string())]);
        let carried = carried_env(&env);
        let args = exec_args("agentmux-x", &carried);
        assert!(args.iter().any(|a| a == "AGENTMUX_AGENT_ID"), "{args:?}");
        assert!(!args.iter().any(|a| a.contains("a1") || a.contains("s3cret")), "no value in argv: {args:?}");
        assert_eq!(args.last().map(String::as_str), Some("bash"));
    }
}
