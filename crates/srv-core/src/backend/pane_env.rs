// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Instance identity must not be inheritable by the processes a pane spawns.
//!
//! # The defect this closes
//!
//! Both pane-spawn paths build their environment by inheriting srv's, and srv's
//! environment is where the launcher injects the whole instance identity set
//! (`DataPaths::to_env_vars` — data dir, config dir, cache dir, channel, runtime
//! mode) and where srv adds more of its own (`AGENTMUX_DATA_HOME`,
//! `AGENTMUX_CONFIG_HOME`, `AGENTMUX_LOCAL_URL`).
//!
//! * terminal panes: `portable_pty::CommandBuilder` seeds from
//!   `std::env::vars_os()`, so `.env()` calls are overrides on a full copy.
//! * agent panes: `tokio::process::Command` inherits by default.
//!
//! So every `AGENTMUX_*` variable reached every pane, and therefore every
//! process launched from one — including another AgentMux build, which then
//! adopted the launching instance's identity instead of the one baked into it.
//! Confirmed live: a 0.56.3 build launched from a pane wrote into a 0.56.2
//! instance's channel. That is invariant I6 breached through a channel I1–I6
//! never named, because they enumerate OS objects and directories and treat the
//! threat as "a new launch must not crash a running one" — this is neither.
//!
//! Full analysis, including the five prior documents that identified this and
//! left it open:
//! `docs/retro/retro-env-inheritance-instance-isolation-breach-2026-09-17.md`.
//!
//! # The rule
//!
//! An `AGENTMUX_*` variable crosses into a pane only if it is on [`PANE_ENV_KEEP`]
//! — an allowlist, not a denylist, so a variable added later is excluded by
//! default rather than leaking until someone remembers to deny it. That
//! direction is the whole point: the previous state of the world was an
//! implicit allow-everything.
//!
//! This strips only what would arrive *by inheritance*. Callers apply their own
//! explicit `.env()` values afterwards, which is why the terminal path can strip
//! nearly everything — it re-sets what it needs a few lines later.

/// `AGENTMUX_*` variables permitted to reach a pane by inheritance.
///
/// Derived from an exhaustive audit of every `process.env` read in
/// `backend/shellintegration/` (`muxsh`, `muxlog`, `muxspect`, `muxopen`,
/// `lib/muxclient.mjs`) plus the shell rc scripts. Each entry needs a reason;
/// anything without one does not belong here.
pub const PANE_ENV_KEEP: &[&str] = &[
    // The instance's own loopback API, and the key to it. `lib/muxclient.mjs`
    // reads exactly these two, and every helper CLI goes through it.
    //
    // These remain the largest residual coupling: a process that inherits both
    // holds an authenticated handle to the instance that spawned it. Replacing
    // them with a per-invocation handoff is tracked as follow-up in the retro
    // (§9.4) — it is a redesign of how helpers reach the server, not a strip.
    "AGENTMUX_LOCAL_URL",
    "AGENTMUX_AUTH_KEY",
    // Which pane the helper is speaking for.
    "AGENTMUX_BLOCKID",
    "AGENTMUX_TABID",
    // Prompt hook + `muxlog` banner (bash.sh/zsh.sh/fish.fish/pwsh.ps1).
    // With the other two, which build a pane runs in ([`build_info`]).
    "AGENTMUX_VERSION",
    "AGENTMUX_BUILD",
    "AGENTMUX_INSTANCE_CHANNEL",
    "AGENTMUX_LOG_DIR",
    // Agent identity: the OSC-16162 prompt hook, external tooling that
    // selects credentials per agent, and bashwrap's per-instance cwd-state
    // file key.
    //
    // AGENTMUX_AGENT_COLOR/AGENTMUX_AGENT_TEXT_COLOR decommissioned
    // 2026-09-20 (SPEC_AGENT_HEADER_COLOR_UNIFICATION_2026_09_20.md) — the
    // only consumer was the frontend's env-var-driven pane header/border
    // color detection, itself replaced by reusing the agent's persisted
    // `ui:color` (SPEC_AGENT_COLOR_2026_08_08.md). Nothing reads these two
    // keys downstream of the OSC-16162 `cmd:env` payload anymore.
    "AGENTMUX_AGENT_ID",
    "AGENTMUX_AGENT_SLUG",
    "AGENTMUX_AGENT_DISPLAY",
    "AGENTMUX_INSTANCE_SLUG",
];

// What AppRun's start puts in this process's environment, and the edits that keep it out of a child's, live in
// `agentmux_common::external_env`: the browser opens (crates/common/src/open_url.rs) need the same edits.
use agentmux_common::external_env::launch_env_edits;

/// The nesting sentinel. Presence tells a launcher started from a pane to
/// ignore ambient `AGENTMUX_*` and re-derive from its own exe path
/// (`crates/launcher/src/data_dir.rs`).
pub const NESTING_SENTINEL_KEY: &str = "AGENTMUX";

/// Names a container platform puts in a process's environment that lead to the container's own cloud credentials (the path of
/// its credentials endpoint is the whole capability to ask for them) or to the container's metadata. Nothing srv starts for an
/// agent or a pane has a use for them, and a process that held one could act as the container's role, so none crosses into a
/// pane or an external program. The container should not start srv with them at all (a process's initial environment is
/// readable by every process of the same user); this is the second line, for what srv starts.
pub const CONTAINER_CREDENTIAL_ENV: &[&str] = &[
    "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI",
    "AWS_CONTAINER_CREDENTIALS_FULL_URI",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN",
    "AWS_CONTAINER_AUTHORIZATION_TOKEN_FILE",
    "ECS_CONTAINER_METADATA_URI",
    "ECS_CONTAINER_METADATA_URI_V4",
    "ECS_AGENT_URI",
];

/// Keys in *this process's* environment that must not cross into a pane.
///
/// Computed from the live environment rather than a hardcoded list, so a
/// variable introduced anywhere — including by a dependency or a future
/// `set_var` — is stripped without anyone updating this file.
pub fn keys_to_strip() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| should_strip(k))
        .collect()
}

