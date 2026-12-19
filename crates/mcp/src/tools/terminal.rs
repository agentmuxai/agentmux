// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Terminal: one tool for the agent's terminals, with an `action`
//! (docs/specs/SPEC_MUXAPI_TOOL_CONSOLIDATION_2026_10_15.md §4.2, slice S1;
//! docs/specs/SPEC_AGENT_TERMINAL_DRIVING_2026_10_15.md P1). It replaces
//! Shell*, PtyShell* and ConnList. Their handlers (shell.rs, pty_shell.rs)
//! still make the srv calls whose answer needs no structure; this file does
//! the rest: keys by name, Enter as CR on every platform, reads without ANSI
//! from a cursor, waits, and `run`'s exit code.

use super::*;
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

pub(super) const ACTIONS: &[&str] = &["open", "type", "read", "wait", "run", "close", "connections"];

/// What a terminal id names: a PTY shell (the drawer) or a background job (a pipe).
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Pty,
    Background,
}

#[derive(Clone, Debug)]
struct Known {
    kind: Kind,
    connection: Option<String>,
    /// The shell's family once known: local terminals at once, remote ones
    /// after [`probe_family`].
    family: Option<ShellFamily>,
}

#[derive(Default)]
struct State {
    known: HashMap<String, Known>,
    drawer: Option<String>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(Default::default);

/// Background jobs started with `capture`: `wait` and `read` say what their
/// capture came to once they end.
static CAPTURES: LazyLock<Mutex<std::collections::HashSet<String>>> = LazyLock::new(Default::default);

fn captures(arguments: &Value) -> bool {
    arguments.get("capture").and_then(Value::as_array).is_some_and(|a| !a.is_empty())
}

/// A capture job's outcome once it has ended: the entries it stored
/// (`captured`) and why its output is withheld (`withheld`), added to `out`.
/// Nothing for another job, or if srv can't say.
async fn add_capture_outcome(cx: &ToolCtx<'_>, id: &str, out: &mut Value) {
    if !CAPTURES.lock().unwrap_or_else(|p| p.into_inner()).contains(id) {
        return;
    }
    let Ok(auth) = sign_ui_automation_auth() else { return };
    let Ok(body) = serde_json::to_value(agentmux_common::api_types::ShellOutputRequest { shell_id: id.to_string(), auth }) else { return };
    let base = cx.local_url.trim_end_matches('/');
    let Ok(v) = srv_post_json(cx.client, &format!("{base}/api/v1/shell/output"), cx.auth_key, &body, "Terminal output").await else { return };
    let Ok(r) = serde_json::from_value::<agentmux_common::api_types::ShellOutputResponse>(v) else { return };
    if r.running {
        return;
    }
    out["captured"] = json!(r.captured);
    if let Some(why) = r.withheld {
        out["withheld"] = json!(why);
    }
}

/// Per call to the PTY input endpoint: under cmd.exe's console line limit
/// (a 3,000-character line reads back as 511 there), with room for keys.
const CHUNK_CHARS: usize = 400;
const CHUNK_GAP: Duration = Duration::from_millis(15);
const POLL: Duration = Duration::from_millis(200);
const DEFAULT_TIMEOUT_MS: u64 = 30_000;
const MAX_TIMEOUT_MS: u64 = 600_000;
/// Room left inside a client's tool-call budget for the call's setup, its
/// last poll and the answer. The wait cap is the client's limit minus this.
const CLIENT_WAIT_MARGIN_MS: u64 = 20_000;

/// An MCP client whose own tool-call timeout is shorter than the wait a tool
/// can be asked for. The protocol does not carry that limit, so it is known
/// here from the client's `initialize` name.
struct ClientCallLimit {
    client: &'static str,
    limit_ms: u64,
}

const SHORT_TOOL_CALL_CLIENTS: &[ClientCallLimit] = &[
    ClientCallLimit { client: "dsh-mcp-client", limit_ms: 60_000 },
];

/// `timeout_ms` as asked for and as this client can be made to wait.
#[derive(Clone, Debug, PartialEq)]
struct WaitTimeout {
    requested_ms: u64,
    effective_ms: u64,
    client_limit_ms: Option<u64>,
}

impl WaitTimeout {
    fn was_clamped(&self) -> bool {
        self.effective_ms < self.requested_ms
    }

    /// When this wait's budget starts. For a client with a known tool-call
    /// limit it starts at the call's entry, so setup cannot push the answer
    /// past that limit. Any other client keeps the old behaviour: the budget
    /// starts when polling starts, so setup never eats into the wait.
    fn budget_started(&self, call_started: Instant, polling_started: Instant) -> Instant {
        if self.client_limit_ms.is_some() { call_started } else { polling_started }
    }

