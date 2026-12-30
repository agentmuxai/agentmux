// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux doctor`: what is wrong on this machine for the server, and what to do about it. The
//! judging is a function of facts ([`evaluate`]); gathering them ([`gather`]) is the only part that
//! looks at the machine, so each rule has a test that needs no machine.

use std::path::{Path, PathBuf};

use agentmux_common::win32::NoWindow;
use serde::Serialize;

use crate::state::ServerState;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Ok,
    Warn,
    Fail,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Check {
    pub name: &'static str,
    pub level: Level,
    pub detail: String,
    /// What to do, when there is something to do.
    pub fix: Option<String>,
}

fn check(name: &'static str, level: Level, detail: impl Into<String>, fix: Option<&str>) -> Check {
    Check { name, level, detail: detail.into(), fix: fix.map(str::to_string) }
}

/// Everything `evaluate` judges.
#[derive(Debug, Clone)]
pub struct Facts {
    pub os: &'static str,
    pub arch: &'static str,
    pub srv: Result<PathBuf, String>,
    pub web: Result<PathBuf, String>,
    pub folders: Result<(), String>,
    pub free_bytes: Option<u64>,
    /// The key file's permission bits, when it exists (Unix).
    pub key_mode: Option<u32>,
    pub port: u16,
    pub running: Option<ServerState>,
    pub answering: bool,
    /// Whether the port and the one after it can be bound now; `None` when it was not asked.
    pub port_free: Option<bool>,
    pub tools: Vec<(&'static str, bool)>,
    /// The shared libraries the agent tools link that are not on this machine (Linux; empty elsewhere).
    pub missing_libs: Vec<&'static str>,
    /// Whether the system's certificates are there for the server's https to trust (Linux; `None` elsewhere, where
    /// the system always has a store).
    pub certs_found: Option<bool>,
    pub installed_version: &'static str,
    /// What `node --version` says, when node is on the PATH and answers.
    pub node_version: Option<String>,
    /// The note a start left when another AgentMux's version held the shared folder.
    pub blocked: Option<crate::state::Blocked>,
    /// The service: whether its file exists, and whether it names this command's program.
    pub service_installed: bool,
    pub service_names_exe: Option<bool>,
    /// The Windows service of this channel, when one is installed (`agentmux service install`; `None` elsewhere).
    pub windows_service: Option<WindowsService>,
    /// The version folders of the install this program is in (`<base>/<version>/bin/agentmux` beside a `current` link), when it is one.
    pub install_folders: Option<InstallFolders>,
    /// Where the Windows Firewall rules that let other computers reach AgentMux stand (`None` where they are not asked about).
    pub lan_firewall: Option<agentmux_lan_firewall::Status>,
}

/// What `doctor` says of the install's version folders (spec 6.5 and 8.1).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallFolders {
    pub base: PathBuf,
    pub bytes: u64,
    pub versions: Vec<String>,
    /// The version the last upgrade came from, which `agentmux update --rollback` goes back to.
    pub previous: Option<String>,
    /// Other instances (channels) on this install that run another version than this program: (channel, version).
    pub behind: Vec<(String, String)>,
}