/// Is `key` an AgentMux variable that must not be inherited by a pane?
pub fn should_strip(key: &str) -> bool {
    if CONTAINER_CREDENTIAL_ENV.contains(&key) {
        return true;
    }
    if !key.starts_with("AGENTMUX") {
        return false;
    }
    // The sentinel is set deliberately by both spawn paths; never strip it.
    if key == NESTING_SENTINEL_KEY {
        return false;
    }
    !PANE_ENV_KEEP.contains(&key)
}


/// Apply the policy to a PTY command: strip inherited identity, then mark the
/// child as running inside AgentMux.
///
/// Exists so a caller cannot apply half of it. The first version of this fix
/// inlined the strip at ONE of `shell/lifecycle.rs`'s three `CommandBuilder`
/// branches, leaving the direct-spawn path (agent CLIs launched with args) and
/// the shell-wrapped `cmd` path fully leaking — caught in review as a P0.
/// Call this once on the finished command instead.
///
/// Safe to call after the caller's own `.env()` values: everything a pane
/// legitimately sets is on [`PANE_ENV_KEEP`], so nothing it just set is removed,
/// and a launch setting the caller set itself (`LD_LIBRARY_PATH`, say) is kept
/// ([`apply_edits_pty`]).
pub fn sanitize_pty_command(c: &mut portable_pty::CommandBuilder) {
    for key in keys_to_strip() {
        c.env_remove(&key);
    }
    apply_launch_env_pty(c);
    if let Some(locale) = utf8_locale_default(|key| c.get_env(key).is_some_and(|v| !v.is_empty())) {
        c.env("LC_CTYPE", locale);
    }
    c.env(NESTING_SENTINEL_KEY, "1");
    for (key, value) in build_info() {
        c.env(key, value);
    }
}

/// The character set a pane's programs are told when nothing tells them one. An app started from the macOS Dock or a desktop
/// launcher has no `LANG`, so a pane's shell has none, and a program that decides from the locale takes the terminal for
/// plain ASCII: tmux then draws every non-ASCII character as `_`. AgentMux's terminal is UTF-8, so when none of `LC_ALL`,
/// `LC_CTYPE` and `LANG` is set (`is_set` says whether one is, and not empty), the pane gets `LC_CTYPE` for UTF-8: only the
/// character set, never the language or the formats. `None` when the person or the launcher already chose one, whatever it
/// is, and on Windows, whose panes take no locale from the environment.
pub fn utf8_locale_default(is_set: impl Fn(&str) -> bool) -> Option<&'static str> {
    if !cfg!(unix) || ["LC_ALL", "LC_CTYPE", "LANG"].iter().any(|key| is_set(key)) {
        return None;
    }
    // macOS ships en_US.UTF-8 and no C.UTF-8 in older releases; the others have C.UTF-8 built in.
    Some(if cfg!(target_os = "macos") { "en_US.UTF-8" } else { "C.UTF-8" })
}

/// Which AgentMux a pane runs in, set on every process a pane starts so an
/// agent can say so without reading it out of a log path:
/// - `AGENTMUX_VERSION`: the release version (`0.59.16`). The shell helpers
///   also use it to name log pointer files, so it stays the plain version.
/// - `AGENTMUX_BUILD`: the exact build: a local portable's label
///   (`0.59.16+g2a5424fe2.20261008T234046.81801`), else the version.
/// - `AGENTMUX_INSTANCE_CHANNEL`: the channel this instance runs in (`stable`,
///   or a local build's own channel). Information only: `AGENTMUX_CHANNEL`,
///   which says where an instance keeps its data, never reaches a pane, and
///   nothing reads this one to choose a data directory.
pub fn build_info() -> &'static [(&'static str, String)] {
    static INFO: std::sync::OnceLock<Vec<(&'static str, String)>> = std::sync::OnceLock::new();
    INFO.get_or_init(|| {
        let version = env!("CARGO_PKG_VERSION").to_string();
        let build = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().and_then(agentmux_common::runtime_mode::portable_build_label))
            .unwrap_or_else(|| version.clone());
        let mut info = vec![("AGENTMUX_VERSION", version), ("AGENTMUX_BUILD", build)];
        if let Some(channel) = std::env::var("AGENTMUX_CHANNEL").ok().filter(|c| !c.trim().is_empty()) {
            info.push(("AGENTMUX_INSTANCE_CHANNEL", channel));
        }
        info
    })
}

/// `sanitize_pty_command` for a `tokio::process::Command` — agent subprocesses,
/// and the `/api/v1/shell/create` runner behind the MCP `Shell` tool, which is
/// how CLAUDE.md tells agents to launch `task dev` / `task package`. That path
/// was missed entirely by the first revision of this fix (ReAgent P0), which is
/// notable because it is the single most likely way for an agent to start a
/// second instance.
pub fn sanitize_process_command(cmd: &mut tokio::process::Command) {
    for key in keys_to_strip() {
        cmd.env_remove(&key);
    }
    apply_launch_env(cmd.as_std_mut());
    cmd.env(NESTING_SENTINEL_KEY, "1");
    for (key, value) in build_info() {
        cmd.env(key, value);
    }
}


/// Strip **every** `AGENTMUX_*` variable, including the in-pane helper keep-set.
///
/// For processes that are neither ours nor helpers: provider CLIs launched for
/// OAuth login (`server/identity_auth_spawn.rs`). Those are third-party,
/// network-connected binaries, so even [`PANE_ENV_KEEP`] is too generous —
/// `AGENTMUX_LOCAL_URL` would hand them this instance's API endpoint, and
/// `AGENTMUX_AUTH_KEY` the credential to it. `muxsh` needs those; `claude
/// login` does not.
///
/// The nesting sentinel is still set: it carries no identity, and it stops a
/// launcher started anywhere below from adopting ambient state.
pub fn sanitize_external_command(cmd: &mut tokio::process::Command) {
    for key in all_agentmux_keys() {
        cmd.env_remove(&key);
    }
    apply_launch_env(cmd.as_std_mut());
    cmd.env(NESTING_SENTINEL_KEY, "1");
}

/// On a login terminal's block meta: the CLI is not to open a browser on this computer (`no_local_browser`).
pub const META_KEY_NO_LOCAL_BROWSER: &str = "cmd:nolocalbrowser";