    /// The note on a clamped answer: the caller must know its wait ended
    /// early, why, and that it can call again.
    fn clamp_note(&self) -> String {
        let limit_s = self.client_limit_ms.unwrap_or(0) / 1000;
        format!(
            "This MCP client stops a tool call after {limit_s} s, so the wait was clamped from {} s to {} s and returned before that limit. Call again to keep waiting.",
            self.requested_ms / 1000,
            self.effective_ms / 1000,
        )
    }
}

fn wait_timeout(arguments: &Value, client: &str) -> WaitTimeout {
    wait_timeout_or(arguments, client, DEFAULT_TIMEOUT_MS)
}

fn wait_timeout_or(arguments: &Value, client: &str, default_ms: u64) -> WaitTimeout {
    let requested_ms = arguments
        .get("timeout_ms")
        .and_then(|v| v.as_u64())
        .unwrap_or(default_ms)
        .min(MAX_TIMEOUT_MS);
    let client_limit_ms = SHORT_TOOL_CALL_CLIENTS
        .iter()
        .find(|c| c.client == client)
        .map(|c| c.limit_ms);
    let cap = client_limit_ms
        .map(|limit| limit.saturating_sub(CLIENT_WAIT_MARGIN_MS))
        .unwrap_or(MAX_TIMEOUT_MS);
    WaitTimeout { requested_ms, effective_ms: requested_ms.min(cap), client_limit_ms }
}

/// Marks a timeout that returned early because of the client's own limit.
fn add_timeout_clamp(out: &mut Value, wait: &WaitTimeout) {
    if !wait.was_clamped() {
        return;
    }
    out["requested_timeout_ms"] = json!(wait.requested_ms);
    out["timeout_ms"] = json!(wait.effective_ms);
    out["clamped"] = json!(true);
    let note = wait.clamp_note();
    let note = match out.get("note").and_then(Value::as_str) {
        Some(existing) => format!("{existing} {note}"),
        None => note,
    };
    out["note"] = json!(note);
}
/// Enough to cover a whole run's output; the result is cut to `MAX_RUN_LINES`.
const READ_ALL_LINES: u32 = 20_000;
const MAX_RUN_LINES: usize = 400;

pub(super) async fn call(name: &str, arguments: &Value, client_name: &str, cx: &ToolCtx<'_>) -> Result<String> {
    match name {
        "Terminal" => {
            let action = arguments.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let out = match action {
                "open" => open(arguments, cx).await?,
                "type" => type_action(arguments, client_name, cx).await?,
                "read" => read_action(arguments, cx).await?,
                "wait" => wait_action(arguments, client_name, cx).await?,
                "run" => run_action(arguments, client_name, cx).await?,
                "close" => close(arguments, cx).await?,
                "connections" => return shell::call("ConnList", arguments, cx).await,
                "" => anyhow::bail!("missing required parameter: action (one of {})", ACTIONS.join(", ")),
                other => anyhow::bail!("unknown action {other:?}: use one of {}", ACTIONS.join(", ")),
            };
            Ok(serde_json::to_string_pretty(&out)?)
        }
        _ => Err(not_in_family()),
    }
}

// ── Which terminal ───────────────────────────────────────────────────────

/// The platform and shell a terminal runs on, so an agent that needs shell
/// syntax reads it instead of guessing. Local: this machine; srv runs the
/// Windows PTY shell as cmd.exe (http_pty_shell.rs).
fn target(connection: Option<&str>) -> Value {
    match connection.filter(|c| *c != "local") {
        None => {
            let shell = if cfg!(windows) {
                "cmd".to_string()
            } else {
                std::env::var("SHELL")
                    .ok()
                    .and_then(|s| std::path::Path::new(&s).file_name().map(|f| f.to_string_lossy().into_owned()))
                    .unwrap_or_else(|| "sh".to_string())
            };
            json!({ "platform": std::env::consts::OS, "shell": shell, "connection": "local" })
        }
        Some(c) if c.starts_with("wsl://") => json!({ "platform": "linux", "shell": "login shell", "connection": c }),
        Some(c) => json!({ "platform": "remote", "shell": "login shell", "connection": c }),
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum ShellFamily {
    Cmd,
    Posix,
    /// fish has no `$?`: its last status is `$status`.
    Fish,
    /// PowerShell (an SSH login to Windows can land in it).
    Pwsh,
}

/// The family of a local terminal, which srv starts itself (cmd.exe on
/// Windows, `$SHELL` elsewhere); `None` for a remote one, which is probed.
fn local_family(connection: Option<&str>) -> Option<ShellFamily> {
    match connection.filter(|c| *c != "local") {
        None if cfg!(windows) => Some(ShellFamily::Cmd),
        None if target(None)["shell"] == "fish" => Some(ShellFamily::Fish),
        None => Some(ShellFamily::Posix),
        Some(_) => None,
    }
}

fn remember(id: &str, kind: Kind, connection: Option<String>) {
    let mut st = STATE.lock().unwrap();
    let family = local_family(connection.as_deref());
    st.known.insert(id.to_string(), Known { kind: kind.clone(), connection, family });
    if kind == Kind::Pty {
        st.drawer = Some(id.to_string());
    }
}

fn known(id: &str) -> Known {
    STATE
        .lock()
        .unwrap()
        .known
        .get(id)
        .cloned()
        .unwrap_or(Known { kind: Kind::Pty, connection: None, family: local_family(None) })
}

/// The terminal's shell family: known for a local terminal, probed once for a
/// remote one (WSL and SSH run the login shell there, which can be fish, cmd
/// or PowerShell as well as a POSIX shell).
async fn family_of(cx: &ToolCtx<'_>, id: &str) -> Result<ShellFamily> {
    if let Some(f) = known(id).family {
        return Ok(f);
    }
    let family = probe_family(cx, id).await.unwrap_or(ShellFamily::Posix);
    if let Some(k) = STATE.lock().unwrap().known.get_mut(id) {
        k.family = Some(family);
    }
    Ok(family)
}

/// One line every shell expands differently: cmd fills in `%COMSPEC%`, fish
/// `$FISH_VERSION`, PowerShell `$PSVersionTable`; a POSIX shell none of them.
pub(super) fn probe_line(nonce: &str) -> String {
    format!("echo __AMX_FAM_{nonce}_{PROBE_EXPR}.end")
}

/// What the probe line asks each shell to expand.
const PROBE_EXPR: &str = "%COMSPEC%_$FISH_VERSION.$PSVersionTable";

/// The family the probe's output (after the echo of the probe line) shows,
/// or `None` while it hasn't arrived.
pub(super) fn classify_probe(text: &str, nonce: &str) -> Option<ShellFamily> {
    let re = regex::Regex::new(&format!(r"__AMX_FAM_{}_(.*?)\.end", regex::escape(nonce))).ok()?;
    // The echo of the probe line is the line as typed, which no shell prints
    // back unchanged; with echo off there is none.
    let got = re
        .captures_iter(text)
        .filter_map(|c| c.get(1).map(|g| g.as_str().to_string()))
        .find(|g| g != PROBE_EXPR)?;
    let lower = got.to_ascii_lowercase();
    Some(if lower.contains("cmd.exe") {
        ShellFamily::Cmd
    } else if got.contains("PSVersionHashTable") {
        ShellFamily::Pwsh
    } else if got.starts_with("%COMSPEC%_") && got[10..].starts_with(|c: char| c.is_ascii_digit()) {
        ShellFamily::Fish
    } else {
        ShellFamily::Posix
    })
}

async fn probe_family(cx: &ToolCtx<'_>, id: &str) -> Result<ShellFamily> {
    let nonce = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    let start = read_log(cx, id, None, 1).await?.end;
    write(cx, id, &format!("{}\r", probe_line(&nonce))).await?;
    let deadline = Instant::now() + Duration::from_secs(5);
    while Instant::now() < deadline {
        tokio::time::sleep(POLL).await;
        let text = strip_ansi(&read_log(cx, id, Some(start), READ_ALL_LINES).await?.content);
        if let Some(f) = classify_probe(&text, &nonce) {
            return Ok(f);
        }
    }
    anyhow::bail!("the shell didn't answer the probe")
}

/// The `terminal` an action names (`shell_id` is accepted too), else the
/// agent's drawer, opened if this process hasn't opened it yet.
async fn resolve(arguments: &Value, cx: &ToolCtx<'_>) -> Result<String> {
    if let Some(id) = arg_str(arguments, "terminal").or_else(|| arg_str(arguments, "shell_id")) {
        return Ok(id.to_string());
    }
    if let Some(id) = STATE.lock().unwrap().drawer.clone() {
        return Ok(id);
    }
    let opened = open(arguments, cx).await?;
    Ok(opened["terminal"].as_str().unwrap_or_default().to_string())
}

// ── open / close ─────────────────────────────────────────────────────────

async fn open(arguments: &Value, cx: &ToolCtx<'_>) -> Result<Value> {
    let id = pty_shell::call("PtyShell", arguments, cx).await?;
    let connection = arg_str(arguments, "connection").map(str::to_string);
    remember(&id, Kind::Pty, connection.clone());
    // A remote shell's family is probed now, and only while it sits at a
    // prompt: the probe is typed, and a busy terminal would hand it to
    // whatever is running instead.
    if known(&id).family.is_none() {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let tail = strip_ansi(&read_log(cx, &id, None, 5).await?.content);
        if at_any_prompt(&tail, None) {
            family_of(cx, &id).await?;
        }
    }
    let mut out = target(connection.as_deref());
    out["terminal"] = json!(id);
    out["kind"] = json!("drawer");
    out["note"] = json!("Your pane's shell drawer: the same terminal the user sees there.");
    Ok(out)
}

async fn close(arguments: &Value, cx: &ToolCtx<'_>) -> Result<Value> {
    let id = resolve(arguments, cx).await?;
    let args = json!({ "shell_id": id });
    let message = match known(&id).kind {
        Kind::Background => shell::call("ShellStop", &args, cx).await?,
        Kind::Pty => pty_shell::call("PtyShellStop", &args, cx).await?,
    };
    Ok(json!({ "terminal": id, "result": message }))
}

// ── type ─────────────────────────────────────────────────────────────────

async fn type_action(arguments: &Value, client_name: &str, cx: &ToolCtx<'_>) -> Result<Value> {
    let started = Instant::now();
    let wait = wait_timeout(arguments, client_name);
    let id = resolve(arguments, cx).await?;
    let text = arguments.get("text").and_then(|v| v.as_str()).unwrap_or("");
    let keys = key_list(arguments)?;
    let submit = arguments.get("submit").and_then(|v| v.as_bool()).unwrap_or(false);
    if text.is_empty() && keys.is_empty() && !submit {
        anyhow::bail!("type needs text, keys or submit");
    }

    if known(&id).kind == Kind::Background {
        if !keys.is_empty() {
            anyhow::bail!("keys go to a terminal; a background job takes text on stdin only");
        }
        // A job's stdin takes whole lines (srv ends each write with a newline),
        // so text can't be typed without Enter: say so rather than submit it.
        if !submit {
            anyhow::bail!("a background job's stdin takes whole lines: pass submit: true to send text as a line");
        }
        let result = shell::call("ShellInput", &json!({ "shell_id": id, "text": text }), cx).await?;
        return Ok(json!({ "terminal": id, "result": result }));
    }

    if let (Some(rows), Some(cols)) = (arguments.get("rows"), arguments.get("cols")) {
        pty_shell::call("PtyShellResize", &json!({ "shell_id": id, "rows": rows, "cols": cols }), cx).await?;
    }
    let start = read_log(cx, &id, None, 1).await?.end;
    let mut bytes = to_cr(text);
    for k in &keys {
        bytes.push_str(k);
    }
    if submit {
        bytes.push('\r');
    }
    write(cx, &id, &bytes).await?;

    let mut out = json!({ "terminal": id, "since": start });
    if arguments.get("until").is_some() {
        // Skip the echo of typed text, one line per line typed (whether or
        // not the last was submitted): keys or a bare Enter echo no line of
        // their own.
        let waited = wait_on(arguments, cx, &id, start, text.lines().count(), started, wait).await?;
        out["wait"] = waited;
    } else {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    let tail_lines = arguments.get("tail_lines").and_then(|v| v.as_u64()).unwrap_or(15) as u32;
    if tail_lines > 0 {
        let log = read_log(cx, &id, Some(start), tail_lines).await?;
        out["output"] = json!(strip_ansi(&log.content));
        out["since"] = json!(log.end);
    }
    Ok(out)
}

/// `keys` as the bytes each names. An unknown name is an error, never typed.
fn key_list(arguments: &Value) -> Result<Vec<String>> {
    let Some(list) = arguments.get("keys") else { return Ok(vec![]) };
    let names: Vec<&str> = match list {
        Value::String(s) => vec![s.as_str()],
        Value::Array(a) => a.iter().filter_map(|v| v.as_str()).collect(),
        _ => anyhow::bail!("keys is a list of key names, e.g. [\"Ctrl+C\"] or [\"Down\", \"Enter\"]"),
    };
    names
        .iter()
        .map(|n| {
            key_bytes(n).ok_or_else(|| {
                anyhow::anyhow!(
                    "unknown key {n:?}: use Enter, Tab, Shift+Tab, Esc, Backspace, Delete, Insert, Space, \
                     Up, Down, Left, Right, Home, End, PageUp, PageDown, F1-F12, Ctrl+<letter>, Alt+<key>"
                )
            })
        })
        .collect()
}

/// The bytes a terminal expects for a named key. Enter is CR on every
/// platform: Windows consoles (ConPTY) end a line only on CR, and a Unix tty
/// maps CR to newline as it does for a Return key.
pub(super) fn key_bytes(name: &str) -> Option<String> {
    let trimmed = name.trim();
    let lower = trimmed.to_ascii_lowercase();
    let fixed = match lower.as_str() {
        "enter" | "return" => "\r",
        "tab" => "\t",
        "shift+tab" => "\x1b[Z",
        "esc" | "escape" => "\x1b",
        "backspace" => "\x7f",
        "delete" | "del" => "\x1b[3~",
        "insert" => "\x1b[2~",
        "space" => " ",
        "up" => "\x1b[A",
        "down" => "\x1b[B",
        "right" => "\x1b[C",
        "left" => "\x1b[D",
        "home" => "\x1b[H",
        "end" => "\x1b[F",
        "pageup" => "\x1b[5~",
        "pagedown" => "\x1b[6~",
        "f1" => "\x1bOP",
        "f2" => "\x1bOQ",
        "f3" => "\x1bOR",
        "f4" => "\x1bOS",
        "f5" => "\x1b[15~",
        "f6" => "\x1b[17~",
        "f7" => "\x1b[18~",
        "f8" => "\x1b[19~",
        "f9" => "\x1b[20~",
        "f10" => "\x1b[21~",
        "f11" => "\x1b[23~",
        "f12" => "\x1b[24~",
        _ => "",
    };
    if !fixed.is_empty() {
        return Some(fixed.to_string());
    }
    if let Some(rest) = lower.strip_prefix("ctrl+") {
        let mut chars = rest.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            return match c {
                'a'..='z' => Some(((c as u8 - b'a' + 1) as char).to_string()),
                '[' => Some("\x1b".to_string()),
                '\\' => Some("\x1c".to_string()),
                ']' => Some("\x1d".to_string()),
                '@' | ' ' => Some("\0".to_string()),
                _ => None,
            };
        }
    }
    if lower.starts_with("alt+") {
        let rest = &trimmed[4..];
        if rest.chars().count() == 1 {
            return Some(format!("\x1b{rest}"));
        }
        if let Some(k) = key_bytes(rest) {
            return Some(format!("\x1b{k}"));
        }
    }
    None
}

/// Typed text with every line break as CR, what a Return key sends: a lone
/// LF doesn't end a line in a Windows console.
pub(super) fn to_cr(text: &str) -> String {
    text.replace("\r\n", "\r").replace('\n', "\r")
}

/// Splits `s` into pieces of at most `max` characters, on char boundaries.
pub(super) fn chunks(s: &str, max: usize) -> Vec<String> {
    let chars: Vec<char> = s.chars().collect();
    chars.chunks(max.max(1)).map(|c| c.iter().collect()).collect()
}

async fn write(cx: &ToolCtx<'_>, id: &str, bytes: &str) -> Result<()> {
    for (i, piece) in chunks(bytes, CHUNK_CHARS).iter().enumerate() {
        if i > 0 {
            tokio::time::sleep(CHUNK_GAP).await;
        }
        let res = pty_shell::call("PtyShellInput", &json!({ "shell_id": id, "text": piece }), cx).await?;
        if !res.starts_with("wrote to shell") {
            anyhow::bail!("{res}");
        }
    }
    Ok(())
}

// ── read ─────────────────────────────────────────────────────────────────

struct Log {
    content: String,
    end: u64,
    truncated: bool,
}

async fn read_log(cx: &ToolCtx<'_>, id: &str, since: Option<u64>, tail_lines: u32) -> Result<Log> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let url = format!("{}/api/v1/ptyshell/read", cx.local_url.trim_end_matches('/'));
    let req = PtyShellReadRequest {
        shell_id: id.to_string(),
        agent_block_id: cx.block_id.to_string(),
        tail_lines: Some(tail_lines.max(1)),
        since,
    };
    let body = srv_post_json(cx.client, &url, cx.auth_key, &serde_json::to_value(&req)?, "Terminal read").await?;
    let r: PtyShellReadResponse = serde_json::from_value(body)?;
    // An escape sequence cut off by the end of what has been written so far
    // is left for the next read, with the cursor before it, so its tail
    // (`31m`) isn't read as text.
    let held = incomplete_escape(&r.content);
    let mut content = r.content;
    content.truncate(content.len() - held);
    Ok(Log { content, end: r.end.saturating_sub(held as u64), truncated: r.truncated })
}

/// The length in bytes of an escape sequence at the end of `s` that hasn't
/// ended yet: an `ESC`, a CSI (`ESC [`) without its final byte, or an OSC,
/// DCS, APC or PM string without its terminator. A long one is let through:
/// a string that never ends must not hold back everything after it.
pub(super) fn incomplete_escape(s: &str) -> usize {
    const MOST: usize = 256;
    let Some(p) = s.rfind('\x1b') else { return 0 };
    let rest = &s[p..];
    if rest.len() > MOST {
        return 0;
    }
    let mut chars = rest.chars().skip(1);
    let open = match chars.next() {
        None => true,
        Some('[') => !chars.any(|d| ('@'..='~').contains(&d)),
        Some(']' | 'P' | '_' | '^') => !chars.any(|d| d == '\x07'),
        Some(_) => false,
    };
    if open { rest.len() } else { 0 }
}

async fn read_action(arguments: &Value, cx: &ToolCtx<'_>) -> Result<Value> {
    let id = resolve(arguments, cx).await?;
    let (running, exit_code) = status(cx, &id).await?;
    if known(&id).kind == Kind::Background {
        let mut out = json!({
            "terminal": id, "kind": "background", "running": running, "exit_code": exit_code,
            "note": "A background job's output streams into its shell row in this conversation; this reads its state only.",
        });
        if !running {
            add_capture_outcome(cx, &id, &mut out).await;
        }
        return Ok(out);
    }
    let since = arguments.get("since").and_then(|v| v.as_u64());
    let tail_lines = arguments.get("tail_lines").and_then(|v| v.as_u64()).unwrap_or(80) as u32;
    let log = read_log(cx, &id, since, tail_lines).await?;
    let raw = arguments.get("raw").and_then(|v| v.as_bool()).unwrap_or(false);
    Ok(json!({
        "terminal": id,
        "output": if raw { log.content } else { strip_ansi(&log.content) },
        "truncated": log.truncated,
        "since": log.end,
        "running": running,
        "exit_code": exit_code,
    }))
}

async fn status(cx: &ToolCtx<'_>, id: &str) -> Result<(bool, Option<i32>)> {
    require_agent_env(cx.local_url, cx.auth_key, cx.block_id)?;
    let base = cx.local_url.trim_end_matches('/');
    match known(id).kind {
        Kind::Background => {
            let body = serde_json::to_value(ShellStatusRequest { shell_id: id.to_string() })?;
            let v = srv_post_json(cx.client, &format!("{base}/api/v1/shell/status"), cx.auth_key, &body, "Terminal status").await?;
            let r: ShellStatusResponse = serde_json::from_value(v)?;
            Ok((r.running, r.exit_code))
        }
        Kind::Pty => {
            let body = serde_json::to_value(PtyShellStatusRequest {
                shell_id: id.to_string(),
                agent_block_id: cx.block_id.to_string(),
            })?;
            let v = srv_post_json(cx.client, &format!("{base}/api/v1/ptyshell/status"), cx.auth_key, &body, "Terminal status").await?;
            let r: PtyShellStatusResponse = serde_json::from_value(v)?;
            Ok((r.running, r.exit_code))
        }
    }
}

/// Terminal output as plain text: escape sequences (CSI, OSC, DCS, two-byte
/// escapes) removed, a cursor move to another row read as a line break, CRLF as LF, a lone CR starting its line over (a
/// progress bar reads as its last state), backspace applied, other control
/// characters dropped.
pub(super) fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut line = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\x1b' => match chars.peek().copied() {
                Some('[') => {
                    chars.next();
                    for d in chars.by_ref() {
                        if ('@'..='~').contains(&d) {
                            // ConPTY often starts a new line by moving the cursor
                            // (CUP, HVP, CNL, VPA, CUD) instead of writing CRLF.
                            if matches!(d, 'H' | 'f' | 'E' | 'd' | 'B') && !line.trim().is_empty() {
                                out.push_str(line.trim_end());
                                out.push('\n');
                                line.clear();
                            }
                            break;
                        }
                    }
                }
                Some(']') | Some('P') | Some('_') | Some('^') => {
                    chars.next();
                    while let Some(d) = chars.next() {
                        if d == '\x07' {
                            break;
                        }
                        if d == '\x1b' {
                            if chars.peek() == Some(&'\\') {
                                chars.next();
                            }
                            break;
                        }
                    }
                }
                Some(_) => {
                    chars.next();
                }
                None => {}
            },
            '\r' => {
                if chars.peek() != Some(&'\n') {
                    line.clear();
                }
            }
            '\n' => {
                out.push_str(line.trim_end());
                out.push('\n');
                line.clear();
            }
            '\x08' => {
                line.pop();
            }
            '\t' => line.push('\t'),
            c if c.is_control() => {}
            c => line.push(c),
        }
    }
    out.push_str(&line);
    out
}

