// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux-mcp doctor [--heal]`: why this agent's AgentMux tools aren't
//! connected, run from its shell with no MCP session
//! (docs/specs/SPEC_AGENT_MCP_SELF_HEAL_2026_10_10.md §7). It checks what a
//! person would check by hand: that this binary starts and answers MCP, also
//! through Claude Code's shell prefix the way the CLI starts it; the agent's
//! `.mcp.json`; what srv saw and tried; and Claude Code's own log for the
//! server. Read-only, except `--heal`, which asks srv to run the repair for
//! the caller's own pane.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{json, Value};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);
const INITIALIZE: &str = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05","capabilities":{},"clientInfo":{"name":"agentmux-mcp-doctor","version":"0"}}}"#;

#[derive(Default)]
struct Report {
    lines: Vec<(&'static str, String)>,
}

impl Report {
    fn ok(&mut self, text: impl Into<String>) {
        self.lines.push(("ok  ", text.into()));
    }
    fn fail(&mut self, text: impl Into<String>) {
        self.lines.push(("FAIL", text.into()));
    }
    fn info(&mut self, text: impl Into<String>) {
        self.lines.push(("info", text.into()));
    }
    fn failed(&self) -> bool {
        self.lines.iter().any(|(k, _)| *k == "FAIL")
    }
}

/// Run the checks, print the report, and return the exit code: 1 when a
/// check failed.
pub async fn run(args: Vec<String>) -> i32 {
    let heal = args.iter().any(|a| a == "--heal");
    let mut report = Report::default();
    let workdir = std::env::var("AGENTMUX_AGENT_WORKDIR")
        .ok()
        .filter(|w| !w.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::current_dir().ok())
        .unwrap_or_default();

    report.ok(format!(
        "agentmux-mcp {} ({})",
        env!("CARGO_PKG_VERSION"),
        std::env::current_exe().map(|p| p.display().to_string()).unwrap_or_default()
    ));
    // Asked first, about the folder the config is in (wherever this process was told the config is): srv's
    // answer says whether a command read from a file there may be started.
    let config = config_path(&workdir);
    let config_folder = config.parent().map(|dir| dir.to_string_lossy().into_owned()).unwrap_or_default();
    let srv = Srv::from_env();
    let health = match &srv {
        Some(srv) => Some(srv.post("/api/v1/agent/self/mcp-health", Some(&config_folder)).await),
        None => None,
    };
    let rule = match &health {
        Some(Ok((200, body))) => body.get("folder_rule").and_then(Value::as_bool),
        _ => None,
    };
    let entry = check_config(&mut report, &config);
    let may_start = may_start_entry(&config, in_container(), rule);
    let entry = match &may_start {
        Ok(()) => entry,
        Err(why) => {
            if entry.is_some() {
                report.fail(why.clone());
            }
            None
        }
    };
    check_handshakes(&mut report, entry.as_ref(), &config, may_start.is_ok());
    match (&srv, health) {
        (Some(srv), Some(answer)) => report_srv(&mut report, srv, answer),
        _ => report.fail("AGENTMUX_LOCAL_URL, AGENTMUX_AUTH_KEY, AGENTMUX_AGENT_TOKEN or AGENTMUX_AGENT_SLUG is not set: run this from the agent's own shell"),
    }
    if let Some(srv) = &srv {
        if let Ok((200, body)) = srv.get("/agentmux/identity/fallbacks").await {
            report.info(grant_report_line(&body));
        }
    }
    check_cli_log(&mut report, &workdir);
    if heal {
        match &srv {
            Some(srv) => request_heal(&mut report, srv).await,
            None => report.fail("--heal needs srv (see above)"),
        }
    }

    for (kind, text) in &report.lines {
        println!("{kind} {text}");
    }
    if !heal && report.failed() {
        println!("\nRun `agentmux-mcp doctor --heal` to ask AgentMux to repair it, and tell the operator.");
    }
    i32::from(report.failed())
}

/// The `agentmux` entry in the agent's `.mcp.json`: its command and args.
struct Entry {
    command: String,
    args: Vec<String>,
}

/// The config this doctor reads: the workspace file in a folder AgentMux owns, the relocated
/// one in a user's project (#3680), and the bind-mounted one inside a container.
fn config_path(workdir: &Path) -> PathBuf {
    // srv resolves it at spawn, where it knows the data root and the cwd; a pane strips the
    // instance variables a reconstruction would need (#47385).
    let configured = std::env::var_os("AGENTMUX_MCP_CONFIG")
        .map(PathBuf::from)
        .filter(|p| !p.as_os_str().is_empty());
    resolve_config_path(workdir, configured.as_deref(), in_container())
}

/// Whether this doctor runs inside a container, for deciding what it may start. The hint in the environment
/// (`self_keys::in_container`) is a word, not a fact about this system, so it is not enough for that. It
/// also takes the fact: a Linux system with the container runtime's own marker at the root of the filesystem.
fn in_container() -> bool {
    is_in_container(crate::self_keys::in_container(), cfg!(target_os = "linux"), || {
        Path::new("/.dockerenv").exists() || Path::new("/run/.containerenv").exists()
    })
}

fn is_in_container(hint: bool, linux: bool, runtime_marker: impl FnOnce() -> bool) -> bool {
    hint && linux && runtime_marker()
}

/// [`config_path`] with its inputs given, so a test can pin them.
fn resolve_config_path(workdir: &Path, configured: Option<&Path>, in_container: bool) -> PathBuf {
    if let Some(configured) = configured {
        return configured.to_path_buf();
    }
    if in_container {
        let mounted = agentmux_common::mcp_config_path::container_config_path();
        if mounted.is_file() {
            return mounted;
        }
    }
    let expanded = agentmux_common::mcp_config_path::expand_home(workdir);
    agentmux_common::mcp_config_path::config_path_for(&expanded, "")
}

/// Whether doctor may start a command read from `config` (its `agentmux` entry, and the shell prefix it is
/// started through). `rule` is srv's answer about the folder the file is in: whether a host agent there gets
/// only the servers AgentMux writes, because a container agent can write the folder or has run in it (`None`
/// when srv gave no answer). On this computer a command from the file is started only on a plain no, wherever
/// the file is and whatever named it. Inside a container nothing here runs on the host.
fn may_start_entry(config: &Path, in_container: bool, rule: Option<bool>) -> Result<(), String> {
    if in_container {
        return Ok(());
    }
    let folder = config.parent().unwrap_or(config).display();
    match rule {
        Some(false) => Ok(()),
        Some(true) => Err(format!(
            "a container agent can write in {folder} (or has run in it), so no command from {} is started on this computer: run doctor inside the container, or from a host agent's own pane",
            config.display()
        )),
        None => Err(format!(
            "AgentMux did not say whether a container agent can write in {folder}, so no command from {} is started: run doctor from the agent's own pane",
            config.display()
        )),
    }
}

fn check_config(report: &mut Report, path: &Path) -> Option<Entry> {
    let parsed = match std::fs::read_to_string(&path).map(|t| serde_json::from_str::<Value>(&t)) {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => {
            report.fail(format!("{} is not valid JSON: {e}", path.display()));
            return None;
        }
        Err(e) => {
            report.fail(format!("can't read {}: {e}", path.display()));
            return None;
        }
    };
    let Some(server) = parsed.pointer("/mcpServers/agentmux") else {
        report.fail(format!("{} has no mcpServers.agentmux entry", path.display()));
        return None;
    };
    let command = server.get("command").and_then(Value::as_str).unwrap_or_default().to_string();
    if command.is_empty() {
        report.fail(format!("the agentmux entry in {} has no command", path.display()));
        return None;
    }
    let args: Vec<String> = server
        .get("args")
        .and_then(Value::as_array)
        .map(|a| a.iter().filter_map(Value::as_str).map(str::to_string).collect())
        .unwrap_or_default();
    // The file holds references, not values: the keys come from srv. A value an older version wrote is
    // replaced at the agent's next start. Present or not, never the value.
    let has_value = |k: &str| server.pointer(&format!("/env/{k}")).and_then(Value::as_str).is_some_and(|v| !v.is_empty());
    if has_value("AGENTMUX_JEKT_KEY") || has_value("AGENTMUX_LAN_KEY") {
        report.ok(format!("{} has the agentmux entry ({command}); it still holds a signing value an older version wrote, replaced when the agent next starts", path.display()));
    } else {
        report.ok(format!("{} has the agentmux entry ({command}); its signing keys come from srv", path.display()));
    }
    Some(Entry { command, args })
}

/// Start the server the way the CLI does, and without the prefix too, so a
/// failure says which part broke.
///
/// With no entry to start it is this executable that is started, by its own path and never by name. With
/// `from_the_environment` false (the config's folder is one a container agent can write, or srv did not say)
/// nothing named by a file or a variable is started: this executable alone, and no shell prefix.
fn check_handshakes(report: &mut Report, entry: Option<&Entry>, config: &Path, from_the_environment: bool) {
    let (command, args) = match entry {
        Some(e) => (e.command.clone(), e.args.clone()),
        None => match std::env::current_exe() {
            Ok(own) => (own.to_string_lossy().into_owned(), Vec::new()),
            Err(e) => {
                report.fail(format!("can't tell where this agentmux-mcp is, so it is not started: {e}"));
                return;
            }
        },
    };
    // Said before it is started, not with the report at the end: the command was read from a file.
    if entry.is_some() {
        let line = std::iter::once(command.as_str()).chain(args.iter().map(String::as_str)).collect::<Vec<_>>().join(" ");
        println!("info about to start `{line}`, the agentmux entry of {}", config.display());
        let _ = std::io::stdout().flush();
    }
    match handshake(Command::new(&command).args(&args)) {
        Ok(version) => report.ok(format!("`{command}` starts and answers MCP (server {version})")),
        Err(e) => report.fail(format!("`{command}` doesn't answer MCP: {e}")),
    }
    if !from_the_environment {
        report.info("the shell prefix is not started here either");
        return;
    }
    let Some(prefix) = std::env::var("CLAUDE_CODE_SHELL_PREFIX").ok().filter(|p| !p.is_empty()) else {
        report.info("no CLAUDE_CODE_SHELL_PREFIX: the CLI starts the server directly");
        return;
    };
    // The CLI passes the prefix one argument: the command line, joined as the CLI joins it.
    let joined = prefix_line(&command, &args);
    let name = Path::new(&prefix).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or(prefix.clone());
    match handshake(Command::new(&prefix).arg(&joined)) {
        Ok(_) => report.ok(format!("it starts through the shell prefix ({name}), as the CLI starts it")),
        Err(e) => report.fail(format!(
            "it does NOT start through the shell prefix ({name}), which is how the CLI starts it: {e}"
        )),
    }
}

/// The command line the CLI hands the shell prefix: the words joined by spaces, a word it finds unsafe (one with a
/// backslash, a space or a quote) in single quotes, a quote inside it as `'\''`. A bare name is left as it is.
fn prefix_line(command: &str, args: &[String]) -> String {
    let word = |w: &str| {
        if w.is_empty() || w.contains(['\\', ' ', '\'', '"']) {
            format!("'{}'", w.replace('\'', "'\\''"))
        } else {
            w.to_string()
        }
    };
    std::iter::once(command).chain(args.iter().map(String::as_str)).map(word).collect::<Vec<_>>().join(" ")
}

/// Send `initialize` and wait for the answer: the server's version, or why not.
fn handshake(cmd: &mut Command) -> Result<String, String> {
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use agentmux_common::win32::NoWindow;
        cmd.no_window();
    }
    let mut child = cmd.spawn().map_err(|e| format!("can't start it: {e}"))?;
    let mut stdin = child.stdin.take().ok_or("no stdin")?;
    let stdout = child.stdout.take().ok_or("no stdout")?;
    let stderr = child.stderr.take().ok_or("no stderr")?;
    let _ = writeln!(stdin, "{INITIALIZE}");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(stdout).read_line(&mut line);
        let _ = tx.send(line);
    });
    let answer = rx.recv_timeout(HANDSHAKE_TIMEOUT);
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
    let first_stderr_line = || {
        let mut text = String::new();
        let _ = BufReader::new(stderr).read_line(&mut text);
        text.trim().to_string()
    };
    match answer {
        Ok(line) if !line.trim().is_empty() => match serde_json::from_str::<Value>(&line) {
            Ok(v) => v
                .pointer("/result/serverInfo/version")
                .and_then(Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| format!("unexpected answer: {}", line.trim())),
            Err(_) => Err(format!("not JSON-RPC on stdout: {}", line.trim())),
        },
        Ok(_) => {
            let err = first_stderr_line();
            Err(if err.is_empty() { "it exited without answering".to_string() } else { format!("it exited: {err}") })
        }
        Err(_) => Err(format!("no answer in {} s", HANDSHAKE_TIMEOUT.as_secs())),
    }
}

