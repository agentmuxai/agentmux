// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `agentmux` server in a Muse agent's workspace `.mcp.json`, given the agent's `AGENTMUX_*` variables by reference.
//!
//! `muse serve` in a trusted workspace loads the workspace's own `.mcp.json` itself. When that file holds AgentMux's server
//! (the same program and agent id), the host rejects the session's copy of it, which carries the agent's address and key
//! (`session_mcp_name_conflict`), and the copy is asked for again without it. The server the host loaded has only the
//! `env` of the file, so `agentmux-mcp` starts without them and every call is refused. A server's `env` value `${VAR}` is
//! expanded by Muse from its own environment, which holds the agent's variables: so each is written to the file as a
//! reference, never as a value, and the key is not copied into a second file.

use std::collections::HashMap;
use std::path::Path;

use serde_json::{json, Value};

/// The names the file should reference: the agent's `AGENTMUX_*` variables that hold a value, and srv's address, minus the
/// signing values (the server asks srv for those with its own token, and no start file holds them).
fn names_to_reference(agent_env: &HashMap<String, String>, local_url: bool) -> Vec<String> {
    let mut names: Vec<String> = agent_env
        .iter()
        .filter(|(k, v)| k.starts_with("AGENTMUX_") && !v.is_empty() && !crate::backend::mcp_json_identity::SIGNING_SECRETS.contains(&k.as_str()))
        .map(|(k, _)| k.clone())
        .collect();
    if local_url && !names.iter().any(|n| n == "AGENTMUX_LOCAL_URL") {
        names.push("AGENTMUX_LOCAL_URL".to_string());
    }
    names.sort();
    names
}

/// `content` with each of `names` set on the `agentmux` server's `env` as `${NAME}`, leaving an entry the server already
/// has as it is. `None` when nothing is to be added, there is no such server, or `content` is not JSON.
pub(super) fn with_env_references(content: &str, names: &[String]) -> Option<String> {
    let mut json: Value = serde_json::from_str(content).ok()?;
    let server = json.pointer_mut("/mcpServers/agentmux")?.as_object_mut()?;
    let env = server.entry("env").or_insert_with(|| json!({})).as_object_mut()?;
    let mut added = false;
    for name in names {
        if !env.contains_key(name) {
            env.insert(name.clone(), Value::String(format!("${{{name}}}")));
            added = true;
        }
    }
    added.then(|| serde_json::to_string_pretty(&json).ok()).flatten()
}