// ── wait ─────────────────────────────────────────────────────────────────

async fn wait_action(arguments: &Value, client_name: &str, cx: &ToolCtx<'_>) -> Result<Value> {
    let started = Instant::now();
    let wait = wait_timeout(arguments, client_name);
    let id = resolve(arguments, cx).await?;
    let since = match arguments.get("since").and_then(|v| v.as_u64()) {
        Some(s) => s,
        None if known(&id).kind == Kind::Pty => read_log(cx, &id, None, 1).await?.end,
        None => 0,
    };
    let mut out = wait_on(arguments, cx, &id, since, 0, started, wait).await?;
    out["terminal"] = json!(id);
    Ok(out)
}

#[derive(Debug)]
enum Until {
    Pattern(regex::Regex),
    Quiet,
    Prompt,
    Exit,
}

fn parse_until(arguments: &Value) -> Result<Until> {
    let until = arguments.get("until").and_then(|v| v.as_str()).unwrap_or("");
    let pattern = arguments.get("pattern").and_then(|v| v.as_str());
    match until {
        "pattern" => {
            let p = pattern.ok_or_else(|| anyhow::anyhow!("until \"pattern\" needs pattern"))?;
            let fixed = arguments.get("fixed").and_then(|v| v.as_bool()).unwrap_or(false);
            let src = if fixed { regex::escape(p) } else { p.to_string() };
            Ok(Until::Pattern(regex::Regex::new(&src).map_err(|e| anyhow::anyhow!("pattern: {e}"))?))
        }
        "quiet" => Ok(Until::Quiet),
        "prompt" => Ok(Until::Prompt),
        "exit" => Ok(Until::Exit),
        "" => anyhow::bail!("wait needs until: \"pattern\", \"quiet\", \"prompt\" or \"exit\""),
        other => anyhow::bail!("unknown until {other:?}: use \"pattern\", \"quiet\", \"prompt\" or \"exit\""),
    }
}