/// The size of `dir` and everything in it, links not followed.
fn folder_bytes(dir: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.file_type().is_symlink() => 0,
            Ok(m) if m.is_dir() => folder_bytes(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

/// The install this program is in, as the package lays it out, with its folders and the other instances that run from it.
/// `None` for a program anywhere else (a build tree, a package manager's copy).
pub fn install_folders(exe: Option<&Path>, instance_dir: &Path, installed_version: &str) -> Option<InstallFolders> {
    let base = exe?.parent()?.parent()?.parent()?.to_path_buf();
    base.join("current").symlink_metadata().ok()?;
    let mut versions: Vec<String> = std::fs::read_dir(&base)
        .ok()?
        .flatten()
        .filter(|e| e.path().join("bin").is_dir() && e.file_type().is_ok_and(|t| t.is_dir()))
        .filter_map(|e| e.file_name().to_str().map(str::to_string))
        .collect();
    versions.sort();
    let previous = std::fs::read_to_string(base.join("upgrade").join("previous")).ok().map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    let own = instance_dir.file_name().map(|n| n.to_os_string());
    let mut behind: Vec<(String, String)> = std::fs::read_dir(instance_dir.parent()?)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| Some(e.file_name()) != own)
        .filter_map(|e| {
            let record = crate::state::read(&e.path()).filter(|s| crate::process::is_server(s.pid))?;
            // Only an instance that runs from this install (another install's channel is not moved by restarting it here).
            let from_here = crate::uninstall::is_under(&crate::service::plain_path(&record.srv), &crate::service::plain_path(&base));
            from_here.then(|| (e.file_name().to_string_lossy().into_owned(), record.version))
        })
        .filter(|(_, version)| version != installed_version)
        .collect();
    behind.sort();
    Some(InstallFolders { bytes: folder_bytes(&base), base, versions, previous, behind })
}

/// The install's version folders: how much room they take and which version a rollback goes back to; a warning for another
/// instance still on an older version, with the command that moves it.
fn install_folders_check(f: &InstallFolders, installed_version: &str) -> Check {
    let size = if f.bytes >= 1024 * MIB { format!("{:.1} GiB", f.bytes as f64 / (1024.0 * MIB as f64)) } else { format!("{} MiB", f.bytes / MIB) };
    let previous = f.previous.as_deref().map_or("none yet".to_string(), str::to_string);
    let mut detail = format!("{} version folder{} ({size}) in {}; the previous version is {previous}", f.versions.len(), if f.versions.len() == 1 { "" } else { "s" }, f.base.display());
    match f.behind.first() {
        None => check("versions", Level::Ok, detail, None),
        Some((channel, _)) => {
            let who: Vec<String> = f.behind.iter().map(|(c, v)| format!("{c} runs {v}")).collect();
            detail.push_str(&format!(". Not on {installed_version} yet: {}", who.join(", ")));
            check("versions", Level::Warn, detail, Some(&format!("`agentmux --channel {channel} restart` runs the installed version")))
        }
    }
}

/// What `doctor` asks a Windows service about itself (spec E: its state, its account, the program path and the last start).
#[derive(Debug, Clone)]
#[cfg_attr(not(windows), allow(dead_code))]
pub struct WindowsService {
    pub name: String,
    /// The service manager's word: running, stopped, start pending and so on.
    pub state: String,
    pub account: String,
    /// The account the install gives it (`NT SERVICE\<name>`).
    pub expected_account: String,
    /// What the service manager runs.
    pub program: String,
    /// The version in its program folder, when that can be read.
    pub version: Option<String>,
    /// When the server last started (it writes a new key file at every start), as a date and time.
    pub last_start: Option<String>,
}

/// The check for an installed Windows service: running, as its own account, and the version this install is.
fn windows_service_check(w: &WindowsService, installed_version: &str) -> Check {
    let version = w.version.as_deref().unwrap_or("unknown");
    let started = w.last_start.as_deref().map(|t| format!(", last start {t}")).unwrap_or_default();
    let detail = format!("Windows service {} is {}, as {}, version {version}{started}; it runs {}", w.name, w.state, w.account, w.program);
    if !w.account.eq_ignore_ascii_case(&w.expected_account) {
        return check("windows service", Level::Warn, format!("{detail}. It should run as {}", w.expected_account), Some("`agentmux service install` puts it right"));
    }
    if w.state != "running" {
        return check("windows service", Level::Warn, detail, Some("`agentmux service start`; its log is server.log in its data folder, and Event Viewer (Application, source AgentMux Headless) has its start and stop entries"));
    }
    match &w.version {
        Some(v) if v != installed_version => check("windows service", Level::Warn, format!("{detail}. This install is {installed_version}"), Some("`agentmux service update` puts this version in the service")),
        _ => check("windows service", Level::Ok, detail, None),
    }
}

/// The LAN firewall rules, on Windows. A missing rule is said here, with the one command that makes it: without it the server
/// keeps its LAN listener off and says nothing else.
fn lan_firewall_check(status: &agentmux_lan_firewall::Status, port: u16) -> Option<Check> {
    use agentmux_lan_firewall::Status;
    let ports = format!("{port},{}", port.saturating_add(1));
    match status {
        Status::NotWindows => None,
        Status::Open => Some(check("lan firewall", Level::Ok, "the two Windows Firewall rules on AgentMux's ports are in place (a new version keeps them); a setting such as \"block all incoming connections\" would still override them, and the LAN status in the app says whether peers can reach it", None)),
        Status::NeedsSetup => Some(check(
            "lan firewall",
            Level::Warn,
            format!("Windows Firewall's rules for AgentMux are not as the setup makes them (a port rule is missing or does not name ports {ports}, or an old version's rule is left), so other computers on your private networks may not reach AgentMux (this computer's own use is not affected)"),
            Some(&format!("run `agentmux --configure-lan-firewall --lan-tcp-ports {ports}` once: Windows asks for administrator permission, and no version change asks again")),
        )),
        Status::Managed => Some(check(
            "lan firewall",
            Level::Warn,
            "a policy decides this computer's firewall rules, so AgentMux cannot open its LAN ports",
            Some(&format!("ask the administrator to allow AgentMux's ports (TCP {ports} and 29700-29799, UDP 5353, 29700 and 47891) on private networks")),
        )),
        Status::Unknown(why) => Some(check("lan firewall", Level::Warn, format!("the firewall's rules could not be read: {why}"), None)),
    }
}

const MIB: u64 = 1024 * 1024;

/// The port `doctor` judges: the one asked for; with none, the running server's own, which a `--port` at its start may have
/// made another than the saved one; with no server, the saved one.
fn judged_port<E>(asked: Option<u16>, running: Option<u16>, saved: impl FnOnce() -> Result<u16, E>) -> Result<u16, E> {
    asked.or(running).map_or_else(saved, Ok)
}

/// `agentmux doctor [--port N]`: the checks, for [`judged_port`]. Prints them as lines or as JSON; 1 when one failed.
pub fn command(paths: &crate::DataPaths, json: bool, port: Option<u16>) -> i32 {
    let port = match judged_port(port, crate::running(paths).map(|s| s.web_port), || crate::settings::read(&paths.instance_dir).map(|s| s.port)) {
        Ok(port) => port,
        Err(e) => return crate::fail(&e),
    };
    let mut checks = evaluate(&crate::facts(paths, port, None, None));
    let store = crate::settings::read(&paths.instance_dir).map_or(crate::settings::SecretStore::File, |s| s.secret_store);
    checks.extend(secrets_check_here(store));
    let checks = crate::said(checks);
    if json {
        println!("{}", serde_json::json!({ "ok": !failed(&checks), "checks": checks }));
    } else {
        for line in lines(&checks) {
            println!("{line}");
        }
    }
    if failed(&checks) { 1 } else { 0 }
}

/// How this machine keeps secrets: in the operating system's keychain, or in the file store, which is sealed by `systemd-creds`
/// (Linux) or protected by Windows DPAPI (Windows) where it can be, and else plain owner-only files, and why.
fn secrets_check_here(store: crate::settings::SecretStore) -> Option<Check> {
    if store == crate::settings::SecretStore::Keychain {
        return Some(check("secrets", Level::Ok, "headless entries are in the operating system's keychain", None));
    }
    let sealing = agentmux_srv_core::identity::secret_sealing::probe_this_machine();
    let tpm2 = if cfg!(target_os = "linux") { tpm2_answer() } else { None };
    Some(secrets_check(&sealing, tpm2.as_deref()))
}

/// What `systemd-analyze has-tpm2` prints (yes, partial or no), when it can be run.
fn tpm2_answer() -> Option<String> {
    let out = std::process::Command::new("systemd-analyze").arg("has-tpm2").no_window().output().ok()?;
    String::from_utf8_lossy(&out.stdout).lines().next().map(|l| l.trim().to_string()).filter(|l| !l.is_empty())
}

fn secrets_check(sealing: &agentmux_srv_core::identity::secret_sealing::Sealing, tpm2: Option<&str>) -> Check {
    use agentmux_srv_core::identity::secret_dpapi::Scope;
    use agentmux_srv_core::identity::secret_sealing::Sealing;
    let tpm = tpm2.map_or(String::new(), |t| format!(" (TPM2: {t})"));
    let detail = match sealing {
        Sealing::Sealed => format!("headless entries are sealed by systemd-creds{tpm}"),
        Sealing::Dpapi(Scope::User) => "headless entries are protected by Windows DPAPI: only this account on this machine can open them".to_string(),
        Sealing::Dpapi(Scope::Machine) => "headless entries are protected by Windows DPAPI for this machine: any account on it can open them, a copy elsewhere cannot".to_string(),
        Sealing::Plain(why) => format!("systemd-creds is not usable ({why}){tpm}: entries are sealed with the Vault key once it is read, and are owner-only files until then"),
        Sealing::FilesOnly(why) => format!("no system sealing here ({why}): entries are sealed with the Vault key once it is read, and are owner-only files until then"),
    };
    check("secrets", Level::Ok, detail, None)
}

pub fn evaluate(f: &Facts) -> Vec<Check> {
    let mut out = Vec::new();
    let supported = (matches!(f.os, "linux" | "macos") && matches!(f.arch, "x86_64" | "aarch64")) || (f.os == "windows" && f.arch == "x86_64");
    out.push(if supported {
        check("platform", Level::Ok, format!("{} {}", f.os, f.arch), None)
    } else {
        check("platform", Level::Fail, format!("{} {} is not in a package (Linux and macOS on x86_64 and arm64, Windows on x86_64)", f.os, f.arch), Some("use one of those machines, or the container image"))
    });
    for (what, found, flag) in [("server program", &f.srv, "--srv-bin"), ("web UI", &f.web, "--web-dir")] {
        out.push(match found {
            Ok(path) => check("install", Level::Ok, format!("{what}: {}", path.display()), None),
            Err(e) => check("install", Level::Fail, e.clone(), Some(&format!("reinstall AgentMux, or name it with {flag}"))),
        });
    }
    out.push(match &f.folders {
        Ok(()) => check("folders", Level::Ok, "the channel's folders are writable", None),
        Err(e) => check("folders", Level::Fail, e.clone(), Some("make the folder writable by this user (its owner and mode), then run this again")),
    });
    out.push(match f.free_bytes {
        None => check("disk", Level::Warn, "cannot read the free space", None),
        Some(b) if b < 200 * MIB => check("disk", Level::Fail, format!("{} MiB free", b / MIB), Some("free space: agent work and the databases of AgentMux Headless are written here")),
        Some(b) if b < 1024 * MIB => check("disk", Level::Warn, format!("{} MiB free", b / MIB), Some("free some space soon")),
        Some(b) => check("disk", Level::Ok, format!("{:.1} GiB free", b as f64 / (1024.0 * MIB as f64)), None),
    });
    out.push(match f.key_mode {
        None => check("key file", Level::Ok, "none yet (AgentMux Headless makes it at its first start, owner-only)", None),
        Some(mode) if mode & 0o077 != 0 => check("key file", Level::Fail, format!("the key file is readable by others (mode {:o})", mode & 0o777), Some("chmod 600 the file named in `agentmux status`, then `agentmux restart`")),
        Some(_) => check("key file", Level::Ok, "owner-only", None),
    });
    out.push(match (&f.running, f.answering, f.port_free) {
        // Another port than the running server's is asked for, and it cannot be had.
        (Some(s), _, Some(false)) if s.web_port != f.port => check("port", Level::Fail, format!("port {} or {} is in use by another program", f.port, f.port.saturating_add(1)), Some("choose another with `agentmux setup --port <port>`")),
        (Some(s), true, _) => check("port", Level::Ok, format!("AgentMux Headless answers on port {}", s.web_port), None),
        (Some(s), false, _) => check("port", Level::Warn, format!("AgentMux Headless (pid {}) is running but does not answer on port {} yet", s.pid, s.web_port), Some("wait a moment, then `agentmux logs`")),
        (None, _, Some(true)) => check("port", Level::Ok, format!("ports {} and {} are free", f.port, f.port + 1), None),
        (None, _, Some(false)) => check("port", Level::Fail, format!("port {} or {} is in use by another program", f.port, f.port + 1), Some("choose another with `agentmux setup --port <port>`")),
        (None, _, None) => check("port", Level::Warn, "not checked", None),
    });
    for (tool, found) in &f.tools {
        out.push(if *found {
            check("tools", Level::Ok, format!("{tool} found"), None)
        } else {
            check("tools", Level::Warn, format!("{tool} is not on the PATH"), Some("agent command-line tools are installed through npm: install Node.js and git with your package manager"))
        });
    }
    out.extend(node_version_check(f.node_version.as_deref()));
    match f.certs_found {
        Some(true) => out.push(check("certificates", Level::Ok, "the system's certificates are found", None)),
        Some(false) => out.push(check(
            "certificates",
            Level::Fail,
            agentmux_common::system_certs::NO_SYSTEM_CERTS,
            Some(agentmux_common::system_certs::NO_SYSTEM_CERTS_FIX),
        )),
        None => {}
    }
    if !f.missing_libs.is_empty() {
        out.push(check(
            "libraries",
            Level::Warn,
            format!("not found: {} (the agent tools link them)", f.missing_libs.join(", ")),
            Some("install them with your package manager (Debian and Ubuntu: `apt install libdbus-1-3 libxcb1`; Fedora: `dnf install dbus-libs libxcb`)"),
        ));
    }
    if let Some(b) = f.blocked.as_ref().filter(|_| f.running.is_none()) {
        // A warning, not a failure: this is the note of an earlier start, which may have cleared since (the other AgentMux
        // closed). `setup` stops on a failure before it starts the server, and the start is what finds out and clears it.
        // The desktop app running is its own refusal (one AgentMux per computer): nothing about versions or data.
        let (what, hint) = if b.desktop {
            (
                format!("the last start was refused: the AgentMux desktop app ({}) is running on this computer, and there is one AgentMux per computer", b.owner),
                "quit the desktop app, then run `agentmux start`".to_string(),
            )
        } else {
            (
                format!("the last start was refused: {} is using it, and this version's data needs preparing first", b.owner),
                format!("close {} and run `agentmux start`, or update one of the two so both are the same version", b.owner),
            )
        };
        out.push(check("shared folder", Level::Warn, what, Some(&hint)));
    }
    if let Some(s) = &f.running {
        if s.version != f.installed_version {
            out.push(check("version", Level::Warn, format!("running {}, installed {}", s.version, f.installed_version), Some("`agentmux restart` runs the installed version")));
        }
    }
    if let Some(folders) = &f.install_folders {
        out.push(install_folders_check(folders, f.installed_version));
    }
    if let Some(w) = &f.windows_service {
        out.push(windows_service_check(w, f.installed_version));
    }
    out.extend(f.lan_firewall.as_ref().and_then(|s| lan_firewall_check(s, f.port)));
    // A computer whose Headless is a Windows service is not told to set up a login service as well.
    if f.windows_service.is_none() || f.service_installed {
        out.push(login_service_check(f));
    }
    out
}

/// The login service (a systemd unit, a launchd agent or the logon task), judged by its file.
fn login_service_check(f: &Facts) -> Check {
    match (f.service_installed, f.service_names_exe) {
        (false, _) => check("service", Level::Ok, "none: AgentMux Headless runs only when you start it", Some("`agentmux setup --service` starts it at every login")),
        (true, Some(false)) => check("service", Level::Warn, "the service runs a different install of this command", Some("`agentmux setup --service` points it at this one")),
        (true, _) => check("service", Level::Ok, "installed, and it runs this install", None),
    }
}

/// The least Node.js any agent of the new-agent panel asks for: the lowest `minVersion` in
/// `frontend/app/view/agent/providers/catalog.ts` (a test keeps the two the same). Some agents ask for more.
pub const NODE_MIN: &str = "20.0.0";

/// `v22.1.0` or `22.1.0` as numbers; `None` for anything else.
pub(super) fn parse_version(text: &str) -> Option<(u64, u64, u64)> {
    let mut parts = text.trim().trim_start_matches('v').split('.');
    let mut next = || parts.next()?.split(['-', '+']).next()?.parse::<u64>().ok();
    Some((next()?, next()?, next()?))
}

/// What the installed Node.js comes to against the one the panel asks for; nothing when it is not known.
fn node_version_check(found: Option<&str>) -> Option<Check> {
    let found = found?.trim();
    let have = parse_version(found)?;
    let need = parse_version(NODE_MIN)?;
    let shown = found.trim_start_matches('v');
    Some(if have >= need {
        check("node version", Level::Ok, format!("Node.js {shown}; the new-agent panel needs at least {NODE_MIN}, and some agents need a newer one"), None)
    } else {
        check(
            "node version",
            Level::Warn,
            format!("Node.js {shown} is older than the {NODE_MIN} that is the least any agent in the new-agent panel needs"),
            Some(&format!("install Node.js {NODE_MIN} or newer (nodejs.org, or your package manager's NodeSource repository), then run this again")),
        )
    })
}

/// `node --version`, when node is on the PATH and answers.
pub fn node_version() -> Option<String> {
    if !on_path("node") {
        return None;
    }
    let out = std::process::Command::new("node").arg("--version").no_window().stdin(std::process::Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string()).filter(|v| !v.is_empty())
}

/// Is any check a failure?
pub fn failed(checks: &[Check]) -> bool {
    checks.iter().any(|c| c.level == Level::Fail)
}

/// The checks as lines for a terminal.
pub fn lines(checks: &[Check]) -> Vec<String> {
    checks
        .iter()
        .map(|c| {
            let tag = match c.level {
                Level::Ok => "ok  ",
                Level::Warn => "warn",
                Level::Fail => "FAIL",
            };
            match &c.fix {
                Some(fix) if c.level != Level::Ok => format!("{tag} {}: {}\n       -> {fix}", c.name, c.detail),
                _ => format!("{tag} {}: {}", c.name, c.detail),
            }
        })
        .collect()
}

/// Where the system keeps its certificates on Linux: bundle files and folders of certificate files (the places the
/// platform verifier reads).
const CERT_FILES: &[&str] = &[
    "/etc/ssl/certs/ca-certificates.crt",
    "/etc/pki/tls/certs/ca-bundle.crt",
    "/etc/ssl/ca-bundle.pem",
    "/etc/pki/tls/cacert.pem",
    "/etc/ssl/cert.pem",
    "/usr/local/share/certs/ca-root-nss.crt",
    "/etc/pki/ca-trust/extracted/pem/tls-ca-bundle.pem",
    "/etc/certs/ca-certificates.crt",
];
const CERT_DIRS: &[&str] = &["/etc/ssl/certs", "/etc/pki/tls/certs", "/usr/local/share/certs", "/etc/pki/ca-trust/extracted/pem/directory-hash", "/var/ssl/certs"];

/// Are there system certificates on this Linux machine? `None` elsewhere.
pub fn system_certs_found() -> Option<bool> {
    cfg!(target_os = "linux").then(|| certs_present(std::env::var_os("SSL_CERT_FILE"), std::env::var_os("SSL_CERT_DIR"), CERT_FILES, CERT_DIRS))
}

/// The environment's bundle or folder counts first, then the usual places; a folder counts when it holds something.
fn certs_present(env_file: Option<std::ffi::OsString>, env_dir: Option<std::ffi::OsString>, files: &[&str], dirs: &[&str]) -> bool {
    let is_file = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.is_file() && m.len() > 0);
    let has_entries = |p: &Path| std::fs::read_dir(p).is_ok_and(|mut d| d.next().is_some());
    env_file.is_some_and(|f| is_file(Path::new(&f)))
        || env_dir.is_some_and(|d| std::env::split_paths(&d).any(|p| has_entries(&p)))
        || files.iter().any(|f| is_file(Path::new(f)))
        || dirs.iter().any(|d| has_entries(Path::new(d)))
}

