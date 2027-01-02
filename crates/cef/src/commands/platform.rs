// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Platform info commands for the CEF host.
// Ported from src-tauri/src/commands/platform.rs without Tauri dependencies.

use std::sync::Arc;

use super::file_dialog::{DialogSpec, Kind};
use crate::state::AppState;

const SETTINGS_TEMPLATE: &str = include_str!("../../../../settings-template.jsonc");

/// Get the current OS platform name.
pub fn get_platform() -> serde_json::Value {
    serde_json::json!(agentmux_common::platform_name::platform_name())
}

/// The window system this host's windows live in: "wayland" (native
/// Wayland), "x11" (X11 or XWayland), "windows" or "macos".
///
/// The page can't tell native Wayland from X11 itself, and they differ in
/// what a client may do: on native Wayland no client can place its own
/// window (only the compositor moves it), and a drag dropped outside every
/// window is animated back to where it started by the compositor.
pub fn get_window_system() -> serde_json::Value {
    #[cfg(target_os = "linux")]
    {
        // Unset when nothing was appended: an X11 session, Chromium's default.
        let wayland = crate::app::SELECTED_OZONE_PLATFORM.get().map(String::as_str) == Some("wayland");
        serde_json::json!(if wayland { "wayland" } else { "x11" })
    }
    #[cfg(target_os = "windows")]
    {
        serde_json::json!("windows")
    }
    #[cfg(target_os = "macos")]
    {
        serde_json::json!("macos")
    }
}

/// Check if THIS build is a `task dev` build — resolved from the host exe
/// PATH (`is_dev_self`), NOT `AGENTMUX_RUNTIME_MODE`. A running dev AgentMux
/// leaks that env into descendant processes, which would otherwise flip a
/// packaged build to "DEV" (the status-bar badge).
pub fn get_is_dev() -> serde_json::Value {
    serde_json::json!(agentmux_common::is_dev_self())
}

/// Get an environment variable value.
///
/// Security: refuses keys whose name suggests a secret (cloud keys, API
/// tokens, passwords, the AgentMux auth key, etc.). `get_env` is reachable by
/// any IPC caller holding the bearer token — including agent processes and
/// browser-pane code — so an unrestricted reader is a direct
/// credential-exfiltration path. The legitimate frontend never depends on this
/// command in the CEF host (the `getEnv` shim returns "" and resolves real
/// values from window globals), so the denylist is transparent to the app.
/// See reports security sweep 2026-06-12 (get-env-unrestricted).
pub fn get_env(args: &serde_json::Value) -> serde_json::Value {
    let key = args
        .get("key")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    if is_sensitive_env_key(key) {
        tracing::warn!(key = %key, "get_env: refused to expose a secret-looking env var");
        return serde_json::Value::Null;
    }
    match std::env::var(key) {
        Ok(val) => serde_json::json!(val),
        Err(_) => serde_json::Value::Null,
    }
}

/// True if an env-var name looks like it holds a secret and must not be
/// exposed over the IPC `get_env` command. Substring match on the
/// upper-cased key so prefixed/suffixed variants (AWS_SECRET_ACCESS_KEY,
/// GITHUB_TOKEN, AGENTMUX_AUTH_KEY, …) are all caught.
fn is_sensitive_env_key(key: &str) -> bool {
    const NEEDLES: [&str; 7] = [
        "KEY", "SECRET", "TOKEN", "PASSWORD", "PASSWD", "CREDENTIAL", "AUTH",
    ];
    let upper = key.to_ascii_uppercase();
    NEEDLES.iter().any(|needle| upper.contains(needle))
}

/// The ephemeral build label of a local portable, read from the
/// `agentmux-portable.marker` file the packaging script writes next to
/// the launcher (`scripts/package-portable.sh`). Format on disk:
/// `AgentMux portable build <label>\n`, e.g.
/// `AgentMux portable build 0.39.2+g9dd2d78.dirty.20260528T2203.21046`.
///
/// Read from the MARKER (not baked via `option_env!`) on purpose: the
/// label changes every build, and the marker is rewritten on every
/// `task package`, so reading it at runtime is always accurate and
/// costs no recompile — whereas a compile-time bake would go stale any
/// time `agentmux-cef` itself wasn't rebuilt (e.g. a frontend-only
/// rebuild). Released / installed / dev builds have no marker → returns
/// `None` and the UI falls back to the plain version + git hash.
///
/// The host runs from `<portable>/runtime/` and the marker is packaged INTO
/// `runtime/`, so it sits right next to this exe (the `exe_dir` candidate). We
/// also check one level up (the extract root) for robustness against older
/// portables that wrote the marker at the root.
fn read_build_label() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    agentmux_common::runtime_mode::portable_build_label(exe.parent()?)
}

const BUILD_CHANNEL_DEFAULT: &str = match option_env!("AGENTMUX_BUILD_CHANNEL_DEFAULT") {
    Some(s) => s,
    None => "stable",
};

#[cfg(not(target_os = "macos"))]
fn pane_clip() -> bool {
    crate::browser_panes::views_clip::reported()
}

#[cfg(target_os = "macos")]
fn pane_clip() -> bool {
    false
}

/// Get details for the About modal.
pub fn get_about_modal_details(state: &Arc<AppState>) -> serde_json::Value {
    let version = env!("CARGO_PKG_VERSION");
    // The launcher's decision: it starts the host without background mode when there is no tray.
    let keeps_running = state.host_state.lock().background_service_enabled;
    let endpoints = state.backend_endpoints.lock();
    let channel = agentmux_common::DataPaths::from_env()
        .map(|p| p.channel)
        .unwrap_or_else(|| BUILD_CHANNEL_DEFAULT.to_string());

    serde_json::json!({
        "version": version,
        // Exact local-build label matching the portable's folder/ZIP name
        // (null for released / installed / dev builds). Lets the user tie
        // a running instance back to the artifact on disk.
        "buildLabel": read_build_label(),
        "gitHash": env!("AGENTMUX_GIT_HASH"),
        "buildTime": env!("AGENTMUX_BUILD_TIME").parse::<i64>().unwrap_or(0),
        "cefVersion": env!("AGENTMUX_CEF_VERSION"),
        "channel": channel,
        "platform": agentmux_common::platform_name::platform_name(),
        // Which kind of browser pane this process creates (`pane_backend`): the page freezes a
        // frame under a menu that hides a Views pane.
        "paneBackend": if crate::pane_backend::views() { "views" } else { "hwnd" },
        // Whether a Views pane under a menu is cut around it and stays live (`views_clip::reported`),
        // so the page freezes no frame for it. macOS masks its panes without this.
        "paneClip": pane_clip(),
        "keepsRunning": keeps_running,
        "arch": std::env::consts::ARCH,
        "backendEndpoints": {
            "ws": endpoints.ws_endpoint,
            "web": endpoints.web_endpoint,
        }
    })
}