struct Srv {
    client: reqwest::Client,
    url: String,
    auth_key: String,
    token: String,
    slug: String,
}

impl Srv {
    fn from_env() -> Option<Self> {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.trim().is_empty());
        Some(Self {
            client: agentmux_common::local_http::builder().timeout(Duration::from_secs(10)).build().ok()?,
            url: var("AGENTMUX_LOCAL_URL")?,
            auth_key: var("AGENTMUX_AUTH_KEY")?,
            token: var("AGENTMUX_AGENT_TOKEN")?,
            slug: var("AGENTMUX_AGENT_SLUG")?,
        })
    }

    async fn get(&self, path: &str) -> Result<(u16, Value), String> {
        let resp = self
            .client
            .get(format!("{}{path}", self.url.trim_end_matches('/')))
            .header(agentmux_common::AUTH_KEY_HEADER, &self.auth_key)
            .header("X-Agent-Token", self.token.trim())
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        Ok((status, resp.json().await.unwrap_or(Value::Null)))
    }

    /// `folder`: the folder doctor runs for, sent with the health question.
    async fn post(&self, path: &str, folder: Option<&str>) -> Result<(u16, Value), String> {
        let mut body = json!({ "agent": self.slug });
        if let Some(folder) = folder {
            body["folder"] = json!(folder);
        }
        let resp = self
            .client
            .post(format!("{}{path}", self.url.trim_end_matches('/')))
            .header(agentmux_common::AUTH_KEY_HEADER, &self.auth_key)
            .header("X-Agent-Token", self.token.trim())
            .json(&body)
            .send()
            .await
            .map_err(|e| e.to_string())?;
        let status = resp.status().as_u16();
        Ok((status, resp.json().await.unwrap_or(Value::Null)))
    }
}

