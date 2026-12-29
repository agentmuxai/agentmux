// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The launch self-test of an agent's `agentmux` MCP server (`SPEC_AGENT_MCP_SELF_HEAL_2026_10_10.md`
//! §2 and §4.1, signal C): once per agent per AgentMux build, start the server the way Claude Code will,
//! through the shell prefix and from the entry in the agent's `.mcp.json`, and speak the MCP handshake
//! to it (`mcp_probe`). The bug this is for (v0.59.19) started fine directly and not through the
//! prefix, so a probe of the bare entry would have said it was healthy.
//!
//! It runs in the background while the agent launches and changes nothing about the launch. A failure
//! is logged and kept for `agentmux-mcp doctor` (`mcp_health::Snapshot::selftest`).

use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

/// The env var Claude Code reads for its shell prefix.
const PREFIX_ENV: &str = "CLAUDE_CODE_SHELL_PREFIX";

/// Agents already tested by this build: `<agent>@<version>`.
fn tested() -> &'static Mutex<HashSet<String>> {
    static SET: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SET.get_or_init(Default::default)
}

/// The variables of the launch environment the server's start depends on: where its command is found
/// and which shell the wrapper runs it in. The rest of the environment is the CLI's, not the server's.
const FORWARDED: [&str; 3] = ["PATH", "AGENTMUX_BASH", "BASH"];

/// The `agentmux` entry of a `.mcp.json`.
fn entry_of(mcp_json: &str) -> Option<Value> {
    let doc: Value = serde_json::from_str(mcp_json).ok()?;
    doc.pointer("/mcpServers/agentmux").cloned()
}

/// The probe's config for `entry` started through `prefix` the way the CLI starts a stdio server: the
/// prefix is the program and the server's command line, joined unquoted, is its one argument. The
/// server gets the entry's `env` and the variables of the agent's launch environment that decide how it
/// starts (`launch_env`, see `FORWARDED`): its `PATH` has the AgentMux tools directory the bare
/// `agentmux-mcp` command is found in, and its `AGENTMUX_BASH` the shell; srv's own may differ. An `env` of the entry wins. It
/// starts in `cwd`, the agent's workspace, as the CLI starts it, so a workspace-relative command resolves.
fn through_prefix(entry: &Value, prefix: &str, launch_env: &HashMap<String, String>, cwd: Option<&Path>) -> Option<Value> {
    let command = entry.get("command")?.as_str()?;
    let mut line = command.to_string();
    for arg in entry.get("args").and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_str) {
        line.push(' ');
        line.push_str(arg);
    }
    let mut env = entry.get("env").and_then(Value::as_object).cloned().unwrap_or_default();
    for (name, value) in launch_env {
        env.entry(name.as_str()).or_insert_with(|| json!(value));
    }
    let mut config = json!({ "command": prefix, "args": [line], "env": env });
    if let Some(cwd) = cwd {
        config["cwd"] = json!(cwd.to_string_lossy());
    }
    Some(config)
}

/// Test the `agentmux` server of the agent about to launch, once per agent per build, in the
/// background. Called with the environment the CLI will get; without a shell prefix there is nothing
/// to test that the server's own start would not show.
pub fn launch(env: &HashMap<String, String>, block_id: &str, block_meta: &crate::backend::obj::MetaMapType) {
    // A container agent has the prefix stripped (`agent_env_scope`) and starts its server inside the image.
    if super::runtime_adapter::RuntimeKind::of_block_meta(block_meta).is_container() {
        return;
    }
    let Some(prefix) = env.get(PREFIX_ENV).filter(|p| !p.is_empty()).cloned() else { return };
    // Only AgentMux's own wrapper: an agent's own prefix is its script, not run by srv.
    if !is_bundled(&prefix, crate::backend::tool_store::bashwrap_path().as_deref()) {
        return;
    }
    let agent = env.get("AGENTMUX_AGENT_ID").cloned().unwrap_or_default();
    let cwd = crate::backend::obj::meta_get_string(block_meta, "cmd:cwd", "");
    if agent.is_empty() || cwd.is_empty() {
        return;
    }
    let key = format!("{agent}@{}", env!("CARGO_PKG_VERSION"));
    if !tested().lock().unwrap().insert(key.clone()) {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tested().lock().unwrap().remove(&key);
        return;
    };
    let launch_env: HashMap<String, String> = FORWARDED.iter().filter_map(|k| env.get(*k).map(|v| (k.to_string(), v.clone()))).collect();
    let (block_id, path) = (block_id.to_string(), mcp_json_path(&cwd, &crate::backend::mcp_config_file::agent_of(block_meta)));
    runtime.spawn(async move {
        let result = run(&path, &prefix, &launch_env).await;
        match &result {
            Ok(()) => tracing::info!(block_id = %block_id, "mcp launch self-test: the agentmux server answers through the shell prefix"),
            Err(e) => {
                tracing::warn!(block_id = %block_id, "mcp launch self-test failed: {e}");
                // Not final: the agent's next launch tests it again.
                tested().lock().unwrap().remove(&key);
            }
        }
        crate::backend::mcp_health::on_selftest(&block_id, result);
    });
}

