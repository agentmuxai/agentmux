// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Headless mode: srv started directly — a container entrypoint, a server, CI —
//! with no launcher or desktop host. docs/specs/SPEC_SRV_HEADLESS_MODE_2026_09_26.md.
//!
//! Normally the launcher prepares srv's world before spawning it: the data-path
//! env (`DataPaths::to_env_vars`), a per-launch auth key, and a stdin pipe and
//! parent process whose end means "shut down". Headless srv does that itself:
//!
//! - resolves and exports the data-path env when it isn't already set;
//! - takes srv's data-dir lock early (the same lock every srv takes), so no two
//!   servers — headless or launcher-started — share a set of databases;
//! - takes its auth key from `AGENTMUX_AUTH_KEY`, `--auth-key-file`, or
//!   generates one and writes it to `<data dir>/srv-auth-key` (0600) — the key
//!   is never printed, only the file's path;
//! - keeps secrets in owner-only files under the shared dir instead of the OS
//!   keychain, which a container usually doesn't have (`--secret-store
//!   keychain` to use the keychain anyway);
//! - joins the LAN and the cloud relay as the desktop app does, on the same settings and the same checks:
//!   `network:lan_discovery` (off until the person turns it on) adds the LAN listeners and the mDNS advertisement,
//!   and the relay connects once the channel has its own sign-in;
//! - is not tied to stdin or a parent process (`main` skips those watchers);
//!   SIGINT/SIGTERM still shut it down.
//!
//! Its startup listeners are loopback (`--web-port` / `--ws-port` fix the ports), and the web UI is
//! served there only. Another AgentMux reaches it over the LAN or the relay the way it reaches a desktop
//! one: through the LAN listeners the supervisor adds on those ports when `network:lan_discovery` is on,
//! behind the LAN key and the pins. A browser on another machine is a reverse proxy's job, not srv's. For a
//! client behind such a proxy, `--frontend-dir` serves the built frontend and
//! `--allowed-origin` names the proxy's origin for CORS and the /ws check.
//!
//! The key opens the HTTP routes, not the app's own socket (`/ws`) or service route: a headless srv with no registered host
//! (`--external-host-key-file`) and no sign-in of its own (`--frontend-dir`) admits no connection there, whatever key is
//! sent (`server::channel_policy`).

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use agentmux_common::server_kind::{self, ServerKind};

use crate::config::{CliArgs, SecretStoreKind};


/// `--web-port` / `--ws-port`, held in-process (never in the env, so a
/// launcher-spawned srv or an agent can't inherit them — ReAgent P1 on #3893).
static PORTS: OnceLock<(Option<u16>, Option<u16>)> = OnceLock::new();

/// `--frontend-dir` / `--allowed-origin`, held in-process like the ports.
static WEB: OnceLock<WebOptions> = OnceLock::new();

/// The directory srv keeps its databases in (`--wavedata`, else the resolved data dir), set once headless started.
static DATA_DIR: OnceLock<PathBuf> = OnceLock::new();
/// What the file of kept browser sessions is bound to: nothing for a key srv generated (new at every start), the key itself for one
/// the person provided.
static SESSION_BINDING: OnceLock<crate::server::local_session_file::KeyBinding> = OnceLock::new();

/// The file the key was read from or written to, when it came from a file (not the environment).
static KEY_FILE: OnceLock<PathBuf> = OnceLock::new();

#[derive(Debug, Default)]
struct WebOptions {
    frontend_dir: Option<PathBuf>,
    /// `--public-origin`, normalized: `http://127.0.0.1:<port>`.
    public_origin: Option<String>,
    /// Normalized by [`normalize_origin`].
    allowed_origins: Vec<String>,
}

/// Which startup listener a bind address is for.
#[derive(Clone, Copy)]
pub enum Listener {
    Web,
    Ws,
}

/// The data directory this headless srv uses (the one its databases and key file are in), when headless.
pub fn data_dir() -> Option<&'static Path> {
    DATA_DIR.get().map(PathBuf::as_path)
}

/// File name of the generated auth key, beside the databases.
pub const AUTH_KEY_FILE_NAME: &str = "srv-auth-key";

/// The server kind this process was launched as, from its arguments and its environment: `Headless` for `--headless` or
/// `AGENTMUX_HEADLESS=1`, `Web` for the `web` server kind, otherwise `Desktop`. Never a server for a subcommand such as `migrate`:
/// it needs none of the headless setup, and its lock would refuse a `migrate --verify` run beside a running headless server (#3893).
/// `Err` is a request that contradicts itself (`agentmux_common::server_kind::from_launch`), which `main` reports.
pub fn launch_kind() -> Result<ServerKind, String> {
    let args: Vec<OsString> = std::env::args_os().collect();
    launch_kind_from(&args, std::env::var("AGENTMUX_HEADLESS").ok().as_deref(), std::env::var(server_kind::ENV).ok().as_deref())
}

fn launch_kind_from(args: &[OsString], env_headless: Option<&str>, env_kind: Option<&str>) -> Result<ServerKind, String> {
    // Parse with the same CliArgs `load_config` uses. A subcommand, or
    // --help/--version (which clap reports as an Err), is not the server, so
    // no setup and no lock (Codex P2 on #3893). Any other argv clap rejects is
    // left for `load_config` to report.
    use clap::error::ErrorKind;
    let not_the_server = match <CliArgs as clap::Parser>::try_parse_from(args) {
        Ok(a) => a.command.is_some(),
        Err(e) => matches!(
            e.kind(),
            ErrorKind::DisplayHelp | ErrorKind::DisplayVersion | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
        ),
    };
    if not_the_server {
        return Ok(ServerKind::Desktop);
    }
    let words: Vec<String> = args.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    server_kind::from_launch(&words, env_headless, env_kind)
}

