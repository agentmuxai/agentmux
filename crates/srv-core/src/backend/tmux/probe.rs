// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Finding tmux on a connection (§3.1): the path and version, or the reason there is none.
//!
//! On a connection (`local`, `wsl://<distro>`, an SSH destination) the probe runs, through that
//! connection's own login shell (`$SHELL`, or the account's passwd entry; `sh` where neither can
//! run the script), `command -v tmux`; when that finds nothing it tries the directories the macOS
//! app's own `PATH` lacks (`/opt/homebrew/bin`, `/usr/local/bin`, `/usr/bin`). It then runs
//! `<path> -V` and reads the version. A setting `tmux:path` (`super::path_override`) skips the
//! search and names the program directly.
//!
//! A local connection on Windows reports "tmux runs in WSL or on another computer" without
//! running anything. The result is cached per connection for the life of the connection; a
//! reconnect forgets it ([`forget_connection`]), so a tmux installed or removed in between is
//! seen. A failed probe is never cached.
//!
//! `<path> -V` is read from its last non-empty line, and from stderr only when stdout is empty,
//! so a banner printed ahead of the version is not part of it.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::backend::remote::ConnTarget;

use super::run::{self, Output, RunError, PROBE_ASKPASS_TIMEOUT, PROBE_TIMEOUT};
use super::socket::Socket;
use super::transport::Transport;
use super::version::Version;

/// The directories the search tries after the login shell, in the order the spec names them.
pub(crate) const EXTRA_PATHS: [&str; 3] = ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"];