/// The variables a login child loses so that no screen and no desktop session is found (`no_local_browser`).
const NO_SCREEN: [&str; 6] = [
    "DISPLAY",
    "WAYLAND_DISPLAY",
    "XDG_CURRENT_DESKTOP",
    "DESKTOP_SESSION",
    "GNOME_DESKTOP_SESSION_ID",
    "KDE_FULL_SESSION",
];

/// What a login child is given so that it opens no browser on a headless server's own desktop, where nobody sees it and a sign-in
/// page is left open in the server user's default profile. The person signs in from the link AgentMux shows in their own browser.
/// `(set, remove)`: `BROWSER` is a command that does nothing and succeeds (`opener`: `true` where there is one, a program of
/// AgentMux's own on Windows, which has no `true`), so a CLI that runs `BROWSER` instead of a browser starts nothing. On Linux the
/// display variables are gone too, so a CLI that looks for a screen finds none, and the desktop-session variables: with one set,
/// `xdg-open` takes the desktop's own route (a D-Bus call that starts the default browser on the server's screen) and never reads
/// `BROWSER`; without them it falls back to `BROWSER`. (`DBUS_SESSION_BUS_ADDRESS` stays: a CLI stores its sign-in through it.)
/// Nothing for a desktop AgentMux, whose person is at the screen; on Windows, with no `opener` (no such program beside the server),
/// nothing.
pub fn no_local_browser(hostless: bool, windows: bool, opener: Option<&str>) -> (Vec<(&'static str, String)>, Vec<&'static str>) {
    if !hostless {
        return (Vec::new(), Vec::new());
    }
    if windows {
        return (opener.map(|o| vec![("BROWSER", o.to_string())]).unwrap_or_default(), Vec::new());
    }
    (vec![("BROWSER", opener.unwrap_or("true").to_string())], NO_SCREEN.to_vec())
}

/// The program `BROWSER` names on Windows: `agentmuxw.exe` in this server's own folder, which exits 0 at once when it is given a web
/// address (a batch file would hand the address to `cmd`, where `&` in a sign-in link starts another command). `None` where there
/// is no such program beside the server.
#[cfg(windows)]
fn windows_no_op_opener() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let opener = exe.parent()?.join("agentmuxw.exe");
    opener.is_file().then(|| opener.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
fn windows_no_op_opener() -> Option<String> {
    None
}

fn local_browser_kept() -> (Vec<(&'static str, String)>, Vec<&'static str>) {
    let windows = cfg!(windows);
    let hostless = agentmux_common::server_kind::server_kind().is_hostless();
    let opener = if windows && hostless { windows_no_op_opener() } else { None };
    no_local_browser(hostless, windows, opener.as_deref())
}

/// The sign-in commands that print their link (and code) and open no browser: `(provider, the command the catalog gives, the
/// command to run in its place)`. One row per harness. A server with no screen of its own, and sign-in test mode, run the second
/// command, so the page opens only where the person sees it.
const NO_BROWSER_LOGINS: [(&str, &[&str], &[&str]); 1] = [("codex", &["login"], &["login", "--device-auth"])];

/// Whether this server has no screen of its own (a headless or web server).
pub fn is_headless_server() -> bool {
    agentmux_common::server_kind::server_kind().is_hostless()
}

/// The login command to run in place of `args` for `provider`, when the table has one and `args` is the command the catalog
/// gives; `None` when `args` is to run as it is.
pub fn no_browser_login_args(provider: &str, args: &[String]) -> Option<Vec<String>> {
    NO_BROWSER_LOGINS
        .iter()
        .find(|(p, from, _)| *p == provider && args.iter().map(String::as_str).eq(from.iter().copied()))
        .map(|(_, _, to)| to.iter().map(|a| a.to_string()).collect())
}

/// The provider a login program is, by its file name without the folder and the `.cmd`, `.bat` or `.exe` of Windows.
pub(crate) fn provider_of_program(program: &str) -> String {
    let name = program.rsplit(['/', '\\']).next().unwrap_or(program).to_ascii_lowercase();
    for ext in [".cmd", ".bat", ".exe"] {
        if let Some(stem) = name.strip_suffix(ext) {
            return stem.to_string();
        }
    }
    name
}

/// [`no_browser_login_args`] for a sign-in terminal (a block whose meta asks for `META_KEY_NO_LOCAL_BROWSER`) on a server with no
/// screen of its own: the program is `cmd`, the args `cmd:args`.
pub fn no_browser_login_args_for_block(program: &str, args: &[String], block_meta: &crate::backend::obj::MetaMapType) -> Option<Vec<String>> {
    if !is_headless_server() || !crate::backend::obj::meta_get_bool(block_meta, META_KEY_NO_LOCAL_BROWSER, false) {
        return None;
    }
    no_browser_login_args(&provider_of_program(program), args)
}

/// [`no_local_browser`] for a login child run with tokio.
pub fn apply_no_local_browser(cmd: &mut tokio::process::Command) {
    let (set, remove) = local_browser_kept();
    for (k, v) in set {
        cmd.env(k, v);
    }
    for k in remove {
        cmd.env_remove(k);
    }
}

/// [`no_local_browser`] for a PTY command (the login's own, or the sign-in terminal's).
pub fn apply_no_local_browser_pty(c: &mut portable_pty::CommandBuilder) {
    let (set, remove) = local_browser_kept();
    for (k, v) in set {
        c.env(k, v);
    }
    for k in remove {
        c.env_remove(k);
    }
}

/// What Hermes's sign-in terminal is given as `BROWSER` on a Linux desktop: the system's opener with everything the browser
/// prints thrown away. Hermes starts the browser through Python's `webbrowser`, and a browser started from the terminal
/// writes its own log lines there, over the link and the code the person may need. `%s` is the address, passed as an
/// argument and never read by the shell; `&` keeps Hermes from waiting for the browser.
const QUIET_BROWSER: &str = "sh -c 'unset BROWSER; exec xdg-open \"$0\" >/dev/null 2>&1' %s &";

/// The `BROWSER` a sign-in terminal running `program` gets: [`QUIET_BROWSER`] for Hermes on a Linux desktop whose person
/// has named no browser of their own (`named`). Hermes only: another CLI may take `BROWSER` for the name of one program.
pub fn quiet_sign_in_browser(program: &str, linux: bool, hostless: bool, named: bool) -> Option<&'static str> {
    (linux && !hostless && !named && provider_of_program(program) == "hermes").then_some(QUIET_BROWSER)
}

/// A sign-in terminal (a block whose meta asks for `META_KEY_NO_LOCAL_BROWSER`): [`apply_no_local_browser_pty`], and on a
/// desktop [`quiet_sign_in_browser`]. Any other block is left as it is.
pub fn apply_no_local_browser_for_block(c: &mut portable_pty::CommandBuilder, block_meta: &crate::backend::obj::MetaMapType) {
    if crate::backend::obj::meta_get_bool(block_meta, META_KEY_NO_LOCAL_BROWSER, false) {
        apply_no_local_browser_pty(c);
        let program = crate::backend::obj::meta_get_string(block_meta, "cmd", "");
        let named = c.get_env("BROWSER").is_some();
        if let Some(browser) = quiet_sign_in_browser(&program, cfg!(target_os = "linux"), is_headless_server(), named) {
            c.env("BROWSER", browser);
        }
    }
}

/// `sanitize_external_command` for a PTY command.
pub fn sanitize_external_pty_command(c: &mut portable_pty::CommandBuilder) {
    for key in all_agentmux_keys() {
        c.env_remove(&key);
    }
    apply_launch_env_pty(c);
    c.env(NESTING_SENTINEL_KEY, "1");
}

/// Every `AGENTMUX*` key in this process's environment except the sentinel, and the container's credential names.
fn all_agentmux_keys() -> Vec<String> {
    std::env::vars_os()
        .filter_map(|(k, _)| k.into_string().ok())
        .filter(|k| (k.starts_with("AGENTMUX") && k != NESTING_SENTINEL_KEY) || CONTAINER_CREDENTIAL_ENV.contains(&k.as_str()))
        .collect()
}


/// `sanitize_external_command` for a synchronous `std::process::Command`.
///
/// Needed because not every external spawn is async — `npm install` in
/// `backend/cli_install.rs` is a blocking `.output()` call, and it runs
/// arbitrary postinstall scripts.
pub fn sanitize_external_std_command(cmd: &mut std::process::Command) {
    for key in all_agentmux_keys() {
        cmd.env_remove(&key);
    }
    apply_launch_env(cmd);
    cmd.env(NESTING_SENTINEL_KEY, "1");
}

/// Take AgentMux's own launch settings out of `cmd`'s environment
/// ([`launch_env_edits`]): what it inherits, never what the caller set on it.
fn apply_launch_env(cmd: &mut std::process::Command) {
    apply_edits(cmd, launch_env_edits());
}

/// [`apply_launch_env`] with the edits given. A key the command sets explicitly
/// (a pane's own `LD_LIBRARY_PATH`, set before this runs) is left as it is.
fn apply_edits(cmd: &mut std::process::Command, edits: Vec<(String, Option<String>)>) {
    let explicit: Vec<String> =
        cmd.get_envs().filter(|(_, v)| v.is_some()).map(|(k, _)| k.to_string_lossy().into_owned()).collect();
    for (key, value) in edits.into_iter().filter(|(k, _)| !explicit.contains(k)) {
        match value {
            Some(v) => cmd.env(key, v),
            None => cmd.env_remove(key),
        };
    }
}

/// [`apply_launch_env`] for a PTY command.
fn apply_launch_env_pty(c: &mut portable_pty::CommandBuilder) {
    apply_edits_pty(c, launch_env_edits());
}

/// [`apply_edits`] for a PTY command, whose environment starts as a copy of this
/// process's: only what was added on top of that counts as set by the caller.
fn apply_edits_pty(c: &mut portable_pty::CommandBuilder, edits: Vec<(String, Option<String>)>) {
    let explicit: Vec<String> = c.iter_extra_env_as_str().map(|(k, _)| k.to_string()).collect();
    for (key, value) in edits.into_iter().filter(|(k, _)| !explicit.contains(k)) {
        match value {
            Some(v) => c.env(key, v),
            None => c.env_remove(key),
        };
    }
}

/// Build a provider-CLI command with this instance's identity already stripped.
///
/// Sanitizing HERE rather than at each call site is deliberate. This factory has
/// eight callers across srv (agent spawn, ACP, app-server, persistent
/// controller, session probe, auth check, version probe), and none of them
/// contains a literal `Command::new` — so a grep for spawn constructors, which
/// is how the other sites in this codebase were audited, cannot see them. Five
/// review rounds on PR #3326 each found a spawn the previous fix had missed;
/// this one was invisible to the verification command the spec recommends.
/// A factory is the one place a fix cannot be half-applied.
///
/// Pane policy, not strict: most callers launch an agent CLI that legitimately
/// uses the in-pane helpers. Call sites that spawn the CLI as a plain
/// third-party binary (auth checks, version probes) tighten this to
/// `sanitize_external_command` on top, which only removes more.
pub fn make_cli_cmd(cli_path: &str) -> tokio::process::Command {
    let mut cmd = agentmux_common::make_cli_cmd(cli_path);
    sanitize_process_command(&mut cmd);
    cmd.env(CONTINUE_OTHER_ACCOUNT.0, CONTINUE_OTHER_ACCOUNT.1);
    cmd
}

/// Claude Code 2.1.341 and later stops a headless run before it continues a session another account or API key
/// started, unless this is set. An agent moved to another account resumes exactly such a session, and nothing is at a
/// terminal to answer. Older CLIs, and other providers' CLIs, do not read it.
pub const CONTINUE_OTHER_ACCOUNT: (&str, &str) = ("CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG", "1");

/// [`make_cli_cmd`] for a program that is third-party to us (a provider's sign-in, an MCP server's command): the strict
/// policy, which drops the in-pane helpers' keep-set too. Same shim resolution and `CREATE_NO_WINDOW`.
pub fn make_external_cli_cmd(cli_path: &str) -> tokio::process::Command {
    let mut cmd = agentmux_common::make_cli_cmd(cli_path);
    sanitize_external_command(&mut cmd);
    cmd
}

/// [`make_external_cli_cmd`] for a program that is given its own PATH after this call (an MCP server's config `env`): a bare
/// name is looked for on that PATH first.
pub fn make_external_cli_cmd_in(cli_path: &str, path_var: Option<&str>) -> tokio::process::Command {
    let mut cmd = agentmux_common::make_cli_cmd_in(cli_path, path_var);
    sanitize_external_command(&mut cmd);
    cmd
}

/// [`make_external_cli_cmd`] for a start on a thread that waits for the output (a `--version` probe).
pub fn make_external_cli_std_cmd(cli_path: &str) -> std::process::Command {
    let mut cmd = agentmux_common::make_cli_std_cmd(cli_path);
    sanitize_external_std_command(&mut cmd);
    cmd
}

#[cfg(test)]
mod spawn_site_coverage {
    //! Invariant I7: an instance's identity must not be inheritable by the
    //! processes it spawns.
    //!
    //! The tests below this module check the *policy* — which variables get
    //! stripped. Nothing checked the *call sites*, and that is the gap that let
    //! this class of bug survive five write-ups: the policy was never the hard
    //! part, applying it at a NEW spawn site was. Both P0s on the original fix
    //! were exactly that.
    //!
    //! # Why an exact inventory rather than "does this file sanitize?"
    //!
    //! The first version of this test asked, per file, whether any sanitizer
    //! appeared anywhere in it. That is too weak, and reagent was right to
    //! block on it (#3365 P1): a file that already sanitizes one command
    //! passes wholesale, so a new unsanitized spawn added beside it is invisible
    //! — and that describes most non-trivial spawn files in the crate.
    //!
    //! Per-*occurrence* matching does not work either, and `shell/lifecycle.rs`
    //! shows why: it builds four `CommandBuilder`s as `c` and sanitizes once,
    //! later, at a choke point as `cmd`. That is the correct pattern, and any
    //! syntactic per-site rule flags it. Proving it needs dataflow analysis.
    //!
    //! So this pins the whole surface instead: every `(file, program)` pair that
    //! constructs a process, with an exact count and a stated classification. The
    //! rows are in `crates/common/tests/spawn_sites.json`, the one list this test
    //! shares with the console-window test: its last column is this test's.
    //! A new spawn anywhere changes the map and fails, regardless of what its
    //! neighbours do. Removing one fails too, so the table cannot rot.
    //!
    //! Adding a spawn is then a one-row diff: sanitize it, and say so there.

    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    /// Ways a process gets constructed in this crate.
    const SPAWN_MARKERS: &[&str] = &["CommandBuilder::new", "process::Command::new", "Command::new("];

    /// Recognised classifications. The prefix is load-bearing: `sanitized:`
    /// entries are cross-checked against the file actually calling a sanitizer, and `allowlisted:` ones (the
    /// environment is cleared and only a named list is passed) against the file calling `env_clear()`.
    const CLASSES: &[&str] = &["sanitized:", "allowlisted:", "probe:", "test:", "own-exe:", "not a spawn:", "mixed:"];

    /// The server's rows of the shared list: `(file, program, count, classification)`, the file from the repository root.
    ///
    /// `program` is the literal text between `new(` and the first `,` or `)`,
    /// which is stable across edits in a way line numbers are not.
    fn inventory() -> Vec<(String, String, usize, String)> {
        type Row = (String, String, usize, String, Option<String>);
        let rows: Vec<Row> = serde_json::from_str(include_str!("../../../common/tests/spawn_sites.json"))
            .expect("crates/common/tests/spawn_sites.json is a list of rows");
        rows.into_iter().filter_map(|(f, p, c, _, env)| env.map(|why| (f, p, c, why))).collect()
    }

    fn rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                rs_files(&path, out);
            } else if path.extension().is_some_and(|e| e == "rs") {
                out.push(path);
            }
        }
    }

    /// `Command::new(` must not match `AgentCommand::new(` — a substring hit
    /// preceded by an identifier character is a different type.
    fn line_spawns(line: &str) -> bool {
        if line.trim_start().starts_with("//") {
            return false;
        }
        for marker in SPAWN_MARKERS {
            let mut from = 0;
            while let Some(idx) = line[from..].find(marker) {
                let at = from + idx;
                let prev_is_ident = at > 0
                    && line[..at]
                        .chars()
                        .next_back()
                        .is_some_and(|c| c.is_alphanumeric() || c == '_');
                if !prev_is_ident {
                    return true;
                }
                from = at + marker.len();
            }
        }
        false
    }

    /// The text between `new(` and the first `,` or `)`.
    fn program_of(line: &str) -> String {
        let Some(at) = line.find("new(") else { return "?".to_string() };
        let rest = &line[at + 4..];
        let end = rest.find([',', ')']).unwrap_or(rest.len());
        rest[..end].trim().to_string()
    }

    fn actual_inventory() -> BTreeMap<(String, String), usize> {
        let mut files = Vec::new();
        for root in crate::test_support::server_package_dirs() {
            let mut own = Vec::new();
            rs_files(&root.join("src"), &mut own);
            files.extend(own.into_iter().map(|file| (root.clone(), file)));
        }
        assert!(files.len() > 50, "source walk found only {} files — the walk is broken", files.len());

        let mut map: BTreeMap<(String, String), usize> = BTreeMap::new();
        for (root, file) in &files {
            let package = root.file_name().expect("a package folder").to_string_lossy();
            let rel = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/");
            let rel = format!("crates/{package}/{rel}");
            // This file defines the sanitizers and names the markers; it does
            // not spawn.
            if rel.ends_with("backend/pane_env.rs") {
                continue;
            }
            let Ok(src) = std::fs::read_to_string(file) else { continue };
            for line in src.lines() {
                if line_spawns(line) {
                    *map.entry((rel.clone(), program_of(line))).or_default() += 1;
                }
            }
        }
        map
    }

    #[test]
    fn the_spawn_surface_matches_the_inventory_exactly() {
        let actual = actual_inventory();
        let expected: BTreeMap<(String, String), usize> =
            inventory().into_iter().map(|(f, p, c, _)| ((f, p), c)).collect();

        let mut problems = Vec::new();
        for (key, count) in &actual {
            match expected.get(key) {
                None => problems.push(format!(
                    "NEW spawn site: {} -> Command::new({}) x{count}",
                    key.0, key.1
                )),
                Some(exp) if exp != count => problems.push(format!(
                    "COUNT changed: {} -> Command::new({}): inventory says {exp}, source has {count}",
                    key.0, key.1
                )),
                _ => {}
            }
        }
        for key in expected.keys() {
            if !actual.contains_key(key) {
                problems.push(format!("STALE entry (no longer in source): {} -> {}", key.0, key.1));
            }
        }

        assert!(
            problems.is_empty(),
            "I7: srv's process-spawn surface changed.\n  {}\n\n\
             If you added a spawn: apply the right `pane_env::sanitize_*` to it, then add \n\
             it to crates/common/tests/spawn_sites.json with a classification. If you removed one, drop its row. \n\
             The inventory is pinned deliberately — a new spawn must not be able to hide \n\
             beside an already-sanitized one (#3365 P1). Background: \n\
             docs/retro/retro-env-inheritance-instance-isolation-breach-2026-09-17.md",
            problems.join("\n  ")
        );
    }

    #[test]
    fn every_inventory_row_is_classified_and_justified() {
        let repository = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        for (file, program, _, reason) in &inventory() {
            assert!(
                CLASSES.iter().any(|c| reason.starts_with(c)),
                "{file} -> {program}: reason must start with one of {CLASSES:?}, got {reason:?}"
            );
            assert!(
                reason.len() > 30,
                "{file} -> {program}: needs a real reason, got {reason:?}"
            );
            // A row claiming to be sanitized must be in a file that sanitizes.
            // Cheap, and it catches a table that says one thing while the code
            // does another.
            if reason.starts_with("sanitized:") {
                let src = std::fs::read_to_string(repository.join(file)).expect("read inventory file");
                assert!(
                    SANITIZERS_FOR_AUDIT.iter().any(|s| src.contains(s)),
                    "{file} -> {program} is classified `sanitized:` but the file calls no sanitizer"
                );
            }
            // A row claiming an allow-list must be in a file that clears the environment first.
            if reason.starts_with("allowlisted:") {
                let src = std::fs::read_to_string(repository.join(file)).expect("read inventory file");
                assert!(
                    src.contains(".env_clear()"),
                    "{file} -> {program} is classified `allowlisted:` but the file does not clear the environment"
                );
            }
        }
    }

    const SANITIZERS_FOR_AUDIT: &[&str] = &[
        "sanitize_pty_command",
        "sanitize_process_command",
        "sanitize_external_command",
        "sanitize_external_pty_command",
        "sanitize_external_std_command",
    ];
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::external_env::launch_env_edits_for;

    fn edits(env: &[(&str, &str)], own: &[&str]) -> Vec<(String, Option<String>)> {
        let own: Vec<std::path::PathBuf> = own.iter().map(std::path::PathBuf::from).collect();
        launch_env_edits_for(&|k| env.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string()), &own)
    }

    #[test]
    fn a_pane_loses_the_appimages_own_settings_and_keeps_the_users_library_path() {
        let own = ["/home/u/.local/share/agentmux/extracted/0.59.30/usr/bin"];
        let none = |k: &str| (k.to_string(), None);
        // From an AppImage: its names go, and only its own entry of the path.
        let e = edits(
            &[
                ("APPIMAGE", "/home/u/AgentMux.AppImage"),
                ("LD_LIBRARY_PATH", "/home/u/.local/share/agentmux/extracted/0.59.30/usr/bin:/opt/cuda/lib64:/usr/local/lib"),
            ],
            &own,
        );
        for k in ["APPIMAGE", "APPDIR", "OWD", "ARGV0"] {
            assert!(e.contains(&none(k)), "{k}");
        }
        assert!(e.contains(&("LD_LIBRARY_PATH".to_string(), Some("/opt/cuda/lib64:/usr/local/lib".to_string()))), "{e:?}");
        // Only our own entry: the variable goes entirely.
        let e = edits(&[("LD_LIBRARY_PATH", "/home/u/.local/share/agentmux/extracted/0.59.30/usr/bin/")], &own);
        assert_eq!(e, vec![("LD_LIBRARY_PATH".to_string(), None)]);
        // The tarball's: no APPIMAGE, but the same path entry.
        let e = edits(&[("LD_LIBRARY_PATH", "/opt/AgentMux/usr/bin:/lib")], &["/opt/AgentMux/usr/bin"]);
        assert_eq!(e, vec![("LD_LIBRARY_PATH".to_string(), Some("/lib".to_string()))]);
    }

    #[test]
    fn what_a_pane_sets_itself_is_kept_and_only_what_it_inherits_is_edited() {
        let edits = vec![
            ("LD_LIBRARY_PATH".to_string(), None),
            ("APPIMAGE".to_string(), None),
            ("OWD".to_string(), Some("rewritten".to_string())),
        ];
        // A PTY command: its own LD_LIBRARY_PATH survives, the others are edited.
        let mut pty = portable_pty::CommandBuilder::new("sh");
        pty.env("LD_LIBRARY_PATH", "/opt/cuda/lib64");
        apply_edits_pty(&mut pty, edits.clone());
        assert_eq!(pty.get_env("LD_LIBRARY_PATH").and_then(|v| v.to_str()), Some("/opt/cuda/lib64"));
        assert_eq!(pty.get_env("APPIMAGE"), None);
        assert_eq!(pty.get_env("OWD").and_then(|v| v.to_str()), Some("rewritten"));
        // A process command, the same.
        let mut std_cmd = std::process::Command::new("sh");
        std_cmd.env("LD_LIBRARY_PATH", "/opt/cuda/lib64").env("APPIMAGE", "/set/by/the/pane");
        apply_edits(&mut std_cmd, edits);
        let envs: std::collections::HashMap<_, _> =
            std_cmd.get_envs().map(|(k, v)| (k.to_string_lossy().into_owned(), v.map(|v| v.to_string_lossy().into_owned()))).collect();
        assert_eq!(envs["LD_LIBRARY_PATH"].as_deref(), Some("/opt/cuda/lib64"));
        assert_eq!(envs["APPIMAGE"].as_deref(), Some("/set/by/the/pane"), "a pane that sets APPIMAGE itself keeps it");
        assert_eq!(envs["OWD"].as_deref(), Some("rewritten"));
    }

    #[test]
    fn nothing_is_touched_when_the_environment_has_none_of_it() {
        assert!(edits(&[], &["/opt/AgentMux/usr/bin"]).is_empty());
        assert!(edits(&[("LD_LIBRARY_PATH", "/opt/cuda/lib64")], &["/opt/AgentMux/usr/bin"]).is_empty());
        // ARGV0 or OWD of something else, with no AppImage, stay.
        assert!(edits(&[("ARGV0", "busybox"), ("OWD", "/x")], &[]).is_empty());
        assert!(edits(&[("APPIMAGE", "")], &[]).is_empty());
    }

    /// The four variables behind the confirmed failures in the retro. If any of
    /// these is ever added to the keep-set, the breach reopens.
    #[test]
    fn the_identity_vars_that_caused_the_breach_are_stripped() {
        for key in [
            "AGENTMUX_CHANNEL",        // a build joined the launching instance's channel
            "AGENTMUX_DATA_DIR",       // …and its data dir
            "AGENTMUX_DATA_HOME",      // a dev srv resolved another instance's data dir
            "AGENTMUX_EXTRACTED_RUN",  // a fresh AppImage ran the previous build's binary
            "AGENTMUX_CONFIG_DIR",
            "AGENTMUX_CONFIG_HOME",
            "AGENTMUX_CEF_CACHE_DIR",
            "AGENTMUX_INSTANCE_DIR",
            "AGENTMUX_INSTANCE_RUNTIME_DIR",
            "AGENTMUX_AGENTS_DIR",
            "AGENTMUX_RUNTIME_MODE",
            "AGENTMUX_CLONE_ID",
            "AGENTMUX_APP_PATH",
            "AGENTMUX_SRV_PIPE_PATH",
            "AGENTMUX_SPLASH_READY_FILE",
            "AGENTMUX_HOME_OVERRIDE",
        ] {
            assert!(should_strip(key), "{key} must not be inheritable by a pane");
        }
    }

    #[test]
    fn the_helper_keep_set_survives() {
        for key in PANE_ENV_KEEP {
            assert!(!should_strip(key), "{key} is required by an in-pane helper");
        }
    }

    /// An allowlist, not a denylist: a variable nobody has thought about yet
    /// must be excluded by default. This is the property that makes the fix
    /// survive variable #21 — the previous behaviour was allow-everything.
    #[test]
    fn an_unknown_agentmux_var_is_stripped_by_default() {
        assert!(should_strip("AGENTMUX_SOME_FUTURE_IDENTITY_VAR"));
    }

    #[test]
    fn non_agentmux_vars_are_left_alone() {
        for key in ["PATH", "HOME", "TERM", "SSH_AUTH_SOCK", "LANG", "SystemRoot", "AGENT_ID"] {
            assert!(!should_strip(key), "{key} is not ours to strip");
        }
    }

    /// The sentinel is what tells a nested launcher to ignore ambient vars.
    /// Stripping it would re-open the hole it exists to close.
    #[test]
    fn the_nesting_sentinel_is_never_stripped() {
        assert!(!should_strip(NESTING_SENTINEL_KEY));
    }

    /// The external policy must be stricter than the pane one: a provider CLI
    /// doing OAuth has no business holding this instance's API endpoint, and
    /// would hold its credential too if one were present in the environment.
    #[test]
    fn the_external_policy_strips_even_the_helper_keep_set() {
        std::env::set_var("AGENTMUX_LOCAL_URL", "http://127.0.0.1:1");
        let stripped = all_agentmux_keys();
        assert!(stripped.iter().any(|k| k == "AGENTMUX_LOCAL_URL"),
            "external processes must not receive the instance API endpoint");
        assert!(!stripped.iter().any(|k| k == NESTING_SENTINEL_KEY),
            "the sentinel carries no identity and must survive");
        std::env::remove_var("AGENTMUX_LOCAL_URL");
    }

    #[cfg(unix)]
    #[test]
    fn a_pane_with_no_locale_is_told_its_characters_are_utf8_and_one_with_a_locale_is_left_alone() {
        let none = |_: &str| false;
        let chosen = utf8_locale_default(none).expect("nothing chosen: UTF-8 by default");
        assert!(chosen.ends_with(".UTF-8"), "{chosen}");
        for var in ["LC_ALL", "LC_CTYPE", "LANG"] {
            assert_eq!(utf8_locale_default(|key| key == var), None, "{var} is the person's or the launcher's choice");
        }
        // On the command a pane starts: the default lands once, and a LANG the pane already has is not overridden.
        let mut bare = portable_pty::CommandBuilder::new("sh");
        bare.env_clear();
        sanitize_pty_command(&mut bare);
        assert_eq!(bare.get_env("LC_CTYPE").and_then(|v| v.to_str()), Some(chosen));
        let mut chosen_lang = portable_pty::CommandBuilder::new("sh");
        chosen_lang.env_clear();
        chosen_lang.env("LANG", "fr_FR.UTF-8");
        sanitize_pty_command(&mut chosen_lang);
        assert!(chosen_lang.get_env("LC_CTYPE").is_none());
        assert_eq!(chosen_lang.get_env("LANG").and_then(|v| v.to_str()), Some("fr_FR.UTF-8"));
    }

    /// An agent asked "which AgentMux are you in?" reads it from its env.
    #[test]
    fn a_pane_is_told_which_build_it_runs_in() {
        let mut cmd = tokio::process::Command::new("agent");
        sanitize_process_command(&mut cmd);
        let envs: std::collections::BTreeMap<String, String> = cmd
            .as_std()
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_str()?.to_string(), v?.to_str()?.to_string())))
            .collect();
        let version = env!("CARGO_PKG_VERSION");
        assert_eq!(envs["AGENTMUX_VERSION"], version, "the plain version: log pointer files are named by it");
        assert!(envs["AGENTMUX_BUILD"].starts_with(version));
        assert!(!envs.contains_key("AGENTMUX_CHANNEL"), "the data channel itself still never reaches a pane");
    }

    /// A container's credential variables are not an agent's or a pane's to hold, in a pane's environment or an external program's.
    #[test]
    fn a_containers_credential_variables_are_stripped_from_panes_and_external_programs() {
        for key in CONTAINER_CREDENTIAL_ENV {
            assert!(should_strip(key), "{key} is stripped from a pane");
            std::env::set_var(key, "/v2/credentials/test-only");
        }
        assert!(keys_to_strip().iter().any(|k| k == "AWS_CONTAINER_CREDENTIALS_RELATIVE_URI"));
        let external = all_agentmux_keys();
        for key in CONTAINER_CREDENTIAL_ENV {
            assert!(external.iter().any(|k| k == key), "{key} is stripped from an external program");
        }
        let mut cmd = std::process::Command::new("noop");
        for key in CONTAINER_CREDENTIAL_ENV {
            cmd.env(key, "inherited");
        }
        sanitize_external_std_command(&mut cmd);
        for key in CONTAINER_CREDENTIAL_ENV {
            assert_eq!(cmd.get_envs().find(|(k, _)| *k == std::ffi::OsStr::new(key)).map(|(_, v)| v), Some(None), "{key} is removed from the command");
        }
        for key in CONTAINER_CREDENTIAL_ENV {
            std::env::remove_var(key);
        }
    }

    #[test]
    fn keys_to_strip_reads_the_live_environment() {
        std::env::set_var("AGENTMUX_TEST_ONLY_LEAK", "1");
        assert!(keys_to_strip().iter().any(|k| k == "AGENTMUX_TEST_ONLY_LEAK"));
        std::env::remove_var("AGENTMUX_TEST_ONLY_LEAK");
    }

    #[test]
    fn a_cli_from_the_factory_continues_a_session_another_account_started() {
        let cmd = make_cli_cmd("claude");
        let set = cmd.as_std().get_envs().find(|(k, _)| *k == std::ffi::OsStr::new("CLAUDE_CODE_DISABLE_ACCOUNT_DIALOG"));
        assert_eq!(set.and_then(|(_, v)| v), Some(std::ffi::OsStr::new("1")));
    }
}