fn report_srv(report: &mut Report, srv: &Srv, answer: Result<(u16, Value), String>) {
    match answer {
        Ok((200, body)) => {
            report.ok(format!("AgentMux (srv) answers at {}", srv.url));
            report.info(srv_health_line(&body));
        }
        Ok((404, _)) => report.info("this AgentMux is older than this doctor: it can't say what it saw, or repair"),
        Ok((code, body)) => report.fail(format!("srv refused ({code}): {}", body.get("error").and_then(Value::as_str).unwrap_or(""))),
        Err(e) => report.fail(format!("can't reach srv at {}: {e}", srv.url)),
    }
}

/// What AgentMux did with requests on host agents' credentials since it started, for any agent, from its counters (a counter
/// that never fired is absent).
fn grant_report_line(body: &Value) -> String {
    let count = |name: &str| body.pointer(&format!("/counters/m4.host_grant_{name}")).and_then(Value::as_u64).unwrap_or(0);
    format!("host credential senders since AgentMux started: {} refused, {} unplaced", count("refused"), count("unplaced"))
}

/// One line on what srv saw and did, from its `mcp-health` answer.
fn srv_health_line(body: &Value) -> String {
    let auto = if body.get("auto").and_then(Value::as_bool) == Some(false) { " (automatic repair is off)" } else { "" };
    let Some(h) = body.get("health").filter(|h| !h.is_null()) else {
        return format!("srv hasn't seen this agent's MCP status yet{auto}");
    };
    let get = |k: &str| h.get(k).and_then(Value::as_str).unwrap_or("?");
    let mut line = format!("srv saw the server {}; repair: {}", get("status"), get("phase"));
    if h.get("safe_profile").and_then(Value::as_bool) == Some(true) {
        line.push_str("; running in the safe profile (no shell prefix)");
    }
    if let Some(e) = h.get("last_error").and_then(Value::as_str) {
        line.push_str(&format!("; last error: {e}"));
    }
    match h.get("rung").and_then(Value::as_u64) {
        Some(3) => line.push_str("; repair rewrote the agentmux entry of .mcp.json"),
        Some(4) => line.push_str("; repair rewrote the agentmux entry of .mcp.json, then with the absolute path of agentmux-mcp"),
        _ => {}
    }
    line.push_str(match (h.get("status").and_then(Value::as_str), h.get("hello_ms").and_then(Value::as_u64)) {
        (_, Some(_)) => "; the server has contacted AgentMux",
        (Some("failed"), None) => "; the server has never contacted AgentMux, so the process did not run",
        (Some("connected"), None) => "; the server has not contacted AgentMux (the CLI started it; it may not reach AgentMux, or it predates the heartbeat)",
        _ => "",
    });
    match h.get("selftest").and_then(Value::as_str) {
        Some("ok") => line.push_str("; the launch self-test started it through the shell prefix and it answered"),
        Some(failed) => line.push_str(&format!("; the launch self-test failed: {failed}")),
        None => {}
    }
    line + auto
}