#[cfg(test)]
fn requested_from(args: &[OsString], env: Option<&str>) -> bool {
    launch_kind_from(args, env, None).is_ok_and(|kind| kind.is_hostless())
}

/// Prepare the environment the launcher would normally provide. Runs before
/// logging is initialized, so problems are returned for `main` to print.
/// Returns the path the auth key was written to, when it generated one.
pub fn prepare_env() -> Result<Option<PathBuf>, String> {
    // The same parser `load_config` uses, over `args_os`, so path flags that
    // aren't valid UTF-8 arrive intact (Codex P2 on #3893).
    let cli = <CliArgs as clap::Parser>::try_parse_from(std::env::args_os()).map_err(|e| e.to_string())?;
    // Checked before anything is written, so a typo leaves no lock or key behind.
    let origins = per_run_origin(&cli.allowed_origins, std::env::var(ALLOWED_ORIGIN_ENV).ok().as_deref())?;
    let web = web_options(cli.frontend_dir.clone(), &origins, cli.public_origin.as_deref())?;
    // The external host, if there is one, is registered here: once, before srv serves a connection or starts an agent.
    if let Some(file) = &cli.external_host_key_file {
        crate::server::external_host::register_from_file(file)?;
    }
    // A key srv did not generate is held to a floor when a browser can sign in: checked before anything is written.
    let serves_ui = web.frontend_dir.is_some();
    check_env_key(env_key().as_deref(), serves_ui)?;

    let paths = match agentmux_common::DataPaths::from_env() {
        Some(p) => p,
        None => {
            let mode = agentmux_common::RuntimeMode::from_env().unwrap_or(agentmux_common::RuntimeMode::Installed);
            let p = agentmux_common::DataPaths::resolve(env!("CARGO_PKG_VERSION"), &mode)?;
            p.ensure_dirs()?;
            for (k, v) in p.to_env_vars() {
                std::env::set_var(k, v);
            }
            p
        }
    };
    // Every path is now explicit in the env, as the launcher leaves it. Drop the
    // root override so srv resolves its stores the launcher's way — from the
    // exported data dir — rather than at the override root, which would put
    // every version's databases in one place (Codex P1 on #3893).
    // Presence reads the variable too, to keep an isolated home off the account's list of computers: tell it first.
    crate::muxbus::wan_presence::policy::note_isolated_home(std::env::var_os("AGENTMUX_HOME_OVERRIDE").as_deref());
    // The upgrade plan names it too: kept before it is taken out.
    crate::backend::update::handover::note_home(std::env::var_os("AGENTMUX_HOME_OVERRIDE").as_deref());
    std::env::remove_var("AGENTMUX_HOME_OVERRIDE");

    // Lock the directory the databases actually live in — `--wavedata` when
    // given (Config makes it the data home), else the resolved data dir — with
    // the same lock every srv takes (`base::acquire_data_dir_lock`), and before
    // writing anything there, so a second server can't clobber the first's key
    // file (Codex P1/P2 on #3893).
    let data_dir = effective_data_dir(cli.wavedata.as_deref(), &paths.data_dir);
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("cannot create {}: {e}", data_dir.display()))?;
    let _ = DATA_DIR.set(data_dir.clone());
    match crate::backend::base::acquire_data_dir_lock(&data_dir) {
        Ok(()) => {}
        Err(e @ crate::backend::base::DataDirLockError::Held { .. }) => {
            // Another server (a desktop app, another launch) already uses this data folder. Exit with the
            // same code the non-headless path uses, so the launcher shows its plain dialog and the CLI
            // maps it to a line and exit 0 (a service must not restart-loop on a refusal that clears only
            // when the other server closes). This is the headless path's only chance to say it: the lock
            // is taken here, before bootstrap's own take (task #49109).
            eprintln!("agentmux-srv: {e}");
            std::process::exit(agentmux_common::srv_stderr::DATA_DIR_HELD_EXIT);
        }
        Err(e) => return Err(e.to_string()),
    }

    // Secrets: one store per machine, like the keychain, so under the shared
    // dir rather than any one version's data dir.
    if cli.secret_store.unwrap_or(SecretStoreKind::File) == SecretStoreKind::File {
        crate::identity::secret_store::use_file_store(paths.state_dir.join("secrets"))?;
        // Where `systemd-creds` or Windows DPAPI works, each entry is sealed with it. Logging is not up yet: the start-up log says which.
        crate::identity::secret_sealing::enable();
        // Whatever an older build left plain is sealed now: by the way found usable, else by the Vault key once it is read.
        crate::identity::secret_store::seal_plain_entries_at_startup();
    }

    let mut generated = None;
    let mut binding = crate::server::local_session_file::KeyBinding::Generated;
    if agentmux_common::secret_env::is_set("AGENTMUX_AUTH_KEY") {
        if let Some(key) = env_key() {
            binding = crate::server::local_session_file::KeyBinding::Provided(key.into_bytes());
        }
    } else {
        let key_file = cli.auth_key_file.clone().or_else(|| std::env::var_os("AGENTMUX_AUTH_KEY_FILE").map(PathBuf::from));
        let key = match key_file {
            Some(file) => {
                let key = read_provided_key_file(&file, serves_ui)?;
                let _ = KEY_FILE.set(file);
                binding = crate::server::local_session_file::KeyBinding::Provided(key.clone().into_bytes());
                key
            }
            None => {
                let (key, path) = write_generated_key(&data_dir)?;
                let _ = KEY_FILE.set(path.clone());
                generated = Some(path);
                key
            }
        };
        std::env::set_var("AGENTMUX_AUTH_KEY", key);
    }

    let _ = SESSION_BINDING.set(binding);
    let _ = PORTS.set((cli.web_port, cli.ws_port));
    let _ = WEB.set(web);

    Ok(generated)
}