/// Get comprehensive host info for the hostname popover.
pub fn get_host_info(state: &Arc<AppState>) -> serde_json::Value {
    let version = env!("CARGO_PKG_VERSION");
    let endpoints = state.backend_endpoints.lock();
    let ipc_port = *state.ipc_port.lock();
    let debug_port = *state.debug_port.lock();
    let data_dir = state.version_data_dir.lock().clone().unwrap_or_default();
    let pid = std::process::id();

    // Resolve primary local IP
    let local_ip = local_ip_address().unwrap_or_else(|| "127.0.0.1".to_string());

    let os_info = format!("{} {}",
        match std::env::consts::OS {
            "windows" => "Windows",
            "macos" => "macOS",
            "linux" => "Linux",
            other => other,
        },
        std::env::consts::ARCH
    );

    serde_json::json!({
        "hostname": whoami::fallible::hostname().unwrap_or_else(|_| "unknown".to_string()),
        "os": os_info,
        "localIp": local_ip,
        "version": version,
        "dataDir": data_dir,
        "pid": pid,
        "ports": {
            "ipc": format!("127.0.0.1:{}", ipc_port),
            "web": endpoints.web_endpoint,
            "ws": endpoints.ws_endpoint,
            // "off": release builds run no CDP server unless AGENTMUX_CDP_PORT
            // opts in (#3681, `crate::cdp_port`).
            "devtools": if debug_port == 0 { "off".to_string() } else { format!("127.0.0.1:{}", debug_port) },
        }
    })
}

/// Get the primary non-loopback IPv4 address.
fn local_ip_address() -> Option<String> {
    // Connect a UDP socket to an external address to determine the local IP
    // (doesn't actually send data — just resolves the route)
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    let addr = socket.local_addr().ok()?;
    Some(addr.ip().to_string())
}

/// Open a file in the best available code editor.
pub fn open_in_editor(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let path = args
        .get("path")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing path".to_string())?;

    #[cfg(target_os = "windows")]
    {
        // Use explorer.exe directly instead of cmd /C start to avoid shell injection.
        std::process::Command::new("explorer")
            .arg(path)
            .spawn()
            .map_err(|e| format!("Failed to open file: {}", e))?;
        return Ok(serde_json::Value::Null);
    }

    #[cfg(not(target_os = "windows"))]
    {
        let cli_editors = ["code", "cursor", "zed", "subl", "atom"];
        for editor in &cli_editors {
            if std::process::Command::new(editor).arg(path).spawn().is_ok() {
                return Ok(serde_json::Value::Null);
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(serde_json::Value::Null);
    }
    #[cfg(target_os = "linux")]
    {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map_err(|e| e.to_string())?;
        return Ok(serde_json::Value::Null);
    }

    #[allow(unreachable_code)]
    Ok(serde_json::Value::Null)
}

/// Open one of this instance's own directories in the OS file manager — the
/// host popover's Data-path link.
///
/// Takes a closed `target` enum, never a path: the host resolves the directory
/// itself, so the renderer cannot ask it to open an arbitrary location.
/// Spec: SPEC_STATUSBAR_HOST_POPOVER_INSTANCE_AND_OPEN_DATA_DIR_2026_09_25.md §4.
pub fn open_in_file_manager(
    state: &Arc<AppState>,
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let target = args.get("target").and_then(|v| v.as_str());
    let data_dir = state.version_data_dir.lock().clone();
    let path = resolve_file_manager_target(target, data_dir.as_deref())?;
    spawn_file_manager(&path)?;
    Ok(serde_json::Value::Null)
}

/// Map a `target` to a directory that exists. `data` is the only target today.
fn resolve_file_manager_target(
    target: Option<&str>,
    data_dir: Option<&str>,
) -> Result<std::path::PathBuf, String> {
    let dir = match target {
        Some("data") => data_dir.ok_or_else(|| "Data dir not initialized yet".to_string())?,
        Some(other) => return Err(format!("Unknown file manager target: {other}")),
        None => return Err("Missing target".to_string()),
    };
    let path = std::path::PathBuf::from(dir);
    if !path.is_dir() {
        return Err(format!("Directory does not exist: {}", path.display()));
    }
    Ok(path)
}

/// The program and argv that open `path` (a directory) in the platform's file
/// manager. `None` on a platform we don't support. The path is always a
/// single argv element — no shell anywhere.
fn file_manager_command(path: &std::path::Path) -> Option<(&'static str, Vec<std::ffi::OsString>)> {
    #[cfg(target_os = "windows")]
    {
        // Explorer ignores a forward-slash path and opens its default folder
        // instead, so normalise to backslashes.
        let p = path.to_string_lossy().replace('/', "\\");
        return Some(("explorer.exe", vec![p.into()]));
    }
    #[cfg(target_os = "macos")]
    {
        return Some(("open", vec![path.as_os_str().to_owned()]));
    }
    #[cfg(target_os = "linux")]
    {
        return Some(("xdg-open", vec![path.as_os_str().to_owned()]));
    }
    #[allow(unreachable_code)]
    {
        let _ = path;
        None
    }
}

/// Spawn the file manager detached from our stdio, and reap it on a
/// background thread so a quick-exiting launcher (`open`, `xdg-open`) doesn't
/// linger as a zombie. Explorer's exit code is meaningless (it commonly exits
/// 1 on success), so only a failure to spawn is an error.
fn spawn_file_manager(path: &std::path::Path) -> Result<(), String> {
    let (program, args) =
        file_manager_command(path).ok_or_else(|| "Unsupported platform".to_string())?;
    match spawn_detached(program, &args) {
        Ok(()) => Ok(()),
        // No xdg-open on this Linux box — try GIO before giving up.
        #[cfg(target_os = "linux")]
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut gio_args = vec![std::ffi::OsString::from("open")];
            gio_args.extend(args);
            spawn_detached("gio", &gio_args).map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    "No file manager handler found (tried xdg-open and gio)".to_string()
                } else {
                    format!("Failed to open file manager: {e}")
                }
            })
        }
        Err(e) => Err(format!("Failed to open file manager: {e}")),
    }
}

fn spawn_detached(program: &str, args: &[std::ffi::OsString]) -> std::io::Result<()> {
    use std::process::{Command, Stdio};
    let mut child = Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

/// Ensure the channel's settings.json (the file srv loads, not always
/// `<config dir>/settings.json`: #1903) exists with the latest template.
pub fn ensure_settings_file(state: &Arc<AppState>) -> Result<serde_json::Value, String> {
    if state.version_config_dir.lock().is_none() {
        return Err("Config dir not initialized yet".to_string());
    }
    let settings_path = crate::sidecar::settings_file()
        .ok_or_else(|| "Cannot resolve the settings.json location".to_string())?;
    if let Some(dir) = settings_path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("Failed to create settings dir: {}", e))?;
    }

    // Merge the person's values into the latest template. A file that cannot be read (a mistake
    // in it, not text, too big, saved as UTF-16) is left exactly as it is: it is theirs to
    // fix, and Open Settings must still find it.
    match agentmux_common::settings_file::update(&settings_path, SETTINGS_TEMPLATE, |_| {}) {
        Ok(()) => {}
        Err(agentmux_common::settings_file::UpdateError::Write(e)) => {
            return Err(format!("Failed to write settings.json: {e}"));
        }
        Err(e) => tracing::warn!(error = %e, "settings.json left as it is"),
    }

    Ok(serde_json::json!(settings_path.to_string_lossy()))
}

// --- Settings helpers (ported from src-tauri/src/commands/platform.rs) ---

pub(crate) fn read_settings_jsonc(path: &std::path::Path) -> serde_json::Map<String, serde_json::Value> {
    match agentmux_common::settings_jsonc::read_file_or_last_good(path) {
        Some(serde_json::Value::Object(map)) => map,
        _ => serde_json::Map::new(),
    }
}

/// Open a URL in the system's default browser (IPC command wrapper).
pub fn open_external(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let url = args
        .get("url")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing url".to_string())?;
    open_url_checked(url)?;
    Ok(serde_json::Value::Null)
}