/// The shared libraries `agentmux-mcp` links that cannot be found in the usual library folders (Linux only).
pub fn missing_libs() -> Vec<&'static str> {
    if !cfg!(target_os = "linux") {
        return Vec::new();
    }
    let mut dirs: Vec<PathBuf> = ["/lib", "/lib64", "/usr/lib", "/usr/lib64", "/usr/local/lib"].iter().map(PathBuf::from).collect();
    for base in ["/lib", "/usr/lib"] {
        if let Ok(entries) = std::fs::read_dir(base) {
            dirs.extend(entries.flatten().map(|e| e.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.ends_with("-linux-gnu"))));
        }
    }
    ["libdbus-1.so.3", "libxcb.so.1"].into_iter().filter(|lib| !dirs.iter().any(|d| d.join(lib).exists())).collect()
}

/// Is `name` an executable file in a folder of the PATH?
pub fn on_path(name: &str) -> bool {
    let Some(path) = std::env::var_os("PATH") else { return false };
    let suffixes: &[&str] = if cfg!(windows) { &[".exe", ".cmd", ".bat", ""] } else { &[""] };
    std::env::split_paths(&path).any(|dir| suffixes.iter().any(|s| dir.join(format!("{name}{s}")).is_file()))
}

/// Can the port and the one after it be bound on the loopback address now?
pub fn ports_free(port: u16) -> bool {
    let Some(next) = port.checked_add(1) else { return false };
    [port, next].iter().all(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok())
}