/// Whether `prefix` is the bundled wrapper (`bundled`, when there is one).
fn is_bundled(prefix: &str, bundled: Option<&Path>) -> bool {
    bundled.is_some_and(|b| b == Path::new(prefix))
}

/// The agent's MCP config: `cmd:cwd` may be a default folder stored as `~/.agentmux/agents/<slug>`
/// (the file is in it), or a user's project (the config is AgentMux's relocated one, #3680). In a folder a
/// container agent can write it is AgentMux's own file outside the folder, never the folder's.
fn mcp_json_path(cwd: &str, agent: &str) -> std::path::PathBuf {
    crate::backend::mcp_config_file::host_config_path(cwd, agent)
}

/// Probe the `agentmux` entry of the `.mcp.json` at `path` through `prefix`.
async fn run(path: &Path, prefix: &str, launch_env: &HashMap<String, String>) -> Result<(), String> {
    let text = tokio::fs::read_to_string(path).await.map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let entry = entry_of(&text).ok_or_else(|| ".mcp.json has no agentmux entry".to_string())?;
    let config = through_prefix(&entry, prefix, launch_env, path.parent()).ok_or_else(|| "the agentmux entry has no command".to_string())?;
    let probed = crate::backend::mcp_probe::probe("stdio", &config.to_string()).await;
    match probed.status {
        crate::backend::mcp_probe::ProbeStatus::Connected => Ok(()),
        _ => Err(probed.error.unwrap_or_else(|| format!("{:?}", probed.status))),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_entry_is_started_the_way_the_cli_starts_it() {
        let entry = json!({ "command": "agentmux-mcp", "args": ["--stdio", "x"], "env": { "AGENTMUX_AGENT_ID": "manoz" } });
        let config = through_prefix(&entry, "/t/agentmux-bashwrap", &HashMap::new(), Some(Path::new("/work/a"))).unwrap();
        assert_eq!(config["cwd"], "/work/a", "it starts in the agent's workspace");
        assert_eq!(config["command"], "/t/agentmux-bashwrap");
        assert_eq!(config["args"], json!(["agentmux-mcp --stdio x"]), "one argument: the command line");
        assert_eq!(config["env"]["AGENTMUX_AGENT_ID"], "manoz");
        assert_eq!(through_prefix(&json!({ "command": "agentmux-mcp" }), "p", &HashMap::new(), None).unwrap()["args"], json!(["agentmux-mcp"]));
        assert!(through_prefix(&json!({ "args": [] }), "p", &HashMap::new(), None).is_none(), "no command, nothing to start");
    }

    #[test]
    fn the_server_gets_the_agents_path_unless_its_entry_sets_one() {
        let bare = json!({ "command": "agentmux-mcp", "env": { "AGENTMUX_AGENT_ID": "manoz" } });
        let launch = HashMap::from([("PATH".to_string(), "/agent/tools:/usr/bin".to_string()), ("AGENTMUX_BASH".to_string(), "/opt/bash".to_string())]);
        let config = through_prefix(&bare, "p", &launch, None).unwrap();
        assert_eq!(config["env"]["AGENTMUX_BASH"], "/opt/bash", "the shell override reaches the wrapper");
        assert_eq!(config["env"]["PATH"], "/agent/tools:/usr/bin", "the bare command is found where the CLI finds it");
        assert_eq!(config["env"]["AGENTMUX_AGENT_ID"], "manoz");
        let own = json!({ "command": "x", "env": { "PATH": "/entry/own" } });
        assert_eq!(through_prefix(&own, "p", &HashMap::from([("PATH".to_string(), "/agent/tools".to_string())]), None).unwrap()["env"]["PATH"], "/entry/own");
    }

    #[test]
    fn a_container_agent_is_not_tested() {
        let env = HashMap::from([("CLAUDE_CODE_SHELL_PREFIX".to_string(), "/w".to_string()), ("AGENTMUX_AGENT_ID".to_string(), "a-container-agent".to_string())]);
        let meta: crate::backend::obj::MetaMapType = HashMap::from([("agentMode".to_string(), json!("container")), ("cmd:cwd".to_string(), json!("/work"))]);
        launch(&env, "b", &meta);
        assert!(!tested().lock().unwrap().iter().any(|k| k.starts_with("a-container-agent@")), "no test was started for it");
    }

    #[test]
    fn only_the_bundled_wrapper_is_tested_not_an_agents_own_prefix() {
        let wrapper = Path::new("/t/agentmux-bashwrap");
        assert!(is_bundled("/t/agentmux-bashwrap", Some(wrapper)));
        assert!(!is_bundled("/home/me/log-commands.sh", Some(wrapper)), "the agent's own script");
        assert!(!is_bundled("/t/agentmux-bashwrap", None), "no wrapper installed");
    }

    #[test]
    fn a_default_workspace_stored_with_a_tilde_is_found() {
        let path = mcp_json_path("~/.agentmux/agents/x-0930a", "");
        assert!(!path.starts_with("~"), "{}", path.display());
        assert_eq!(path.file_name().unwrap(), ".mcp.json");
        assert!(path.parent().unwrap().ends_with("x-0930a"), "{}", path.display());
        // A user's project gets the config outside it, under AgentMux's data root (#3680).
        let relocated = mcp_json_path("/work/a", "");
        assert!(!relocated.starts_with("/work/a"), "{}", relocated.display());
    }

    #[test]
    fn only_the_agentmux_entry_is_tested() {
        let doc = r#"{"mcpServers":{"github":{"command":"gh-mcp"},"agentmux":{"command":"agentmux-mcp"}}}"#;
        assert_eq!(entry_of(doc).unwrap()["command"], "agentmux-mcp");
        assert!(entry_of(r#"{"mcpServers":{"github":{"command":"x"}}}"#).is_none());
        assert!(entry_of("not json").is_none());
    }

    #[tokio::test]
    async fn a_file_that_is_missing_or_has_no_entry_is_an_error_not_a_panic() {
        let dir = std::env::temp_dir().join(format!("agentmux-selftest-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(".mcp.json");
        assert!(run(&path, "p", &HashMap::new()).await.unwrap_err().contains("cannot read"));
        std::fs::write(&path, r#"{"mcpServers":{}}"#).unwrap();
        assert!(run(&path, "p", &HashMap::new()).await.unwrap_err().contains("no agentmux entry"));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The real wrapper as the prefix and a stub server behind it: the handshake goes through, and a
    /// server that cannot start is an error. Skipped when `agentmux-bashwrap` is not built next to srv, except where
    /// `CI_BUILT_BASHWRAP` says it was built for this test (scripts/ci-nextest-run.sh).
    #[tokio::test]
    async fn a_server_behind_the_real_prefix_answers_and_one_that_cannot_start_does_not() {
        let exe = if cfg!(windows) { "agentmux-bashwrap.exe" } else { "agentmux-bashwrap" };
        let wrapper = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/debug").join(exe);
        let has_node = std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join("node").is_file() || d.join("node.exe").is_file()));
        if !wrapper.is_file() || !has_node {
            assert!(std::env::var_os("CI_BUILT_BASHWRAP").is_none(), "CI built the wrapper for this test, but it or node is missing");
            eprintln!("selftest wrapper test: agentmux-bashwrap or node missing: skipping");
            return;
        }
        let dir = std::env::temp_dir().join(format!("agentmux-selftest-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let stub = dir.join("stub.js");
        std::fs::write(
            &stub,
            r#"const rl = require("readline").createInterface({ input: process.stdin });
rl.on("line", (l) => { let m; try { m = JSON.parse(l); } catch { return; }
  if (m.method === "initialize") console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { protocolVersion: "2024-11-05", capabilities: {}, serverInfo: { name: "stub", version: "1" } } }));
  if (m.method === "tools/list") console.log(JSON.stringify({ jsonrpc: "2.0", id: m.id, result: { tools: [] } })); });"#,
        )
        .unwrap();
        let write = |command: &str| {
            let doc = json!({ "mcpServers": { "agentmux": { "command": command, "args": [] } } });
            std::fs::write(dir.join(".mcp.json"), doc.to_string()).unwrap();
        };
        let prefix = wrapper.to_string_lossy().to_string();
        // Relative to the workspace, as an entry can be: it resolves only if the server starts there.
        write("node stub.js");
        assert_eq!(run(&dir.join(".mcp.json"), &prefix, &HashMap::new()).await, Ok(()));
        write("agentmux-mcp-that-does-not-exist-anywhere");
        assert!(run(&dir.join(".mcp.json"), &prefix, &HashMap::new()).await.is_err());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// The launch self-test reads a host agent's config. For a container agent it does not run at all, in a
    /// marked folder as in any other.
    #[test]
    fn a_container_agents_launch_is_not_tested_on_the_host() {
        let meta: crate::backend::obj::MetaMapType = [("agentMode", json!("container")), ("cmd:cwd", json!("/work/a"))].into_iter().map(|(k, v)| (k.to_string(), v)).collect();
        let prefix = crate::backend::tool_store::bashwrap_path().map(|p| p.to_string_lossy().into_owned()).unwrap_or_else(|| "/t/agentmux-bashwrap".to_string());
        let env = HashMap::from([(PREFIX_ENV.to_string(), prefix), ("AGENTMUX_AGENT_ID".to_string(), "selftest-container-agent".to_string())]);
        launch(&env, "block-selftest-container", &meta);
        assert!(!tested().lock().unwrap().iter().any(|key| key.starts_with("selftest-container-agent@")), "it returned before anything was read");
    }
}