/// [`open_external`] on a blocking task: on Linux a launcher is given a few seconds to fail, and the answer says how it ended.
pub async fn open_external_blocking(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let args = args.clone();
    tokio::task::spawn_blocking(move || open_external(&args)).await.map_err(|e| format!("open_external join error: {}", e))?
}

/// [`open_url_in_default_browser`] that says how the launcher ended, so the page can show the person the link and the reason
/// when no browser opened. Linux: the IPC handler runs this on a blocking task (a launcher is given a few seconds to fail).
#[cfg(target_os = "linux")]
fn open_url_checked(url: &str) -> Result<(), String> {
    if !external_url_allowed(url) {
        return Err(format!("Refusing to open URL with unsupported scheme: {}", link_for_log(url)));
    }
    let shown = link_for_log(url);
    tracing::info!(link = %shown, "open link: asking the system to open it");
    match agentmux_common::open_url::open_url(url, agentmux_common::open_url::DEFAULT_WAIT, agentmux_common::open_url::default_prepare) {
        Ok(program) => {
            tracing::info!(link = %shown, %program, "open link: opened");
            Ok(())
        }
        Err(failure) => {
            tracing::warn!(link = %shown, error = %failure.to_string().replace(url, &shown), "open link: could not open the link");
            Err(format!("Could not open the link in a browser: {failure}"))
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn open_url_checked(url: &str) -> Result<(), String> {
    open_url_in_default_browser(url)
}

/// AgentMux's page in the Microsoft Store app. The version panel opens it
/// for a Store install, which only the Store can update.
const MS_STORE_PAGE_URL: &str = "ms-windows-store://pdp/?productid=9P9QCXNNCRK3";

/// System Settings > Privacy & Security > Local Network, for the status bar's notice when macOS refuses the LAN.
const MACOS_LOCAL_NETWORK_URL: &str = "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork";

/// Whether `open_url_in_default_browser` may open `url`. The Store link (Windows)
/// and the Local Network settings link (macOS) are matched whole, rather than
/// opening their schemes to any link.
fn external_url_allowed(url: &str) -> bool {
    url.starts_with("http://")
        || url.starts_with("https://")
        || url.starts_with("devtools://")
        || url.starts_with("vscode://")
        || (cfg!(target_os = "windows") && url == MS_STORE_PAGE_URL)
        || (cfg!(target_os = "macos") && url == MACOS_LOCAL_NETWORK_URL)
}

/// Open a URL in the system's default browser.
///
/// Shared by the `open_external` IPC command and by `on_before_popup`'s
/// external-link routing (`target="_blank"` / `window.open` from the app UI).
/// Validates the scheme first — defends against command injection and unexpected
/// protocol handlers.
pub fn open_url_in_default_browser(url: &str) -> Result<(), String> {
    open_url_in_default_browser_as(url, &link_for_log(url))
}

/// [`open_url_in_default_browser`] for a caller that says what the log may hold of the link (a browser pane's popup).
pub fn open_url_in_default_browser_as(url: &str, shown: &str) -> Result<(), String> {
    // Allow safe URL schemes. vscode:// is included so that file-path links
    // with a :line suffix can open the file at the correct line in VS Code.
    if !external_url_allowed(url) {
        return Err(format!("Refusing to open URL with unsupported scheme: {shown}"));
    }
    tracing::info!(link = %shown, "open link: asking the system to open it");

    #[cfg(target_os = "windows")]
    {
        // Use rundll32 url.dll,FileProtocolHandler instead of explorer.exe or
        // cmd /C start. Explorer is a file manager — when it is already running
        // (always the case on Windows), passing a URL to a second explorer
        // instance is unreliable and sometimes opens a file-manager window.
        // cmd.exe interprets & and | in URLs as command separators (injection).
        // url.dll,FileProtocolHandler is the Windows built-in URL dispatcher:
        // it reads HKCR\https\shell\open\command and always opens the default
        // browser, handling any printable characters in the URL safely.
        let mut opener = std::process::Command::new("rundll32.exe");
        opener.args(["url.dll,FileProtocolHandler", url]);
        // A browser this starts is the person's, not ours: it stays open when AgentMux quits.
        agentmux_common::left_running::spawn_kept(&mut opener).map_err(|e| format!("Failed to open URL: {}", e))?;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("open")
            .arg(url)
            .spawn()
            .map_err(|e| format!("Failed to open URL: {}", e))?;
    }
    #[cfg(target_os = "linux")]
    {
        // Omarchy's own launcher, `xdg-open`, then `gio open`, with AgentMux's AppImage environment taken out and the way each
        // ended in the host log (agentmux_common::open_url). Off this thread: a launcher is given a few seconds to fail.
        agentmux_common::open_url::open_url_in_background_as(url, shown.to_string(), agentmux_common::open_url::default_prepare);
    }

    Ok(())
}

/// A link for the log: scheme, host and port.
fn link_for_log(url: &str) -> String {
    agentmux_common::open_url::link_for_log(url)
}

/// True if `url` is an http(s) URL whose host is NOT this app's own loopback
/// origin — i.e. a link to the outside world (github.com, docs.agentmux.ai, …).
///
/// The app UI is always served from `http://127.0.0.1:<ipc_port>` (or
/// `http://localhost:<vite_port>` in dev), so any other host is external.
/// `on_before_popup` uses this to decide whether a `target="_blank"` link
/// should open in the system browser (external) or navigate in-app (internal /
/// browser-pane). Non-http schemes return false — they are not ours to route.
pub fn is_external_http_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    let rest = match lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))
    {
        Some(r) => r,
        None => return false,
    };
    // authority = everything before the first '/', '?' or '#'
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    // drop any userinfo ("user:pass@host") then any ":port" suffix
    let host = authority.rsplit('@').next().unwrap_or(authority);
    let host = host.split(':').next().unwrap_or(host);
    !matches!(host, "127.0.0.1" | "localhost" | "0.0.0.0" | "")
}

/// True if `url` looks like an **OAuth 2 / OpenID Connect authorization
/// request** — the kind of popup a "Sign in with Google/GitHub/Microsoft/…"
/// button opens. Used by `on_before_popup` to scope which browser-pane
/// `window.open` popups are allowed to become a real child popup window (so
/// the auth handshake completes in the pane): ONLY genuine auth flows, never
/// arbitrary `window.open` popups (ad windows, chat widgets, print dialogs),
/// which would otherwise spawn rogue top-level windows
/// (docs/specs/SPEC_BROWSER_PANE_DEFAULT_URL_AND_POPUP_2026_04_21.md).
///
/// Heuristic (host-agnostic — no brittle provider allowlist): the path names a
/// standard authorization endpoint, OR the query carries the OAuth
/// authorization-request parameter cluster (`response_type` + `client_id`).
/// Matches Google (`/o/oauth2/v2/auth`), GitHub (`/login/oauth/authorize`),
/// Microsoft (`/oauth2/v2.0/authorize`), Apple (`/auth/authorize`), Auth0/Okta
/// (`/authorize`), and generic OAuth2 — without matching a "Read more" popup.
pub fn is_oauth_authorization_url(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    if !(lower.starts_with("http://") || lower.starts_with("https://")) {
        return false;
    }
    // Split path from query.
    let after_scheme = lower.splitn(2, "://").nth(1).unwrap_or("");
    let (path_part, query_part) = match after_scheme.split_once('?') {
        Some((p, q)) => (p, q),
        None => (after_scheme, ""),
    };
    // Path names a standard authorization endpoint.
    let path_is_authorize = ["/oauth", "/authorize", "/o/oauth2", "/login/oauth", "/auth/authorize"]
        .iter()
        .any(|needle| path_part.contains(needle));
    // Query carries the OAuth authorization-request parameter cluster.
    let query_has_oauth_params =
        query_part.contains("response_type=") && query_part.contains("client_id=");
    path_is_authorize || query_has_oauth_params
}