/// The directory srv will open its databases in: `--wavedata` if given (the
/// same precedence `Config::from_env_and_args` applies), else `resolved`.
fn effective_data_dir(wavedata: Option<&Path>, resolved: &Path) -> PathBuf {
    wavedata
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(resolved)
        .to_path_buf()
}

/// The environment variable a launcher that starts srv per run gives its one allowed origin in (a hosted
/// workspace is served at a host of its own), as `--allowed-origin` would.
pub const ALLOWED_ORIGIN_ENV: &str = "AGENTMUX_ALLOWED_ORIGIN";

/// The origins to allow once `AGENTMUX_ALLOWED_ORIGIN` is taken into account. Unset or empty: `--allowed-origin`
/// as given. Set: exactly that one origin, and nothing else (so a request from any other origin, including one
/// an earlier launch allowed, is refused). It must be one `https` origin (a host, an optional port, no path,
/// no wildcard, no list), and a `--allowed-origin` given too must name the same origin: srv refuses to start
/// on a launch whose two forms disagree, rather than pick one.
fn per_run_origin(cli: &[String], env: Option<&str>) -> Result<Vec<String>, String> {
    let Some(raw) = env.map(str::trim).filter(|v| !v.is_empty()) else {
        return Ok(cli.to_vec());
    };
    let name = ALLOWED_ORIGIN_ENV;
    if raw.contains(['*', ',', ' ']) {
        return Err(format!("{name} {raw:?}: one origin, with no wildcard or list"));
    }
    let origin = normalize_origin(raw).map_err(|e| format!("{name} {raw:?}: {e}"))?;
    if !origin.starts_with("https://") {
        return Err(format!("{name} {raw:?}: must be an https origin"));
    }
    for given in cli {
        if normalize_origin(given).map_err(|e| format!("--allowed-origin {given:?}: {e}"))? != origin {
            return Err(format!("--allowed-origin {given:?} and {name} {raw:?} name different origins"));
        }
    }
    Ok(vec![origin])
}

fn web_options(frontend_dir: Option<PathBuf>, origins: &[String], public_origin: Option<&str>) -> Result<WebOptions, String> {
    if let Some(dir) = &frontend_dir {
        if !dir.join("index.html").is_file() {
            return Err(format!("--frontend-dir {}: no index.html there", dir.display()));
        }
    }
    let allowed_origins = origins
        .iter()
        .map(|o| normalize_origin(o).map_err(|e| format!("--allowed-origin {o:?}: {e}")))
        .collect::<Result<_, _>>()?;
    let public_origin = public_origin
        .map(|o| {
            if frontend_dir.is_none() {
                return Err("--public-origin needs --frontend-dir".to_string());
            }
            normalize_public_origin(o).map_err(|e| format!("--public-origin {o:?}: {e}"))
        })
        .transpose()?;
    Ok(WebOptions { frontend_dir, public_origin, allowed_origins })
}

/// The one origin a loopback sign-in accepts besides srv's own: `http://127.0.0.1:<port>`, the
/// other end of a tunnel. Never a real host name, `localhost`, another address or `https`: a
/// browser on a non-loopback origin needs a design of its own (SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI §3).
pub(crate) fn normalize_public_origin(origin: &str) -> Result<String, String> {
    let normalized = normalize_origin(origin)?;
    let url = url::Url::parse(&normalized).map_err(|e| e.to_string())?;
    let loopback = url.scheme() == "http" && url.host_str() == Some("127.0.0.1") && url.port().is_some();
    if loopback { Ok(normalized) } else { Err("must be http://127.0.0.1:<port>".into()) }
}

/// The key file this process generated or was given for its own UI (`None` when the key came only
/// from the environment): the Headless tray helper is passed this path to prove its local channel.
pub(crate) fn key_file() -> Option<PathBuf> {
    KEY_FILE.get().cloned()
}

/// Does this headless srv serve its own UI, so a browser signs in to it? (`--frontend-dir`.)
pub fn local_sign_in() -> bool {
    agentmux_common::server_kind::server_kind().is_hostless() && frontend_dir().is_some()
}

/// `--public-origin`, when given.
pub fn public_origin() -> Option<&'static str> {
    WEB.get().and_then(|w| w.public_origin.as_deref())
}

/// The directory `--frontend-dir` named, when headless and given.
pub fn frontend_dir() -> Option<&'static Path> {
    WEB.get().and_then(|w| w.frontend_dir.as_deref())
}

/// Is `origin` one `--allowed-origin` named? Always false for a srv that
/// isn't headless.
pub fn is_extra_allowed_origin(origin: &str) -> bool {
    WEB.get().is_some_and(|w| origin_in(origin, &w.allowed_origins))
}

fn origin_in(origin: &str, allowed: &[String]) -> bool {
    normalize_origin(origin).is_ok_and(|o| allowed.contains(&o))
}