/// Blocks (polling srv) until the condition holds or the timeout passes.
/// `echo_lines`: the output starts with the echo of that many lines just
/// typed, which a pattern must not match (`type` with `text`).
async fn wait_on(
    arguments: &Value,
    cx: &ToolCtx<'_>,
    id: &str,
    since: u64,
    echo_lines: usize,
    started: Instant,
    wait: WaitTimeout,
) -> Result<Value> {
    wait_on_with_timeout(arguments, cx, id, since, echo_lines, started, wait).await
}

/// The polling loop. `started` and `wait` are the whole call's budget, so
/// time spent resolving the terminal and reading its cursor counts against
/// the same limit; tests pass a short budget without waiting out the cap.
async fn wait_on_with_timeout(
    arguments: &Value,
    cx: &ToolCtx<'_>,
    id: &str,
    since: u64,
    echo_lines: usize,
    started: Instant,
    wait: WaitTimeout,
) -> Result<Value> {
    let until = parse_until(arguments)?;
    let quiet_ms = arguments.get("quiet_ms").and_then(|v| v.as_u64()).unwrap_or(1500);
    let background = known(id).kind == Kind::Background;
    let exit = matches!(until, Until::Exit);
    if background && !exit {
        anyhow::bail!("a background job can only be waited on with until \"exit\"");
    }
    // A wait only reads: it never probes (that would type into whatever is
    // running). Without a known family, any shell's prompt counts.
    let family = known(id).family;
    let started = wait.budget_started(started, Instant::now());
    let deadline = started + Duration::from_millis(wait.effective_ms);
    // Quiet means no new bytes, not text of the same length: a spinner that
    // keeps overwriting one line is still printing.
    let mut last_end = u64::MAX;
    let mut last_change = Instant::now();
    loop {
        let elapsed = started.elapsed().as_millis() as u64;
        if exit {
            let (running, exit_code) = status(cx, id).await?;
            if !running {
                let mut out = json!({ "how": "exited", "exit_code": exit_code, "elapsed_ms": elapsed });
                add_capture_outcome(cx, id, &mut out).await;
                return Ok(out);
            }
        } else {
            let log = read_log(cx, id, Some(since), READ_ALL_LINES).await?;
            let text = strip_ansi(&log.content);
            if log.end != last_end {
                last_end = log.end;
                last_change = Instant::now();
            }
            let quiet_for = last_change.elapsed().as_millis() as u64;
            let searched = after_lines(&text, echo_lines);
            let found = match &until {
                Until::Pattern(re) => re.captures(searched).map(|c| {
                    c.iter().map(|m| m.map(|m| m.as_str().to_string())).collect::<Vec<_>>()
                }),
                Until::Quiet => (quiet_for >= quiet_ms).then(Vec::new),
                // The prompt is the terminal's last line now, whenever it was
                // printed: a shell already idle at it counts, not only output
                // that came after the call.
                Until::Prompt if quiet_for >= 300 => {
                    let now = strip_ansi(&read_log(cx, id, None, 5).await?.content);
                    at_any_prompt(&now, family).then(Vec::new)
                }
                Until::Prompt => None,
                Until::Exit => None,
            };
            if let Some(groups) = found {
                let how = match until {
                    Until::Pattern(_) => "matched",
                    Until::Quiet => "quiet",
                    _ => "prompt",
                };
                let mut out = json!({ "how": how, "elapsed_ms": elapsed, "since": log.end, "tail": tail(&text, 20) });
                if !groups.is_empty() {
                    out["match"] = json!(groups);
                }
                return Ok(out);
            }
            if Instant::now() >= deadline {
                let mut out = json!({ "how": "timeout", "elapsed_ms": elapsed, "since": log.end, "tail": tail(&text, 20) });
                add_timeout_clamp(&mut out, &wait);
                return Ok(out);
            }
        }
        if Instant::now() >= deadline {
            let mut out = json!({ "how": "timeout", "elapsed_ms": started.elapsed().as_millis() as u64 });
            add_timeout_clamp(&mut out, &wait);
            return Ok(out);
        }
        tokio::time::sleep(POLL).await;
    }
}