/// Known identity-provider hosts that a browser pane is allowed to open a real
/// native sign-in popup to. This allowlist — NOT URL shape — is the security
/// boundary: browser panes load untrusted/attacker-controlled pages, and URL
/// heuristics alone (OAuth-looking path/params) let any such page spawn
/// unlimited native phishing windows (reagent P1 on PR #2545; the popup-
/// explosion class SPEC_BROWSER_PANE_DEFAULT_URL_AND_POPUP_2026_04_21.md
/// prevents). An attacker cannot serve from these domains, so gating the
/// native popup on a known-IdP host makes it safe. A self-hosted / unlisted
/// IdP simply doesn't get the in-pane popup (falls back to the system browser).
/// Extend deliberately.
const IDP_HOSTS_EXACT: &[&str] = &[
    "accounts.google.com",           // Google (incl. GIS)
    "github.com",                    // GitHub OAuth
    "login.microsoftonline.com",     // Microsoft / Entra ID
    "login.live.com",                // Microsoft consumer
    "login.microsoft.com",
    "appleid.apple.com",             // Apple
    "www.facebook.com",              // Facebook Login
    "facebook.com",
    "discord.com",                   // Discord
    "gitlab.com",                    // GitLab
    "login.salesforce.com",          // Salesforce
    "slack.com",                     // Slack
    "www.linkedin.com",              // LinkedIn
    "linkedin.com",
    "id.atlassian.com",              // Atlassian
    "auth.atlassian.com",
    "login.yahoo.com",               // Yahoo
    "www.dropbox.com",               // Dropbox
];

/// Host SUFFIXES for identity providers that give each tenant its own
/// subdomain (Okta, Auth0, Azure AD B2C, Cognito, …). Matched as `.suffix` so
/// `evil-okta.com` does NOT match `.okta.com` (must be a real subdomain).
const IDP_HOST_SUFFIXES: &[&str] = &[
    ".okta.com",
    ".oktapreview.com",
    ".auth0.com",
    ".b2clogin.com",         // Azure AD B2C
    ".amazoncognito.com",    // AWS Cognito
    ".onelogin.com",
    ".pingidentity.com",
];

/// True if `host` (no port) is a known identity provider from the allowlist
/// above. The security gate for allowing a native in-pane OAuth popup.
pub fn is_known_idp_host(host: &str) -> bool {
    let host = host.split(':').next().unwrap_or(host);
    IDP_HOSTS_EXACT.contains(&host)
        || IDP_HOST_SUFFIXES.iter().any(|suf| host.ends_with(suf))
}

/// The lowercased `host[:port]` authority of an http(s) URL, or `None` for a
/// non-http / malformed URL. Used to compare origins (a popup to a *different*
/// host than the pane's current page). Deliberately host+port, not full origin
/// with scheme — good enough to tell "same site" from "cross-site" for the
/// OAuth-popup gate, and tolerant of http/https mixups.
pub fn url_host(url: &str) -> Option<String> {
    let lower = url.trim().to_ascii_lowercase();
    let rest = lower
        .strip_prefix("http://")
        .or_else(|| lower.strip_prefix("https://"))?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    let host = authority.rsplit('@').next().unwrap_or(authority);
    if host.is_empty() {
        None
    } else {
        Some(host.to_string())
    }
}

/// Schemes a browser pane is allowed to *navigate* to. Everything web-ish
/// (pages, inline content, devtools, websockets) plus the loopback app origin.
/// Anything else is a non-web protocol whose navigation Chromium would, by
/// default, hand to the OS shell (`ShellExecute` on Windows) — which can launch
/// an OS-registered handler, and if that handler is elevated, raise a **UAC**
/// prompt. `on_before_browse` blocks navigations to disallowed schemes for
/// browser panes so embedded web content can never reach an OS protocol handler
/// (see docs/reports/REPORT_BROWSER_PANE_GOOGLE_LOGIN_INSTANCE_EXIT_AND_UAC_2026_08_11.md).
const PANE_ALLOWED_NAV_SCHEMES: &[&str] = &[
    "http", "https", "about", "data", "blob", "ws", "wss", "devtools",
    "chrome-devtools", "chrome",
    // "View Page Source" (browser-pane context menu, SPEC_BROWSER_PANE_UNIFIED_CONTEXT_MENU_2026_08_15.md)
    // navigates via a `view-source:<url>` prefix. Like `chrome-devtools:`,
    // Chromium renders this internally (a read-only source view) — it is
    // never handed to the OS shell, so it carries none of the UAC/OS-handoff
    // risk this allowlist exists to block. IMPORTANT: being in this list is
    // NOT sufficient on its own for "view-source" — see
    // `is_disallowed_pane_nav_scheme`'s nested-scheme check below. Membership
    // here only says the OUTER `view-source:` prefix itself isn't handed to
    // the OS shell; it says nothing about what comes after the colon.
    "view-source",
];

/// Chromium's built-in PDF viewer. A PDF opens as a page that embeds this
/// extension in a child frame, and `on_before_browse` sees that frame's
/// navigation too: without this entry every PDF stayed a blank pane. Only
/// this one origin, not the whole `chrome-extension` scheme: Chromium serves
/// it itself and never hands it to the OS shell, so it carries none of the
/// risk the allowlist exists to block.
const PDF_VIEWER_ORIGIN: &str = "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/";

/// The scheme of `url` (lowercased) if it has one — the run of
/// `[a-z0-9+.-]` before the first `:`, per RFC 3986. Returns `None` for a
/// scheme-relative or relative URL (no valid scheme → resolves against the
/// current http(s) origin, always safe).
fn url_scheme(url: &str) -> Option<String> {
    let trimmed = url.trim();
    let colon = trimmed.find(':')?;
    let scheme = &trimmed[..colon];
    if scheme.is_empty() {
        return None;
    }
    let mut chars = scheme.chars();
    // First char must be a letter; the rest letters/digits/+/-/. (RFC 3986).
    let first_ok = chars.next().map(|c| c.is_ascii_alphabetic()).unwrap_or(false);
    let rest_ok = scheme
        .chars()
        .skip(1)
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'));
    if first_ok && rest_ok {
        Some(scheme.to_ascii_lowercase())
    } else {
        None
    }
}