/// An origin as browsers send it, via the WHATWG URL parser browsers use:
/// http or https, a host, an optional port — no path, user, query or
/// fragment. Serialized the way `Origin` is: lowercase, IDNA hosts in
/// punycode, canonical IPv4/IPv6, and no default port, so every spelling of
/// one origin compares equal (Codex P2s on #3900). A trailing `/` is fine.
fn normalize_origin(origin: &str) -> Result<String, String> {
    const SHAPE: &str = "expected scheme://host[:port], with no path, user or query";
    let url = url::Url::parse(origin.trim()).map_err(|e| format!("{SHAPE} ({e})"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("scheme must be http or https".into());
    }
    let only_origin = url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.path() == "/"
        && url.query().is_none()
        && url.fragment().is_none();
    // `Url` drops an empty `?` / `#`; refuse them too.
    if !only_origin || origin.contains(['?', '#', '@']) {
        return Err(SHAPE.into());
    }
    agentmux_common::url_guard::origin_string(&url).ok_or_else(|| SHAPE.to_string())
}

/// Where this user's headless srv keeps its generated key: `<data dir>/srv-auth-key`, with the
/// data dir resolved the way `prepare_env` does.
pub fn key_file_path(wavedata: Option<&Path>) -> Result<PathBuf, String> {
    if let Some(file) = std::env::var_os("AGENTMUX_AUTH_KEY_FILE").filter(|f| !f.is_empty()) {
        return Ok(PathBuf::from(file));
    }
    let paths = match agentmux_common::DataPaths::from_env() {
        Some(p) => p,
        None => {
            let mode = agentmux_common::RuntimeMode::from_env().unwrap_or(agentmux_common::RuntimeMode::Installed);
            agentmux_common::DataPaths::resolve(env!("CARGO_PKG_VERSION"), &mode)?
        }
    };
    Ok(effective_data_dir(wavedata, &paths.data_dir).join(AUTH_KEY_FILE_NAME))
}

/// The file that holds a headless srv's web port, beside its key file: `<key file>.port`. One name per
/// key file, so the port is read for the server that key belongs to.
pub(crate) fn port_file_path(key_file: &Path) -> PathBuf {
    let mut name = key_file.file_name().unwrap_or_default().to_os_string();
    name.push(".port");
    key_file.with_file_name(name)
}

/// Write the web port beside the key file (owner-only), so `agentmux-srv open` finds this server
/// without being told the port. Only a headless srv that serves its own UI and whose key came from a
/// file. The file is replaced at every start and removed at a clean exit; after a crash it can name a
/// port nobody listens on, or one another program now holds, which `open` meets with its proof of the
/// key and refuses.
pub(crate) fn publish_port(port: u16) {
    let Some(key_file) = KEY_FILE.get().filter(|_| local_sign_in()) else { return };
    let path = port_file_path(key_file);
    let _ = std::fs::remove_file(&path);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    if let Err(e) = opts.open(&path).and_then(|mut f| f.write_all(format!("{port}\n").as_bytes())) {
        tracing::warn!(file = %path.display(), error = %e, "could not write the web port file; `agentmux-srv open` needs --port");
        return;
    }
    // As a Windows service, the person who installed it reads the port as well as the key (`agentmux open` finds the server by it).
    #[cfg(windows)]
    {
        let readers = agentmux_common::owner_only::key_readers();
        if !readers.is_empty() {
            if let Err(e) = agentmux_common::owner_only::restrict_to_user_and_readers(&path, &readers) {
                tracing::warn!(file = %path.display(), error = %e, "could not let the person who installed the service read the web port file; `agentmux open` needs --port");
            }
        }
    }
}

/// Where the browser sessions are kept across a restart (the data root's `sessions.bin`) and what the file is bound to. Only a
/// headless srv that serves its own UI.
pub(crate) fn session_file() -> Option<(PathBuf, crate::server::local_session_file::KeyBinding)> {
    if !local_sign_in() {
        return None;
    }
    Some((DATA_DIR.get()?.join(crate::server::local_session_file::FILE_NAME), SESSION_BINDING.get()?.clone()))
}

/// Remove the port file at a clean exit.
pub(crate) fn withdraw_port_file() {
    if let Some(key_file) = KEY_FILE.get().filter(|_| local_sign_in()) {
        let _ = std::fs::remove_file(port_file_path(key_file));
    }
}

/// The web port the server that owns `key_file` wrote beside it.
pub(crate) fn read_port_file(key_file: &Path) -> Result<u16, String> {
    let path = port_file_path(key_file);
    let text = std::fs::read_to_string(&path).map_err(|_| format!("no {} (is the server running with its own UI? or pass --port)", path.display()))?;
    text.trim().parse::<u16>().ok().filter(|p| *p != 0).ok_or_else(|| format!("{} does not hold a port (pass --port)", path.display()))
}

/// The fewest characters a key srv did not generate may have when srv serves its own UI. The
/// sign-in's proof (`/auth/hello`) is a MAC under the key over values anyone can send, so a short
/// key could be guessed offline from it; a generated key is 64 characters.
pub(crate) const MIN_PROVIDED_KEY_CHARS: usize = 32;

/// `AGENTMUX_AUTH_KEY`, as the launcher or the operator gave it (stashed at start, or still in the environment).
fn env_key() -> Option<String> {
    const NAME: &str = "AGENTMUX_AUTH_KEY";
    agentmux_common::secret_env::stashed()
        .into_iter()
        .find(|(k, _)| k == NAME)
        .map(|(_, v)| v)
        .or_else(|| std::env::var(NAME).ok())
        .filter(|v| !v.is_empty())
}

fn check_key_floor(key: &str, source: &str, serves_ui: bool) -> Result<(), String> {
    if serves_ui && key.chars().count() < MIN_PROVIDED_KEY_CHARS {
        return Err(format!(
            "{source}: with --frontend-dir the key must be at least {MIN_PROVIDED_KEY_CHARS} characters; leave the key file out and srv generates one"
        ));
    }
    Ok(())
}

/// The key from the environment, when there is one, held to the floor.
fn check_env_key(key: Option<&str>, serves_ui: bool) -> Result<(), String> {
    key.map_or(Ok(()), |k| check_key_floor(k, "AGENTMUX_AUTH_KEY", serves_ui))
}

/// A key file the operator provided, held to the floor.
fn read_provided_key_file(path: &Path, serves_ui: bool) -> Result<String, String> {
    let key = read_key_file(path)?;
    check_key_floor(&key, &format!("--auth-key-file {}", path.display()), serves_ui)?;
    Ok(key)
}

/// Read a key from a file the operator provided; surrounding whitespace is ignored.
pub(crate) fn read_key_file(path: &Path) -> Result<String, String> {
    let key = std::fs::read_to_string(path)
        .map_err(|e| format!("--auth-key-file {}: {e}", path.display()))?
        .trim()
        .to_string();
    if key.is_empty() {
        return Err(format!("--auth-key-file {}: empty", path.display()));
    }
    Ok(key)
}

/// Generate a fresh key and write it to `<dir>/srv-auth-key`, readable by the
/// owner only. A new key every start, like a launcher-spawned srv.
fn write_generated_key(dir: &Path) -> Result<(String, PathBuf), String> {
    let key = format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple());
    let path = dir.join(AUTH_KEY_FILE_NAME);
    let _ = std::fs::remove_file(&path);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    use std::io::Write;
    opts.open(&path)
        .and_then(|mut f| f.write_all(key.as_bytes()))
        .map_err(|e| format!("cannot write the auth key to {}: {e}", path.display()))?;
    // Windows has no mode bits: the file's own access list gives it to the user and the system only, whatever the
    // folder it is in lets others do.
    #[cfg(windows)]
    agentmux_common::owner_only::restrict_to_user_and_readers(&path, &agentmux_common::owner_only::key_readers())
        .map_err(|e| format!("the auth key at {} could not be limited to you: {e}", path.display()))?;
    Ok((key, path))
}