pub(super) fn after_first_line(text: &str) -> &str {
    after_lines(text, 1)
}

/// `text` after its first `n` lines (all of it for 0, none if it has fewer).
pub(super) fn after_lines(text: &str, n: usize) -> &str {
    let mut rest = text;
    for _ in 0..n {
        rest = rest.split_once('\n').map(|(_, r)| r).unwrap_or("");
    }
    rest
}

pub(super) fn tail(text: &str, lines: usize) -> String {
    let all: Vec<&str> = text.lines().collect();
    all[all.len().saturating_sub(lines)..].join("\n")
}

/// Whether the last non-empty line looks like the shell's prompt: cmd's
/// `C:\path>`, PowerShell's `PS C:\path>`, or a Unix prompt ending in $ # % > ❯.
pub(super) fn at_prompt(text: &str, family: ShellFamily) -> bool {
    let Some(last) = text.lines().rev().find(|l| !l.trim().is_empty()) else { return false };
    let last = last.trim_end();
    match family {
        ShellFamily::Cmd | ShellFamily::Pwsh => {
            let b = last.as_bytes();
            (b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && b[2] == b'\\' && last.ends_with('>'))
                || (last.starts_with("PS ") && last.ends_with('>'))
        }
        ShellFamily::Posix | ShellFamily::Fish => ["$", "#", "%", ">", "❯"].iter().any(|p| last.ends_with(p)),
    }
}

/// [`at_prompt`] for a known family, or any shell's prompt when it isn't known.
pub(super) fn at_any_prompt(text: &str, family: Option<ShellFamily>) -> bool {
    match family {
        Some(f) => at_prompt(text, f),
        None => at_prompt(text, ShellFamily::Cmd) || at_prompt(text, ShellFamily::Posix),
    }
}

// ── run ──────────────────────────────────────────────────────────────────

/// `command` without a trailing comment, for the shells whose comments run
/// from an unquoted `#` to the end of the line (a POSIX shell, fish,
/// PowerShell): the exit marker goes after the command on the same line, and
/// a comment would swallow it. Quotes and backslash escapes are respected.
pub(super) fn without_trailing_comment(command: &str, family: ShellFamily) -> &str {
    if family == ShellFamily::Cmd {
        return command;
    }
    let (mut single, mut double, mut escaped) = (false, false, false);
    let mut prev_space = true;
    for (i, c) in command.char_indices() {
        if escaped {
            escaped = false;
        } else if c == '\\' && !single && family != ShellFamily::Pwsh {
            escaped = true;
        } else if c == '`' && family == ShellFamily::Pwsh && !single {
            escaped = true;
        } else if c == '\'' && !double {
            single = !single;
        } else if c == '"' && !single {
            double = !double;
        } else if c == '#' && !single && !double && prev_space {
            return command[..i].trim_end();
        }
        prev_space = c.is_whitespace();
    }
    command
}

/// `command` without a trailing `;` (a POSIX shell, fish, PowerShell): the
/// marker starts with its own `;`, and bash refuses `;;` outside a `case`.
/// cmd has no `;` separator, so its command is unchanged.
pub(super) fn without_trailing_semicolon(command: &str, family: ShellFamily) -> &str {
    let c = command.trim_end();
    let esc = if family == ShellFamily::Pwsh { '`' } else { '\\' };
    match c.strip_suffix(';') {
        Some(before) if family != ShellFamily::Cmd => {
            let escaped = before.chars().rev().take_while(|&ch| ch == esc).count() % 2 == 1;
            if escaped { c } else { before.trim_end() }
        }
        _ => c,
    }
}

/// How `command` ends if it doesn't end a command: in the background (`&`),
/// or waiting for more (a pipe, `&&`, `||`, a line continuation). The exit
/// marker can't follow such a line, so `run` refuses it instead of waiting
/// out its timeout.
pub(super) fn open_ending(command: &str, family: ShellFamily) -> Option<&'static str> {
    let (esc, name) = match family {
        ShellFamily::Cmd => ('^', "^"),
        ShellFamily::Pwsh => ('`', "`"),
        ShellFamily::Posix | ShellFamily::Fish => ('\\', "\\"),
    };
    // An odd run of escape characters escapes what follows; an even run is
    // escaped escape characters.
    let escapes = |s: &str| s.chars().rev().take_while(|&ch| ch == esc).count() % 2 == 1;
    let c = command.trim_end();
    for end in ["&&", "||", "|", "&"] {
        if let Some(before) = c.strip_suffix(end) {
            // `\&` or `^|` is the character itself, typed as an argument.
            return (!escapes(before)).then_some(end);
        }
    }
    escapes(c).then_some(name)
}

/// The command with an exit-code marker after it, in the shell's own syntax,
/// tagged with this run's `nonce` so no earlier run's marker is taken for it.
/// cmd expands `%ERRORLEVEL%` when it reads the line, before the command runs,
/// so `call` with `%^ERRORLEVEL%` defers it; fish has `$status` for `$?`;
/// PowerShell reports a native command's code in `$LASTEXITCODE` and a
/// cmdlet's success in `$?`. The typed line itself never matches
/// [`exit_marker`]: it has `%^ERRORLEVEL%`, `$?`, `$status` or a `$(...)`
/// expression, not digits.
pub(super) fn with_exit_marker(command: &str, family: ShellFamily, nonce: &str) -> String {
    match family {
        ShellFamily::Cmd => format!("{command} & call echo __AMX_RC_{nonce}_%^ERRORLEVEL%__"),
        ShellFamily::Posix => format!("{command}; echo \"__AMX_RC_{nonce}_$?__\""),
        // fish does no brace expansion inside double quotes: $status goes
        // between two quoted parts, which fish joins into one word.
        ShellFamily::Fish => format!("{command}; echo \"__AMX_RC_{nonce}_\"$status\"__\""),
        ShellFamily::Pwsh => format!(
            "{command}; echo \"__AMX_RC_{nonce}_$(if ($?) {{ 0 }} elseif ($LASTEXITCODE) {{ $LASTEXITCODE }} else {{ 1 }})__\""
        ),
    }
}

