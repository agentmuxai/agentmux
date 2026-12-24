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
    //! constructs a process, with an exact count and a stated classification.
    //! A new spawn anywhere changes the map and fails, regardless of what its
    //! neighbours do. Removing one fails too, so the table cannot rot.
    //!
    //! Adding a spawn is then a two-line diff: sanitize it, and say so here.

    use std::collections::BTreeMap;
    use std::path::{Path, PathBuf};

    /// Ways a process gets constructed in this crate.
    const SPAWN_MARKERS: &[&str] = &["CommandBuilder::new", "process::Command::new", "Command::new("];

    /// Recognised classifications. The prefix is load-bearing: `sanitized:`
    /// entries are cross-checked against the file actually calling a sanitizer, and `allowlisted:` ones (the
    /// environment is cleared and only a named list is passed) against the file calling `env_clear()`.
    const CLASSES: &[&str] = &["sanitized:", "allowlisted:", "probe:", "test:", "own-exe:", "not a spawn:", "mixed:"];

    /// Every process spawn in srv: `(file, program, count, classification)`.
    ///
    /// `program` is the literal text between `new(` and the first `,` or `)`,
    /// which is stable across edits in a way line numbers are not.
    const SPAWN_INVENTORY: &[(&str, &str, usize, &str)] = &[
        ("src/identity/gh_agent_token.rs", "&exe", 3,
         "sanitized: the host's `gh-agent token` for a container agent's repository, sanitize_external_command (it is told only the agent id); and its `scan-push`, which judges a container's push from data on stdin, sanitize_external_command, run in a temp directory with fixed arguments; and its `pr merge`, which srv runs for a container agent with arguments it builds itself, sanitize_external_command, run in a temp directory"),
        ("src/backend/disk_encryption.rs", "FDESETUP", 1,
         "probe: macOS only: `/usr/bin/fdesetup status` says whether FileVault is on, for the disk-encryption notice; no input, output parsed then discarded, and no agent code runs through it"),
        ("src/identity/secret_sealing.rs", "program", 1,
         "sanitized: `systemd-creds` (--version, encrypt, decrypt) for the headless file store, sanitize_external_std_command; the value goes by standard input and output, never an argument"),
        ("src/identity/aws_broker/mint.rs", "&spec.program", 1,
         "sanitized: the host program that mints a container agent's AWS session (aws configure export-credentials, or a grant's own recipe), sanitize_external_command, then only an allowlist of the environment is passed on"),
        ("src/backend/app_version.rs", "\"/usr/bin/plutil\"", 1,
         "sanitized: macOS only: reads a binary Info.plist's version for Browse (`plutil -extract CFBundleShortVersionString`), sanitize_external_std_command, no input, output parsed then discarded"),
        ("src/open_cli.rs", "\"open\"", 1,
         "sanitized: `agentmux-srv open` starts the person's browser (macOS) at the sign-in line, sanitize_external_std_command"),
        ("src/open_cli.rs", "\"rundll32\"", 1,
         "sanitized: `agentmux-srv open` starts the person's browser (Windows) at the sign-in line, sanitize_external_std_command"),
        ("src/tray_helper.rs", "&helper", 1,
         "sanitized: starts the Headless tray helper from this install's folder with the port, key-file path, channel, home and version; sanitize_external_std_command (no instance identity reaches it)"),
        ("src/agentmux_cli/main.rs", "&srv", 2,
         "own-exe: `agentmux` runs the server program of its own install (the `run` that becomes it, and `update --offline` when no server runs); the command drops every AGENTMUX_* variable of the shell it runs in before it spawns anything"),
        ("src/agentmux_cli/client.rs", "&srv", 1,
         "own-exe: `agentmux` runs the server program of its own install for the `open`, `logout` and `sessions` client, with the channel's port and key file; the command drops every AGENTMUX_* variable of the shell it runs in before it spawns anything"),
        ("src/agentmux_cli/main.rs", "srv", 1,
         "own-exe: `agentmux run` becomes the server program of its own install (exec), with the channel's own folders in its environment; the shell's AGENTMUX_* variables were dropped first"),
        ("src/agentmux_cli/keyring_probe.rs", "srv", 1,
         "own-exe: `agentmux setup` on Linux runs `agentmux-srv probe-keychain` of its own install, once on a first run, to learn whether the keychain answers (it stores, reads back and deletes one test entry); no input, a few seconds' wait, output (one word) read then discarded; the shell's AGENTMUX_* variables were dropped first"),
        ("src/agentmux_cli/vault_key.rs", "&srv", 1,
         "own-exe: `agentmux vault-key` runs the server program of its own install to back up or restore the Vault key with the server's code identity and secret store (the passphrase comes from the person's terminal or an owner-only file, never an argument); the shell's AGENTMUX_* variables were dropped by the CLI context first, and the folders are passed explicitly"),
        ("src/agentmux_cli/channel.rs", "&srv", 1,
         "own-exe: `agentmux channel import` runs `agentmux-srv channel-import` of its own install to copy accounts, agents, memory or Vault entries from another channel into this one, once, when the person types it; the person's terminal answers its one question, the folders and the secret store are passed explicitly, and the channel name is the only variable added"),
        ("src/backend/lan/firewall_setup.rs", "helper", 1,
         "own-exe: Windows only, when the person clicks Set up in the AgentMux window: runs `agentmux.exe --configure-lan-firewall` of its own install (the folder above this program's), which asks Windows for administrator permission itself and adds two port rules; no input, its last stderr line is read and shown, no environment is added"),
        ("src/agentmuxw.rs", "agentmux", 1,
         "own-exe: `agentmuxw`, the Windows logon task's program, runs the `agentmux.exe` in its own folder with `run` and a channel name, and nothing else; no environment is added"),
        ("src/agentmux_cli/main.rs", "exe", 1,
         "own-exe: `agentmux start` runs `agentmux run` in the background from its own executable; the shell's AGENTMUX_* variables were dropped first"),
        ("src/agentmux_cli/service.rs", "program", 1,
         "mixed: `agentmux setup` and `start`/`stop` drive the person's own service manager (systemctl --user, launchctl) at their command, to install, start or stop the server's user service; no agent code runs through it, and nothing of the environment is added"),
        ("src/agentmux_cli/upgrade_apply.rs", "\"cmd\"", 1,
         "own-exe: Windows only: `agentmux upgrade-apply` makes the install's `current` junction (`mklink /J` through `cmd /C`) from folders it checked to be under the install's own base; no input, nothing of the environment is added"),
        ("src/agentmux_cli/upgrade_apply.rs", "\"taskkill\"", 1,
         "own-exe: Windows only: `agentmux upgrade-apply` ends the `run` it started itself and what that started (`taskkill /T /F` on its own process id), when the new version did not come up; no input, nothing of the environment is added"),
        ("src/agentmux_cli/upgrade_apply.rs", "\"launchctl\"", 1,
         "own-exe: macOS only: `agentmux upgrade-apply` removes the one-shot launchd job it was started in when it has finished; no input, nothing of the environment is added"),
        ("src/agentmux_cli/launchd_app.rs", "\"launchctl\"", 1,
         "own-exe: macOS only: `agentmux` drives the person's own launchd for its own service (print, bootout, bootstrap) when it installs, upgrades or names the AgentMux Headless app in the service's file; fixed arguments, no input, nothing of the environment is added"),
        ("src/agentmux_cli/launchd_app.rs", "\"ditto\"", 1,
         "own-exe: macOS only: copies the AgentMux Headless app, from the folder of the package that holds it to the install folder, with the system's `ditto` (keeps its signature); both paths are the install's own, no input, nothing of the environment is added"),
        ("src/agentmux_cli/launchd_app.rs", "lsregister", 1,
         "own-exe: macOS only: tells Launch Services the AgentMux Headless app is in the install folder (`lsregister -f <app>`), so the system finds it by its identifier; one path of the install's own, no input, output discarded"),
        ("src/agentmux_cli/upgrade_apply.rs", "program", 1,
         "own-exe: `agentmux upgrade-apply` starts the new version's `run` of its own install, detached; no agent code runs through it, and nothing of the environment is added"),
        ("src/backend/update/handover.rs", "&args[0]", 1,
         "sanitized: the server starts `agentmux upgrade-apply` of its own install (its own folder's program, the plan's path as the only argument) detached, so that it outlives the server's stop, sanitize_external_std_command"),
        ("src/backend/update/handover.rs", "exe", 1,
         "sanitized: the server starts `agentmux restart` of its own install (its own folder's program, its own channel and data root) detached, when the signed `/auth/restart` asks, so that it outlives the server's stop, sanitize_external_std_command, no input, output discarded"),
        ("src/backend/update/handover.rs", "program", 1,
         "sanitized: the person's own service manager (systemd-run, launchctl) starts that helper away from the server's job, with arguments the server builds itself, sanitize_external_std_command, no input, output discarded"),
        ("src/agentmux_cli/uninstall.rs", "\"cmd.exe\"", 1,
         "own-exe: `agentmux uninstall` on Windows starts a hidden `cmd` that waits a few seconds and removes the install folder this command ran from, after the command has ended (a running program's own file cannot be deleted); the path was checked to be the install folder and to hold no character `cmd` acts on, and no input or environment is passed on"),
        ("src/agentmux_cli/doctor.rs", "\"node\"", 1,
         "probe: `agentmux doctor` asks the installed Node.js its version (`node --version`) to compare it with the least the new-agent panel needs; no input, output parsed then discarded, no agent code runs through it"),
        ("src/agentmux_cli/doctor.rs", "\"systemd-analyze\"", 1,
         "probe: `agentmux doctor` asks whether this machine has a TPM2 (`systemd-analyze has-tpm2`), to say how well `systemd-creds` can seal the secrets; no input, output parsed then discarded, no agent code runs through it"),
        ("src/agentmux_cli/first_run.rs", "program", 1,
         "probe: `agentmux setup --check` asks each program a first run needs (git, node, npm, the container engine's command) for its version (`<program> --version`), to say what a fresh machine still lacks; no input, output parsed then discarded, no agent code runs through it"),
        ("src/agentmux_cli/process.rs", "\"ps\"", 1,
         "probe: names the program of one process id on macOS (`ps -o comm= -p <pid>`), to check it is the server before it is signalled; no input but the id, no environment passed on"),
        ("src/server/editor_handlers/save_whole.rs", "\"setfacl\"", 1,
         "test: Linux only; gives a scratch folder a default access list, to prove a save writes the file in place; fixed arguments, no agent code"),
        ("src/server/editor_handlers/save_whole.rs", "tool", 1,
         "test: Linux and macOS only; gives a scratch file an access list (setfacl or chmod), to prove a save keeps the same file; fixed arguments, no agent code"),
        ("src/server/files_root.rs", "\"cmd\"", 1,
         "test: Windows only; makes a junction in a temp folder with mklink /J to prove a link swapped in after a pane opened is refused"),
        ("src/server/agent_folder_open.rs", "\"cmd\"", 1,
         "test: Windows only; makes a junction in a temp folder with mklink /J to prove a link opened from a pane is followed to where it leads before it is placed"),
        ("src/server/agent_media_files.rs", "\"cmd\"", 1,
         "test: Windows only; makes a junction in a temp folder with mklink /J to prove a link swapped in after a message's file was found is not followed"),
        ("src/backend/blockcontroller/subprocess/container_spawn.rs", "&argv[0]", 1,
         "test: Unix only; runs the container turn launcher on the host to prove an exported function reaches the provider"),
        ("src/backend/skill_import.rs", "\"git\"", 1,
         "sanitized: a shallow clone of a skill repository to import, sanitize_external_command (third-party network program, needs no instance identity)"),
        ("src/backend/attachments/extract.rs", "exe", 1,
         "sanitized: our own binary re-run as `__extract` to parse one attachment in isolation; it needs no instance identity, so sanitize_external_std_command"),
        ("src/backend/file_icons/pool.rs", "exe", 1,
         "sanitized: our own binary re-run as `__file_icons` to ask the system for a file type's icon in isolation; it needs no instance identity, so sanitize_external_std_command"),
        ("src/backend/attachments/extract.rs", "harness", 1,
         "test: re-runs the test harness as a child that sleeps, to prove the extraction deadline kills it"),
        ("src/backend/spawn_env/endpoint.rs", "\"claude\"", 1,
         "test: builds a command only to read the environment it would get, to prove an emptied login variable is removed from it; never spawned"),
        ("src/backend/storage/private_meta_trial_tests.rs", "std::env::current_exe(", 1,
         "test: re-runs the test harness as a child that the test ends halfway through the Incognito scrub (ignored; run by hand)"),
        ("src/http_client_tests.rs", "std::env::current_exe(", 2,
         "test: re-runs the test harness as a child whose SSL_CERT_FILE names an empty, a valid or a replaced certificate bundle, or whose proxy variables name a loopback stand-in, because both are read from the environment when a client is built; the child makes requests to loopback servers only"),
        ("src/backend/storage/muxbus.rs", "std::env::current_exe(", 1,
         "test: re-runs the test harness as children that save and read one keychain sign-in at once (ignored; real keychain)"),
        ("src/backend/storage/filestore/tests_checkpoint.rs", "std::env::current_exe(", 1,
         "test: Unix only; re-runs the test harness as a child that tries the database's write lock, to prove reading the WAL index leaves a transaction's lock in place"),
        ("src/registry/shared_guard_follow.rs", "&target.srv", 1,
         "sanitized: a srv that has to give the shared folder up to an older Headless runs that install's own `agentmux-srv update --yes` (the program its own `server.json` names, with the port and key file as arguments), detached, sanitize_external_std_command, no input, output discarded"),
        ("src/backend/storage/filestore/tests_tail_slack.rs", "std::env::current_exe(", 1,
         "test: re-runs the test harness as a child that appends lines in a loop until the test kills it, to prove a transcript reads back whole after a kill mid-append"),
        ("src/backend/gpu/nvml.rs", "\"cc\"", 1,
         "test: Linux only; compiles a tiny fake NVIDIA library (a C file written to a temp folder, fixed arguments) so the NVML calls can be exercised without a GPU; skipped where there is no C compiler"),
        ("src/backend/tmux/login_shell_tests.rs", "&launch.program", 1,
         "test: Unix only (the tmux module is cfg(all(test, unix))); runs the probe's search with a stand-in login shell, to prove a login profile's directory is searched"),
        ("src/backend/tmux/login_shell_tests.rs", "\"bash\"", 1,
         "test: Unix only; asks bash, with a tmux alias defined, to search PATH for the executable rather than answer with the alias"),
        ("src/backend/git_program_settings.rs", "\"git\"", 2,
         "sanitized: reads the person's own system and global git configuration for their ssh command, signing programs and editors (`git config --show-scope --get-regexp`, outside any repository), and the version of git (`git --version`, once), sanitize_external_std_command; no input, output parsed then discarded"),
        ("src/backend/git_program_settings.rs", "\"wsl.exe\"", 1,
         "sanitized: reads a WSL distro's own system and global git configuration (`git config --show-scope --get-regexp`, run in the distro's /tmp, outside any repository), sanitize_external_std_command; no input, output parsed then discarded"),
        ("src/backend/git_program_settings_tests.rs", "tool", 1,
         "test: runs git on a pseudoterminal in a scratch repository whose own configuration names marker programs, to prove no pager it names runs; no agent code"),
        ("src/backend/git_program_settings_tests.rs", "program", 1,
         "test: runs git in a scratch repository whose own configuration names marker programs, with none of the person's configuration, to prove they do not run; loopback addresses only, no agent code"),
        ("src/backend/memory/dream_model_tests.rs", "program", 1,
         "test: runs stock programs (`cat` or `findstr` to echo its input; `sleep` or `ping` as a child that never reads it or never ends) to prove the model call gives its prompt and reads its output, and that its one deadline stops a stalled child and its process group; fixed arguments, no agent code"),
        ("src/backend/transcript/framer_tests.rs", "&exe", 1,
         "test: re-runs the test harness as writer, framer and reader children on one scratch store (ignored; the multi-process stress)"),
        ("src/backend/transcript/framer_tests.rs", "\"ping\"", 1,
         "test: a short-lived process whose environment the framer reads, to prove a srv on another home does not block; no agent code"),
        ("src/backend/transcript/framer_tests.rs", "\"sleep\"", 1,
         "test: a short-lived process whose environment the framer reads, to prove a srv on another home does not block; no agent code"),
        ("src/backend/blockcontroller/app_server.rs", "fake_server_binary(", 1,
         "test: runs the fixture server built above; lives and dies with the test"),
        ("src/backend/remote/ssh.rs", "ssh", 1,
         "probe: `ssh -V` for the client's version (forced askpass), output parsed then discarded"),
        ("src/backend/remote/host.rs", "&self.ssh_path", 1,
         "sanitized: a durable SSH pane's ssh (attach, end, helper install: one ssh_command), the same sanitize_process_command"),
        ("src/backend/tmux/run.rs", "&launch.program", 1,
         "sanitized: the reach layer runs one tmux command per call (tmux itself locally and in WSL, ssh for an SSH connection), sanitize_process_command, with an argument vector built from data and no shell string"),
        ("src/backend/blockcontroller/durable_tmux.rs", "ssh", 1,
         "sanitized: a tmux-backed pane's ssh on its own pty, sanitize_pty_command, the remote command quoted by ssh::launch"),
        ("src/backend/blockcontroller/durable_tmux_tests.rs", "\"sh\"", 1,
         "test: Unix only; a pty writer that fills the tmux client's channel, to prove `finish` returns while the reader is blocked in a channel send"),
        ("src/backend/blockcontroller/durable_tmux_tests.rs", "bin", 1,
         "test: Unix only; asks the tmux server it started about its sessions, through the real tmux binary"),
        ("src/backend/blockcontroller/durable_ssh_tests.rs", "&program", 1,
         "test: Unix only; starts a tmux server on AgentMux's own socket in a temp folder (through a `tmux:path` wrapper), to prove a recorded tmux session is kept while it is there"),
        ("src/backend/tmux/real_tests.rs", "&client", 1,
         "test: Unix only; runs the tmux client on a pty against a real tmux to prove the attach command and UTF-8"),
        ("src/backend/tmux/real_tests.rs", "\"sh\"", 1,
         "test: Unix only; stands in for the remote shell a real-tmux test runs its command through"),
        ("src/backend/blockcontroller/persistent/tests/eager_resume.rs", "\"taskkill\"", 1,
         "test: the eager-resume harness's Drop force-kills its stub CLI on Windows so a failed assertion cannot leave it running"),
        ("src/backend/blockcontroller/persistent/tests/eager_resume.rs", "\"kill\"", 1,
         "test: the same Drop teardown on Unix"),
        ("src/backend/blockcontroller/persistent/tests/send_input.rs", "\"echo\"", 1,
         "not a spawn: appears inside a comment explaining why `echo` cannot be spawned directly"),
        ("src/backend/blockcontroller/shell/spawn_command.rs", "\"/bin/sh\"", 1,
         "sanitized: Unix fallback shell, covered by the same single sanitize_pty_command"),
        ("src/backend/blockcontroller/shell/spawn_command.rs", "\"cmd.exe\"", 1,
         "sanitized: Windows fallback shell, covered by the same single sanitize_pty_command"),
        ("src/backend/blockcontroller/shell/lifecycle.rs", "\"shell-under-test\"", 1,
         "not a spawn: global_cmd_env_tests builds a CommandBuilder only to read back the cmd:env applied to it; never spawned"),
        ("src/backend/blockcontroller/shell/spawn_command.rs", "\"agentmux-test-shell\"", 1,
         "not a spawn: the credential-prompt tests build a CommandBuilder only to read back the values applied to it; never spawned"),
        ("src/backend/blockcontroller/shell/spawn_command.rs", "\"agentmux-test-ssh\"", 1,
         "not a spawn: the credential-prompt tests build a CommandBuilder only to read back the values applied to it; never spawned"),
        ("src/backend/blockcontroller/shell/spawn_command.rs", "&program", 1,
         "sanitized: pane PTY, one choke-point sanitize_pty_command covers all four builders here"),
        ("src/backend/blockcontroller/shell/spawn_command.rs", "&shell_path", 1,
         "sanitized: the configured login shell, covered by the same sanitize_pty_command"),
        ("src/backend/blockcontroller/shell/spawn_command.rs", "\"wsl.exe\"", 1,
         "sanitized: a WSL pane's wsl.exe, covered by the same sanitize_pty_command"),
        ("src/backend/shells.rs", "&c.path", 1,
         "probe: each installed shell's `--version` for Settings' default-shell list, output parsed then discarded"),
        ("src/backend/blockcontroller/shell/ssh_pane.rs", "ssh_path", 1,
         "sanitized: an SSH pane's system ssh, built here and sanitized by lifecycle.rs's sanitize_pty_command"),
        ("src/backend/blockcontroller/shell/container_pane.rs", "\"docker\"", 1,
         "sanitized: a container agent's drawer shell, `docker exec` on a PTY, sanitize_pty_command here, then only the shell's own identity env and DOCKER_HOST added"),
        ("src/backend/blockcontroller/shell/tests.rs", "\"sleep\"", 1,
         "test: disposable `sleep 30` made its own process-group leader, to prove a group-kill reaches an isolated group"),
        ("src/backend/blockcontroller/shell/tests.rs", "\"/bin/sh\"", 3,
         "test: Unix only; a shell or pane command in its own process group, to prove stopping the pane ends it; fixed scripts, no agent code"),
        ("src/backend/shellintegration.rs", "\"zsh\"", 1,
         "test: Unix only; runs the zsh integration script in a scratch home to prove the history file it leaves; no agent code"),
        ("src/backend/shellintegration.rs", "zsh", 1,
         "test: Unix only; starts an interactive zsh as a pane does, in a scratch home with a cleared environment; no agent code"),
        ("src/bootstrap/watchers.rs", "\"sleep\"", 2,
         "test: disposable `sleep 60` the launcher-watcher tests wait on (a pidfd on Linux, a kqueue on macOS), to prove a signal doesn't end the wait"),
        ("src/backend/claude_layout.rs", "\"git\"", 1,
         "test: builds a throwaway repository with a linked worktree in a temp dir, to check the CLI's memory-folder rule"),
        ("src/backend/gh_guard.rs", "\"git\"", 1,
         "test: runs `git credential fill` in a temp folder with no helper, to prove an agent's environment ends at once and never runs the askpass it carried"),
        ("src/backend/container/mounts/credential_mode.rs", "\"sh\"", 1,
         "test: Unix only; runs the container's credential-tightening script against a temp dir, to prove what it changes and what it leaves"),
        ("src/backend/container/cli.rs", "\"sh\"", 2,
         "test: Unix only; runs the container CLI install and check scripts against a stub npm in a temp dir, to prove they are idempotent and write no marker on failure"),
        ("src/backend/container/cli_release_tests.rs", "\"sh\"", 3,
         "test: Unix only; runs the container download and uv install scripts against a fake curl in a temp dir, to prove the hash check, the size cap and the marker-last order"),
        ("src/backend/container/cli_release_tests.rs", "\"tar\"", 2,
         "test: Unix only; builds throwaway tarballs in a temp dir (one with a `..` member) as the download script tests' fixtures"),
        ("src/backend/container/acp_channel_tests.rs", "\"sh\"", 1,
         "test: Linux only; runs the ACP stop script against real processes, to prove it signals only the session it was started for"),
        ("src/backend/container/acp_channel_tests.rs", "\"setsid\"", 1,
         "test: Linux only; starts a throwaway session the way the container channel does, as the stop script test's fixture"),
        ("src/backend/container/shared_cli_tests.rs", "\"sh\"", 1,
         "test: Linux only; runs the shared-CLI install script against a stand-in uv in a temp dir, to prove what a complete and a failed install leave"),
        ("src/backend/container_task_probe.rs", "\"sh\"", 1,
         "test: Linux only; runs the probe's script against this test's own pid and a pid no process has, to prove what it prints"),
        ("src/backend/lsp/supervisor.rs", "&resolved", 1,
         "sanitized: language server, sanitize_process_command"),
        ("src/backend/lsp/supervisor.rs", "\"ping\"", 1,
         "test: Windows only; a disposable `ping -n 120 127.0.0.1` stands for a running language server, to prove the last client to stop ends the process"),
        ("src/backend/lsp/supervisor.rs", "\"sleep\"", 1,
         "test: Unix only; a disposable `sleep 120` stands for a running language server, to prove the last client to stop ends the process"),
        ("src/backend/process_tracker/windows.rs", "\"cmd\"", 3,
         "test: a short-lived child placed in a Job Object, to check the below-normal priority limit applies to it, that the memory limit is reported once a process has used it, and that listing the job reads its parent, path and memory"),
        ("src/backend/container/keychain_credentials.rs", "\"/usr/bin/security\"", 1,
         "sanitized: macOS only; the Keychain read and write of a container agent's login, sanitize_external_std_command (the tool needs no instance identity)"),
        ("src/backend/container/keychain_credentials/tests.rs", "\"/usr/bin/security\"", 5,
         "test: macOS only; the ignored live tests add and delete their own throwaway entries in the real login keychain"),
        ("src/identity/secret_store.rs", "\"/usr/bin/security\"", 1,
         "test: adds a keychain entry that trusts no app, for the macOS needs-consent test (ignored; real keychain)"),
        ("src/server/keychain_probe.rs", "\"/usr/bin/security\"", 1,
         "sanitized: macOS only; asks which keychain is the user's default before a Claude sign-in (`security default-keychain -d user`), sanitize_external_command (it keeps HOME, which is what it checks), output parsed then discarded"),
        ("src/server/app_api/blockstats.rs", "\"ping\"", 1,
         "test: a disposable child (Windows) registered as a pane's shell, so the stats tooltip test has a Tower task to read"),
        ("src/server/app_api/blockstats.rs", "\"sleep\"", 1,
         "test: the same disposable child on Unix"),
        ("src/backend/process_tracker/registry.rs", "\"cmd\"", 5,
         "test: disposable children for the job-object tracker (assign, adopt, CPU accounting)"),
        ("src/backend/process_tracker/registry.rs", "\"sh\"", 3,
         "test: disposable child for the job-object tracker; two more read their own nice level (the agent-priority tests)"),
        ("src/backend/process_tracker/registry.rs", "&argv[0]", 1,
         "test: runs the nice-wrapped PTY argv and reads its nice level"),
        ("src/backend/process_tracker/registry.rs", "\"ping\"", 1,
         "test: a disposable child (Windows) put in an agent's or a terminal's tree, for the which-agent's-tree test"),
        ("src/backend/process_tracker/registry.rs", "\"sleep\"", 1,
         "test: the same disposable child on Unix"),
        ("src/server/peer_process.rs", "\"lsof\"", 1,
         "sanitized: macOS only; asks which process holds the other end of a loopback connection (`lsof -i`), sanitize_external_std_command, no input, output parsed then discarded"),
        ("src/backend/process_tracker/scan.rs", "\"sh\"", 1,
         "test: disposable children the scan tracker tests find and kill"),
        ("src/backend/process_tracker/cgroup_linux.rs", "\"sleep\"", 2,
         "test: the argv the PTY-wrap test wraps, and a child the listing test describes; never spawned as built"),
        ("src/backend/process_tracker/roots_file.rs", "\"sleep\"", 1,
         "test: a stand-in agent CLI the roots-file prune test records and kills"),
        ("src/backend/process_tracker/cgroup_linux.rs", "&argv[0]", 1,
         "test: runs the wrapped argv the cgroup tests track and kill"),
        ("src/backend/process_tracker/cgroup_linux.rs", "\"sh\"", 2,
         "test: disposable children the cgroup tests track and kill"),
        ("src/sagas/close_pane.rs", "\"cmd\"", 2,
         "test: stand-in background dev servers (Stop ends one; a failed Stop keeps one)"),
        ("src/sagas/close_pane.rs", "\"sh\"", 2,
         "test: stand-in background dev servers (Stop ends one; a failed Stop keeps one)"),
        ("src/server/agent_resources.rs", "\"cmd\"", 2,
         "test: children for the survivor check and the forced tree kill"),
        ("src/server/agent_resources.rs", "\"sh\"", 2,
         "test: children for the survivor check and the forced tree kill"),
        ("src/backend/remote/helper_install.rs", "\"sh\"", 2,
         "test: runs the install scripts in a real sh against a temp home"),
        ("src/backend/fs_ops/host_jobs/tests.rs", "\"mkfifo\"", 1,
         "test: makes a FIFO for the host transfer tests (Linux only)"),
        ("src/backend/tower/remote.rs", "\"wsl.exe\"", 1,
         "sanitized: Tower's helper inside a WSL distribution, sanitize_external_command"),
        ("src/backend/remote/wsl.rs", "\"wsl.exe\"", 1,
         "probe: `wsl.exe --list --quiet`, output parsed then discarded"),
        ("src/backend/remote/address.rs", "\"wsl.exe\"", 1,
         "sanitized: a WSL pane's address (`cat /proc/net/...`), sanitize_external_command"),
        ("src/backend/remote/address.rs", "binary", 1,
         "sanitized: an SSH pane's host (`ssh -G`), sanitize_external_command"),
        ("src/backend/shell_node.rs", "\"cmd\"", 1,
         "sanitized: persistent shell node, choke-point sanitize_process_command"),
        ("src/backend/shell_node.rs", "\"sh\"", 1,
         "sanitized: Unix branch of the same node, one sanitize_process_command covers both"),
        ("src/backend/shell_node.rs", "program", 1,
         "sanitized: an agent Shell run elsewhere (wsl.exe for WSL, ssh for SSH), the same sanitize_process_command"),
        ("src/backend/update/download.rs", "dir.join(\"bin\"", 1,
         "sanitized: a downloaded Headless package's own `agentmux version --json`, run once in its staging folder to check it starts and names the version it should, sanitize_external_command, no input, output parsed then discarded"),
        ("src/backend/update/download.rs", "tar_exe(", 2,
         "sanitized: the system tar unpacks a downloaded Linux release, sanitize_external_command (a Windows release is decoded in srv, update::unpack); the other is the Linux test that builds its tarball"),
        ("src/crash_monitor.rs", "&exe", 1,
         "own-exe: re-spawns OUR OWN binary as the crash monitor; it must stay this instance, so inheritance is the requirement here, not the defect"),
        ("src/crash_monitor.rs", "std::env::current_exe(", 1,
         "test: re-runs the test harness as a child that hardens itself, to prove its crash dump is still written"),
        ("src/backend/cli_install.rs", "\"cmd\"", 1,
         "sanitized: shell wrapper for npm install, sanitize_external_std_command"),
        ("src/backend/cli_install.rs", "\"npm\"", 1,
         "sanitized: npm runs arbitrary postinstall scripts, sanitize_external_std_command"),
        ("src/backend/cli_uv.rs", "self.uv", 1,
         "sanitized: the pinned uv downloads and installs Python and wheels, sanitize_external_command"),
        ("src/backend/cli_prune.rs", "\"ps\"", 1,
         "sanitized: lists running command lines to see which installed CLI is in use, sanitize_external_std_command"),
        ("src/backend/fs_ops/git.rs", "\"git\"", 6,
         "mixed: git_command (Files pane git markers, agents' work facts) is sanitize_external_command'd, and set to fetch nothing and allow no transport; five are this file's own #[cfg(test)] module"),
        ("src/backend/work_facts/git.rs", "\"git\"", 1,
         "test: builds a throwaway repository in a temp dir to check the work-facts probe; production git goes through fs_ops::git's run_git"),
        ("src/backend/fs_ops/platform.rs", "\"explorer.exe\"", 2,
         "sanitized: Files pane open/reveal (file manager, default app), sanitize_external_std_command in platform::spawn_detached"),
        ("src/backend/fs_ops/platform.rs", "\"open\"", 2,
         "sanitized: Files pane open/reveal (file manager, default app), sanitize_external_std_command in platform::spawn_detached"),
        ("src/backend/fs_ops/platform.rs", "\"xdg-open\"", 3,
         "sanitized: Files pane open/reveal (file manager, default app), sanitize_external_std_command in platform::spawn_detached"),
        ("src/backend/fs_ops/platform.rs", "\"dbus-send\"", 1,
         "sanitized: Linux reveal asks the file manager over D-Bus to select the file, sanitize_external_std_command in platform::succeeds_within"),
        ("src/backend/fs_ops/platform.rs", "\"agentmux-no-such-program-for-this-test\"", 1,
         "test: a program that does not exist, to prove a missing program is not a success"),
        ("src/backend/fs_ops/platform.rs", "\"false\"", 1,
         "test: exits non-zero, to prove a failing program is not a success"),
        ("src/backend/fs_ops/platform.rs", "\"sleep\"", 1,
         "test: runs past the limit, to prove it is stopped and is not a success"),
        ("src/backend/fs_ops/platform.rs", "\"true\"", 1,
         "test: exits zero, to prove a succeeding program is a success"),
        ("src/backend/fs_watch/pool.rs", "\"wsl.exe\"", 2,
         "test: an ignored test writes and removes a file inside a WSL distro"),
        ("src/server/streamed_browser/chromium.rs", "&binary", 1,
         "allowlisted: the streamed Browser pane's Chromium (unix only): it opens pages from the web, so its environment is cleared and only a short named list (chromium.rs ENV_KEEP) is passed, never srv's own"),
        ("src/server/streamed_browser/screen/session.rs", "program", 1,
         "allowlisted: the screen-mode Browser pane's Xvfb, window manager and Chrome (unix only): the environment is cleared and only the same short named list as the streamed pane (chromium.rs ENV_KEEP) plus DISPLAY is passed, never srv's own"),
        ("src/server/editor_handlers/file_io.rs", "\"explorer.exe\"", 1,
         "sanitized: file manager, strict policy (I7 fix, this PR)"),
        ("src/server/editor_handlers/file_io.rs", "\"open\"", 1,
         "sanitized: file manager, strict policy (I7 fix, this PR)"),
        ("src/server/identity_auth_spawn_steps.rs", "&spawn_program", 1,
         "sanitized: provider OAuth CLI under a PTY (the resolved npm shim), strict policy"),
        ("src/server/identity_auth_container_tests.rs", "\"sh\"", 2,
         "test: unix only; runs the container sign-in's input wrapper and its seed script against stand-ins in a temp dir, to prove what each leaves"),
        ("src/server/tests/tmux_stand.rs", "\"tmux\"", 1,
         "test: tmux servers of the tests' own on sockets in a temp dir, ended with the test"),
        ("src/server/tests/tmux_stand.rs", "\"script\"", 1,
         "test: attaches to one of them on a terminal, killed at the end"),
        ("src/server/tests/confirm_peer_tests.rs", "\"sleep\"", 1,
         "test: a stand-in for a person's or an agent's process, killed at the end"),
        ("src/server/tests/confirm_peer_tests.rs", "\"sh\"", 1,
         "test: a stand-in whose parent has exited, killed at the end"),
        ("src/server/tests/confirm_peer_tests.rs", "\"setsid\"", 1,
         "test: runs a command on a terminal in its own session"),
        ("src/server/install_task.rs", "if cfg!(windows", 1,
         "sanitized: installer shell, sanitize_external_command"),
        ("src/server/shell_handlers.rs", "&shell", 1,
         "sanitized: /api/v1/shell/create runner (resolved POSIX shell), sanitize_process_command"),
        ("src/server/system_install_handlers.rs", "\"apt-cache\"", 1,
         "probe: package-manager availability query, no install"),
        ("src/server/system_install_handlers.rs", "\"brew\"", 1,
         "probe: package-manager availability query, no install"),
        ("src/server/system_install_handlers.rs", "\"winget\"", 1,
         "probe: package-manager availability query, no install"),
        ("src/server/system_install_handlers.rs", "&step.program", 1,
         "sanitized: package-manager install step, sanitize_external_command"),
        ("src/server/system_install_handlers.rs", "program", 1,
         "not a spawn: appears inside this module's header comment describing the argv rule"),
        ("src/server/voice.rs", "&cli", 1,
         "sanitized: voice CLI, sanitize_process_command"),
        ("src/test_support.rs", "\"rustc\"", 1,
         "test: builds the fixture App Server binary once per source hash, shared by the app_server tests"),
        ("src/util.rs", "\"cmd\"", 3,
         "mixed: one is open_browser's sanitized Windows branch; two are in this file's own #[cfg(test)] module"),
        ("src/util.rs", "\"open\"", 1,
         "sanitized: browser launch, strict policy (I7 fix, this PR)"),
    ];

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
            let rel = file.strip_prefix(root).unwrap_or(file).to_string_lossy().replace('\\', "/");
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
        let expected: BTreeMap<(String, String), usize> = SPAWN_INVENTORY
            .iter()
            .map(|(f, p, c, _)| ((f.to_string(), p.to_string()), *c))
            .collect();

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
             it to SPAWN_INVENTORY with a classification. If you removed one, drop its row. \n\
             The inventory is pinned deliberately — a new spawn must not be able to hide \n\
             beside an already-sanitized one (#3365 P1). Background: \n\
             docs/retro/retro-env-inheritance-instance-isolation-breach-2026-09-17.md",
            problems.join("\n  ")
        );
    }

    #[test]
    fn every_inventory_row_is_classified_and_justified() {
        let packages = crate::test_support::server_package_dirs();
        for (file, program, _, reason) in SPAWN_INVENTORY {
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
                let src = packages
                    .iter()
                    .find_map(|root| std::fs::read_to_string(root.join(file)).ok())
                    .expect("read inventory file");
                assert!(
                    SANITIZERS_FOR_AUDIT.iter().any(|s| src.contains(s)),
                    "{file} -> {program} is classified `sanitized:` but the file calls no sanitizer"
                );
            }
            // A row claiming an allow-list must be in a file that clears the environment first.
            if reason.starts_with("allowlisted:") {
                let src = packages
                    .iter()
                    .find_map(|root| std::fs::read_to_string(root.join(file)).ok())
                    .expect("read inventory file");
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