async fn request_heal(report: &mut Report, srv: &Srv) {
    match srv.post("/api/v1/agent/self/mcp-heal", None).await {
        Ok((202, _)) => report.ok("repair started: AgentMux is reconnecting the server; the pane shows how it goes"),
        Ok((404, _)) => report.fail("this AgentMux is older than this doctor and can't repair: ask the operator to restart the agent"),
        Ok((200, body)) => {
            let status = body.get("status").and_then(Value::as_str).unwrap_or("?");
            report.info(match status {
                "connected" => "nothing to repair: srv saw the server connected".to_string(),
                "already_healing" => "a repair is already under way".to_string(),
                "no_status_yet" => "srv hasn't seen the server's status yet; try again once the agent has started".to_string(),
                "no_process" => "the agent's CLI isn't running".to_string(),
                other => format!("srv: {other}"),
            });
        }
        Ok((code, body)) => report.fail(format!("srv refused the repair ({code}): {}", body.get("error").and_then(Value::as_str).unwrap_or(""))),
        Err(e) => report.fail(format!("can't reach srv: {e}")),
    }
}

/// Claude Code's folder name for a project: its path with every character
/// that isn't a letter or digit made `-`.
fn project_key(dir: &Path) -> String {
    dir.to_string_lossy().chars().map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect()
}