/// The search, as one POSIX `sh` script. Nothing from outside is in it, so it is safe to run in
/// a login shell of any connection.
///
/// `type -P` asks for the executable on `PATH` rather than an alias or a shell function of the
/// same name, which `command -v` would name (an alias's text is not a program); `command -v` is
/// still asked where the shell has no `-P` (dash). It exits 90 when tmux is not there: a shell
/// that could not run the script at all exits something else, and the caller tells the two apart
/// ([`super::transport::LOGIN_SHELL_WRAPPER`]) so a missing tmux costs one login profile, not two.
pub(crate) const FIND_SCRIPT: &str = "\
p=$(type -P tmux 2>/dev/null) || p=
if [ -z \"$p\" ] || [ ! -x \"$p\" ]; then
  p=$(command -v tmux 2>/dev/null) || p=
fi
case \"$p\" in
  /*) if [ -x \"$p\" ]; then printf '%s\\n' \"$p\"; exit 0; fi ;;
esac
for p in /opt/homebrew/bin/tmux /usr/local/bin/tmux /usr/bin/tmux; do
  if [ -x \"$p\" ]; then printf '%s\\n' \"$p\"; exit 0; fi
done
exit 90
";

/// tmux found on a connection: where it is and what version it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Probe {
    connection: ConnTarget,
    path: String,
    version: Version,
}

impl Probe {
    /// The connection, as a canonical name (`local`, `wsl://Ubuntu`, `user@host:22`).
    pub fn connection(&self) -> String {
        self.connection.name()
    }

    /// The connection as parsed.
    pub fn target(&self) -> &ConnTarget {
        &self.connection
    }

    /// The tmux program the connection runs: an absolute path, or the `tmux:path` setting's
    /// value as given.
    pub fn path(&self) -> &str {
        &self.path
    }

    pub fn version(&self) -> Version {
        self.version
    }

    /// Whether this tmux is new enough for control mode (3.2+). Below it, the fallback (2.1+)
    /// may still work and a caller says so in words (§3.3).
    pub fn supports_control_mode(&self) -> bool {
        self.version.supports_control_mode()
    }

    /// One tmux command on `socket`, with the default timeout and the output cap (§3.2).
    pub async fn run(&self, socket: &Socket, args: &[&str]) -> Result<Output, RunError> {
        self.run_with_timeout(socket, args, run::DEFAULT_TIMEOUT)
            .await
    }

    /// One tmux command on `socket`, or on tmux's own default socket when `socket` is `None`: the
    /// server a person's plain `tmux` reaches.
    pub async fn run_on(&self, socket: Option<&Socket>, args: &[&str]) -> Result<Output, RunError> {
        if !run::arguments_are_passed(args) {
            return Err(RunError::InvalidArgument);
        }
        let launch = Transport::of(&self.connection).tmux(&self.path, socket, args)?;
        run::execute(launch, run::DEFAULT_TIMEOUT).await
    }

    /// Whether this connection is reached over ssh, where an exit of 255 means the link failed.
    pub fn is_ssh(&self) -> bool {
        Transport::of(&self.connection).is_ssh()
    }

    /// Starts a control-mode client (`tmux -C`) attached to `session`, with its input and output
    /// piped. The session name is matched exactly. The caller reads the control stream from it.
    pub(crate) fn spawn_control(
        &self,
        socket: Option<&Socket>,
        session: &str,
    ) -> Result<run::Piped, RunError> {
        let target = format!("={session}");
        let args = ["-C", "attach-session", "-t", target.as_str()];
        if !run::arguments_are_passed(&args) {
            return Err(RunError::InvalidArgument);
        }
        let launch = Transport::of(&self.connection).tmux(&self.path, socket, &args)?;
        run::spawn_piped(&launch)
    }

    /// [`Probe::run`] with a caller's timeout (tests use a short one).
    pub(crate) async fn run_with_timeout(
        &self,
        socket: &Socket,
        args: &[&str],
        timeout: Duration,
    ) -> Result<Output, RunError> {
        if !run::arguments_are_passed(args) {
            return Err(RunError::InvalidArgument);
        }
        let launch = Transport::of(&self.connection).tmux(&self.path, Some(socket), args)?;
        run::execute(launch, timeout).await
    }
}

/// Why tmux cannot be used on a connection, in words a pane or a settings row can show.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeError {
    /// A local connection on Windows: tmux does not run there.
    UnsupportedOnWindows,
    /// The connection name is not one this module can reach.
    BadConnection(String),
    /// The search found no tmux.
    NotFound { connection: String },
    /// tmux is there but older than the fallback floor (2.1).
    TooOld {
        path: String,
        found: Version,
        need: (u32, u32),
    },
    /// `tmux -V` printed something that is not a version.
    UnparseableVersion { path: String, output: String },
    /// The program is there but could not be run.
    CannotRun { program: String, detail: String },
    /// The connection could not be made, or dropped (`ssh` 255).
    Connection { connection: String, detail: String },
    /// Finding tmux took too long.
    Timeout { after: Duration },
    /// The `tmux:path` setting's value is not a value a command can carry.
    BadPathOverride,
}

impl ProbeError {
    /// A definite "there is no usable tmux here" — it was not found, or it is too old. Only a
    /// definite answer is remembered for the life of the connection ([`note_missing`]); a failure
    /// that can pass (a timeout, a dropped connection, a program that could not be run) is not,
    /// and the next pane asks again.
    pub fn is_definite_missing(&self) -> bool {
        matches!(self, ProbeError::NotFound { .. } | ProbeError::TooOld { .. })
    }
}

impl std::fmt::Display for ProbeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ProbeError::UnsupportedOnWindows => {
                f.write_str("tmux runs in WSL or on another computer")
            }
            ProbeError::BadConnection(detail) => f.write_str(detail),
            ProbeError::NotFound { connection } => {
                write!(
                    f,
                    "tmux was not found on {connection}; install tmux 2.1 or newer"
                )
            }
            ProbeError::TooOld { path, found, need } => write!(
                f,
                "{path} is tmux {found}; tmux {}.{} or newer is needed",
                need.0, need.1
            ),
            ProbeError::UnparseableVersion { path, output } => write!(
                f,
                "`{path} -V` printed {output:?}, which is not a tmux version"
            ),
            ProbeError::CannotRun { program, detail } => {
                write!(f, "`{program}` could not be run: {detail}")
            }
            ProbeError::Connection { connection, detail } => {
                write!(f, "could not reach {connection}: {detail}")
            }
            ProbeError::Timeout { after } => write!(
                f,
                "finding tmux did not finish within {} s",
                after.as_secs()
            ),
            ProbeError::BadPathOverride => {
                f.write_str("the tmux:path setting is not a program name or path")
            }
        }
    }
}

impl std::error::Error for ProbeError {}

/// Find tmux on `connection`, or say why not. A `path_override` (the `tmux:path` setting) names
/// the program and skips the search.
pub async fn probe(connection: &str, path_override: Option<&str>) -> Result<Probe, ProbeError> {
    probe_with(connection, path_override, &[]).await
}

/// [`probe`] for a person's pane. `askpass` is that pane's askpass environment: an SSH probe can
/// then ask in the pane. Empty `askpass` is [`probe`] (`BatchMode`, no prompt).
async fn probe_with(
    connection: &str,
    path_override: Option<&str>,
    askpass: &[(String, String)],
) -> Result<Probe, ProbeError> {
    let target = ConnTarget::parse(connection).map_err(ProbeError::BadConnection)?;
    if matches!(target, ConnTarget::Local) && cfg!(windows) {
        return Err(ProbeError::UnsupportedOnWindows);
    }
    let transport = Transport::of(&target);
    let path = match path_override {
        Some(value) => normalize_override(value)?,
        None => find_path(&transport, &target.name(), askpass).await?,
    };
    let version = read_version(&transport, &target.name(), &path, askpass).await?;
    if !version.supports_fallback() {
        return Err(ProbeError::TooOld {
            path,
            found: version,
            need: super::version::FALLBACK_MIN,
        });
    }
    Ok(Probe {
        connection: target,
        path,
        version,
    })
}

/// [`probe`] with the per-connection cache (§3.1): the same answer for the life of the
/// connection, re-probed only after [`forget_connection`] (a reconnect) or when the `tmux:path`
/// override differs from the one the cached answer was found with.
pub async fn probe_cached(
    connection: &str,
    path_override: Option<&str>,
) -> Result<Probe, ProbeError> {
    probe_cached_with(connection, path_override, &[]).await
}

/// [`probe_cached`] for a person's pane. The cache key is still the connection and the path
/// override: `askpass` is used only when the answer is not cached yet.
pub async fn probe_cached_with(
    connection: &str,
    path_override: Option<&str>,
    askpass: &[(String, String)],
) -> Result<Probe, ProbeError> {
    // A test supplies the failure, so a pane can be shown a refused login without a host.
    #[cfg(test)]
    if let Some(error) = scripted_error(connection) {
        return Err(error);
    }
    let wanted = path_override.map(normalize_override).transpose()?;
    let key = ConnTarget::parse(connection)
        .map_err(ProbeError::BadConnection)?
        .name();
    if let Some(hit) = cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
    {
        if hit.path_override == wanted {
            return Ok(hit.probe.clone());
        }
    }
    let probe = probe_with(connection, wanted.as_deref(), askpass).await?;
    cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(
            key,
            Cached {
                probe: probe.clone(),
                path_override: wanted,
            },
        );
    Ok(probe)
}

/// What [`probe_cached`] already knows about `connection`, without probing: `Some` when tmux was
/// found there since srv started and has not been forgotten, `None` when it has not been looked
/// for yet or no usable tmux was found. A caller that only displays what is known uses this; it
/// never opens a connection (§3.1).
pub fn cached(connection: &str) -> Option<Probe> {
    cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&canonical(connection))
        .map(|hit| hit.probe.clone())
}

/// Forget a connection's cached probe: its connection was re-made, so tmux may have changed.
pub fn forget_connection(connection: &str) {
    let key = ConnTarget::parse(connection)
        .map(|target| target.name())
        .unwrap_or_else(|_| connection.trim().to_string());
    cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&key);
    missing()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .remove(&key);
}

/// Forget every cached probe (srv shutting down, or a test).
pub fn forget_all() {
    cache()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
    missing()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .clear();
}

/// Connections where tmux was found missing or too old since srv started (§4.5). A pane that
/// needed it then becomes a plain SSH terminal, and a restart of that pane must not come back to
/// the durable controller and the same failed probe (the fallback's guard and the start
/// condition must agree, or the pane restarts for ever). Only a definite answer is recorded
/// ([`ProbeError::is_definite_missing`]); it lasts until srv restarts or [`forget_connection`].
pub fn note_missing(connection: &str) {
    missing()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(canonical(connection));
}

/// Whether [`note_missing`] recorded this connection since srv started.
pub fn known_missing(connection: &str) -> bool {
    missing()
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .contains(&canonical(connection))
}

/// The canonical name a connection is remembered under (the one `probe_cached` keys on too).
fn canonical(connection: &str) -> String {
    ConnTarget::parse(connection)
        .map(|target| target.name())
        .unwrap_or_else(|_| connection.trim().to_string())
}

fn missing() -> &'static Mutex<HashSet<String>> {
    static MISSING: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    MISSING.get_or_init(|| Mutex::new(HashSet::new()))
}

struct Cached {
    probe: Probe,
    path_override: Option<String>,
}

fn cache() -> &'static Mutex<HashMap<String, Cached>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Cached>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// A `tmux:path` value as a program name: trimmed, not empty, one line, no control bytes. A value
/// that is only whitespace is no value at all; anything a command cannot carry is refused.
pub(super) fn normalize_override(value: &str) -> Result<String, ProbeError> {
    let value = value.trim();
    let ok = !value.is_empty()
        && !value.contains(['\0', '\n', '\r'])
        && !value.chars().any(char::is_control);
    if ok {
        Ok(value.to_string())
    } else {
        Err(ProbeError::BadPathOverride)
    }
}

async fn find_path(
    transport: &Transport,
    connection: &str,
    askpass: &[(String, String)],
) -> Result<String, ProbeError> {
    let launch = transport
        .shell_with(FIND_SCRIPT, askpass)
        .map_err(|error| from_run_error(error, connection))?;
    let timeout = probe_timeout(&launch);
    let output = run::execute(launch, timeout)
        .await
        .map_err(|error| from_run_error(error, connection))?;
    let found = last_nonempty_line(&output.stdout_lossy());
    if output.success() {
        if let Some(found) = found.filter(|line| !line.chars().any(char::is_control)) {
            return Ok(found);
        }
    } else if transport.is_ssh() && output.code == Some(255) {
        return Err(ProbeError::Connection {
            connection: connection.to_string(),
            detail: ssh_complaint(&output),
        });
    }
    Err(ProbeError::NotFound {
        connection: connection.to_string(),
    })
}

/// How long this probe command may run. An ssh that carries askpass can sit at a password
/// prompt, so it gets two minutes. A command with nowhere to ask keeps the short limit.
pub(super) fn probe_timeout(launch: &super::transport::Launch) -> std::time::Duration {
    if launch.env.is_empty() {
        PROBE_TIMEOUT
    } else {
        PROBE_ASKPASS_TIMEOUT
    }
}

/// The last non-empty trimmed line. The search script prints the path last, and `tmux -V` prints
/// the version last, so a login profile that writes a banner on stdout is not the answer.
pub(super) fn last_nonempty_line(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .rev()
        .find(|line| !line.is_empty())
        .map(str::to_string)
}

/// The version `tmux -V` printed. Stdout wins; stderr is used only when stdout is empty, and only
/// the last non-empty line of that text is parsed.
pub(super) fn version_from_output(stdout: &str, stderr: &str) -> Option<Version> {
    let text = if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    Version::parse(&last_nonempty_line(text)?)
}

async fn read_version(
    transport: &Transport,
    connection: &str,
    path: &str,
    askpass: &[(String, String)],
) -> Result<Version, ProbeError> {
    let launch = transport
        .tmux_with(path, None, &["-V"], askpass)
        .map_err(|error| ProbeError::CannotRun {
            program: path.to_string(),
            detail: error.to_string(),
        })?;
    let timeout = probe_timeout(&launch);
    let output = run::execute(launch, timeout)
        .await
        .map_err(|error| ProbeError::CannotRun {
            program: path.to_string(),
            detail: error.to_string(),
        })?;
    if !output.success() {
        // ssh exiting 255 never ran tmux. A refused or cancelled login is named even when a
        // disconnect line follows it. Any other failure stays a retry for the pane.
        if transport.is_ssh() && output.code == Some(255) {
            return Err(ProbeError::Connection {
                connection: connection.to_string(),
                detail: ssh_complaint(&output),
            });
        }
        return Err(ProbeError::CannotRun {
            program: path.to_string(),
            detail: last_line(&output),
        });
    }
    let stdout = output.stdout_lossy();
    let stderr = output.stderr_lossy();
    if let Some(version) = version_from_output(&stdout, &stderr) {
        return Ok(version);
    }
    let text = if stdout.trim().is_empty() {
        stderr
    } else {
        stdout
    };
    Err(ProbeError::UnparseableVersion {
        path: path.to_string(),
        output: text.trim().to_string(),
    })
}

/// The last non-empty line of a command's complaint.
fn last_line(output: &Output) -> String {
    output
        .stderr_lossy()
        .lines()
        .rev()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("no reason given")
        .trim()
        .to_string()
}

/// What ssh said, as one line. A refused or cancelled login is that line even when ssh prints a
/// disconnect after it. Otherwise the last line (a timeout, a dropped link, no route).
fn ssh_complaint(output: &Output) -> String {
    let stderr = output.stderr_lossy();
    refused_login_line(&stderr)
        .map(str::to_string)
        .unwrap_or_else(|| last_line(output))
}

/// Phrases ssh prints when another try would only fail, or open the password dialog again.
const LOGIN_REFUSAL: &[&str] = &[
    "Permission denied (",
    "Too many authentication failures",
    "No more authentication methods",
    "Host key verification failed",
    "REMOTE HOST IDENTIFICATION HAS CHANGED",
];

/// The last line of `text` that says the login was refused or cancelled.
pub(crate) fn refused_login_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .rev()
        .find(|line| LOGIN_REFUSAL.iter().any(|mark| line.contains(mark)))
}

/// Whether `text` is a refused or cancelled login: ssh's stderr, or one line of it.
pub(crate) fn refused_login(text: &str) -> bool {
    refused_login_line(text).is_some()
}

fn from_run_error(error: RunError, connection: &str) -> ProbeError {
    match error {
        RunError::Timeout { after } => ProbeError::Timeout { after },
        RunError::MissingProgram(program) => ProbeError::CannotRun {
            program: program.to_string(),
            detail: "not found on this machine".to_string(),
        },
        RunError::Spawn { program, detail } => ProbeError::CannotRun { program, detail },
        RunError::BadConnection(detail) => ProbeError::Connection {
            connection: connection.to_string(),
            detail,
        },
        other => ProbeError::Connection {
            connection: connection.to_string(),
            detail: other.to_string(),
        },
    }
}

/// A test's stand-in for a probe that failed, keyed by the connection string `begin` passes.
#[cfg(test)]
struct ScriptedProbe {
    error: ProbeError,
    calls: std::sync::Arc<std::sync::atomic::AtomicU32>,
}

#[cfg(test)]
fn scripted_probes() -> &'static Mutex<HashMap<String, ScriptedProbe>> {
    static SCRIPTED: OnceLock<Mutex<HashMap<String, ScriptedProbe>>> = OnceLock::new();
    SCRIPTED.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Make `probe_cached_with` fail with `error` for `connection`, and count each ask.
#[cfg(test)]
pub(crate) fn script_probe_failure(
    connection: &str,
    error: ProbeError,
) -> std::sync::Arc<std::sync::atomic::AtomicU32> {
    let calls = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
    scripted_probes()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .insert(
            connection.to_string(),
            ScriptedProbe {
                error,
                calls: calls.clone(),
            },
        );
    calls
}

/// Drop a failure installed by [`script_probe_failure`].
#[cfg(test)]
pub(crate) fn clear_scripted_probe(connection: &str) {
    scripted_probes()
        .lock()
        .unwrap_or_else(|err| err.into_inner())
        .remove(connection);
}

#[cfg(test)]
fn scripted_error(connection: &str) -> Option<ProbeError> {
    let mut probes = scripted_probes()
        .lock()
        .unwrap_or_else(|err| err.into_inner());
    let hit = probes.get_mut(connection)?;
    hit.calls
        .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    Some(hit.error.clone())
}