/// `command` run in `cwd`: the drawer is a long-lived shell, so `run`'s cwd
/// is a `cd` in front of the command (cmd's `/d` changes the drive too). The
/// path is quoted so the shell takes it literally (no variables, globs or
/// command syntax), except a leading `~`, which still means home.
pub(super) fn in_dir(command: &str, cwd: &str, family: ShellFamily) -> Result<String> {
    let home_rest = match cwd {
        "~" => Some(""),
        _ => cwd.strip_prefix("~/").or_else(|| cwd.strip_prefix("~\\")),
    };
    Ok(match family {
        ShellFamily::Cmd => {
            // cmd expands %VAR% even inside quotes, and has no way to quote it.
            if cwd.contains('%') {
                anyhow::bail!("cmd can't take a cwd with % literally: cd there with type first, then run");
            }
            format!("cd /d \"{cwd}\" && {command}")
        }
        ShellFamily::Posix | ShellFamily::Fish => {
            let quote = |s: &str| match family {
                ShellFamily::Fish => format!("'{}'", s.replace('\\', "\\\\").replace('\'', "\\'")),
                _ => format!("'{}'", s.replace('\'', "'\\''")),
            };
            let dir = match home_rest {
                Some("") => "~".to_string(),
                Some(rest) => format!("~/{}", quote(rest)),
                None => quote(cwd),
            };
            format!("cd {dir} && {command}")
        }
        ShellFamily::Pwsh => {
            let quote = |s: &str| format!("'{}'", s.replace('\'', "''"));
            let dir = match home_rest {
                Some("") => "$HOME".to_string(),
                Some(rest) => format!("(Join-Path $HOME {})", quote(rest)),
                None => quote(cwd),
            };
            format!("Set-Location -LiteralPath {dir}; {command}")
        }
    })
}

/// The key that clears a half-typed input line before `run` types: Esc in
/// cmd and PowerShell, Ctrl+U in a Unix shell (readline, zsh's line editor, fish).
pub(super) fn clear_line(family: ShellFamily) -> &'static str {
    match family {
        ShellFamily::Cmd | ShellFamily::Pwsh => "\x1b",
        ShellFamily::Posix | ShellFamily::Fish => "\x15",
    }
}

/// Finds this run's marker in output after the echo of the typed command:
/// the command's own output (between the echo and the marker) and its exit code.
pub(super) fn exit_marker(text: &str, nonce: &str) -> Option<(String, i64)> {
    let re = regex::Regex::new(&format!(r"__AMX_RC_{}_(-?\d+)__", regex::escape(nonce))).ok()?;
    let caps = re.captures(text)?;
    let m = caps.get(0)?;
    let code = caps[1].parse().ok()?;
    // The output starts after the echo of the typed line, which ends with the
    // marker as typed (its nonce, then no digits); a long line can wrap over
    // several. With echo off (`stty -echo`) there is none, and nothing is cut.
    let tag = format!("__AMX_RC_{nonce}_");
    let before = &text[..m.start()];
    // Matched with the line breaks taken out, as the terminal may wrap the
    // echo in the middle of the tag.
    let kept: Vec<(usize, char)> = before.char_indices().filter(|(_, c)| *c != '\n').collect();
    let joined: String = kept.iter().map(|(_, c)| *c).collect();
    let start = match joined.rfind(&tag) {
        Some(j) => {
            let at = kept[joined[..j + tag.len()].chars().count() - 1].0;
            before[at..].find('\n').map(|n| at + n + 1).unwrap_or(m.start())
        }
        None => 0,
    };
    // Everything up to the marker is output, including a last line that
    // didn't end in a newline (`printf x` puts the marker right after the x).
    Some((text[start..m.start()].trim_end().to_string(), code))
}

/// Waits briefly for the terminal to show a shell prompt, and refuses if it
/// doesn't: something else is running in it.
async fn await_prompt(cx: &ToolCtx<'_>, id: &str) -> Result<()> {
    let family = known(id).family;
    let deadline = Instant::now() + Duration::from_millis(2000);
    loop {
        let tail = strip_ansi(&read_log(cx, id, None, 5).await?.content);
        if at_any_prompt(&tail, family) {
            return Ok(());
        }
        if Instant::now() >= deadline {
            anyhow::bail!(
                "the terminal isn't at a shell prompt, so something is running in it: read it, drive it with type, \
                 or wait with until \"prompt\"; run types a command only at a prompt"
            );
        }
        tokio::time::sleep(POLL).await;
    }
}

/// Whether `run` touches Vault values: gives the command some (`secrets`,
/// `stdin_secret`, `secret_files`) or keeps what it prints (`capture`).
fn gives_secrets(arguments: &Value) -> bool {
    let named = |k: &str| arguments.get(k).is_some_and(|s| s.as_object().is_some_and(|o| !o.is_empty()));
    named("secrets")
        || named("secret_files")
        || arguments.get("stdin_secret").and_then(Value::as_str).is_some_and(|s| !s.trim().is_empty())
        || captures(arguments)
}

/// How long `run` with `secrets` waits for srv to know the job before saying it may not have started.
const NEVER_STARTED: Duration = Duration::from_secs(15);

/// The shell a job runs in, for telling the agent how its secrets are read.
/// A `run` with secrets (and every background `run`) is a pipe job, not the
/// terminal drawer: srv runs it through cmd.exe on Windows and `sh -c`
/// elsewhere locally (`shell_node.rs`), through the distro's `sh -c` in WSL
/// (`remote::wsl::launch`), and through the remote host's login shell over
/// SSH (`remote::ssh::launch_exec`). Which of those ran is decided here, from
/// the connection the agent asked for, the same way srv decides it. One
/// reach limit: srv refuses to deliver Vault values over WSL or SSH
/// (`shell_secrets.rs`), so a run given environment secrets only ever runs
/// locally; the WSL and remote labels serve capture-only runs there, whose
/// answers name the shell without listing variables.
#[derive(Clone, Copy, Debug, PartialEq)]
enum JobShell {
    /// Local on Windows: cmd.exe, which expands `%NAME%` only.
    Cmd,
    /// Local elsewhere or in WSL: `sh -c`, which expands `$NAME` and `${NAME}`.
    Posix,
    /// Over SSH: the remote login shell (bash, zsh, fish, …), not known here.
    Remote,
}

fn job_shell(connection: Option<&str>) -> JobShell {
    match connection.filter(|c| *c != "local") {
        None if cfg!(windows) => JobShell::Cmd,
        None => JobShell::Posix,
        Some(c) if c.starts_with("wsl://") => JobShell::Posix,
        Some(_) => JobShell::Remote,
    }
}

/// What to call the job's shell in an answer: the shell itself, and where.
fn job_shell_label(connection: Option<&str>) -> &'static str {
    match job_shell(connection) {
        JobShell::Cmd => "cmd.exe",
        JobShell::Posix if connection.is_some_and(|c| c.starts_with("wsl://")) => "sh in the distro",
        JobShell::Posix => "sh",
        JobShell::Remote => "the remote host's login shell",
    }
}

/// The environment variable names `run` gives the command, sorted so an
/// answer reads the same however the agent ordered them: the names the Vault
/// values themselves go in under (`secrets`), and the names holding the path
/// to a file with the value in it (`secret_files`) — the two are told apart,
/// because a file's variable holds its path, not its value.
fn secret_var_names(arguments: &Value) -> (Vec<String>, Vec<String>) {
    let names_of = |key: &str| {
        let mut names: Vec<String> = arguments.get(key).and_then(Value::as_object).into_iter().flat_map(|o| o.keys().cloned()).collect();
        names.sort();
        names.dedup();
        names
    };
    (names_of("secrets"), names_of("secret_files"))
}

/// The forms in `command` that name a given secret but that `shell` does not
/// expand, so the placeholder went in literally (or, in `sh`, expanded the
/// wrong variable): `$NAME`/`$env:NAME` under cmd.exe, `%NAME%`/`$env:NAME`
/// under `sh`. Only the given names are looked for, and only names — never a
/// value — come back. A form a child shell the command itself starts would
/// expand is not flagged: `pwsh -Command "...$env:NAME..."` under cmd.exe
/// passes the expression through for PowerShell to read from the inherited
/// environment, and `bash -c '...$NAME...'` likewise under a POSIX shell.
fn unexpanded_forms(command: &str, names: &[String], shell: JobShell) -> Vec<String> {
    let child = child_shells(command);
    let mut forms: Vec<String> = Vec::new();
    for name in names {
        let wrong: Vec<String> = match shell {
            JobShell::Cmd => vec![format!("${{{name}}}"), format!("$env:{name}"), format!("${name}")],
            JobShell::Posix | JobShell::Remote => vec![format!("$env:{name}"), format!("%{name}%")],
        };
        forms.extend(wrong.into_iter().filter(|f| form_present(command, f) && !child_expands(f, &child)));
    }
    forms.sort();
    forms.dedup();
    forms
}