/// Where Claude Code keeps its per-project caches (the `env-paths` cache
/// folder for `claude-cli`). Its own layout, so a miss is reported, not an
/// error.
fn cli_cache_dir() -> Option<PathBuf> {
    let var = |k: &str| std::env::var_os(k).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        Some(var("LOCALAPPDATA")?.join("claude-cli-nodejs").join("Cache"))
    } else if cfg!(target_os = "macos") {
        Some(var("HOME")?.join("Library").join("Caches").join("claude-cli-nodejs"))
    } else {
        let base = var("XDG_CACHE_HOME").or_else(|| var("HOME").map(|h| h.join(".cache")))?;
        Some(base.join("claude-cli-nodejs"))
    }
}

fn check_cli_log(report: &mut Report, workdir: &Path) {
    let Some(dir) = cli_cache_dir().map(|c| c.join(project_key(workdir)).join("mcp-logs-agentmux")) else {
        return;
    };
    let newest = std::fs::read_dir(&dir).ok().and_then(|entries| {
        entries
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "jsonl"))
            .max_by_key(|e| e.metadata().and_then(|m| m.modified()).ok())
    });
    let Some(file) = newest else {
        report.info(format!("no Claude Code MCP log for the server in {}", dir.display()));
        return;
    };
    let text = std::fs::read_to_string(file.path()).unwrap_or_default();
    let name = file.file_name().to_string_lossy().into_owned();
    report.info(format!("Claude Code's latest log for the server ({name}): {}", log_outcome(&text)));
}