/// Bind a listener for this server's own use of its address. Windows lets programs share an address when they ask to
/// (`SO_REUSEADDR`), and a program that did could then receive connections meant for this server, the sign-in among them;
/// with `SO_EXCLUSIVEADDRUSE` the address is this server's alone and any other bind of it is refused, whatever it asks for.
/// Elsewhere the system already refuses a second bind.
pub(crate) async fn bind_exclusive(addr: &str) -> std::io::Result<tokio::net::TcpListener> {
    let listener = bind_exclusive_to(addr).await?;
    // A page in the streamed browser may never connect to a port this server listens on.
    if let Ok(local) = listener.local_addr() {
        crate::server::streamed_browser::note_own_port(local.port());
    }
    Ok(listener)
}

async fn bind_exclusive_to(addr: &str) -> std::io::Result<tokio::net::TcpListener> {
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        use windows_sys::Win32::Networking::WinSock::{setsockopt, SOCKET_ERROR, SOL_SOCKET, SO_EXCLUSIVEADDRUSE};
        let wanted: std::net::SocketAddr = addr.parse().map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidInput, format!("{addr}: {e}")))?;
        let socket = if wanted.is_ipv4() { tokio::net::TcpSocket::new_v4()? } else { tokio::net::TcpSocket::new_v6()? };
        // Tokio's socket is inheritable: a program started from here would keep the port taken after this server has gone.
        // SAFETY: a socket this function owns.
        if unsafe { windows_sys::Win32::Foundation::SetHandleInformation(socket.as_raw_socket() as _, windows_sys::Win32::Foundation::HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let on: i32 = 1;
        // SAFETY: a socket this function owns, and a value that outlives the call.
        let set = unsafe { setsockopt(socket.as_raw_socket() as usize, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&on as *const i32).cast(), std::mem::size_of::<i32>() as i32) };
        if set == SOCKET_ERROR {
            return Err(std::io::Error::last_os_error());
        }
        socket.bind(wanted)?;
        socket.listen(1024)
    }
    #[cfg(not(windows))]
    {
        tokio::net::TcpListener::bind(addr).await
    }
}

/// The address a startup listener binds: `STARTUP_BIND_ADDR` (loopback,
/// OS-chosen port) — or, headless only, the same loopback host with the port
/// `--web-port` / `--ws-port` gave. A non-headless srv always gets the default.
pub fn startup_bind_addr(listener: Listener) -> String {
    let fixed = PORTS.get().and_then(|(web, ws)| match listener {
        Listener::Web => *web,
        Listener::Ws => *ws,
    });
    bind_addr_with(fixed)
}