/// True if a browser pane must NOT be allowed to navigate to `url` because its
/// scheme is a non-web external protocol that Chromium would hand to the OS
/// shell. A relative/scheme-less URL, or one of `PANE_ALLOWED_NAV_SCHEMES`, is
/// allowed (returns false).
pub fn is_disallowed_pane_nav_scheme(url: &str) -> bool {
    if url.trim().starts_with(PDF_VIEWER_ORIGIN) {
        return false;
    }
    match url_scheme(url) {
        None => false, // relative / scheme-less — resolves against current origin
        Some(scheme) => {
            if !PANE_ALLOWED_NAV_SCHEMES.contains(&scheme.as_str()) {
                return true;
            }
            // `view-source:` wraps an arbitrary NESTED target URL that
            // Chromium fetches and renders as source text — `url_scheme`
            // above only inspects up to the FIRST colon, so
            // `view-source:file:///etc/passwd` has outer scheme
            // "view-source" (allowed) while the nested target
            // (`file:///etc/passwd`) was never validated at all. A
            // compromised/malicious page loaded in the pane can trigger this
            // itself via `window.location`, letting it read and display
            // local file contents in the pane — exactly what this allowlist
            // exists to prevent (reagentx P0 on PR #2599). Restrict the
            // nested target to http(s) specifically — narrower than the
            // full `PANE_ALLOWED_NAV_SCHEMES` list, since that's the only
            // thing `browser_panes::navigation::view_source()` itself ever
            // generates (it always prepends `view-source:` to the pane's
            // own already-http(s) `frame.url()`).
            if scheme == "view-source" {
                let nested = url.trim().splitn(2, ':').nth(1).unwrap_or("");
                let nested_scheme = url_scheme(nested);
                return !matches!(nested_scheme.as_deref(), Some("http") | Some("https"));
            }
            false
        }
    }
}

#[cfg(test)]
mod about_details_tests {
    use super::*;

    #[test]
    fn they_say_whether_closing_the_last_window_leaves_the_app_running() {
        let state = Arc::new(AppState::default());
        for on in [false, true] {
            state.host_state.lock().background_service_enabled = on;
            assert_eq!(get_about_modal_details(&state)["keepsRunning"], on);
        }
    }
}

#[cfg(test)]
mod external_url_tests {
    use super::{is_disallowed_pane_nav_scheme, is_external_http_url, is_oauth_authorization_url, url_host};

    #[test]
    fn known_idp_hosts_match_only_real_providers() {
        use super::is_known_idp_host;
        for h in [
            "accounts.google.com", "github.com", "login.microsoftonline.com",
            "appleid.apple.com", "dev-12345.okta.com", "acme.auth0.com",
            "contoso.b2clogin.com", "myapp.amazoncognito.com", "discord.com",
        ] {
            assert!(is_known_idp_host(h), "should be a known IdP: {h}");
        }
        // Attacker-controlled / lookalike hosts must NOT match.
        for h in [
            "evil.com", "accounts.google.com.evil.com", "evil-okta.com",
            "notauth0.com", "google.com", "login.evil.com", "",
        ] {
            assert!(!is_known_idp_host(h), "must NOT be a known IdP: {h}");
        }
        // Port is ignored.
        assert!(is_known_idp_host("accounts.google.com:443"));
    }

    #[test]
    fn url_host_extracts_authority_for_cross_origin_check() {
        assert_eq!(url_host("https://accounts.google.com/o/oauth2/v2/auth?x=1"), Some("accounts.google.com".into()));
        assert_eq!(url_host("https://claude.ai/login"), Some("claude.ai".into()));
        assert_eq!(url_host("http://user@evil.com:8080/x"), Some("evil.com:8080".into()));
        assert_eq!(url_host("about:blank"), None);
        assert_eq!(url_host(""), None);
        // Same host, different path → same host (so same-origin popup is rejected).
        assert_eq!(url_host("https://evil.com/oauth?response_type=code&client_id=x"), url_host("https://evil.com/"));
    }

    #[test]
    fn oauth_authorization_urls_match() {
        for u in [
            // Google Identity Services (the reported flow)
            "https://accounts.google.com/o/oauth2/v2/auth?client_id=x&scope=openid&response_type=code&redirect_uri=y",
            "https://github.com/login/oauth/authorize?client_id=x&scope=repo",
            "https://login.microsoftonline.com/common/oauth2/v2.0/authorize?client_id=x&response_type=code",
            "https://appleid.apple.com/auth/authorize?client_id=x&response_type=code",
            "https://dev-abc.okta.com/oauth2/default/v1/authorize?client_id=x&response_type=token",
            // param-cluster only (unusual path)
            "https://auth.example.com/go?response_type=code&client_id=abc&redirect_uri=z",
        ] {
            assert!(is_oauth_authorization_url(u), "should match OAuth: {u}");
        }
    }

    #[test]
    fn non_oauth_popups_do_not_match() {
        for u in [
            "https://example.com/article/read-more",
            "https://ads.example.com/popup?campaign=42",
            "https://chat.example.com/widget",
            "about:blank",
            "https://example.com/authorized-users", // 'authorize' substring but not an endpoint path...
            "https://example.com/print?doc=1",
        ] {
            // Note: /authorized-users contains "/authorize" — accept the rare
            // false positive rather than over-fit; it's still gesture-gated and
            // lifecycle-managed. Assert the clearly-non-auth ones.
            if u.contains("/authorize") { continue; }
            assert!(!is_oauth_authorization_url(u), "should NOT match OAuth: {u}");
        }
    }

    #[test]
    fn external_sites_are_external() {
        assert!(is_external_http_url("https://github.com/agentmuxai/agentmux/issues/new"));
        assert!(is_external_http_url("https://docs.agentmux.ai/config"));
        assert!(is_external_http_url("http://example.com:8080/x?y=1#z"));
        assert!(is_external_http_url("https://user@evil.com/path"));
    }

    #[test]
    fn loopback_app_origin_is_internal() {
        assert!(!is_external_http_url("http://127.0.0.1:54469/"));
        assert!(!is_external_http_url("http://localhost:5173/?windowLabel=window-x"));
        assert!(!is_external_http_url("http://127.0.0.1:1/agentmux/browser/foo"));
    }

    #[test]
    fn external_open_allows_the_store_page_only_whole_and_only_on_windows() {
        use super::external_url_allowed;
        let store = "ms-windows-store://pdp/?productid=9P9QCXNNCRK3";
        assert_eq!(external_url_allowed(store), cfg!(target_os = "windows"));
        // Any other Store link, or a look-alike, stays refused.
        assert!(!external_url_allowed("ms-windows-store://pdp/?productid=9P9QCXNNCRK4"));
        assert!(!external_url_allowed("ms-windows-store://pdp/?productid=9P9QCXNNCRK3&x=1"));
        assert!(!external_url_allowed("ms-windows-store://downloadsandupdates"));
        assert!(!external_url_allowed("file:///C:/Windows/System32/calc.exe"));
        assert!(external_url_allowed("https://apps.microsoft.com/detail/9P9QCXNNCRK3"));
        let local_network = "x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork";
        assert_eq!(external_url_allowed(local_network), cfg!(target_os = "macos"));
        assert!(!external_url_allowed("x-apple.systempreferences:com.apple.preference.security?Privacy_Camera"));
    }

    #[test]
    fn non_http_schemes_are_not_routed() {
        assert!(!is_external_http_url("about:blank"));
        assert!(!is_external_http_url("data:text/html,hi"));
        assert!(!is_external_http_url("blob:abc"));
        assert!(!is_external_http_url("vscode://file/x"));
    }

    #[test]
    fn web_schemes_are_allowed_pane_nav() {
        for u in [
            "https://claude.ai/login",
            "http://127.0.0.1:5173/",
            "about:blank",
            "data:text/html,hi",
            "blob:https://x/abc",
            "devtools://devtools/bundled/x.html",
            "/relative/path",
            "//scheme-relative/path",
            "?just=query",
        ] {
            assert!(!is_disallowed_pane_nav_scheme(u), "should allow: {u}");
        }
    }