/// [`ports_free`] for a port the person asks for: a running server's own two ports are not another program's, so they are
/// not looked at. `None` when both are its own.
pub fn port_free_for(port: u16, ours: Option<[u16; 2]>) -> Option<bool> {
    let Some(next) = port.checked_add(1) else { return Some(false) };
    let others: Vec<u16> = [port, next].into_iter().filter(|p| !ours.is_some_and(|o| o.contains(p))).collect();
    (!others.is_empty()).then(|| others.iter().all(|p| std::net::TcpListener::bind(("127.0.0.1", *p)).is_ok()))
}

/// Can this folder be written? A file is made and removed.
pub fn writable(dir: &Path) -> Result<(), String> {
    let probe = dir.join(".agentmux-write-test");
    std::fs::write(&probe, b"").map_err(|e| format!("cannot write in {}: {e}", dir.display()))?;
    let _ = std::fs::remove_file(&probe);
    Ok(())
}

/// The permission bits of a file (Unix); `None` when there is no such file or no bits to read.
pub fn mode_of(path: &Path) -> Option<u32> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(path).ok().map(|m| m.permissions().mode())
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_secrets_line_says_which_way_the_file_store_keeps_them() {
        use agentmux_srv_core::identity::secret_sealing::Sealing;
        let sealed = secrets_check(&Sealing::Sealed, Some("yes"));
        assert_eq!((sealed.level, sealed.detail.as_str()), (Level::Ok, "headless entries are sealed by systemd-creds (TPM2: yes)"));
        let plain = secrets_check(&Sealing::Plain("systemd 255 is older than 256, which added --user".into()), None);
        assert!(plain.detail.starts_with("systemd-creds is not usable (systemd 255") && plain.detail.contains("sealed with the Vault key"));
        use agentmux_srv_core::identity::secret_dpapi::Scope;
        let user = secrets_check(&Sealing::Dpapi(Scope::User), None);
        assert!(user.detail.starts_with("headless entries are protected by Windows DPAPI: only this account"));
        let machine = secrets_check(&Sealing::Dpapi(Scope::Machine), None);
        assert!(machine.detail.contains("any account on it can open them"));
        let files = secrets_check(&Sealing::FilesOnly("no sealing".into()), None);
        assert_eq!(files.level, Level::Ok);
        assert!(files.detail.starts_with("no system sealing here (no sealing)") && files.detail.contains("sealed with the Vault key"));
    }

    fn good() -> Facts {
        Facts {
            os: "linux",
            arch: "x86_64",
            srv: Ok("/i/bin/agentmux-srv".into()),
            web: Ok("/i/web".into()),
            folders: Ok(()),
            free_bytes: Some(50 * 1024 * MIB),
            key_mode: Some(0o100600),
            port: 7380,
            running: None,
            answering: false,
            port_free: Some(true),
            tools: vec![("node", true), ("npm", true), ("git", true)],
            missing_libs: vec![],
            certs_found: Some(true),
            installed_version: "0.60.26",
            node_version: None,
            blocked: None,
            service_installed: false,
            service_names_exe: None,
            windows_service: None,
            install_folders: None,
            lan_firewall: None,
        }
    }

    #[test]
    fn a_missing_firewall_rule_is_a_warning_with_the_one_command_and_never_a_failure() {
        use agentmux_lan_firewall::Status;
        let with = |status| evaluate(&Facts { lan_firewall: Some(status), ..good() });
        assert_eq!(level_of(&with(Status::Open), "lan firewall"), vec![Level::Ok]);
        let missing = with(Status::NeedsSetup);
        assert_eq!(level_of(&missing, "lan firewall"), vec![Level::Warn]);
        assert!(!failed(&missing));
        let fix = missing.iter().find(|c| c.name == "lan firewall").and_then(|c| c.fix.clone()).unwrap_or_default();
        // The command names the server's ports, and the warning says which are not open.
        assert!(fix.contains("--configure-lan-firewall --lan-tcp-ports 7380,7381"), "{fix}");
        assert!(missing.iter().any(|c| c.name == "lan firewall" && c.detail.contains("7380,7381")), "{missing:?}");
        assert_eq!(level_of(&with(Status::Managed), "lan firewall"), vec![Level::Warn]);
        assert_eq!(level_of(&with(Status::Unknown("x".into())), "lan firewall"), vec![Level::Warn]);
        assert!(level_of(&with(Status::NotWindows), "lan firewall").is_empty(), "nothing to say where there is no Windows Firewall");
        assert!(level_of(&evaluate(&good()), "lan firewall").is_empty(), "not asked, not said");
    }

    fn level_of(checks: &[Check], name: &str) -> Vec<Level> {
        checks.iter().filter(|c| c.name == name).map(|c| c.level).collect()
    }

    #[test]
    fn the_versions_line_says_the_size_the_count_and_the_previous_version() {
        let folders = InstallFolders { base: "/h/.agentmux/headless".into(), bytes: 412 * MIB, versions: vec!["0.60.56".into(), "0.60.57".into()], previous: Some("0.60.56".into()), behind: vec![] };
        let line = install_folders_check(&folders, "0.60.57");
        assert_eq!(line.level, Level::Ok);
        assert!(line.detail.contains("2 version folders (412 MiB)") && line.detail.contains("previous version is 0.60.56"), "{}", line.detail);
        let none = InstallFolders { previous: None, versions: vec!["0.60.57".into()], bytes: 3 * 1024 * MIB, ..folders.clone() };
        let line = install_folders_check(&none, "0.60.57");
        assert!(line.detail.contains("1 version folder (3.0 GiB)") && line.detail.contains("none yet"), "{}", line.detail);
    }

    #[test]
    fn another_instance_on_an_older_version_is_a_warning_with_the_command_that_moves_it() {
        let folders = InstallFolders { base: "/h/.agentmux/headless".into(), bytes: MIB, versions: vec!["0.60.54".into(), "0.60.57".into()], previous: Some("0.60.54".into()), behind: vec![("work".into(), "0.60.54".into())] };
        let line = install_folders_check(&folders, "0.60.57");
        assert_eq!(line.level, Level::Warn);
        assert!(line.detail.contains("work runs 0.60.54") && line.fix.as_deref().is_some_and(|f| f.contains("--channel work restart")), "{line:?}");
        let facts = Facts { install_folders: Some(folders), ..good() };
        assert_eq!(level_of(&evaluate(&facts), "versions"), [Level::Warn]);
        assert!(level_of(&evaluate(&good()), "versions").is_empty(), "a program that is not an install says nothing about versions");
    }

    #[test]
    fn the_install_is_found_from_where_the_program_is_and_its_folders_are_counted() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("headless");
        for v in ["0.60.56", "0.60.57"] {
            std::fs::create_dir_all(base.join(v).join("bin")).unwrap();
            std::fs::write(base.join(v).join("bin").join("agentmux"), vec![0u8; 1000]).unwrap();
        }
        std::fs::create_dir_all(base.join("upgrade")).unwrap();
        std::fs::write(base.join("upgrade").join("previous"), "0.60.56\n").unwrap();
        let channels = dir.path().join("channels");
        std::fs::create_dir_all(channels.join("headless")).unwrap();
        let exe = base.join("0.60.57").join("bin").join("agentmux");
        assert!(install_folders(Some(&exe), &channels.join("headless"), "0.60.57").is_none(), "no `current` link: not an install this knows");
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(base.join("0.60.57"), base.join("current")).unwrap();
            let found = install_folders(Some(&exe), &channels.join("headless"), "0.60.57").unwrap();
            assert_eq!((found.versions.as_slice(), found.previous.as_deref(), found.bytes >= 2000), (&["0.60.56".to_string(), "0.60.57".to_string()][..], Some("0.60.56"), true));
        }
        assert!(install_folders(None, &channels.join("headless"), "0.60.57").is_none());
    }

    fn running(version: &str) -> ServerState {
        ServerState { pid: 9, version: version.into(), channel: "headless".into(), web_port: 7380, ws_port: 7381, started_unix: 0, key_file: "/k".into(), data_dir: "/d".into(), srv: "/s".into(), secret_store: None, public_origin: None, supervisor: None }
    }

    #[test]
    fn a_good_machine_has_nothing_to_fix() {
        let checks = evaluate(&good());
        assert!(!failed(&checks));
        assert!(checks.iter().all(|c| c.level == Level::Ok), "{checks:?}");
    }

    #[test]
    fn only_the_packaged_platforms_are_supported() {
        for (os, arch, ok) in [("linux", "x86_64", true), ("linux", "aarch64", true), ("macos", "aarch64", true), ("macos", "x86_64", true), ("windows", "x86_64", true), ("windows", "aarch64", false), ("linux", "riscv64", false), ("freebsd", "x86_64", false)] {
            let facts = Facts { os, arch, ..good() };
            assert_eq!(level_of(&evaluate(&facts), "platform"), vec![if ok { Level::Ok } else { Level::Fail }], "{os} {arch}");
        }
    }

    #[test]
    fn a_missing_program_or_web_ui_is_a_failure_with_a_way_out() {
        let facts = Facts { srv: Err("the server program is not at /i/bin".into()), web: Err("no web".into()), ..good() };
        let checks = evaluate(&facts);
        assert!(failed(&checks));
        let fixes: Vec<_> = checks.iter().filter(|c| c.level == Level::Fail).filter_map(|c| c.fix.clone()).collect();
        assert!(fixes.iter().any(|f| f.contains("--srv-bin")) && fixes.iter().any(|f| f.contains("--web-dir")), "{fixes:?}");
    }

    #[test]
    fn disk_warns_under_a_gibibyte_and_fails_under_two_hundred_mebibytes() {
        for (free, want) in [(Some(5 * 1024 * MIB), Level::Ok), (Some(1024 * MIB), Level::Ok), (Some(1023 * MIB), Level::Warn), (Some(200 * MIB), Level::Warn), (Some(199 * MIB), Level::Fail), (None, Level::Warn)] {
            let facts = Facts { free_bytes: free, ..good() };
            assert_eq!(level_of(&evaluate(&facts), "disk"), vec![want], "{free:?}");
        }
    }

    #[test]
    fn a_key_file_others_can_read_is_a_failure() {
        for (mode, want) in [(None, Level::Ok), (Some(0o100600), Level::Ok), (Some(0o100400), Level::Ok), (Some(0o100640), Level::Fail), (Some(0o100604), Level::Fail), (Some(0o100666), Level::Fail)] {
            let facts = Facts { key_mode: mode, ..good() };
            assert_eq!(level_of(&evaluate(&facts), "key file"), vec![want], "{mode:?}");
        }
    }

    #[test]
    fn the_port_is_judged_by_whether_the_server_runs() {
        let busy = Facts { port_free: Some(false), ..good() };
        assert_eq!(level_of(&evaluate(&busy), "port"), vec![Level::Fail]);
        let ours = Facts { running: Some(running("0.60.26")), answering: true, port_free: Some(false), ..good() };
        assert_eq!(level_of(&evaluate(&ours), "port"), vec![Level::Ok], "its own port in use is not a problem");
        let stuck = Facts { running: Some(running("0.60.26")), answering: false, ..good() };
        assert_eq!(level_of(&evaluate(&stuck), "port"), vec![Level::Warn]);
    }

    /// `setup --port` while a server runs: the port asked for is looked at, the running server's own two are not (#51461).
    #[test]
    fn a_port_asked_for_while_the_server_runs_is_looked_at() {
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let taken = held.local_addr().unwrap().port();
        assert_eq!(port_free_for(taken, Some([7380, 7381])), Some(false), "another program holds it");
        assert_eq!(port_free_for(taken, None), Some(false));
        assert_eq!(port_free_for(7380, Some([7380, 7381])), None, "the server's own ports are not another program's");

        let asked = Facts { running: Some(running("0.60.26")), answering: true, port: 7500, port_free: Some(false), ..good() };
        assert_eq!(level_of(&evaluate(&asked), "port"), vec![Level::Fail]);
    }

    /// A server started on a port of its own: `doctor` judges that port, not the saved one another program may hold.
    #[test]
    fn with_no_port_asked_the_running_server_is_judged_on_its_own() {
        let saved = || Ok::<u16, String>(7380);
        assert_eq!(judged_port(None, Some(7500), saved), Ok(7500));
        assert_eq!(judged_port(Some(7600), Some(7500), saved), Ok(7600));
        assert_eq!(judged_port(None, None, saved), Ok(7380));
        let server = ServerState { web_port: 7500, ws_port: 7501, ..running("0.60.26") };
        let facts = Facts { running: Some(server), answering: true, port: 7500, port_free: None, ..good() };
        assert_eq!(level_of(&evaluate(&facts), "port"), vec![Level::Ok]);
    }

    #[test]
    fn a_machine_with_no_certificates_fails_and_names_the_package() {
        let mut f = good();
        f.certs_found = Some(false);
        let checks = evaluate(&f);
        assert_eq!(level_of(&checks, "certificates"), vec![Level::Fail]);
        assert!(failed(&checks));
        assert!(lines(&checks).iter().any(|l| l.contains("ca-certificates") && l.contains("SSL_CERT_FILE")));
        f.certs_found = None;
        assert!(level_of(&evaluate(&f), "certificates").is_empty(), "macOS and Windows have their own store: nothing is said");
    }

    #[test]
    fn certificates_are_found_by_the_environment_a_bundle_or_a_folder_with_something_in_it() {
        let dir = tempfile::tempdir().unwrap();
        let bundle = dir.path().join("bundle.pem");
        let empty_bundle = dir.path().join("empty.pem");
        let folder = dir.path().join("certs");
        let empty_folder = dir.path().join("none");
        std::fs::write(&bundle, b"-----BEGIN CERTIFICATE-----").unwrap();
        std::fs::write(&empty_bundle, b"").unwrap();
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.pem"), b"x").unwrap();
        std::fs::create_dir_all(&empty_folder).unwrap();
        let (b, e, d, n) = (bundle.to_str().unwrap(), empty_bundle.to_str().unwrap(), folder.to_str().unwrap(), empty_folder.to_str().unwrap());
        assert!(!certs_present(None, None, &[e, "/nonexistent/x"], &[n, "/nonexistent"]), "an empty bundle and an empty folder are no store");
        assert!(certs_present(None, None, &[b], &[]));
        assert!(certs_present(None, None, &[], &[d]));
        assert!(certs_present(Some(b.into()), None, &[], &[]), "SSL_CERT_FILE");
        assert!(certs_present(None, Some(d.into()), &[], &[]), "SSL_CERT_DIR");
        assert!(!certs_present(Some("/nonexistent".into()), None, &[], &[]));
    }

    #[test]
    fn a_missing_library_is_a_warning_that_names_the_packages() {
        let mut f = good();
        f.missing_libs = vec!["libdbus-1.so.3"];
        let checks = evaluate(&f);
        assert_eq!(level_of(&checks, "libraries"), vec![Level::Warn]);
        assert!(!failed(&checks));
        assert!(lines(&checks).iter().any(|l| l.contains("libdbus-1.so.3") && l.contains("libdbus-1-3")));
        assert!(level_of(&evaluate(&good()), "libraries").is_empty(), "nothing missing, nothing said");
    }

    #[test]
    fn a_missing_tool_is_a_warning_not_a_failure() {
        let facts = Facts { tools: vec![("node", false), ("npm", false), ("git", true)], ..good() };
        let checks = evaluate(&facts);
        assert!(!failed(&checks));
        assert_eq!(level_of(&checks, "tools"), vec![Level::Warn, Level::Warn, Level::Ok]);
    }

    #[test]
    fn a_server_older_than_the_install_is_said_so() {
        let facts = Facts { running: Some(running("0.60.20")), answering: true, ..good() };
        assert_eq!(level_of(&evaluate(&facts), "version"), vec![Level::Warn]);
        let same = Facts { running: Some(running("0.60.26")), answering: true, ..good() };
        assert!(level_of(&evaluate(&same), "version").is_empty());
    }

    #[test]
    fn a_start_refused_beside_another_version_is_a_warning_that_says_what_to_do_and_never_stops_setup() {
        let blocked = crate::state::Blocked { owner: "AgentMux 0.60.27 (stable)".into(), reason: "29 migration(s) pending".into(), version: "0.60.28".into(), since_unix: 1, desktop: false };
        let facts = Facts { blocked: Some(blocked.clone()), ..good() };
        let checks = evaluate(&facts);
        assert_eq!(level_of(&checks, "shared folder"), vec![Level::Warn]);
        // `setup` refuses to go on after a failure; the note is the last start's, and the next start clears or renews it.
        assert!(!failed(&checks), "a remembered refusal must not stop setup from retrying");
        let text = lines(&checks).join("\n");
        assert!(text.contains("the last start was refused: AgentMux 0.60.27 (stable) is using it") && text.contains("-> close AgentMux 0.60.27 (stable) and run `agentmux start`"), "{text}");
        // A server that is running again has no refusal to report.
        let up = Facts { blocked: Some(blocked), running: Some(running("0.60.26")), answering: true, ..good() };
        assert!(level_of(&evaluate(&up), "shared folder").is_empty());
    }

    #[test]
    fn a_start_refused_beside_the_desktop_app_says_so_and_not_that_data_needs_preparing() {
        let blocked = crate::state::Blocked { owner: "AgentMux 0.60.65 (stable)".into(), reason: String::new(), version: "0.60.65".into(), since_unix: 1, desktop: true };
        let checks = evaluate(&Facts { blocked: Some(blocked), ..good() });
        assert_eq!(level_of(&checks, "shared folder"), vec![Level::Warn]);
        assert!(!failed(&checks), "a remembered refusal must not stop setup from retrying");
        let text = lines(&checks).join("\n");
        assert!(text.contains("the AgentMux desktop app (AgentMux 0.60.65 (stable)) is running on this computer") && text.contains("-> quit the desktop app, then run `agentmux start`"), "{text}");
        assert!(!text.contains("needs preparing") && !text.contains("same version"), "{text}");
    }

    #[test]
    fn a_node_older_than_the_panel_needs_is_a_warning_with_the_same_number() {
        let old = Facts { node_version: Some("v18.20.4".into()), ..good() };
        let checks = evaluate(&old);
        assert_eq!(level_of(&checks, "node version"), vec![Level::Warn]);
        let text = lines(&checks).join("\n");
        assert!(text.contains("Node.js 18.20.4 is older than the 20.0.0 that is the least any agent in the new-agent panel needs") && text.contains("install Node.js 20.0.0 or newer"), "{text}");
        for fine in ["v20.0.0", "v22.1.0", "v24.9.0", "23.0.0-nightly"] {
            let ok = Facts { node_version: Some(fine.into()), ..good() };
            assert_eq!(level_of(&evaluate(&ok), "node version"), vec![Level::Ok], "{fine}");
        }
        let none = Facts { node_version: Some("not a version".into()), ..good() };
        assert!(level_of(&evaluate(&none), "node version").is_empty(), "an answer that is no version says nothing");
        assert!(level_of(&evaluate(&good()), "node version").is_empty(), "no node, no version line");
    }

    #[test]
    fn the_minimum_node_is_the_one_the_agent_panel_names() {
        let catalog = std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../frontend/app/view/agent/providers/catalog.ts")).unwrap();
        let mut lowest: Option<(u64, u64, u64)> = None;
        for part in catalog.split("minVersion: \"").skip(1) {
            let version = part.split('"').next().unwrap_or("");
            if let Some(v) = parse_version(version) {
                lowest = Some(lowest.map_or(v, |l| l.min(v)));
            }
        }
        assert_eq!(lowest, parse_version(NODE_MIN), "the lowest Node.js catalog.ts asks for is no longer {NODE_MIN}: change NODE_MIN in doctor.rs with it");
    }

    #[test]
    fn a_service_of_another_install_is_a_warning() {
        let facts = Facts { service_installed: true, service_names_exe: Some(false), ..good() };
        assert_eq!(level_of(&evaluate(&facts), "service"), vec![Level::Warn]);
        let fine = Facts { service_installed: true, service_names_exe: Some(true), ..good() };
        assert_eq!(level_of(&evaluate(&fine), "service"), vec![Level::Ok]);
    }

    fn installed_service(state: &str, version: Option<&str>) -> WindowsService {
        WindowsService {
            name: "AgentMuxHeadless".into(),
            state: state.into(),
            account: r"NT SERVICE\AgentMuxHeadless".into(),
            expected_account: r"NT SERVICE\AgentMuxHeadless".into(),
            program: r"C:\Program Files\AgentMux\Headless\current\bin\agentmux.exe".into(),
            version: version.map(str::to_string),
            last_start: Some("2026-11-28 09:12".into()),
        }
    }

    fn windows_check(w: WindowsService) -> Check {
        let checks = evaluate(&Facts { windows_service: Some(w), ..good() });
        checks.into_iter().find(|c| c.name == "windows service").expect("a check for the service")
    }

    #[test]
    fn a_running_service_of_this_version_is_fine_and_says_its_state_account_program_and_last_start() {
        let c = windows_check(installed_service("running", Some("0.60.26")));
        assert_eq!(c.level, Level::Ok);
        for part in ["AgentMuxHeadless is running", r"NT SERVICE\AgentMuxHeadless", "Program Files", "last start 2026-11-28 09:12", "0.60.26"] {
            assert!(c.detail.contains(part), "{part} in {}", c.detail);
        }
        assert_eq!(c.fix, None);
    }

    #[test]
    fn a_stopped_service_a_service_of_another_version_and_another_account_are_warnings_with_the_command_that_fixes_each() {
        let stopped = windows_check(installed_service("stopped", Some("0.60.26")));
        assert_eq!((stopped.level, stopped.fix.as_deref().is_some_and(|f| f.contains("agentmux service start") && f.contains("Event Viewer"))), (Level::Warn, true));
        let older = windows_check(installed_service("running", Some("0.60.20")));
        assert_eq!(older.level, Level::Warn);
        assert!(older.detail.contains("This install is 0.60.26") && older.fix.as_deref().is_some_and(|f| f.contains("agentmux service update")), "{older:?}");
        let mut other = installed_service("running", Some("0.60.26"));
        other.account = "LocalSystem".into();
        let other = windows_check(other);
        assert_eq!(other.level, Level::Warn);
        assert!(other.detail.contains(r"should run as NT SERVICE\AgentMuxHeadless"), "{}", other.detail);
        // A version that cannot be read is not called old.
        assert_eq!(windows_check(installed_service("running", None)).level, Level::Ok);
    }

    #[test]
    fn a_computer_with_a_windows_service_is_not_told_to_set_up_a_login_service_too() {
        let with = evaluate(&Facts { windows_service: Some(installed_service("running", Some("0.60.26"))), ..good() });
        assert!(with.iter().all(|c| c.name != "service"), "{with:?}");
        let without = evaluate(&good());
        assert!(without.iter().any(|c| c.name == "service") && without.iter().all(|c| c.name != "windows service"));
        // A login service that is installed as well is still judged.
        let both = evaluate(&Facts { windows_service: Some(installed_service("running", Some("0.60.26"))), service_installed: true, service_names_exe: Some(false), ..good() });
        assert_eq!(level_of(&both, "service"), vec![Level::Warn]);
    }

    #[test]
    fn the_lines_show_a_way_out_only_where_there_is_something_to_fix() {
        let facts = Facts { free_bytes: Some(10 * MIB), ..good() };
        let text = lines(&evaluate(&facts)).join("\n");
        assert!(text.contains("FAIL disk: 10 MiB free\n       -> free space"), "{text}");
        assert!(text.contains("ok   platform: linux x86_64\n"), "{text}");
        assert!(!text.contains("ok   service: none: AgentMux Headless runs only when you start it\n       ->"), "an ok line carries no arrow: {text}");
    }

    #[test]
    fn the_machine_probes_answer_for_a_real_folder_and_a_taken_port() {
        let dir = tempfile::tempdir().unwrap();
        assert!(writable(dir.path()).is_ok());
        assert!(writable(&dir.path().join("missing")).is_err());
        assert!(!dir.path().join(".agentmux-write-test").exists());
        let held = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = held.local_addr().unwrap().port();
        assert!(!ports_free(port), "a port in use");
        drop(held);
        assert!(!on_path("agentmux-no-such-program-xyz"));
    }
}