fn bind_addr_with(port: Option<u16>) -> String {
    let default = crate::backend::lan::listeners::STARTUP_BIND_ADDR;
    match port {
        Some(port) => {
            let host = default.rsplit_once(':').map(|(h, _)| h).unwrap_or(default);
            format!("{host}:{port}")
        }
        None => default.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(v: &[&str]) -> Vec<OsString> {
        v.iter().map(OsString::from).collect()
    }

    fn cli(v: &[&str]) -> CliArgs {
        <CliArgs as clap::Parser>::try_parse_from(args(v)).unwrap()
    }

    /// A second bind of an address the server holds is refused, even by a program that asks to share it.
    #[tokio::test]
    async fn the_address_the_server_holds_is_not_given_to_a_second_binder() {
        let held = bind_exclusive("127.0.0.1:0").await.unwrap();
        let addr = held.local_addr().unwrap();
        let _guard = crate::server::streamed_browser::note_own_port_scoped(addr.port());
        assert!(bind_exclusive(&addr.to_string()).await.is_err(), "a second exclusive bind");
        let sharing = tokio::net::TcpSocket::new_v4().unwrap();
        sharing.set_reuseaddr(true).unwrap();
        let got = sharing.bind(addr).and_then(|()| sharing.listen(16).map(|_| ()));
        assert!(got.is_err(), "a bind that asks to share the address must not get it");
        // The holder still answers.
        let client = tokio::net::TcpStream::connect(addr).await.unwrap();
        let (_server_side, _) = held.accept().await.unwrap();
        drop(client);
    }

    #[test]
    fn an_origin_must_be_a_plain_http_or_https_one() {
        assert_eq!(normalize_origin("HTTPS://Example.com:443/").unwrap(), "https://example.com");
        let deep = format!("{}https://example.com/", "blob:".repeat(50_000));
        for bad in ["blob:https://example.com/", "blob:blob:https://example.com/", deep.as_str()] {
            assert!(normalize_origin(bad).is_err(), "{}", &bad[..bad.len().min(40)]);
        }
    }

    #[test]
    fn headless_is_requested_by_flag_or_env() {
        assert!(requested_from(&args(&["srv", "--headless"]), None));
        assert!(requested_from(&args(&["srv"]), Some("1")));
        assert!(!requested_from(&args(&["srv", "--wavedata", "x"]), None));
        assert!(!requested_from(&args(&["srv"]), Some("0")));
    }

    /// A subcommand, --help or --version never runs the headless setup (or
    /// takes its lock), even with AGENTMUX_HEADLESS=1 set for the whole env.
    #[test]
    fn a_subcommand_or_help_is_never_headless() {
        assert!(!requested_from(&args(&["srv", "migrate", "--verify"]), Some("1")));
        assert!(!requested_from(&args(&["srv", "--headless", "migrate", "--list"]), None));
        assert!(!requested_from(&args(&["srv", "--headless", "--help"]), None));
        assert!(!requested_from(&args(&["srv", "--help"]), Some("1")));
    }

    /// The server kind follows the command line and the variable (`agentmux_common::server_kind`); a subcommand is no server.
    #[test]
    fn the_server_kind_is_the_one_asked_for_and_a_subcommand_is_never_a_server() {
        let kind = |v: &[&str], headless: Option<&str>, kind: Option<&str>| launch_kind_from(&args(v), headless, kind);
        assert_eq!(kind(&["srv"], None, None), Ok(ServerKind::Desktop));
        assert_eq!(kind(&["srv", "--headless"], None, None), Ok(ServerKind::Headless));
        assert_eq!(kind(&["srv", "--headless"], None, Some("web")), Ok(ServerKind::Web));
        assert_eq!(kind(&["srv", "--server-kind", "web"], None, None), Ok(ServerKind::Web));
        assert!(kind(&["srv", "--headless", "--server-kind", "desktop"], None, None).is_err());
        assert_eq!(kind(&["srv", "migrate", "--verify"], Some("1"), Some("web")), Ok(ServerKind::Desktop));
        assert!(requested_from(&args(&["srv", "--server-kind", "web"]), None));
    }

    /// The lock goes where the databases go: --wavedata wins, as in Config.
    #[test]
    fn the_lock_follows_wavedata() {
        let resolved = Path::new("/home/u/.agentmux/channels/stable/versions/1/data");
        let dir = |v: &[&str]| effective_data_dir(cli(v).wavedata.as_deref(), resolved);
        assert_eq!(dir(&["srv", "--headless"]), resolved);
        assert_eq!(dir(&["srv", "--headless", "--wavedata", "/shared"]), Path::new("/shared"));
        assert_eq!(dir(&["srv", "--wavedata=/shared"]), Path::new("/shared"));
        // An empty --wavedata is a parse error (clap's PathBuf parser), so
        // prepare_env exits before taking any lock; Config also treats an
        // empty value as absent (Codex P2 on #3893).
        assert!(<CliArgs as clap::Parser>::try_parse_from(args(&["srv", "--headless", "--wavedata", ""])).is_err());
        assert!(<CliArgs as clap::Parser>::try_parse_from(args(&["srv", "--headless", "--wavedata="])).is_err());
        assert!(requested_from(&args(&["srv", "--headless", "--wavedata", ""]), None));
        assert_eq!(effective_data_dir(Some(Path::new("")), resolved), resolved);
    }

    /// A `--wavedata` that isn't valid UTF-8 is locked byte for byte, the same
    /// directory Config then opens the stores in.
    #[cfg(unix)]
    #[test]
    fn a_non_utf8_wavedata_is_kept() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let raw = OsStr::from_bytes(b"/data/caf\xe9");
        let a = vec![OsString::from("srv"), OsString::from("--headless"), OsString::from("--wavedata"), raw.to_os_string()];
        assert!(requested_from(&a, None));
        let parsed = <CliArgs as clap::Parser>::try_parse_from(a).unwrap();
        assert_eq!(effective_data_dir(parsed.wavedata.as_deref(), Path::new("/x")).as_os_str(), raw);
    }

    #[test]
    fn secret_store_flag_parses() {
        assert_eq!(cli(&["srv", "--headless"]).secret_store, None);
        assert_eq!(cli(&["srv", "--headless", "--secret-store", "keychain"]).secret_store, Some(SecretStoreKind::Keychain));
        assert_eq!(cli(&["srv", "--headless", "--secret-store=file"]).secret_store, Some(SecretStoreKind::File));
        assert!(<CliArgs as clap::Parser>::try_parse_from(args(&["srv", "--secret-store", "vault"])).is_err());
    }

    #[test]
    fn flags_parse_in_both_forms() {
        let c = cli(&["srv", "--headless", "--web-port", "8190", "--ws-port=8191"]);
        assert_eq!((c.web_port, c.ws_port), (Some(8190), Some(8191)));
        assert_eq!(c.auth_key_file, None);
        assert!(<CliArgs as clap::Parser>::try_parse_from(args(&["srv", "--web-port", "x"])).is_err());
    }

    #[test]
    fn origins_normalize_the_way_browsers_send_them() {
        let n = |o: &str| normalize_origin(o);
        assert_eq!(n("https://App.Example.com").unwrap(), "https://app.example.com");
        assert_eq!(n("https://app.example.com/").unwrap(), "https://app.example.com");
        assert_eq!(n("https://app.example.com:443").unwrap(), "https://app.example.com");
        assert_eq!(n("http://app.example.com:80").unwrap(), "http://app.example.com");
        assert_eq!(n("https://app.example.com:8443").unwrap(), "https://app.example.com:8443");
        assert_eq!(n("http://[::1]:8190").unwrap(), "http://[::1]:8190");
        assert_eq!(n("https://app.example.com:0443").unwrap(), "https://app.example.com");
        assert_eq!(n("https://app.example.com:08443").unwrap(), "https://app.example.com:8443");
        assert_eq!(n("http://[0:0:0:0:0:0:0:1]:8190").unwrap(), "http://[::1]:8190");
        assert_eq!(n("http://127.1:8190").unwrap(), "http://127.0.0.1:8190");
        // An empty port is the default one, as browsers parse it.
        assert_eq!(n("https://app.example.com:").unwrap(), "https://app.example.com");
        assert_eq!(n("https://bücher.example").unwrap(), "https://xn--bcher-kva.example");
        for bad in [
            "app.example.com",
            "ftp://app.example.com",
            "https://",
            "https://app.example.com/path",
            "https://user@app.example.com",
            "https://app.example.com?x=1",
            "https://app.example.com?",
            "https://app.example.com#",
            "https://user:pw@app.example.com",
            "https://app.example.com:99999",
            "http://[evil/x]",
            "*",
            "null",
        ] {
            assert!(n(bad).is_err(), "{bad} should be rejected");
        }
    }

    #[test]
    fn only_the_named_origins_are_added() {
        let allowed = vec![normalize_origin("https://app.example.com").unwrap()];
        assert!(origin_in("https://app.example.com", &allowed));
        assert!(origin_in("https://APP.example.com:443", &allowed));
        assert!(!origin_in("http://app.example.com", &allowed));
        assert!(!origin_in("https://app.example.com.evil.test", &allowed));
        assert!(!origin_in("https://evil.test", &allowed));
        assert!(!origin_in("null", &allowed));
        assert!(!origin_in("https://app.example.com", &[]));
    }

    #[test]
    fn frontend_dir_needs_an_index_and_origins_must_parse() {
        let dir = tempfile::tempdir().unwrap();
        assert!(web_options(Some(dir.path().to_path_buf()), &[], None).is_err());
        std::fs::write(dir.path().join("index.html"), "<!doctype html>").unwrap();
        let w = web_options(Some(dir.path().to_path_buf()), &["https://App.example.com/".into()], None).unwrap();
        assert_eq!(w.allowed_origins, vec!["https://app.example.com".to_string()]);
        assert!(web_options(None, &["https://app.example.com/ui".into()], None).is_err());
        let c = cli(&["srv", "--headless", "--allowed-origin", "https://a.test", "--allowed-origin=https://b.test"]);
        assert_eq!(c.allowed_origins, vec!["https://a.test", "https://b.test"]);
    }

    /// The declared origin only moves the port: loopback address, http, a port. Nothing else starts.
    #[test]
    fn the_public_origin_is_loopback_http_with_a_port() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("index.html"), "<!doctype html>").unwrap();
        let web = |o: &str| web_options(Some(dir.path().to_path_buf()), &[], Some(o));
        assert_eq!(web("http://127.0.0.1:8080").unwrap().public_origin.as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(web("http://127.1:8080/").unwrap().public_origin.as_deref(), Some("http://127.0.0.1:8080"));
        for bad in [
            "http://localhost:8080",
            "http://127.0.0.1",
            "https://127.0.0.1:8080",
            "http://[::1]:8080",
            "http://203.0.113.7:8080",
            "http://app.example.com:8080",
            "https://app.example.com",
            "http://127.0.0.1:8080/ui",
            "*",
        ] {
            assert!(web(bad).is_err(), "{bad} should be refused");
        }
        assert!(web_options(None, &[], Some("http://127.0.0.1:8080")).is_err(), "it names a UI to sign in to");
        assert_eq!(cli(&["srv", "--headless", "--public-origin", "http://127.0.0.1:8080"]).public_origin.as_deref(), Some("http://127.0.0.1:8080"));
    }

    /// A srv that isn't headless never set WEB: no extra origins, no frontend.
    #[test]
    fn a_non_headless_srv_adds_nothing() {
        assert!(!is_extra_allowed_origin("https://app.example.com"));
        assert!(frontend_dir().is_none());
        assert!(!local_sign_in());
        assert!(public_origin().is_none());
    }

    #[test]
    fn generated_key_is_written_owner_only_and_fresh_each_time() {
        let dir = tempfile::tempdir().unwrap();
        let (k1, p1) = write_generated_key(dir.path()).unwrap();
        assert_eq!(std::fs::read_to_string(&p1).unwrap(), k1);
        assert_eq!(k1.len(), 64);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&p1).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        let (k2, _) = write_generated_key(dir.path()).unwrap();
        assert_ne!(k1, k2);
        assert_eq!(std::fs::read_to_string(&p1).unwrap(), k2);
    }

    #[test]
    fn key_file_is_trimmed_and_must_not_be_empty() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k");
        std::fs::write(&p, "  secret-key\n").unwrap();
        assert_eq!(read_key_file(&p).unwrap(), "secret-key");
        std::fs::write(&p, "\n").unwrap();
        assert!(read_key_file(&p).is_err());
        assert!(read_key_file(&dir.path().join("missing")).is_err());
    }

    /// With a UI served, a key srv did not generate needs a floor, from a file and from the environment alike.
    #[test]
    fn a_provided_key_has_a_floor_when_srv_serves_its_own_ui() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("k");
        let long = "k".repeat(MIN_PROVIDED_KEY_CHARS);
        let short = "k".repeat(MIN_PROVIDED_KEY_CHARS - 1);

        std::fs::write(&p, &short).unwrap();
        let err = read_provided_key_file(&p, true).unwrap_err();
        assert!(err.contains("at least 32") && err.contains("leave the key file out") && err.contains("--auth-key-file"), "{err}");
        assert_eq!(read_provided_key_file(&p, false).unwrap(), short, "no UI served: no floor");
        std::fs::write(&p, format!("{long}\n")).unwrap();
        assert_eq!(read_provided_key_file(&p, true).unwrap(), long);

        let err = check_env_key(Some(&short), true).unwrap_err();
        assert!(err.contains("AGENTMUX_AUTH_KEY") && err.contains("at least 32"), "{err}");
        assert!(check_env_key(Some(&short), false).is_ok());
        assert!(check_env_key(Some(&long), true).is_ok());
        assert!(check_env_key(None, true).is_ok(), "no environment key: srv generates one");
        // Characters, not bytes.
        assert!(check_key_floor(&"é".repeat(MIN_PROVIDED_KEY_CHARS), "x", true).is_ok());
        assert!(check_key_floor(&"é".repeat(MIN_PROVIDED_KEY_CHARS - 1), "x", true).is_err());
        // What srv generates itself passes.
        assert!(format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple()).chars().count() >= MIN_PROVIDED_KEY_CHARS);
    }

    #[test]
    fn bind_addr_is_the_startup_address_or_its_host_with_a_fixed_port() {
        let default = crate::backend::lan::listeners::STARTUP_BIND_ADDR;
        assert_eq!(bind_addr_with(None), default);
        assert_eq!(bind_addr_with(Some(8190)), "127.0.0.1:8190");
    }

    /// Only `prepare_env` sets the fixed ports, and only in-process: a srv
    /// that isn't headless binds the default whatever its env says.
    #[test]
    fn a_non_headless_srv_ignores_port_env() {
        std::env::set_var("AGENTMUX_SRV_WEB_PORT", "8190");
        assert_eq!(
            startup_bind_addr(Listener::Web),
            crate::backend::lan::listeners::STARTUP_BIND_ADDR
        );
        std::env::remove_var("AGENTMUX_SRV_WEB_PORT");
    }

    #[test]
    fn the_data_dir_lock_is_reentrant_here_and_exclusive_otherwise() {
        use crate::backend::base::{acquire_data_dir_lock, MuxLock, MuxLockError, SRV_DATA_LOCK_FILE};
        let dir = tempfile::tempdir().unwrap();
        acquire_data_dir_lock(dir.path()).unwrap();
        // Headless takes it early, bootstrap again later: fine in one process.
        acquire_data_dir_lock(dir.path()).unwrap();
        // Anyone else is refused while it's held, on every platform (a second handle in this same
        // process counts as anyone else). This is the guard that keeps a desktop app and a headless
        // server from sharing one data folder; on Windows it was a no-op before task #49109.
        let err = MuxLock::acquire_at(&dir.path().join(SRV_DATA_LOCK_FILE)).err().expect("the lock is held");
        assert_eq!(err, MuxLockError::Held);
    }
}