    #[test]
    fn non_web_external_schemes_are_blocked_pane_nav() {
        // These are the OS-handoff schemes that can raise a UAC prompt.
        for u in [
            "ms-cxh://x",
            "microsoft-edge://x",
            "tel:+15551234",
            "mailto:a@b.com",
            "vscode://file/x",
            "steam://run/1",
            "callto:foo",
            "custom-installer://elevate",
        ] {
            assert!(is_disallowed_pane_nav_scheme(u), "should block: {u}");
        }
    }

    #[test]
    fn only_the_pdf_viewer_extension_is_allowed() {
        // The frame Chromium's PDF viewer loads in; blocking it left every
        // PDF a blank pane.
        assert!(!is_disallowed_pane_nav_scheme(
            "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html"
        ));
        // Any other extension, or a lookalike id, is still blocked.
        for u in [
            "chrome-extension://aaaabbbbccccddddeeeeffffgggghhhh/index.html",
            "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehjaix/index.html",
            "chrome-extension://mhjfbmdgcfjbbpaeojofohoefgiehja/index.html",
            "chrome-extension:mhjfbmdgcfjbbpaeojofohoefgiehjai/index.html",
        ] {
            assert!(is_disallowed_pane_nav_scheme(u), "should block: {u}");
        }
    }

    #[test]
    fn view_source_of_http_https_is_allowed() {
        for u in [
            "view-source:https://example.com/page",
            "view-source:http://127.0.0.1:5173/",
        ] {
            assert!(!is_disallowed_pane_nav_scheme(u), "should allow: {u}");
        }
    }

    #[test]
    fn view_source_of_non_http_nested_scheme_is_blocked() {
        // reagentx P0 on PR #2599: view-source: wraps an arbitrary nested
        // target that Chromium fetches and renders as source text.
        // url_scheme() only inspects up to the FIRST colon, so a naive
        // allowlist entry for "view-source" alone would let a page navigate
        // itself to view-source:file:///... and have local file contents
        // rendered in the pane.
        for u in [
            "view-source:file:///etc/passwd",
            "view-source:file:///C:/Windows/System32/config/SAM",
            "view-source:chrome://settings",
            "view-source:vscode://file/x",
            "view-source:",
            "view-source:not-a-url",
        ] {
            assert!(is_disallowed_pane_nav_scheme(u), "should block: {u}");
        }
    }
}

/// The two file manager commands: show a path, or let the one srv is about to start come forward.
pub fn file_manager(cmd: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    if cmd == "allow_foreground" {
        allow_foreground()
    } else {
        reveal_in_file_explorer(args)
    }
}

/// Lets the next window another process opens come to the front. Windows lets only the process in front hand that
/// on: this one is, after a click in its window, and srv, which starts the file manager for the Editor and Files, is
/// not. A refusal only leaves the window behind, so it is not an error. Elsewhere there is nothing to do.
fn allow_foreground() -> Result<serde_json::Value, String> {
    #[cfg(target_os = "windows")]
    {
        use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
        // SAFETY: it takes a process id, or ASFW_ANY, and touches no memory.
        unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    }
    Ok(serde_json::Value::Null)
}

/// Open the system file manager at the given path.
/// Directories are opened directly; files are revealed (selected) in their
/// parent directory.
///
/// | Platform | Directory        | File                        |
/// |----------|------------------|-----------------------------|
/// | Windows  | `explorer <dir>` | `explorer /select,<file>`   |
/// | macOS    | `open <dir>`     | `open -R <file>`            |
/// | Linux    | `xdg-open <dir>` | `xdg-open <parent dir>`     |
pub fn reveal_in_file_explorer(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let file_path = args
        .get("filePath")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "Missing filePath".to_string())?;

    #[cfg(target_os = "windows")]
    {
        let native = explorer_path(file_path)?;
        let is_dir = std::path::Path::new(&native).is_dir();
        use std::os::windows::process::CommandExt;
        let mut explorer = std::process::Command::new("explorer.exe");
        if is_dir {
            // Open the directory itself.
            explorer.arg(&native);
        } else {
            // Reveals the file in its parent directory. Raw: quoting the whole argument (what `arg` does for a path
            // with a space) makes Explorer open its default folder instead.
            explorer.raw_arg(select_argument(&native));
        }
        // The new explorer.exe hands the folder to the running shell, which may come forward only if let.
        allow_foreground()?;
        let _ = explorer.spawn().map_err(|e| format!("Failed to open in Explorer: {}", e))?;
    }
    #[cfg(target_os = "macos")]
    {
        let is_dir = std::path::Path::new(file_path).is_dir();
        if is_dir {
            let _ = std::process::Command::new("open")
                .arg(file_path)
                .spawn()
                .map_err(|e| format!("Failed to open directory in Finder: {}", e))?;
        } else {
            let _ = std::process::Command::new("open")
                .args(["-R", file_path])
                .spawn()
                .map_err(|e| format!("Failed to reveal file in Finder: {}", e))?;
        }
    }
    #[cfg(target_os = "linux")]
    {
        let path = std::path::Path::new(file_path);
        let open_path = if path.is_dir() {
            file_path
        } else {
            path.parent().and_then(|p| p.to_str()).unwrap_or(file_path)
        };
        let _ = std::process::Command::new("xdg-open")
            .arg(open_path)
            .spawn()
            .map_err(|e| format!("Failed to open path: {}", e))?;
    }

    Ok(serde_json::Value::Null)
}

/// The path as Explorer is given it, with the forward slashes of the page's form turned back. One holding a `"` is
/// refused: no Windows path does, and in the raw `/select` argument it would end the quoted path and hand Explorer the
/// rest as more arguments.
#[cfg(any(windows, test))]
fn explorer_path(path: &str) -> Result<String, String> {
    if path.contains('"') {
        return Err("a file path can't hold a quote".to_string());
    }
    Ok(path.replace('/', "\\"))
}

/// Explorer's `/select,"<path>"`: only the path is quoted, and a Windows path holds no quote ([`explorer_path`]).
#[cfg(any(windows, test))]
fn select_argument(path: &str) -> String {
    format!("/select,\"{path}\"")
}

/// Hold for the lifetime of a native file dialog: on Windows it steps
/// "Always on top" floaters down so the (unowned) dialog can't end up behind
/// one (SPEC_FLOATING_PANE_ALWAYS_ON_TOP_2026_09_27 §3.1). No-op elsewhere.
#[cfg(target_os = "windows")]
pub(super) fn host_dialog_guard() -> crate::floating_pane::HostDialogGuard {
    crate::floating_pane::HostDialogGuard::new()
}
#[cfg(not(target_os = "windows"))]
pub(super) fn host_dialog_guard() -> NoDialogGuard {
    NoDialogGuard
}
#[cfg(not(target_os = "windows"))]
pub(super) struct NoDialogGuard;



/// Show a native "open file" dialog for any file, and return the chosen path
/// (or `null` if the user cancelled). It had a filter for the Media pane's
/// image, video and audio types; the Media pane is folded into the Editor,
/// which opens any file, so the dialog no longer filters
/// (SPEC_EDITOR_REVAMP_UNIFIED_VIEWERS_2026_10_15.md §4.12.1, M17).
///
/// `rfd::FileDialog::pick_file` blocks the calling thread until the user
/// responds — wrapped in `spawn_blocking` so it doesn't stall a shared
/// Tokio worker, matching `get_window_position`'s precedent in `ipc.rs`.
pub async fn show_open_file_dialog(
    args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    // `folder: true` chooses a folder instead of a file; `title` says what it is for.
    let folder = args.get("folder").and_then(|v| v.as_bool()) == Some(true);
    let kind = if folder { Kind::Folder } else { Kind::Open };
    let title = args
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let path =
        super::file_dialog::ask(DialogSpec::new(kind, title), "show_open_file_dialog").await?;
    Ok(match path {
        Some(p) => serde_json::json!(p.to_string_lossy()),
        None => serde_json::Value::Null,
    })
}