/// Whether `command` holds the placeholder `form` as a whole reference. The
/// bare forms (`$NAME`, `$env:NAME`) need a boundary after the name — the
/// next character must not continue an identifier — or `$API_KEY_2` would
/// pass for the secret `API_KEY`. The bracketed forms (`${NAME}`, `%NAME%`)
/// are delimited by their closing character.
fn form_present(command: &str, form: &str) -> bool {
    let bare = form.starts_with('$') && !form.starts_with("${");
    command.match_indices(form).any(|(at, _)| {
        !bare || command[at + form.len()..].chars().next().is_none_or(|c| !(c.is_ascii_alphanumeric() || c == '_'))
    })
}

/// Which child shells `command` itself starts: a known shell program
/// (`pwsh`, `powershell`, `bash`, `sh`, `zsh`, `cmd`, with or without `.exe`
/// or a path) in command position — the first word of the command or of a
/// step after `;`, `&&`, `||`, `|` or a bracket. A shell name appearing as an
/// ordinary argument or path (`./cmd/config.json`) starts nothing, so it
/// exempts nothing.
fn child_shells(command: &str) -> std::collections::HashSet<String> {
    let known = ["pwsh", "powershell", "bash", "sh", "zsh", "cmd"];
    command
        .split(|c: char| matches!(c, ';' | '&' | '|' | '(' | ')' | '\n'))
        .filter_map(|segment| {
            let word = segment.split_whitespace().next()?;
            let word = word.trim_matches(|c| c == '"' || c == '\'');
            let base = word.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
            let base = base.strip_suffix(".exe").unwrap_or(&base);
            known.contains(&base).then(|| base.to_string())
        })
        .collect()
}

/// Whether a child shell among `child` expands the placeholder form `form`
/// (a `$NAME`, `${NAME}`, `$env:NAME` or `%NAME%` built by
/// [`unexpanded_forms`]): PowerShell reads `$env:NAME`, a POSIX shell
/// `$NAME`/`${NAME}`, and cmd.exe `%NAME%`.
fn child_expands(form: &str, child: &std::collections::HashSet<String>) -> bool {
    if form.starts_with("$env:") {
        child.contains("pwsh") || child.contains("powershell")
    } else if form.starts_with("%") {
        child.contains("cmd")
    } else {
        child.iter().any(|c| c == "bash" || c == "sh" || c == "zsh")
    }
}

/// What a `run` with secrets says about its shell: which shell ran the
/// command, the variable names the secrets went in under, that shell's syntax
/// for reading them, and a warning for any placeholder in the command that
/// shell does not expand. Names only, never a value.
fn secrets_note(arguments: &Value, command: &str) -> String {
    let connection = arg_str(arguments, "connection");
    let shell = job_shell(connection);
    let label = job_shell_label(connection);
    let (values, files) = secret_var_names(arguments);
    let mut note = format!("Ran in {label}.");
    if !values.is_empty() {
        let read_as = match shell {
            JobShell::Cmd => format!("cmd.exe reads them as %NAME% (e.g. %{0}%)", values[0]),
            JobShell::Posix => format!("sh reads them as $NAME (e.g. ${0})", values[0]),
            JobShell::Remote => format!("a POSIX login shell (bash, zsh) reads them as $NAME (e.g. ${0})", values[0]),
        };
        note.push_str(&format!(" The secrets are environment variables ({}) in its environment: {read_as}.", values.join(", ")));
    }
    if !files.is_empty() {
        note.push_str(&format!(" secret_files put the path to the file holding each value in environment variable(s) ({}).", files.join(", ")));
    }
    let mut names = values;
    names.extend(files);
    let forms = unexpanded_forms(command, &names, shell);
    if !forms.is_empty() {
        let warning = match shell {
            JobShell::Cmd => "cmd.exe does not expand that form, so it went in literally; use %NAME%".to_string(),
            JobShell::Posix => "sh does not expand that form, so the secret did not reach the command that way; use $NAME".to_string(),
            JobShell::Remote => "a POSIX login shell does not expand that form, so the secret may not have reached the command that way; use $NAME".to_string(),
        };
        note.push_str(&format!(" Warning: {} in the command names a secret in a form {warning}.", forms.join(", ")));
    }
    note
}

/// Adds the shell a secrets run ran in to its answer: a `shell` field naming
/// it, and [`secrets_note`] appended to the answer's note.
fn say_which_shell(out: &mut Value, arguments: &Value, command: &str) {
    out["shell"] = json!(job_shell_label(arg_str(arguments, "connection")));
    let note = secrets_note(arguments, command);
    match out.get_mut("note") {
        Some(Value::String(existing)) => *existing = format!("{existing} {note}"),
        _ => out["note"] = json!(note),
    }
}

/// `run` with `secrets`, not in the background: starts the job (srv asks the person
/// first), waits for it to end, and returns its output as srv cleaned it of the
/// Vault values, with its exit code. A job that outlasts `timeout_ms` keeps running
/// as a background job.
async fn run_with_secrets(
    arguments: &Value,
    command: &str,
    cx: &ToolCtx<'_>,
    started: Instant,
    wait: WaitTimeout,
) -> Result<Value> {
    if command.contains('\n') {
        anyhow::bail!("run takes one command line; join steps with && (or put them in a script file)");
    }
    let mut args = arguments.clone();
    args["cmd"] = json!(command);
    let created = shell::create(&args, cx).await?;
    let mut out = wait_for_job(arguments, created.shell_id, cx, started, wait).await?;
    if let Some(a) = created.approval {
        out["approval"] = json!(a);
    }
    say_which_shell(&mut out, arguments, command);
    Ok(out)
}

/// Waits for job `id`, started by [`run_with_secrets`], and returns its output.
async fn wait_for_job(
    arguments: &Value,
    id: String,
    cx: &ToolCtx<'_>,
    started: Instant,
    wait: WaitTimeout,
) -> Result<Value> {
    remember(&id, Kind::Background, arg_str(arguments, "connection").map(str::to_string));
    if captures(arguments) {
        CAPTURES.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone());
    }
    let started = wait.budget_started(started, Instant::now());
    let deadline = started + Duration::from_millis(wait.effective_ms);
    let base = cx.local_url.trim_end_matches('/').to_string();
    // Proves which agent is asking: the output is the pane's own. Signed afresh for each poll, since srv
    // refuses a signature older than five minutes and a wait can be longer.
    sign_ui_automation_auth().map_err(|e| anyhow::anyhow!("the job started, but reading its output needs this agent's signed identity: {e}"))?;
    // srv registers a job's output only once its process has started, so the first polls
    // can find nothing, and a poll can fail for a moment: retry, and never lose the job.
    let mut seen = false;
    let mut last_error = String::new();
    let mut last: Option<agentmux_common::api_types::ShellOutputResponse> = None;
    loop {
        let body = serde_json::to_value(agentmux_common::api_types::ShellOutputRequest { shell_id: id.clone(), auth: sign_ui_automation_auth()? })?;
        let polled = srv_post_json(cx.client, &format!("{base}/api/v1/shell/output"), cx.auth_key, &body, "Terminal output").await;
        match polled.and_then(|v| Ok(serde_json::from_value::<agentmux_common::api_types::ShellOutputResponse>(v)?)) {
            Ok(r) => {
                seen = true;
                last = Some(r);
            }
            Err(e) => last_error = e.to_string(),
        }
        // A job that never shows up (it failed to start) isn't waited for the whole timeout.
        if !seen && (started.elapsed() > NEVER_STARTED || Instant::now() >= deadline) {
            return Ok(json!({
                "terminal": id,
                "how": "no-output",
                "note": format!("The job was created but srv has no output for it, so it may not have started ({last_error}). Check it with wait until \"exit\"; close stops it."),
            }));
        }
        let Some(r) = last.clone() else {
            tokio::time::sleep(POLL).await;
            continue;
        };
        let lines: Vec<&str> = r.output.lines().collect();
        let cut = lines.len() > MAX_RUN_LINES;
        let output = lines[lines.len().saturating_sub(MAX_RUN_LINES)..].join("\n");
        // The job ended, as the last good poll saw it; a poll that failed since is not news.
        if !r.running {
            let mut done = json!({
                "terminal": id,
                "exit_code": r.exit_code,
                "output": output,
                "truncated": r.truncated || cut,
                "duration_ms": started.elapsed().as_millis() as u64,
                "note": "The output is cleaned of the Vault values the command was given or printed: they show as [vault:<id>].",
            });
            if !r.captured.is_empty() {
                done["captured"] = json!(r.captured);
            }
            if let Some(why) = r.withheld {
                done["withheld"] = json!(why);
                done["note"] = json!(if r.captured.is_empty() {
                    "The capture failed, so the output is withheld: nothing it printed went into the Vault. The person can open the output in the Vault."
                } else {
                    "The values went into the Vault (captured), but the output is withheld: it couldn't be cleaned of them."
                });
            }
            return Ok(done);
        }
        if Instant::now() >= deadline {
            let mut out = json!({
                "terminal": id,
                "how": "timeout",
                "running": true,
                "output": output,
                "truncated": r.truncated || cut,
                "note": if arguments.get("capture").is_some_and(|c| !c.is_null()) {
                    "Still running as a background job; its output is held until it ends, for capture: wait with until \"exit\" waits for it; close stops it."
                } else {
                    "Still running as a background job: wait with until \"exit\" waits for it; close stops it."
                },
            });
            add_timeout_clamp(&mut out, &wait);
            return Ok(out);
        }
        tokio::time::sleep(POLL).await;
    }
}