#[cfg(test)]
mod per_run_origin_tests {
    use super::*;

    fn v(items: &[&str]) -> Vec<String> {
        items.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn without_the_variable_the_flag_is_as_given() {
        assert_eq!(per_run_origin(&v(&["https://a.example"]), None), Ok(v(&["https://a.example"])));
        assert_eq!(per_run_origin(&v(&["https://a.example"]), Some("  ")), Ok(v(&["https://a.example"])));
        assert_eq!(per_run_origin(&[], None), Ok(vec![]));
    }

    #[test]
    fn the_variable_alone_allows_that_origin_and_a_request_from_the_old_shared_one_is_refused() {
        let allowed = per_run_origin(&[], Some("https://w1.web.example")).unwrap();
        assert_eq!(allowed, v(&["https://w1.web.example"]));
        assert!(origin_in("https://w1.web.example", &allowed));
        assert!(origin_in("HTTPS://W1.web.example/", &allowed), "every spelling of the same origin");
        assert!(!origin_in("https://app.example", &allowed), "the old shared origin");
        assert!(!origin_in("https://w2.web.example", &allowed), "another workspace's");
    }

    #[test]
    fn the_flag_and_the_variable_must_agree_or_srv_does_not_start() {
        assert_eq!(per_run_origin(&v(&["https://w1.web.example/"]), Some("https://W1.web.example")), Ok(v(&["https://w1.web.example"])));
        let e = per_run_origin(&v(&["https://app.example"]), Some("https://w1.web.example")).unwrap_err();
        assert!(e.contains("different origins"), "{e}");
        assert!(per_run_origin(&v(&["https://w1.web.example", "https://app.example"]), Some("https://w1.web.example")).is_err());
    }

    #[test]
    fn the_variable_is_one_https_origin_and_nothing_looser() {
        for bad in [
            "http://w1.web.example",
            "https://*.web.example",
            "https://w1.web.example,https://w2.web.example",
            "https://w1.web.example https://w2.web.example",
            "https://w1.web.example/path",
            "https://user@w1.web.example",
            "w1.web.example",
            "https://",
        ] {
            assert!(per_run_origin(&[], Some(bad)).is_err(), "{bad}");
        }
    }
}