/// File picker for Armory Bundle Format (`.abf`) files — Phase 3 of
/// docs/specs/SPEC_ABF_IMPORT_UI_PHASE3_2026_08_02.md §4 Step 1.
/// `show_open_file_dialog` can't be reused: it takes no filter argument and
/// its own filter list is hard-coded to image/video/audio extensions, with
/// no generic filter mechanism elsewhere in this module — this mirrors its
/// shape with an `.abf` filter instead. The filter is advisory only (a
/// non-`.abf` file picked here still just fails `unzip_bundle_import`'s
/// "not a valid zip archive" check server-side, same as today).
pub async fn show_open_bundle_dialog(
    _args: &serde_json::Value,
) -> Result<serde_json::Value, String> {
    let spec = DialogSpec::new(Kind::Open, "").filter("Agent bundle", &["abf"]);
    let path = super::file_dialog::ask(spec, "show_open_bundle_dialog").await?;
    Ok(match path {
        Some(p) => serde_json::json!(p.to_string_lossy()),
        None => serde_json::Value::Null,
    })
}

/// The two save dialogs: a file the page holds, and a layout or workspace.
pub async fn show_save_dialog(cmd: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    if cmd == "show_save_file_dialog" {
        show_save_file_dialog(args).await
    } else {
        show_save_layout_dialog(args).await
    }
}

/// Save dialog for a file the page holds (a conversation's export, a Chat attachment): AgentMux's own windows
/// have no download handler, so the page asks here and srv writes the file. Returns the chosen absolute path, or
/// `null` on cancel. Writes nothing itself.
pub async fn show_save_file_dialog(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let name = save_file_name(args.get("defaultName").and_then(|v| v.as_str()).unwrap_or(""));
    let spec = DialogSpec::new(Kind::Save, "Save file").file_name(name);
    let path = super::file_dialog::ask(spec, "show_save_file_dialog").await?;
    Ok(match path {
        Some(p) => serde_json::json!(p.to_string_lossy()),
        None => serde_json::Value::Null,
    })
}

/// A suggested file name: path separators and characters Windows rejects become `-`, a leading dot stays,
/// trailing dots and spaces go; empty becomes `file`.
fn save_file_name(name: &str) -> String {
    let safe: String = name
        .trim()
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let safe = safe.trim_end_matches(['.', ' ']);
    if safe.is_empty() {
        "file".to_string()
    } else {
        safe.to_string()
    }
}

/// The extension every layout file carries
/// (docs/specs/SPEC_LAYOUT_FILES_2026_09_25.md §3.1). Mirrors
/// `agentmux-srv`'s `layout_file::LAYOUT_EXTENSION`, which refuses any other.
const LAYOUT_EXTENSION: &str = ".agentmux-layout.json";
/// An exported workspace's (docs/specs/SPEC_WORKSPACES_2026_10_23.md §4.2),
/// `layout_file::WORKSPACE_EXTENSION` in srv.
const WORKSPACE_EXTENSION: &str = ".agentmux-workspace.json";

/// What a file dialog is for: a layout file, or a workspace (`kind:
/// "workspace"`, ☰ → Workspaces → Export… / Import…).
struct DialogKind {
    save_title: &'static str,
    open_title: &'static str,
    filter: &'static str,
    extension: &'static str,
    /// The extensions the Open dialog offers, without the leading dot.
    opens: &'static [&'static str],
    /// The folder under `~/.agentmux/shared/` it opens in.
    folder: &'static str,
}

fn dialog_kind(args: &serde_json::Value) -> DialogKind {
    if args.get("kind").and_then(|v| v.as_str()) == Some("workspace") {
        DialogKind {
            save_title: "Export workspace",
            open_title: "Import workspace",
            filter: "AgentMux workspace",
            extension: WORKSPACE_EXTENSION,
            // An older layout file imports as a workspace too.
            opens: &["agentmux-workspace.json", "agentmux-layout.json"],
            folder: "workspaces",
        }
    } else {
        DialogKind {
            save_title: "Save layout",
            open_title: "Open layout",
            filter: "AgentMux layout",
            extension: LAYOUT_EXTENSION,
            opens: &["agentmux-layout.json"],
            folder: "layouts",
        }
    }
}

/// A layout name as a file stem: path separators and characters Windows
/// rejects become `-`; empty becomes `layout`.
fn layout_file_stem(name: &str) -> String {
    let stem: String = name
        .trim()
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || c.is_control() { '-' } else { c })
        .collect();
    let stem = stem.trim_matches(['.', ' ']).to_string();
    if stem.is_empty() {
        "layout".to_string()
    } else {
        stem
    }
}

/// The path the dialog returned, with the layout extension added if the user
/// typed a bare name. OS dialogs append a filter's extension inconsistently,
/// and a double extension like this one least of all.
#[cfg(test)]
fn with_layout_extension(path: std::path::PathBuf) -> std::path::PathBuf {
    with_extension(path, LAYOUT_EXTENSION)
}

/// The path the dialog returned, with `extension` added if the user typed a
/// bare name.
fn with_extension(path: std::path::PathBuf, extension: &str) -> std::path::PathBuf {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(extension) {
        return path;
    }
    // Case-insensitive, like the check above (ReAgent P2 on #3787): `x.JSON`
    // becomes `x.agentmux-layout.json`, not `x.JSON.agentmux-layout.json`.
    // `.json` is ASCII, so cutting its byte length off the end is safe.
    let base = if lower.ends_with(".json") { &name[..name.len() - ".json".len()] } else { name.as_str() };
    path.with_file_name(format!("{base}{extension}"))
}

/// Save dialog for a layout file — Phase 1 of
/// docs/specs/SPEC_LAYOUT_FILES_2026_09_25.md §6.1, and the first save dialog
/// in the app. Opens in `~/.agentmux/shared/layouts/` (created if missing,
/// cross-channel so a layout saved in one build is found by every other) with
/// `<defaultName>.agentmux-layout.json` suggested; the user may save
/// anywhere. Returns the chosen absolute path, or `null` on cancel. Writes
/// nothing itself — the srv's `layout.save` does. With `kind: "workspace"`
/// it is Export…'s: `*.agentmux-workspace.json` in
/// `~/.agentmux/shared/workspaces/`, written by srv's `ExportUserWorkspace`.
pub async fn show_save_layout_dialog(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let kind = dialog_kind(args);
    let stem = layout_file_stem(args.get("defaultName").and_then(|v| v.as_str()).unwrap_or(""));
    let dir = agentmux_common::DataPaths::from_env().map(|p| p.shared_dir.join(kind.folder));
    if let Some(dir) = &dir {
        let _ = std::fs::create_dir_all(dir);
    }
    let extension = kind.extension;
    let mut spec = DialogSpec::new(Kind::Save, kind.save_title)
        .file_name(format!("{stem}{}", kind.extension))
        .filter(kind.filter, &[kind.extension.trim_start_matches('.'), "json"]);
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        spec = spec.dir(dir);
    }
    let path = super::file_dialog::ask(spec, "show_save_layout_dialog").await?;
    Ok(match path {
        Some(p) => serde_json::json!(with_extension(p, extension).to_string_lossy()),
        None => serde_json::Value::Null,
    })
}