/// Write the references into `<cwd>/.mcp.json`. The caller has found the server in it to be AgentMux's own. Best effort: a
/// failure is logged and the start goes on, as it did before.
pub(super) fn carry_env_by_reference(cwd: &str, agent_env: &HashMap<String, String>) {
    let Ok(wd) = crate::backend::workdir_fs::Workdir::open(Path::new(cwd)) else { return };
    let Ok(path) = wd.resolve(".mcp.json") else { return };
    // Held from the read to the rewrite, the same lock the launch writes this file with
    // (`agent_config::write_mcp_json_respecting_user_servers`, `mcp_json_identity`): without it a
    // concurrent Connectors update or launch can be overwritten by this older snapshot, leaving a
    // new ownership manifest beside old servers. Without the lock, no rewrite: the next launch
    // tries again.
    let _lock = match wd
        .open_lock_file(crate::backend::agent_config::MCP_JSON_WRITE_LOCK)
        .and_then(|f| f.lock().map(|()| f))
    {
        Ok(lock) => lock,
        Err(e) => {
            tracing::warn!(cwd, error = %e, "[msp] the workspace .mcp.json lock is unavailable; the agent's variables are not carried by reference this start");
            return;
        }
    };
    let Ok(content) = std::fs::read_to_string(&path) else { return };
    let names = names_to_reference(agent_env, std::env::var("AGENTMUX_LOCAL_URL").is_ok_and(|u| !u.is_empty()));
    let Some(body) = with_env_references(&content, &names) else { return };
    match crate::backend::mcp_config_file::write_relocated(&path, &body) {
        Ok(()) => tracing::info!(cwd, "[msp] the workspace .mcp.json's agentmux server now takes the agent's AGENTMUX_ variables by reference"),
        Err(e) => tracing::warn!(cwd, error = %e, "[msp] could not give the workspace .mcp.json's agentmux server the agent's variables"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file() -> String {
        json!({"mcpServers": {"agentmux": {"type": "stdio", "command": "agentmux-mcp", "args": [], "env": {"AGENTMUX_AGENT_ID": "manko"}}}}).to_string()
    }

    fn env(pairs: &[(&str, &str)]) -> HashMap<String, String> {
        pairs.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect()
    }

    #[test]
    fn the_server_gets_the_key_and_address_as_references_and_no_value() {
        let names = names_to_reference(&env(&[("AGENTMUX_AUTH_KEY", "the-secret-key"), ("AGENTMUX_BLOCKID", "b1"), ("PATH", "/bin")]), true);
        assert_eq!(names, ["AGENTMUX_AUTH_KEY", "AGENTMUX_BLOCKID", "AGENTMUX_LOCAL_URL"]);
        let body = with_env_references(&file(), &names).expect("changed");
        let env: Value = serde_json::from_str(&body).unwrap();
        let env = &env["mcpServers"]["agentmux"]["env"];
        assert_eq!(env["AGENTMUX_AUTH_KEY"], "${AGENTMUX_AUTH_KEY}");
        assert_eq!(env["AGENTMUX_LOCAL_URL"], "${AGENTMUX_LOCAL_URL}");
        assert_eq!(env["AGENTMUX_AGENT_ID"], "manko", "the identity the file names is kept");
        assert!(!body.contains("the-secret-key"), "no literal key in the file");
    }

    #[test]
    fn signing_values_and_empty_variables_are_not_referenced() {
        let names = names_to_reference(&env(&[("AGENTMUX_JEKT_KEY", "k"), ("AGENTMUX_LAN_KEY", "k"), ("AGENTMUX_WAN_KEY", "k"), ("AGENTMUX_AUTH_KEY", "")]), false);
        assert!(names.is_empty(), "{names:?}");
    }

    #[test]
    fn a_file_that_already_has_them_is_left_alone() {
        let names = vec!["AGENTMUX_AUTH_KEY".to_string()];
        let once = with_env_references(&file(), &names).unwrap();
        assert_eq!(with_env_references(&once, &names), None);
        let own = json!({"mcpServers": {"agentmux": {"command": "agentmux-mcp", "env": {"AGENTMUX_AUTH_KEY": "set-by-hand"}}}}).to_string();
        assert_eq!(with_env_references(&own, &names), None, "an entry the file has is not replaced");
    }

    #[test]
    fn a_file_with_no_agentmux_server_or_not_json_is_not_touched() {
        let names = vec!["AGENTMUX_AUTH_KEY".to_string()];
        assert_eq!(with_env_references(&json!({"mcpServers": {"other": {"command": "x"}}}).to_string(), &names), None);
        assert_eq!(with_env_references("not json", &names), None);
    }

    #[test]
    fn a_server_with_no_env_gets_one() {
        let bare = json!({"mcpServers": {"agentmux": {"command": "agentmux-mcp"}}}).to_string();
        let body = with_env_references(&bare, &["AGENTMUX_AUTH_KEY".to_string()]).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&body).unwrap()["mcpServers"]["agentmux"]["env"]["AGENTMUX_AUTH_KEY"], "${AGENTMUX_AUTH_KEY}");
    }

    #[test]
    fn the_file_on_disk_is_rewritten_once() {
        let dir = std::env::temp_dir().join(format!("amux-msp-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".mcp.json"), file()).unwrap();
        let vars = env(&[("AGENTMUX_AUTH_KEY", "the-secret-key")]);
        carry_env_by_reference(dir.to_str().unwrap(), &vars);
        let first = std::fs::read_to_string(dir.join(".mcp.json")).unwrap();
        assert!(first.contains("${AGENTMUX_AUTH_KEY}") && !first.contains("the-secret-key"));
        carry_env_by_reference(dir.to_str().unwrap(), &vars);
        assert_eq!(std::fs::read_to_string(dir.join(".mcp.json")).unwrap(), first);
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Holds the folder's write lock, as a launch writing the file would.
    fn hold_write_lock(dir: &std::path::Path) -> std::fs::File {
        let wd = crate::backend::workdir_fs::Workdir::open(dir).unwrap();
        let f = wd.open_lock_file(crate::backend::agent_config::MCP_JSON_WRITE_LOCK).unwrap();
        f.lock().unwrap();
        f
    }

    /// The rewrite waits for the folder's lock and reads the file as it stands once the lock is
    /// its: a server another writer added meanwhile is kept, not overwritten by the older snapshot
    /// this launch first saw.
    #[test]
    fn a_rewrite_waits_for_the_lock_and_follows_a_file_changed_meanwhile() {
        let dir = std::env::temp_dir().join(format!("amux-msp-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".mcp.json"), file()).unwrap();
        let vars = env(&[("AGENTMUX_AUTH_KEY", "the-secret-key")]);
        let held = hold_write_lock(&dir);
        let (tx, rx) = std::sync::mpsc::channel();
        let (cwd, thread_vars) = (dir.to_string_lossy().into_owned(), vars.clone());
        std::thread::spawn(move || {
            carry_env_by_reference(&cwd, &thread_vars);
            let _ = tx.send(());
        });
        assert!(rx.recv_timeout(std::time::Duration::from_millis(300)).is_err(), "the rewrite did not wait for the folder's lock");
        // Another writer, holding the lock now, adds its server.
        let other = json!({"mcpServers": {"agentmux": {"type": "stdio", "command": "agentmux-mcp", "args": [], "env": {"AGENTMUX_AGENT_ID": "manko"}}, "other": {"command": "x"}}}).to_string();
        std::fs::write(dir.join(".mcp.json"), &other).unwrap();
        drop(held);
        rx.recv_timeout(std::time::Duration::from_secs(10)).expect("the rewrite finished once the lock was free");
        let after = std::fs::read_to_string(dir.join(".mcp.json")).unwrap();
        assert!(after.contains("\"other\""), "the server added meanwhile is kept: {after}");
        assert!(after.contains("${AGENTMUX_AUTH_KEY}") && !after.contains("the-secret-key"), "the references are carried: {after}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// No lock, no rewrite: a `.claude` that is a file makes the lock unopenable, and the file
    /// stays for the next launch.
    #[test]
    fn no_rewrite_without_the_lock() {
        let dir = std::env::temp_dir().join(format!("amux-msp-ws-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(".mcp.json"), file()).unwrap();
        std::fs::write(dir.join(".claude"), "not a folder").unwrap();
        carry_env_by_reference(dir.to_str().unwrap(), &env(&[("AGENTMUX_AUTH_KEY", "the-secret-key")]));
        assert_eq!(std::fs::read_to_string(dir.join(".mcp.json")).unwrap(), file());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