/// What a `run` can't work with, found before it runs anything.
fn check_run_arguments(arguments: &Value) -> Result<()> {
    for key in ["secrets", "secret_files"] {
        if let Some(s) = arguments.get(key).filter(|v| !v.is_null()) {
            if !s.as_object().is_some_and(|o| o.values().all(|v| v.is_string())) {
                anyhow::bail!("{key} must be an object of environment variable names to Vault entry ids, e.g. {{\"STRIPE_API_KEY\": \"api-key-stripe\"}}");
            }
        }
    }
    if arguments.get("stdin_secret").is_some_and(|v| !v.is_null() && !v.is_string()) {
        anyhow::bail!("stdin_secret is one Vault entry id, e.g. \"api-key-registry\"");
    }
    // Checked before choosing how to run: a malformed capture must never fall
    // through to the terminal the person watches, where the value would show.
    if let Some(c) = arguments.get("capture").filter(|v| !v.is_null()) {
        if !c.as_array().is_some_and(|a| !a.is_empty() && a.iter().all(Value::is_object)) {
            anyhow::bail!("capture is a list of rules, e.g. [{{\"as\": {{\"kind\": \"api-key\", \"label\": \"GitHub token\"}}, \"from\": {{\"stdout\": \"all\"}}}}]; the command did not run");
        }
    }
    Ok(())
}

/// `run` with `background: true`: starts the job and returns at once.
async fn run_background(arguments: &Value, command: &str, cx: &ToolCtx<'_>) -> Result<Value> {
    let mut args = arguments.clone();
    args["cmd"] = json!(command);
    let created = shell::create(&args, cx).await?;
    let id = created.shell_id;
    remember(&id, Kind::Background, arg_str(arguments, "connection").map(str::to_string));
    if captures(arguments) {
        CAPTURES.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone());
    }
    let mut out = json!({
        "terminal": id,
        "kind": "background",
        "note": "Runs as a background job; its output streams into a shell row in this conversation. \
                 wait with until \"exit\" waits for it; close stops it.",
    });
    if let Some(a) = created.approval {
        out["approval"] = json!(a);
    }
    // A background job given Vault values runs in the same job shell as a
    // foreground one, so its answer names that shell the same way.
    if gives_secrets(arguments) {
        say_which_shell(&mut out, arguments, command);
    }
    Ok(out)
}

async fn run_action(arguments: &Value, client_name: &str, cx: &ToolCtx<'_>) -> Result<Value> {
    let started = Instant::now();
    let wait = wait_timeout_or(arguments, client_name, 120_000);
    let command = arg_str(arguments, "command").ok_or_else(|| anyhow::anyhow!("run needs command"))?;
    let background = arguments.get("background").and_then(|v| v.as_bool()).unwrap_or(false);
    check_run_arguments(arguments)?;
    // A command given Vault secrets never goes through the terminal the person watches (its
    // line would be typed there with the value in the environment's reach, and its output
    // read back from the screen): it runs as a job whose output srv cleans of the values.
    if !background && gives_secrets(arguments) {
        return run_with_secrets(arguments, command, cx, started, wait).await;
    }
    if background {
        return run_background(arguments, command, cx).await;
    }
    if command.contains('\n') {
        anyhow::bail!("run takes one command line; join steps with && (or use type for a script)");
    }
    let mut id = resolve(arguments, cx).await?;
    // A connection other than the drawer's goes through open, so srv answers
    // as it does for open: the drawer switches, or a conflict says why not.
    // Without this the command would run on whatever the drawer is on.
    if let Some(wanted) = arg_str(arguments, "connection") {
        let current = known(&id).connection.unwrap_or_else(|| "local".to_string());
        if wanted != current && arg_str(arguments, "terminal").is_none() {
            id = open(arguments, cx).await?["terminal"].as_str().unwrap_or_default().to_string();
        }
    }
    // run types a command line, which only a shell at its prompt reads as
    // one: anything else (a REPL, a wizard, a TUI) would take the keys.
    await_prompt(cx, &id).await?;
    let family = family_of(cx, &id).await?;
    let command = without_trailing_semicolon(without_trailing_comment(command, family), family);
    if let Some(end) = open_ending(command, family) {
        anyhow::bail!(
            "run waits for a command to finish, and this one ends with {end:?}: \
             complete it, or for one that keeps running pass background: true"
        );
    }
    let line = match arg_str(arguments, "cwd") {
        Some(cwd) => in_dir(command, cwd, family)?,
        None => command.to_string(),
    };
    let nonce = uuid::Uuid::new_v4().simple().to_string()[..8].to_string();
    write(cx, &id, clear_line(family)).await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    let start = read_log(cx, &id, None, 1).await?.end;
    write(cx, &id, &format!("{}\r", with_exit_marker(&line, family, &nonce))).await?;
    let started = wait.budget_started(started, Instant::now());
    let deadline = started + Duration::from_millis(wait.effective_ms);
    loop {
        let log = read_log(cx, &id, Some(start), READ_ALL_LINES).await?;
        let text = strip_ansi(&log.content);
        if let Some((output, exit_code)) = exit_marker(&text, &nonce) {
            let lines: Vec<&str> = output.lines().collect();
            let truncated = lines.len() > MAX_RUN_LINES;
            let output = lines[lines.len().saturating_sub(MAX_RUN_LINES)..].join("\n");
            return Ok(json!({
                "terminal": id,
                "exit_code": exit_code,
                "output": output,
                "truncated": truncated,
                "duration_ms": started.elapsed().as_millis() as u64,
                "since": log.end,
            }));
        }
        if Instant::now() >= deadline {
            let mut out = json!({
                "terminal": id,
                "how": "timeout",
                "note": "Still running (or waiting for input). Read it, type into it, or send keys [\"Ctrl+C\"].",
                "tail": tail(&text, 20),
                "since": log.end,
            });
            add_timeout_clamp(&mut out, &wait);
            return Ok(out);
        }
        tokio::time::sleep(POLL).await;
    }
}

#[cfg(test)]
#[path = "../tests/terminal_tests.rs"]
mod tests;