/// What the CLI's log says happened: the last attempt's error, with what the
/// server printed on stderr (the useful half), or that it connected.
fn log_outcome(text: &str) -> String {
    let flat = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut outcome = "no connection attempt recorded".to_string();
    let mut stderr: Option<String> = None;
    for line in text.lines() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        let debug = v.get("debug").and_then(Value::as_str).unwrap_or_default();
        if debug.starts_with("Starting connection") {
            stderr = None;
        } else if debug.starts_with("Successfully connected") {
            outcome = "connected".to_string();
        } else if let Some(e) = v.get("error").and_then(Value::as_str) {
            match e.strip_prefix("Server stderr:") {
                Some(rest) => stderr = Some(flat(rest)),
                None => {
                    outcome = match &stderr {
                        Some(s) => format!("error: {} (server stderr: {s})", flat(e)),
                        None => format!("error: {}", flat(e)),
                    }
                }
            }
        }
    }
    outcome
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_prefix_is_handed_the_line_as_the_cli_joins_it() {
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(prefix_line("agentmux-mcp", &args(&["serve", "--stdio"])), "agentmux-mcp serve --stdio", "a bare name is as it was");
        assert_eq!(prefix_line(r"C:\Users\a\agentmux-mcp.exe", &[]), r"'C:\Users\a\agentmux-mcp.exe'", "a Windows path is quoted");
        assert_eq!(
            prefix_line(r"C:\Users\a\agentmux-mcp.exe", &args(&["--config", r"C:\x\mcp.json", "serve"])),
            r"'C:\Users\a\agentmux-mcp.exe' --config 'C:\x\mcp.json' serve",
            "with arguments, each unsafe word is quoted and the rest are not"
        );
        assert_eq!(prefix_line("/opt/my tools/mcp", &args(&["a"])), "'/opt/my tools/mcp' a", "a space is quoted");
        assert_eq!(prefix_line("mcp", &args(&["it's"])), r"mcp 'it'\''s'", "a quote inside is closed, escaped and opened");
        assert_eq!(prefix_line("mcp", &args(&[""])), "mcp ''", "an empty word is kept");
    }

    #[test]
    fn the_host_credential_counts_are_read_from_the_counters_and_absent_is_none() {
        let counted = json!({ "counters": { "m4.host_grant_refused": 3, "m4.host_grant_unplaced": 2 } });
        assert!(grant_report_line(&counted).ends_with("3 refused, 2 unplaced"));
        assert!(grant_report_line(&json!({ "counters": {} })).ends_with("0 refused, 0 unplaced"));
    }

    /// #3680: a user's project keeps its own `.mcp.json`, so the doctor must read the agent's
    /// relocated config instead; an AgentMux-owned folder still reads the file in it.
    #[test]
    fn the_config_checked_follows_the_agent_where_its_config_lives() {
        // Not `config_path`: that reads AGENTMUX_MCP_CONFIG, which a test run inside an agent
        // pane inherits from the real spawn and would otherwise override this fixture.
        let project = Path::new("/agentmux-test-project");
        let path = resolve_config_path(project, None, false);
        assert!(!path.starts_with(project), "the project file is not the agent's: {}", path.display());
        assert_eq!(path.file_name().and_then(|n| n.to_str()), Some("mcp.json"));

        let owned = dirs_home().join(".agentmux").join("agents").join("aria");
        assert_eq!(resolve_config_path(&owned, None, false), owned.join(".mcp.json"));
    }

    fn dirs_home() -> PathBuf {
        std::env::var_os("USERPROFILE")
            .or_else(|| std::env::var_os("HOME"))
            .map(PathBuf::from)
            .unwrap_or_default()
    }

    /// #47385: the path srv resolved at spawn wins over any reconstruction, and without it the
    /// fallback still relocates a user's project.
    #[test]
    fn the_config_is_the_path_srv_resolved_when_it_is_given() {
        let dir = tempfile::tempdir().unwrap();
        let configured = dir.path().join("mcp.json");
        assert_eq!(resolve_config_path(Path::new("/agentmux-test-project"), Some(&configured), false), configured);
        let fallback = resolve_config_path(Path::new("/agentmux-test-project"), None, false);
        assert!(!fallback.starts_with("/agentmux-test-project"), "{}", fallback.display());
    }

    #[test]
    fn the_project_key_is_claude_codes_folder_name() {
        assert_eq!(
            project_key(Path::new(r"C:\Users\u\.agentmux\agents\agenty-0629j")),
            "C--Users-u--agentmux-agents-agenty-0629j"
        );
        assert_eq!(project_key(Path::new("/home/u/work")), "-home-u-work");
    }

    #[test]
    fn the_log_outcome_is_the_last_thing_that_happened() {
        let failed = r#"{"debug":"Starting connection with timeout of 30000ms"}
{"error":"Server stderr: error: unrecognized subcommand 'agentmux-mcp'\n\nUsage: agentmux-bashwrap.exe <COMMAND>\n"}
{"error":"Connection failed (CONNECTION_CLOSED): Connection closed"}"#;
        assert_eq!(
            log_outcome(failed),
            "error: Connection failed (CONNECTION_CLOSED): Connection closed (server stderr: error: unrecognized \
             subcommand 'agentmux-mcp' Usage: agentmux-bashwrap.exe <COMMAND>)"
        );
        let ok = r#"{"debug":"Starting connection with timeout of 30000ms"}
{"debug":"Successfully connected (transport: stdio) in 39ms"}"#;
        assert_eq!(log_outcome(ok), "connected");
        assert_eq!(log_outcome(""), "no connection attempt recorded");
    }

    #[test]
    fn the_srv_line_says_what_srv_saw() {
        assert_eq!(srv_health_line(&json!({ "health": null, "auto": true })), "srv hasn't seen this agent's MCP status yet");
        let body = json!({ "auto": false, "health": {
            "status": "failed", "phase": "gave_up", "safe_profile": true, "last_error": "Connection closed" } });
        assert_eq!(
            srv_health_line(&body),
            "srv saw the server failed; repair: gave_up; running in the safe profile (no shell prefix); \
             last error: Connection closed; the server has never contacted AgentMux, so the process did not run \
             (automatic repair is off)"
        );
        let heard = json!({ "health": { "status": "connected", "phase": "ok", "hello_ms": 5 } });
        assert_eq!(srv_health_line(&heard), "srv saw the server connected; repair: ok; the server has contacted AgentMux");
        let tested = json!({ "health": { "status": "failed", "phase": "ok", "selftest": "no response within 10s" } });
        assert!(srv_health_line(&tested).ends_with("; the launch self-test failed: no response within 10s"));
        let passed = json!({ "health": { "status": "connected", "phase": "ok", "hello_ms": 5, "selftest": "ok" } });
        assert!(srv_health_line(&passed).contains("the launch self-test started it through the shell prefix and it answered"));
        let rewrote = json!({ "health": { "status": "failed", "phase": "healing", "rung": 4, "hello_ms": 5 } });
        assert!(srv_health_line(&rewrote).contains("rewrote the agentmux entry of .mcp.json, then with the absolute path"));
        let silent = json!({ "health": { "status": "connected", "phase": "ok" } });
        assert!(srv_health_line(&silent).contains("has not contacted AgentMux"));
    }

    #[test]
    fn a_failed_check_fails_the_run() {
        let mut r = Report::default();
        r.ok("a");
        r.info("b");
        assert!(!r.failed());
        r.fail("c");
        assert!(r.failed());
    }

    #[test]
    fn a_command_from_a_file_is_started_only_when_srv_says_no_container_agent_can_write_its_folder() {
        let (folder, data) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        // The folder's own file, and a file somewhere else that this process was told is the config.
        for config in [folder.path().join(".mcp.json"), data.path().join("mcp").join("abc").join("mcp.json")] {
            assert_eq!(may_start_entry(&config, false, Some(false)), Ok(()), "srv said no container agent can");
            let refused = may_start_entry(&config, false, Some(true)).unwrap_err();
            assert!(refused.contains("a container agent can write in") && refused.contains("no command from") && refused.contains("is started on this computer"), "{refused}");
            let untold = may_start_entry(&config, false, None).unwrap_err();
            assert!(untold.contains("did not say") && untold.contains("no command from"), "{untold}");
            assert_eq!(may_start_entry(&config, true, Some(true)), Ok(()), "inside the container nothing runs on the host");
        }
    }

    /// The hint in the environment does not make a host a container.
    #[test]
    fn only_a_linux_system_with_the_runtimes_marker_is_a_container() {
        assert!(is_in_container(true, true, || true));
        assert!(!is_in_container(true, true, || false), "the hint with no marker of the runtime");
        assert!(!is_in_container(true, false, || true), "the hint on a system that is not Linux");
        assert!(!is_in_container(false, true, || true), "no hint: srv did not start it as a container agent's");
        #[cfg(not(target_os = "linux"))]
        {
            std::env::set_var("AGENTMUX_IN_CONTAINER", "1");
            let said = in_container();
            std::env::remove_var("AGENTMUX_IN_CONTAINER");
            assert!(!said, "set in the environment on this computer, and still not a container");
        }
    }

    /// With nothing to start from a file, doctor starts itself by its own path, so a file named like it in
    /// the folder it runs in is never the one started.
    #[test]
    fn with_no_entry_to_start_doctor_names_its_own_executable_by_path() {
        let folder = tempfile::tempdir().unwrap();
        let planted = folder.path().join(if cfg!(windows) { "agentmux-mcp.exe" } else { "agentmux-mcp" });
        std::fs::write(&planted, b"not the real one").unwrap();
        let mut report = Report::default();
        check_handshakes(&mut report, None, &folder.path().join(".mcp.json"), false);
        let own = std::env::current_exe().unwrap();
        let lines: Vec<&String> = report.lines.iter().map(|(_, text)| text).collect();
        assert!(lines.iter().any(|text| text.contains(&*own.to_string_lossy())), "{lines:?}");
        assert!(!lines.iter().any(|text| text.contains(&*planted.to_string_lossy())), "{lines:?}");
        assert!(lines.iter().any(|text| text.contains("shell prefix is not started")), "{lines:?}");
    }
}