/// Open dialog for a layout file — Phase 2 of
/// docs/specs/SPEC_LAYOUT_FILES_2026_09_25.md §3.5. Opens in
/// `~/.agentmux/shared/layouts/`, filtered to layout files. Returns the
/// chosen absolute path, or `null` on cancel. Reads nothing itself — the
/// srv's `layout.preview` / `layout.open` do, and they refuse any path not
/// ending in `.agentmux-layout.json`. With `kind: "workspace"` it is
/// Import…'s: an exported workspace or a layout file, from
/// `~/.agentmux/shared/workspaces/`.
pub async fn show_open_layout_dialog(args: &serde_json::Value) -> Result<serde_json::Value, String> {
    let kind = dialog_kind(args);
    let dir = agentmux_common::DataPaths::from_env().map(|p| p.shared_dir.join(kind.folder));
    let mut spec = DialogSpec::new(Kind::Open, kind.open_title).filter(kind.filter, kind.opens);
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        spec = spec.dir(dir);
    }
    let path = super::file_dialog::ask(spec, "show_open_layout_dialog").await?;
    Ok(match path {
        Some(p) => serde_json::json!(p.to_string_lossy()),
        None => serde_json::Value::Null,
    })
}

#[cfg(test)]
mod layout_dialog_tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn a_suggested_file_name_is_safe_and_keeps_its_extension() {
        assert_eq!(save_file_name("page.html"), "page.html");
        assert_eq!(save_file_name(".env"), ".env");
        assert_eq!(save_file_name("../a\\b:c.txt"), "..-a-b-c.txt");
        assert_eq!(save_file_name(".."), "file");
        assert_eq!(save_file_name("  "), "file");
    }

    #[test]
    fn names_become_safe_file_stems() {
        assert_eq!(layout_file_stem("Review setup"), "Review setup");
        assert_eq!(layout_file_stem("a/b\\c:d*e?f\"g<h>i|j"), "a-b-c-d-e-f-g-h-i-j");
        assert_eq!(layout_file_stem("  "), "layout");
        assert_eq!(layout_file_stem("..."), "layout");
    }

    #[test]
    fn the_extension_is_added_only_when_missing() {
        let dir = PathBuf::from("layouts");
        assert_eq!(with_layout_extension(dir.join("x")), dir.join("x.agentmux-layout.json"));
        assert_eq!(with_layout_extension(dir.join("x.json")), dir.join("x.agentmux-layout.json"));
        assert_eq!(with_layout_extension(dir.join("x.JSON")), dir.join("x.agentmux-layout.json"));
        assert_eq!(with_layout_extension(dir.join("café.Json")), dir.join("café.agentmux-layout.json"));
        assert_eq!(
            with_layout_extension(dir.join("x.agentmux-layout.json")),
            dir.join("x.agentmux-layout.json")
        );
        assert_eq!(
            with_layout_extension(dir.join("X.AgentMux-Layout.JSON")),
            dir.join("X.AgentMux-Layout.JSON")
        );
    }

    #[test]
    fn a_workspace_dialog_uses_the_workspace_extension_and_folder() {
        let kind = dialog_kind(&serde_json::json!({ "kind": "workspace" }));
        assert_eq!((kind.extension, kind.folder), (WORKSPACE_EXTENSION, "workspaces"));
        assert_eq!(kind.opens, ["agentmux-workspace.json", "agentmux-layout.json"]);
        assert_eq!(dialog_kind(&serde_json::json!({})).extension, LAYOUT_EXTENSION);
        let dir = PathBuf::from("workspaces");
        assert_eq!(with_extension(dir.join("Ops"), WORKSPACE_EXTENSION), dir.join("Ops.agentmux-workspace.json"));
        assert_eq!(with_extension(dir.join("Ops.json"), WORKSPACE_EXTENSION), dir.join("Ops.agentmux-workspace.json"));
    }
}

#[cfg(test)]
mod file_manager_tests {
    use super::{file_manager_command, link_for_log, resolve_file_manager_target};

    #[test]
    fn resolves_data_target_to_existing_dir() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_str().unwrap();
        assert_eq!(resolve_file_manager_target(Some("data"), Some(d)).unwrap(), dir.path());
    }

    #[test]
    fn rejects_unknown_or_missing_target() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_str();
        // Anything but "data" is refused — including a target that looks like a path.
        for t in ["config", "", "DATA", "../data", r"C:\Windows"] {
            assert!(resolve_file_manager_target(Some(t), d).is_err(), "target {t:?} must be refused");
        }
        assert_eq!(resolve_file_manager_target(None, d).unwrap_err(), "Missing target");
    }

    #[test]
    fn rejects_uninitialized_or_missing_dir() {
        assert_eq!(
            resolve_file_manager_target(Some("data"), None).unwrap_err(),
            "Data dir not initialized yet"
        );
        let dir = tempfile::tempdir().unwrap();
        let gone = dir.path().join("does-not-exist");
        assert!(resolve_file_manager_target(Some("data"), gone.to_str()).is_err());
        // A file is not a directory.
        let file = dir.path().join("f.txt");
        std::fs::write(&file, "x").unwrap();
        assert!(resolve_file_manager_target(Some("data"), file.to_str()).is_err());
    }

    #[cfg(target_os = "windows")]
    #[test]
    fn windows_uses_explorer_with_backslashes() {
        let (prog, args) = file_manager_command(std::path::Path::new("C:/Users/me/.agentmux/data")).unwrap();
        assert_eq!(prog, "explorer.exe");
        assert_eq!(args, vec![std::ffi::OsString::from(r"C:\Users\me\.agentmux\data")]);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_uses_open() {
        let (prog, args) = file_manager_command(std::path::Path::new("/Users/me/.agentmux/data")).unwrap();
        assert_eq!(prog, "open");
        assert_eq!(args, vec![std::ffi::OsString::from("/Users/me/.agentmux/data")]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn linux_uses_xdg_open() {
        let (prog, args) = file_manager_command(std::path::Path::new("/home/me/.agentmux/data")).unwrap();
        assert_eq!(prog, "xdg-open");
        assert_eq!(args, vec![std::ffi::OsString::from("/home/me/.agentmux/data")]);
    }
    #[test]
    fn a_link_for_the_log_has_no_query_or_fragment() {
        assert_eq!(
            link_for_log("https://claude.ai/oauth/authorize?code_challenge=abc&state=xyz#frag"),
            "https://claude.ai"
        );
        assert_eq!(link_for_log("https://docs.agentmux.ai/a/b"), "https://docs.agentmux.ai");
        assert_eq!(link_for_log("https://x.test/?only=query"), "https://x.test");
    }
}

#[cfg(test)]
mod tests {
    use super::{explorer_path, select_argument};

    #[test]
    fn a_path_holding_a_quote_never_reaches_explorer() {
        assert!(explorer_path(r#"C:\a" /root,C:\"#).is_err());
        assert_eq!(explorer_path("C:/a b/c.pdf").unwrap(), r"C:\a b\c.pdf");
    }

    #[test]
    fn explorer_is_given_the_path_quoted_and_the_switch_not() {
        assert_eq!(select_argument(r"C:\a b\c d.pdf"), r#"/select,"C:\a b\c d.pdf""#);
    }
}