#[cfg(test)]
mod no_browser_login_tests {
    use super::{no_browser_login_args, provider_of_program};

    fn args(a: &[&str]) -> Vec<String> {
        a.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn codex_runs_its_device_code_sign_in_and_nothing_else_changes() {
        assert_eq!(no_browser_login_args("codex", &args(&["login"])), Some(args(&["login", "--device-auth"])));
        assert_eq!(no_browser_login_args("codex", &args(&["login", "--device-auth"])), None, "already the command to run");
        assert_eq!(no_browser_login_args("codex", &args(&["login", "status"])), None, "another command of the CLI");
        assert_eq!(no_browser_login_args("codex", &args(&[])), None);
        for other in ["claude", "grok", "copilot", "gemini", "hermes", "agy"] {
            assert_eq!(no_browser_login_args(other, &args(&["login"])), None, "{other}");
        }
    }

    #[test]
    fn a_program_is_the_provider_by_its_name() {
        for program in ["codex", "codex.cmd", "C:\\Users\\a\\AppData\\Roaming\\npm\\Codex.CMD", "/usr/local/bin/codex", "C:\\x\\codex.exe"] {
            assert_eq!(provider_of_program(program), "codex", "{program}");
        }
        assert_eq!(provider_of_program("claude"), "claude");
    }
}

#[cfg(test)]
mod no_local_browser_tests {
    use super::no_local_browser;

    #[test]
    fn a_headless_server_gives_a_login_no_browser_and_no_screen_and_a_desktop_gives_it_nothing() {
        let (set, remove) = no_local_browser(true, false, None);
        assert_eq!(set, vec![("BROWSER", "true".to_string())]);
        assert!(remove.contains(&"DISPLAY") && remove.contains(&"WAYLAND_DISPLAY"));
        assert!(remove.contains(&"XDG_CURRENT_DESKTOP"), "xdg-open's desktop route ignores BROWSER");
        assert!(!remove.contains(&"DBUS_SESSION_BUS_ADDRESS"), "a CLI stores its sign-in through the session bus");
        assert_eq!(no_local_browser(false, false, None), (Vec::new(), Vec::new()), "the person at a desktop sees its browser");
        assert_eq!(no_local_browser(false, true, Some("C:\\x.cmd")), (Vec::new(), Vec::new()), "a Windows desktop likewise");
    }

    #[test]
    fn a_headless_windows_server_names_a_program_that_does_nothing_and_nothing_else() {
        let (set, remove) = no_local_browser(true, true, Some("C:\\data\\agentmuxw.exe"));
        assert_eq!(set, vec![("BROWSER", "C:\\data\\agentmuxw.exe".to_string())]);
        assert!(remove.is_empty(), "Windows has no display variable to remove");
        assert_eq!(no_local_browser(true, true, None), (Vec::new(), Vec::new()), "no program, no change");
    }

    #[test]
    fn hermes_on_a_linux_desktop_starts_the_browser_with_its_output_thrown_away() {
        use super::quiet_sign_in_browser;
        let set = quiet_sign_in_browser("/home/u/.local/bin/hermes", true, false, false).expect("Hermes on a Linux desktop");
        assert!(set.contains("xdg-open \"$0\" >/dev/null 2>&1") && set.ends_with("%s &"), "{set}");
        assert!(set.contains("unset BROWSER"), "xdg-open must not come back to this command");
        assert!(!set.contains(':'), "Python reads a colon as the next browser in the list");
        assert_eq!(quiet_sign_in_browser("claude", true, false, false), None, "another CLI may run BROWSER as one program");
        assert_eq!(quiet_sign_in_browser("hermes", false, false, false), None, "macOS and Windows show the link as it is");
        assert_eq!(quiet_sign_in_browser("hermes", true, true, false), None, "a headless server opens none");
        assert_eq!(quiet_sign_in_browser("hermes", true, false, true), None, "the person's own browser is left");
    }
}
