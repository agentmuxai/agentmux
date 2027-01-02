// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux`: run and manage the AgentMux server on this machine (a server with no desktop app,
//! whose UI is a browser on its own loopback address). SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI §4.1.
//!
//! The server runs on its own channel (`headless` unless `--channel` says otherwise), which gives it
//! its own data folder, lock and ports, so it can run beside a desktop AgentMux of the same person.
//! This command starts nothing of the server's own logic: `run` prepares the channel's data for this
//! version (`agentmux-srv migrate --prepare`) and becomes `agentmux-srv --headless`; `start` runs
//! `run` in the background; `stop` asks the server to shut down; `open` and `logout` are the browser
//! client of the server (`agentmux-srv open`, `agentmux-srv logout`), run for the server of this channel.
//!
//! Exit codes: 0 done, 1 the thing asked is not so (not running), 2 bad use, 3 could not do it.
//! Nothing here prints a key, a code or a token.

mod account;
mod browsers;
mod doctor;
mod first_run;
mod logs;
mod uninstall;
mod upgrade_apply;
mod channel;
mod vault_key;
mod keyring_probe;
mod launchd_app;
mod manager_program;
#[cfg(test)]
mod own_folder_test_init;
mod prepare_child;
mod process;
mod reach;
mod service;
mod settings;
mod setup;
mod state;
mod winevent;
// The service entry's parts that need no Windows (the names, the command line, what is told to the service manager) are also
// for the installer (`winsvc_*`); where the installer is not built, only the tests use some of them.
#[allow(dead_code)]
mod winservice;
#[cfg(windows)]
mod winsvc_apply;
mod winsvc_cli;
mod winsvc_files;
mod winsvc_plan;
mod winsvc_release;
#[cfg(windows)]
mod winsvc_report;
#[cfg(windows)]
mod winsvc_trust;
#[cfg(windows)]
mod winsvc_win;

use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use agentmux_common::win32::NoWindow;
use agentmux_common::{DataPaths, RuntimeMode};
use clap::{Args, Parser, Subcommand};

use settings::SecretStore;
use winsvc_cli::ServiceCmd;
use state::ServerState;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A line to the person on stderr, led by the program's name.
macro_rules! warn {
    ($($arg:tt)*) => { eprintln!("{}: {}", $crate::invoked_name(), $crate::say_as(&format!($($arg)*))) };
}

/// A line to the person on stdout, with the commands it names under the name they ran.
macro_rules! tell {
    ($($arg:tt)*) => { println!("{}", $crate::say_as(&format!($($arg)*))) };
}
mod setup_run;
mod update_cmd;
// Declared after the `warn!`/`tell!` macros above, so it can use them.
mod jekt;
mod cli_output;
mod refusal;
mod client;
mod logout_note;
mod status;
pub(crate) use cli_output::{fail, invoked_name, say_as};
const DEFAULT_CHANNEL: &str = "headless";
/// The environment variable that moves the whole data root (`channels/` and `shared/`) off `~/.agentmux`.
const HOME_VAR: &str = "AGENTMUX_HOME_OVERRIDE";
/// The server's key file name inside its data folder.
const KEY_FILE_NAME: &str = "srv-auth-key";
/// How long `start` waits for the server to answer, which includes preparing the data of a new version.
const START_WAIT: Duration = Duration::from_secs(120);
/// How long `stop` waits for the server to leave after it was asked to.
const STOP_WAIT: Duration = Duration::from_secs(30);

#[derive(Parser, Debug)]
#[command(name = "agentmux", version, about = "Run and manage AgentMux Headless on this machine")]
struct Cli {
    /// The server's channel: its own settings, log, ports, workspaces and windows, apart from a desktop AgentMux's. Agents, their
    /// memory, accounts and history are shared by every channel of this folder.
    #[arg(long, global = true, default_value = DEFAULT_CHANNEL)]
    channel: String,
    /// Keep everything in this folder instead of `~/.agentmux`: this server's own data, and the agents, accounts and
    /// history that servers on the same folder share. A server given a folder of its own shares nothing with the
    /// AgentMux on this machine. The login service made by `setup` carries the same folder.
    #[arg(long, global = true, value_name = "DIR")]
    home: Option<PathBuf>,
    #[command(subcommand)]
    command: Cmd,
}

#[derive(Args, Debug, Clone, Default)]
struct ServerArgs {
    /// The web port the browser opens (the websocket port is the next one). Default: the one `setup` kept, else 7380.
    #[arg(long, value_parser = clap::value_parser!(u16).range(1024..=65534))]
    port: Option<u16>,
    /// Where the server keeps secrets. Default: the one `setup` kept, else `file`.
    #[arg(long, value_enum)]
    secret_store: Option<SecretStore>,
    /// The address a browser reaches the server on when it is not the server's own: `http://127.0.0.1:<port>`.
    #[arg(long)]
    public_origin: Option<String>,
    /// The server program (default: `agentmux-srv` beside this command).
    #[arg(long, value_name = "FILE")]
    srv_bin: Option<PathBuf>,
    /// The built web UI (default: `web` beside the install's `bin` folder).
    #[arg(long, value_name = "DIR")]
    web_dir: Option<PathBuf>,
}

#[derive(Subcommand, Debug)]
enum Cmd {
    /// Run AgentMux Headless in this terminal (what a service runs): prepare this version's data, then become the server.
    Run(ServerArgs),
    /// Start AgentMux Headless in the background.
    Start(ServerArgs),
    /// Ask AgentMux Headless to shut down.
    Stop {
        /// End it at once if it has not left 30 seconds after being asked.
        #[arg(long)]
        force: bool,
    },
    /// Stop, then start.
    Restart(ServerArgs),
    /// The first-run choices: port, where secrets live, a service that starts it at login; then start it and open it in your browser.
    Setup(setup::SetupArgs),
    /// Check this machine for AgentMux Headless, and say what to do about each problem.
    Doctor {
        #[arg(long)]
        json: bool,
        /// Check this web port (the websocket port is the next one) instead of the one `setup` kept, else 7380. A server
        /// that is running is judged on the port it runs on.
        #[arg(long, value_parser = clap::value_parser!(u16).range(1024..=65534))]
        port: Option<u16>,
    },
    /// Is AgentMux Headless running, and where.
    Status {
        #[arg(long)]
        json: bool,
    },
    /// Open AgentMux in your browser: opens it at this server's address, then asks you to confirm in this terminal that it is the page you opened.
    Open {
        /// Print the one-time line for your own browser instead of opening one.
        #[arg(long)]
        print: bool,
        /// The address your browser reaches AgentMux Headless on, when it is not its own (the end of a tunnel).
        #[arg(long)]
        origin: Option<String>,
    },
    /// Disconnect every browser from this server; `open` connects one again.
    Logout,
    /// The browsers signed in to this server: each session's label and when it ends. `--end <label>` ends one.
    Sessions {
        /// End the one session this label names, instead of listing them.
        #[arg(long, value_name = "LABEL")]
        end: Option<String>,
    },
    /// The log of AgentMux Headless.
    Logs {
        /// How many of the last lines to show (50 when `--since` is not given).
        #[arg(long)]
        lines: Option<usize>,
        /// Only the lines written in the last while: a number and s, m, h or d (`30m`, `1h`).
        #[arg(long, value_name = "AGE")]
        since: Option<String>,
        /// Keep showing new lines until interrupted.
        #[arg(short, long)]
        follow: bool,
    },
    /// Upgrade this server to the latest release: shows what would happen, asks, restarts into the new version and says how it
    /// went. Without a running server it says how to update instead.
    Update {
        /// Only show what would happen; change nothing.
        #[arg(long)]
        check: bool,
        /// Do not ask first, for a script you start yourself. On Linux a scheduled job (cron, a timer) cannot upgrade the server.
        #[arg(long)]
        yes: bool,
        /// The release to install: only the latest, and only when it is newer than the running one.
        #[arg(long, value_name = "X.Y.Z")]
        version: Option<String>,
        /// Do not wait for agents to finish their turns.
        #[arg(long)]
        now: bool,
        /// Go back to the version that was current before the last upgrade, instead of upgrading.
        #[arg(long, conflicts_with = "version")]
        rollback: bool,
    },
    /// The AgentMux account of this server: whether one is connected, signing in through your browser, and signing out.
    Account(account::AccountArgs),
    /// Remove AgentMux Headless that the install command put here: its login service and its program folder.
    Uninstall {
        /// Also delete this channel's own folder: its settings, key and log, and the workspaces, windows, tabs and
        /// files it keeps, and any agents' folders inside it. Your agents, accounts and history are in the shared folder
        /// and are never removed.
        #[arg(long)]
        remove_data: bool,
        /// Do not ask before deleting with --remove-data.
        #[arg(long)]
        yes: bool,
    },
    /// Switch this install to another version and watch it come up (what the server starts when it upgrades itself).
    #[command(hide = true)]
    UpgradeApply {
        /// The plan the server wrote: `<install folder>/upgrade/plan.json`.
        plan: PathBuf,
    },
    /// Name the AgentMux Headless app in this install's launchd service, once (what the server starts after an upgrade from a version that had no app). macOS.
    #[command(hide = true)]
    ResponsibleApp {
        /// The install folder.
        #[arg(long)]
        base: PathBuf,
        /// The one-shot launchd job this runs in, which it takes away when it is done.
        #[arg(long)]
        job: String,
    },
    /// The version.
    Version {
        #[arg(long)]
        json: bool,
    },
    /// AgentMux Headless as a Windows service: install, uninstall, start, stop and status.
    // A Windows-only installer. On macOS and Linux the command still parses (a script may call it, and it refuses in
    // words there), but help does not offer it: a person on another OS has no Windows service to install (wish#72).
    #[cfg_attr(not(windows), command(hide = true))]
    Service {
        #[command(subcommand)]
        command: ServiceCmd,
    },
    /// Send a message to another agent, or read the messages waiting for you, through this instance.
    Jekt(jekt::JektArgs),
    /// Back up the Vault key to a `.vaultkey` file, or restore it from one (the key that unlocks the
    /// Vault and this machine's sealed keys, including its LAN/WAN identity and pins).
    VaultKey(vault_key::VaultKeyArgs),
    /// Copy accounts, agents, memory or Vault entries from another channel on this computer into this one, once.
    Channel(channel::ChannelArgs),
}

fn main() {
    // Rust ignores SIGPIPE, so `println!` panics when the reader has gone
    // (`agentmux status | head -1`). Restore the default disposition so a
    // closed pipe ends every subcommand quietly, as other Unix tools end.
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    // The Windows Firewall helper (`agentmux --configure-lan-firewall`, `--remove-lan-firewall`): the install and the uninstall
    // run it, and `agentmux doctor` names it. Answered before the command line is read, which has no such command.
    let args = with_server_ports(std::env::args().collect());
    if let Some(code) = agentmux_lan_firewall::run_if_requested(&args) {
        std::process::exit(code);
    }
    let cli = Cli::parse();
    let code = dispatch(cli);
    std::process::exit(code);
}

fn dispatch(cli: Cli) -> i32 {
    if let Cmd::Version { json } = cli.command {
        return cmd_version(&cli.channel, json);
    }
    // The installer's commands run no server and read no data folder of the person's: they take nothing from the environment
    // of the terminal or the data folders `context` prepares.
    if matches!(&cli.command, Cmd::Service { command } if !command.runs_the_server()) {
        let Cmd::Service { command } = cli.command else { unreachable!("matched above") };
        return winsvc_cli::manage(command, &cli.channel);
    }
    // Read before `context` takes the terminal's AgentMux variables out of the environment: an agent's terminal carries its id.
    let in_an_agents_terminal = std::env::var_os("AGENTMUX_AGENT_ID").is_some_and(|v| !v.is_empty());
    // Likewise for any pane, a person's terminal too.
    let in_a_pane = in_an_agents_terminal || std::env::var_os("AGENTMUX_BLOCKID").is_some_and(|v| !v.is_empty());
    // `jekt` never takes an identity from the environment; say so before `context` removes them.
    if matches!(&cli.command, Cmd::Jekt(_)) {
        jekt::warn_ignored_env();
    }
    let paths = match context(&cli.channel, cli.home.as_deref()) {
        Ok(p) => p,
        Err(e) => return fail(&e),
    };
    match cli.command {
        Cmd::Run(args) => cmd_run(&paths, &args, "agentmux setup --port <port>"),
        Cmd::Start(args) => cmd_start(&paths, &args),
        Cmd::Stop { force } => cmd_stop(&paths, force),
        Cmd::Restart(args) => cmd_restart(&paths, args, in_a_pane),
        Cmd::Setup(args) => setup_run::cmd_setup(&paths, &args),
        Cmd::Doctor { json, port } => doctor::command(&paths, json, port),
        Cmd::Status { json } => status::cmd_status(&paths, json),
        Cmd::Open { print, origin } => client::cmd_client(&paths, "open", &client::client_args(print, origin)),
        Cmd::Logout => client::cmd_client(&paths, "logout", &[]),
        Cmd::Sessions { end } => browsers::sessions(&paths, end.as_deref()),
        Cmd::Logs { lines, since, follow } => match since.as_deref().map(logs::parse_age).transpose() {
            Ok(age) => logs::cmd_logs(&paths, lines, age, follow),
            Err(e) => {
                warn!("logs --since: {e}");
                2
            }
        },
        Cmd::UpgradeApply { plan } => upgrade_apply::command(&paths, &plan),
        Cmd::ResponsibleApp { base, job } => launchd_app::command(&paths, &base, &job),
        Cmd::Update { check, yes, version, now, rollback } => update_cmd::cmd_update(&paths, &update_args(check, yes, version, now, rollback), check, in_an_agents_terminal),
        Cmd::Account(args) => account::cmd_account(&paths, &args),
        Cmd::Uninstall { remove_data, yes } => cmd_uninstall(&paths, remove_data, yes),
        Cmd::Version { .. } => unreachable!("answered above"),
        Cmd::Service { command } => winsvc_cli::dispatch(command, &paths),
        Cmd::Jekt(args) => jekt::cmd_jekt(&paths, args),
        Cmd::VaultKey(args) => vault_key::cmd_vault_key(&paths, &args),
        Cmd::Channel(args) => channel::cmd_channel(&paths, &args),
    }
}

impl ServerArgs {
    /// Any flag that says how the server is started.
    fn any(&self) -> bool {
        self.port.is_some() || self.secret_store.is_some() || self.public_origin.is_some() || self.srv_bin.is_some() || self.web_dir.is_some()
    }
}

/// With a service installed the server is started by the service from the saved settings, so flags given to `start`
/// or `restart` would be dropped without a word: refuse them, and say where they are changed.
fn service_ignores(paths: &DataPaths, args: &ServerArgs) -> Option<i32> {
    if !args.any() {
        return None;
    }
    service_here(paths)?;
    warn!("AgentMux starts from its service, which uses the saved settings, so these flags would be ignored. Change them with `agentmux setup` (for example `agentmux setup --port 7500`).");
    Some(2)
}

/// How `restart` is carried out. A pane's processes end with the server that holds them, so a command run in one must
/// not be the one that stops it: it would never get to starting it again.
#[derive(Debug, PartialEq, Eq)]
enum RestartWay {
    /// The service manager does it in one request, which it finishes whatever becomes of this command.
    Service,
    /// The server starts a `restart` of its own, outside its panes.
    Outside,
    /// Stop, then start.
    Here,
}

/// `service`: a service manager that restarts in one request (systemd, launchd; not the Windows logon task).
fn restart_way(service: bool, from_a_pane_of_a_running_server: bool) -> RestartWay {
    match (service, from_a_pane_of_a_running_server) {
        (true, _) => RestartWay::Service,
        (false, true) => RestartWay::Outside,
        (false, false) => RestartWay::Here,
    }
}

fn cmd_restart(paths: &DataPaths, args: ServerArgs, in_a_pane: bool) -> i32 {
    if let Some(code) = service_ignores(paths, &args) {
        return code;
    }
    let flags_given = args.any();
    // Saved settings are the choice when there are any; what the server runs with is kept only when setup never ran.
    let args = if settings::settings_path(&paths.instance_dir).exists() { args } else { restart_args(running(paths), args) };
    let service = service_here(paths).filter(|_| !cfg!(windows));
    match restart_way(service.is_some(), in_a_pane && running(paths).is_some()) {
        RestartWay::Service => {
            state::clear_blocked(&paths.instance_dir);
            match service.ok_or_else(|| "no service".to_string()).and_then(|home| service::control(&home, &paths.channel, "restart")) {
                Ok(()) => status::wait_for_server(paths, None),
                Err(e) => fail(&e),
            }
        }
        RestartWay::Outside if flags_given => fail("flags cannot be passed on from inside a pane: run this from a terminal outside AgentMux"),
        RestartWay::Outside => match client::run_client(paths, "restart", &[], true) {
            (0, _) => {
                println!("AgentMux is restarting. This terminal ends with it; AgentMux is back in a few seconds.");
                0
            }
            _ => fail("AgentMux could not start a restart from inside this pane, and stopping it from here would leave it off. Run `agentmux restart` from a terminal outside AgentMux."),
        },
        RestartWay::Here => match cmd_stop(paths, false) {
            0 => match cmd_start(paths, &args) {
                0 => 0,
                _ => {
                    warn!("AgentMux did not start; trying once more.");
                    cmd_start(paths, &args)
                }
            },
            code => code,
        },
    }
}

/// A restart keeps the port, secret store and public address the running server was started with unless a flag says
/// otherwise. The program is not kept: a restart runs the installed one, which is the point of restarting after an install.
fn restart_args(was: Option<ServerState>, mut args: ServerArgs) -> ServerArgs {
    if let Some(was) = was {
        args.port = args.port.or(Some(was.web_port));
        args.secret_store = args.secret_store.or(was.secret_store);
        args.public_origin = args.public_origin.or(was.public_origin);
    }
    args
}

/// The channel's paths. The environment of the shell this runs in is not trusted to say anything about
/// the server: a terminal inside a desktop AgentMux carries that instance's variables, which would
/// point the server at the desktop's data. Only the root override is kept, and `--home` sets it: the server this
/// starts and the programs it starts inherit it, so one folder holds all of it.
fn context(channel: &str, home: Option<&Path>) -> Result<DataPaths, String> {
    for (key, _) in std::env::vars_os() {
        if key.to_string_lossy().starts_with("AGENTMUX_") && key != HOME_VAR && key != agentmux_common::owner_only::KEY_READERS_ENV {
            std::env::remove_var(key);
        }
    }
    if let Some(home) = home {
        std::env::set_var(HOME_VAR, checked_home(home)?);
    }
    std::env::set_var("AGENTMUX_CHANNEL", channel);
    DataPaths::resolve(VERSION, &RuntimeMode::Installed).map_err(|e| format!("channel {channel:?}: {e}"))
}

/// The folder `--home` names, as a full path (a service and the server it starts have another working folder), and
/// one a service file can carry whole: no quote or line break in it.
fn checked_home(home: &Path) -> Result<PathBuf, String> {
    let text = home.to_string_lossy();
    if text.is_empty() || text.contains(['"', '\n', '\r']) {
        return Err(format!("--home {text:?} is not a folder name (it is empty, or has a quote or a line break in it)"));
    }
    std::path::absolute(home).map_err(|e| format!("--home {text:?}: {e}"))
}

/// The folder this run keeps everything in when it is not `~/.agentmux`: `--home`, or the root override in the
/// environment. A login service made by `setup` is given the same.
fn data_home_override() -> Option<PathBuf> {
    std::env::var_os(HOME_VAR).filter(|v| !v.is_empty()).map(PathBuf::from)
}

/// The flags `agentmux-srv update` takes, from this command's.
fn update_args(check: bool, yes: bool, version: Option<String>, now: bool, rollback: bool) -> Vec<String> {
    let flags = [(check, "--check"), (yes, "--yes"), (now, "--now"), (rollback, "--rollback")];
    let mut args: Vec<String> = flags.iter().filter(|(on, _)| *on).map(|(_, flag)| flag.to_string()).collect();
    if let Some(version) = version {
        args.extend(["--version".to_string(), version]);
    }
    args
}

/// This command's own folder, with links resolved: the install's `bin`.
fn exe_dir() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot find this command's own folder: {e}"))?;
    exe.parent().map(Path::to_path_buf).ok_or_else(|| "cannot find this command's own folder".to_string())
}

/// Make the channel's folders. On Windows, which has no folder modes, a channel folder that is new is limited to the person
/// first (the data and the key made inside it inherit that), and one that is not new must already be theirs alone: another
/// account of the computer being able to open it is refused, in words that name the folder and the command that fixes it.
fn ensure_channel_dirs(paths: &DataPaths) -> Result<(), String> {
    #[cfg(windows)]
    {
        use agentmux_common::owner_only;
        let dir = &paths.instance_dir;
        if !dir.exists() {
            if let Some(parent) = dir.parent() {
                std::fs::create_dir_all(parent).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            std::fs::create_dir(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
            owner_only::restrict_to_user(dir)?;
        }
        let key = paths.data_dir.join(KEY_FILE_NAME);
        for path in [dir.clone(), key] {
            if !path.exists() {
                continue;
            }
            // A service's key is also readable by the person who installed it (`service install`): not a stranger.
            let readers = owner_only::key_readers();
            let mut others = owner_only::others_who_can_open(&path)?;
            others.retain(|o| !owner_only::is_key_reader(&o.sid, &readers));
            if !others.is_empty() {
                let user = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
                    (Ok(domain), Ok(name)) if !domain.is_empty() && !name.is_empty() => format!("{domain}\\{name}"),
                    _ => "%USERNAME%".to_string(),
                };
                return Err(owner_only::refusal(&path, &others, &user));
            }
        }
    }
    paths.ensure_dirs().map_err(|e| format!("cannot create the channel's folders: {e}"))
}

/// `existing` with `dir` in front of it (once), so the helpers installed beside the server are found first.
fn path_with_dir(dir: Option<&Path>, existing: Option<std::ffi::OsString>) -> std::ffi::OsString {
    let existing = existing.unwrap_or_default();
    // An empty entry would mean the current folder: it is dropped.
    let rest = std::env::split_paths(&existing).filter(|p| !p.as_os_str().is_empty() && Some(p.as_path()) != dir);
    std::env::join_paths(dir.map(Path::to_path_buf).into_iter().chain(rest)).unwrap_or(existing)
}

fn find_srv_in(bin_dir: &Path, flag: Option<&Path>) -> Result<PathBuf, String> {
    let path = flag.map(Path::to_path_buf).unwrap_or_else(|| bin_dir.join(if cfg!(windows) { "agentmux-srv.exe" } else { "agentmux-srv" }));
    let wanted = if cfg!(windows) { "agentmux-srv.exe" } else { "agentmux-srv" };
    // Absolute, so the folder put first on the server's PATH is a real one and never the current folder.
    match path.canonicalize() {
        Ok(abs) if abs.is_file() => {
            // `status`, `stop` and `restart` find the server's process by this name; another name would leave it running unseen.
            if abs.file_name().is_some_and(|n| n == wanted) {
                Ok(abs)
            } else {
                Err(format!("the program that runs AgentMux Headless must be named {wanted} (it is found by that name), not {}", abs.display()))
            }
        }
        _ => Err(format!("the program that runs AgentMux Headless is not at {} (--srv-bin names another)", path.display())),
    }
}

fn find_web_in(bin_dir: &Path, flag: Option<&Path>) -> Result<PathBuf, String> {
    let candidates: Vec<PathBuf> = match flag {
        Some(dir) => vec![dir.to_path_buf()],
        None => vec![bin_dir.join("..").join("web"), bin_dir.join("web")],
    };
    candidates
        .iter()
        .find(|dir| dir.join("index.html").is_file())
        .map(|dir| dir.canonicalize().unwrap_or_else(|_| dir.clone()))
        .ok_or_else(|| format!("the built web UI (a folder with index.html) is not at {} (--web-dir names another)", candidates[0].display()))
}

/// The running server of this channel, by its record and its process.
fn running(paths: &DataPaths) -> Option<ServerState> {
    state::read(&paths.instance_dir).filter(|s| process::is_server(s.pid))
}

/// `agentmux --configure-lan-firewall` typed with no ports: the ones this person's server serves on are added, so that the rules
/// open them (the running server's, else the one `setup` kept). The elevated copy is given its ports and reads none, since it may
/// run as another account.
fn with_server_ports(mut args: Vec<String>) -> Vec<String> {
    use agentmux_lan_firewall::{CONFIGURE_FLAG, ELEVATED_FLAG, TCP_PORTS_FLAG};
    let has = |f: &str| args.iter().any(|a| a == f);
    if !has(CONFIGURE_FLAG) || has(TCP_PORTS_FLAG) || has(ELEVATED_FLAG) {
        return args;
    }
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let channel = value("--channel").unwrap_or_else(|| DEFAULT_CHANNEL.to_string());
    let Ok(paths) = context(&channel, value("--home").map(PathBuf::from).as_deref()) else { return args };
    let (web, ws) = running(&paths).map_or_else(
        || {
            let port = settings::read(&paths.instance_dir).map_or(settings::DEFAULT_PORT, |s| s.port);
            (port, port.saturating_add(1))
        },
        |s| (s.web_port, s.ws_port),
    );
    args.extend([TCP_PORTS_FLAG.to_string(), format!("{web},{ws}")]);
    args
}

/// The commit this build was made from (the release workflow sets AGENTMUX_COMMIT); `None` for a build that was not given one.
fn build_commit() -> Option<&'static str> {
    option_env!("AGENTMUX_COMMIT").filter(|c| !c.is_empty())
}

/// What `agentmux version` says: the version and channel, and the commit when the build has one.
fn version_line(name: &str, channel: &str, commit: Option<&str>) -> String {
    match commit {
        Some(commit) => format!("{name} {VERSION} (channel {channel}, commit {commit})"),
        None => format!("{name} {VERSION} (channel {channel})"),
    }
}

fn cmd_version(channel: &str, json: bool) -> i32 {
    let build = option_env!("BUILD_TIME").unwrap_or("dev");
    if json {
        println!("{}", serde_json::json!({ "version": VERSION, "channel": channel, "build": build, "commit": build_commit() }));
    } else {
        println!("{}", version_line(&invoked_name(), channel, build_commit()));
    }
    0
}

fn cmd_run(paths: &DataPaths, args: &ServerArgs, choose_port: &str) -> i32 {
    if let Err(e) = ensure_channel_dirs(paths) {
        return fail(&e);
    }
    if let Some(other) = running(paths).filter(|s| s.pid != std::process::id()) {
        warn!("AgentMux Headless is already running (pid {}) at {}", other.pid, other.url());
        return 1;
    }
    let bin_dir = match exe_dir() {
        Ok(d) => d,
        Err(e) => return fail(&e),
    };
    let (srv, web) = match (find_srv_in(&bin_dir, args.srv_bin.as_deref()), find_web_in(&bin_dir, args.web_dir.as_deref())) {
        (Ok(srv), Ok(web)) => (srv, web),
        (Err(e), _) | (_, Err(e)) => return fail(&e),
    };
    let settings = match settings::read(&paths.instance_dir) {
        Ok(s) => s,
        Err(e) => return fail(&e),
    };
    let port = args.port.unwrap_or(settings.port);
    let secret_store = args.secret_store.unwrap_or(settings.secret_store);
    let public_origin = args.public_origin.clone().or(settings.public_origin);
    if doctor::system_certs_found() == Some(false) {
        warn!("no system certificates found: its https requests will fail. Install the ca-certificates package, or run `agentmux doctor`.");
    }
    // One AgentMux per computer: a desktop app that runs here is asked before anything is prepared or started.
    if let Some(owner) = agentmux_srv_core::registry::shared_guard::desktop_beside_headless(&paths.state_dir) {
        return refused_beside_desktop(paths, &owner);
    }
    if let Err(code) = prepare_data(paths, &srv) {
        return code;
    }
    if prepare_child::PREPARING.stopping() {
        return 0;
    }
    if let Ok(exe) = stable_exe() {
        launchd_app::schedule_if_needed(paths, &exe, data_home_override().as_deref());
    }
    state::clear_blocked(&paths.instance_dir);
    // Before the record is written: whoever waits on it would take the other program's answer for this server's.
    if !doctor::ports_free(port) {
        return fail(&winsvc_plan::port_taken(port, choose_port));
    }
    let record = ServerState {
        pid: std::process::id(),
        version: VERSION.to_string(),
        channel: paths.channel.clone(),
        web_port: port,
        ws_port: port + 1,
        started_unix: agentmux_common::time::now_secs_u64(),
        key_file: paths.data_dir.join(KEY_FILE_NAME),
        data_dir: paths.data_dir.clone(),
        srv: srv.clone(),
        secret_store: Some(secret_store),
        public_origin: public_origin.clone(),
        supervisor: None,
    };
    if let Err(e) = state::write(&paths.instance_dir, &record) {
        return fail(&format!("cannot write the record of AgentMux Headless: {e}"));
    }
    let mut cmd = Command::new(&srv);
    cmd.arg("--headless")
        .arg("--frontend-dir")
        .arg(&web)
        .args(["--web-port", &record.web_port.to_string(), "--ws-port", &record.ws_port.to_string()])
        .args(["--secret-store", secret_store.flag()]);
    if let Some(origin) = &public_origin {
        cmd.args(["--public-origin", origin]);
    }
    // The agents the server starts find their helpers (`agentmux-mcp`, `agentmux-bashwrap`) by name on the PATH.
    cmd.envs(paths.to_env_vars()).env("PATH", path_with_dir(srv.parent(), std::env::var_os("PATH"))).stdin(Stdio::null());
    become_server(cmd, paths, record)
}

/// `agentmux-srv migrate --prepare` for this version's data: carries the previous version's data
/// forward and runs the pending migrations. It does nothing when there is nothing to do.
fn prepare_data(paths: &DataPaths, srv: &Path) -> Result<(), i32> {
    let log = |e: std::io::Error| fail(&format!("cannot open the log of AgentMux Headless: {e}"));
    let out = state::open_log(&paths.instance_dir).map_err(log)?;
    let err = out.try_clone().map_err(log)?;
    let mut cmd = Command::new(srv);
    cmd.arg("--wavedata")
        .arg(&paths.data_dir)
        .args(["migrate", "--prepare"])
        .envs(paths.to_env_vars())
        // Argument parsing asks for a key; the migration never uses it.
        .env("AGENTMUX_AUTH_KEY", "migrate-placeholder")
        // It prepares for a Headless: its place in the shared folder is a Headless's, never a desktop's.
        .env(agentmux_srv_core::registry::shared_guard::PREPARE_FOR_HEADLESS_ENV, "1")
        .stdin(Stdio::null())
        .stdout(out)
        .stderr(err)
        .no_window();
    // The preparation also backs up the shared stores, which alone can take a long time.
    let written = vec![paths.data_dir.clone(), paths.state_dir.join("backups")];
    let mut progress = prepare_child::Progress::new(written, paths.data_dir.join(winsvc_plan::PROGRESS_FILE));
    let status = match prepare_child::PREPARING.run(&mut cmd, prepare_child::BEAT, || progress.beat()) {
        Ok(prepare_child::Ran::Ended(status)) => Ok(status),
        // A stop ended it: the start ends cleanly, so nothing starts the service again by itself.
        Ok(prepare_child::Ran::Stopped) => return Err(0),
        Err(e) => Err(e),
    };
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(s) if s.code() == Some(agentmux_common::srv_stderr::SHARED_FOLDER_HELD_EXIT) => Err(refusal::refused_beside_another(paths)),
        Ok(_) => Err(fail("preparing this version's data failed; nothing was started (see `agentmux logs`)")),
        Err(e) => Err(fail(&format!("cannot run {}: {e}", srv.display()))),
    }
}

use refusal::refused_beside_desktop;

/// Replace this process with the server, so the server keeps this process id and whoever supervises
/// this command (a service, `start`) supervises the server itself.
#[cfg(unix)]
fn become_server(mut cmd: Command, _paths: &DataPaths, _record: ServerState) -> i32 {
    use std::os::unix::process::CommandExt;
    let e = cmd.exec();
    fail(&format!("cannot start AgentMux Headless: {e}"))
}

/// Windows has no `exec`: this process starts the server with no window, records the server's id (its own, as the
/// supervisor), waits for it, and ends with it, so a Scheduled Task that runs this command is running while the server is.
#[cfg(not(unix))]
fn become_server(mut cmd: Command, paths: &DataPaths, mut record: ServerState) -> i32 {
    cmd.no_window();
    // The server's output goes to the channel's log, whoever started this (a logon task has no console and no log of its own).
    if let Some((out, err)) = state::open_log(&paths.instance_dir).ok().and_then(|out| out.try_clone().ok().map(|err| (out, err))) {
        cmd.stdout(out).stderr(err);
    }
    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(&format!("cannot start the server: {e}")),
    };
    record.supervisor = Some(record.pid);
    record.pid = child.id();
    if let Err(e) = state::write(&paths.instance_dir, &record) {
        let _ = child.kill();
        return fail(&format!("cannot write the server's record: {e}"));
    }
    let code = match child.wait() {
        Ok(status) => status.code().unwrap_or(1),
        Err(_) => 1,
    };
    // The record is this server's: one a later server wrote is not removed.
    if state::read(&paths.instance_dir).is_some_and(|s| s.pid == record.pid) {
        state::remove(&paths.instance_dir);
    }
    if code == agentmux_common::srv_stderr::DATA_DIR_HELD_EXIT {
        // Another server (a desktop app, another launch) already uses this channel's data folder. Say so
        // plainly, and exit 0: a service restarts a server that exits non-zero, and this refusal does not
        // clear until that AgentMux is closed (the same reason `refused_beside_another` exits 0).
        warn!(
            "another AgentMux is already using this channel's data folder ({}); not starting a second server. Open that one, or stop it with `agentmux stop`.",
            paths.data_dir.display()
        );
        return 0;
    }
    code
}

fn cmd_start(paths: &DataPaths, args: &ServerArgs) -> i32 {
    if let Some(code) = service_ignores(paths, args) {
        return code;
    }
    if let Err(e) = ensure_channel_dirs(paths) {
        return fail(&e);
    }
    if let Some(s) = running(paths) {
        println!("AgentMux is already running: {}", s.url());
        return 0;
    }
    // Any refusal found while waiting below is this start's own.
    state::clear_blocked(&paths.instance_dir);
    if let Some(home) = service_here(paths) {
        return match service::control(&home, &paths.channel, "start") {
            Ok(()) => status::wait_for_server(paths, None),
            Err(e) => fail(&e),
        };
    }
    let exe = match std::env::current_exe() {
        Ok(e) => e,
        Err(e) => return fail(&format!("cannot find this command: {e}")),
    };
    if let Err(e) = exe_dir().and_then(|d| find_srv_in(&d, args.srv_bin.as_deref()).and_then(|_| find_web_in(&d, args.web_dir.as_deref()))) {
        return fail(&e);
    }
    let log = |e: std::io::Error| fail(&format!("cannot open the log of AgentMux Headless: {e}"));
    let out = match state::open_log(&paths.instance_dir) {
        Ok(f) => f,
        Err(e) => return log(e),
    };
    let err = match out.try_clone() {
        Ok(f) => f,
        Err(e) => return log(e),
    };
    let mut cmd = Command::new(exe);
    cmd.args(["--channel", &paths.channel, "run"]);
    if let Some(port) = args.port {
        cmd.args(["--port", &port.to_string()]);
    }
    if let Some(store) = args.secret_store {
        cmd.args(["--secret-store", store.flag()]);
    }
    if let Some(origin) = &args.public_origin {
        cmd.args(["--public-origin", origin]);
    }
    if let Some(srv) = &args.srv_bin {
        cmd.arg("--srv-bin").arg(srv);
    }
    if let Some(web) = &args.web_dir {
        cmd.arg("--web-dir").arg(web);
    }
    cmd.stdin(Stdio::null()).stdout(out).stderr(err).no_window();
    process::detach(&mut cmd);
    process::keep_std_handles_private();
    let child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => return fail(&format!("cannot start AgentMux Headless: {e}")),
    };
    status::wait_for_server(paths, Some(child))
}

fn cmd_stop(paths: &DataPaths, force: bool) -> i32 {
    let Some(record) = state::read(&paths.instance_dir) else {
        println!("AgentMux is not running.");
        return 0;
    };
    if !process::is_server(record.pid) {
        // The record outlived its server (a crash, a reboot), and the id may be another program's now: nothing is signalled.
        state::remove(&paths.instance_dir);
        println!("AgentMux is not running (cleared a record left by a server that is gone).");
        return 0;
    }
    // A service restarts a server that exits non-zero, so a service's server is stopped through the service.
    let stopped = match service_here(paths).filter(|_| !cfg!(windows)) {
        Some(home) => service::control(&home, &paths.channel, "stop"),
        None if process::terminate(record.pid) => Ok(()),
        // Windows has no signal to send: the server is asked over its signed channel.
        None if cfg!(windows) => ask_to_shut_down(paths),
        None => Err(format!("could not signal AgentMux Headless (pid {})", record.pid)),
    };
    let mut gone = false;
    match stopped {
        Ok(()) => gone = wait_gone(record.pid, STOP_WAIT),
        // `--force` is for the server that does not answer: it goes on to the identity-checked end.
        Err(e) if force && cfg!(windows) => warn!("{e}"),
        Err(e) => return fail(&e),
    }
    if !gone {
        if !force {
            warn!("AgentMux Headless has not left after {} seconds. `agentmux stop --force` ends it at once.", STOP_WAIT.as_secs());
            return 3;
        }
        process::kill(record.pid);
        if !wait_gone(record.pid, Duration::from_secs(5)) {
            return fail("AgentMux Headless did not end");
        }
    }
    state::remove(&paths.instance_dir);
    println!("AgentMux stopped.");
    0
}

/// Ask the running server to shut down, over the channel `open` and `logout` use (the key is proved, never sent).
fn ask_to_shut_down(paths: &DataPaths) -> Result<(), String> {
    match client::run_client(paths, "shutdown", &[], true) {
        (0, _) => Ok(()),
        _ => Err("AgentMux Headless did not accept the request to shut down (it does not serve its own UI, or does not answer); `agentmux stop --force` ends it".to_string()),
    }
}

fn wait_gone(pid: u32, limit: Duration) -> bool {
    let begun = Instant::now();
    while process::is_server(pid) {
        if begun.elapsed() > limit {
            return false;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    true
}

fn user_home() -> Result<PathBuf, String> {
    agentmux_common::home::dir().ok_or_else(|| "cannot find your home folder".to_string())
}

/// The person's home folder, when this channel has a login service that starts the server on this run's folder. A service
/// is named by its channel alone, so one that starts a server on another folder is not this server's to start or stop.
fn service_here(paths: &DataPaths) -> Option<PathBuf> {
    user_home().ok().filter(|h| service::installed_on(h, &paths.channel, data_home_override().as_deref()))
}

/// The refusal for a login service of this channel that starts a server on another folder, which the command (`would`)
/// would take from that server without a word.
fn service_elsewhere(paths: &DataPaths, would: &str) -> Option<String> {
    let home = user_home().ok()?;
    service::runs_elsewhere(&home, &paths.channel, data_home_override().as_deref()).then(|| {
        say_as(&format!(
            "the login service of channel {:?} starts a server on another folder than this one, and {would}. Give this server a channel of its own (`agentmux --channel NAME --home FOLDER setup`).",
            paths.channel
        ))
    })
}

/// The path a service should run this command by: the one it was started as, when that is a link
/// to this program (an install's `current` link survives an update), else its resolved path.
fn stable_exe() -> Result<PathBuf, String> {
    let resolved = std::env::current_exe().and_then(|p| p.canonicalize()).map_err(|e| format!("cannot find this command: {e}"))?;
    let as_run = std::env::args_os().next().map(PathBuf::from).and_then(|argv0| {
        if argv0.is_absolute() {
            Some(argv0)
        } else if argv0.components().count() == 1 {
            // Run by name: the entry of the PATH that holds it.
            std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).map(|dir| dir.join(&argv0)).find(|p| p.is_file())
        } else {
            None
        }
    });
    // The install's `current` name first: what an update moves, so a service made from here keeps to the version that is current.
    if let Some(stable) = service::through_current(&resolved) {
        return Ok(stable);
    }
    Ok(as_run.filter(|p| p.canonicalize().is_ok_and(|c| c == resolved)).unwrap_or(resolved))
}

/// What the doctor judges; `srv_flag` and `web_dir_flag` are the places the person named, when they did.
fn facts(paths: &DataPaths, port: u16, srv_flag: Option<&Path>, web_dir_flag: Option<&Path>) -> doctor::Facts {
    let bin_dir = exe_dir();
    let find = |f: fn(&Path, Option<&Path>) -> Result<PathBuf, String>, flag: Option<&Path>| bin_dir.clone().and_then(|d| f(&d, flag));
    let record = running(paths);
    let key_file = record.as_ref().map(|s| s.key_file.clone()).unwrap_or_else(|| paths.data_dir.join(KEY_FILE_NAME));
    let exe = stable_exe().ok();
    let service_file = user_home().ok().and_then(|h| service::manager().map(|m| service::file_path(m, &h, &paths.channel)));
    let service_text = service_file.as_ref().and_then(|f| service::read_text(f));
    doctor::Facts {
        os: std::env::consts::OS,
        arch: std::env::consts::ARCH,
        srv: find(find_srv_in, srv_flag),
        web: find(find_web_in, web_dir_flag),
        folders: ensure_channel_dirs(paths).and_then(|()| doctor::writable(&paths.instance_dir)),
        free_bytes: agentmux_common::disk_space::volume_free_total_bytes(&paths.instance_dir).map(|(free, _)| free),
        key_mode: doctor::mode_of(&key_file),
        port,
        answering: record.as_ref().is_some_and(|s| process::health_ok(s.web_port)),
        port_free: doctor::port_free_for(port, record.as_ref().map(|s| [s.web_port, s.ws_port])),
        running: record,
        tools: ["node", "npm", "git"].into_iter().map(|t| (t, doctor::on_path(t))).collect(),
        missing_libs: doctor::missing_libs(),
        certs_found: doctor::system_certs_found(),
        installed_version: VERSION,
        node_version: doctor::node_version(),
        blocked: state::read_blocked(&paths.instance_dir),
        service_installed: service_text.is_some(),
        service_names_exe: service_text.zip(exe).map(|(text, exe)| service::file_names_exe(&text, &exe)),
        windows_service: winsvc_cli::doctor_facts(&paths.channel),
        install_folders: doctor::install_folders(exe_dir().ok().map(|d| d.join("agentmux")).as_deref(), &paths.instance_dir, VERSION),
        lan_firewall: cfg!(windows).then(|| agentmux_lan_firewall::status_for(&[port, port.saturating_add(1)])),
    }
}

/// The checks with each command they name written the way this program was run.
fn said(checks: Vec<doctor::Check>) -> Vec<doctor::Check> {
    checks.into_iter().map(|c| doctor::Check { fix: c.fix.map(|f| say_as(&f)), ..c }).collect()
}

/// `agentmux-srv update --offline` (no server runs): the person's own console is its terminal. `port` is the port the server will
/// start on, and the home the data root is kept in when it is not `~/.agentmux`. Its exit code is the answer.
fn run_update_offline(paths: &DataPaths, srv: &Path, port: u16, args: &[String]) -> std::io::Result<std::process::ExitStatus> {
    let mut command = Command::new(&srv);
    command.arg("update").arg("--offline").args(["--port", &port.to_string()]).args(args).envs(paths.to_env_vars());
    if let Some(home) = data_home_override() {
        command.env(HOME_VAR, home);
    }
    command.status()
}

/// Why the program folder `plain_base` cannot go: another server depends on it.
fn used_by_another(paths: &DataPaths, home: &Path, plain_base: &Path) -> Option<String> {
    // The program folder is shared by every channel run from this install: another channel whose running server, or whose
    // login service, is a program inside it would be left with its program gone. A channel whose program is somewhere
    // else (a package unpacked by hand, the folder the install script used before the rename) does not depend on it.
    let in_use: Vec<String> = paths
        .instance_dir
        .parent()
        .map(|channels| uninstall::other_channels(channels, &paths.channel))
        .unwrap_or_default()
        .into_iter()
        .filter(|name| {
            service::runs_from(home, name, plain_base)
                || paths
                    .instance_dir
                    .parent()
                    .is_some_and(|c| state::read(&c.join(name)).is_some_and(|s| process::is_server(s.pid) && uninstall::is_under(&service::plain_path(&s.srv), plain_base)))
        })
        .collect();
    if !in_use.is_empty() {
        return Some(format!(
            "the install is also used by the channel(s) {}: stop each (`agentmux --channel <name> stop`) and remove its login service (`agentmux --channel <name> setup --no-service --no-start`), then run uninstall again",
            in_use.join(", ")
        ));
    }
    // A server started with another `--home` keeps its record there, so the channel folders above do not list it: look at
    // what runs.
    let elsewhere: Vec<String> = uninstall::strays(&process::all(), running(paths).map(|s| s.pid), plain_base)
        .iter()
        .filter_map(|p| Some(format!("process {} ({})", p.pid, service::plain_path(p.server.as_deref()?).display())))
        .collect();
    (!elsewhere.is_empty()).then(|| {
        format!(
            "the install is also used by a server that is not one of this home's: {}. Stop it where it was started (`agentmux --home <its home> --channel <its channel> stop`) and remove its login service, then run uninstall again",
            elsewhere.join(", ")
        )
    })
}

/// Remove what the install command put in place: stop it, take away its login service, its links and its program
/// folder, and (only with `--remove-data`, asked first) this channel's own folder.
fn cmd_uninstall(paths: &DataPaths, remove_data: bool, yes: bool) -> i32 {
    if let Some(refusal) = winsvc_cli::uninstall_refusal(&paths.channel) {
        return fail(&refusal);
    }
    let exe = match std::env::current_exe().and_then(|p| p.canonicalize()) {
        Ok(p) => p,
        Err(e) => return fail(&format!("cannot find this command: {e}")),
    };
    let Some(base) = uninstall::install_of(&exe) else {
        return fail("this copy of AgentMux Headless was not put here by the install command, so there is no install folder to remove (a copy you unpacked yourself is removed by deleting its folder)");
    };
    let home = match user_home() {
        Ok(h) => h,
        Err(e) => return fail(&e),
    };
    let data = if remove_data {
        match uninstall::data_to_remove(&paths.instance_dir, &paths.channel) {
            Some(d) => Some(d),
            None => return fail(&format!("{} is not a channel folder, so --remove-data will not delete it", paths.instance_dir.display())),
        }
    } else {
        None
    };
    if let (Some(dir), false) = (&data, yes) {
        let mut terminal = setup::Terminal;
        if !setup::Ask::interactive(&terminal) {
            return fail("--remove-data deletes this channel's folder (settings, key, log and any agents' folders inside it), and there is no terminal to ask on: add --yes");
        }
        if !setup::Ask::yes_no(&mut terminal, &uninstall::remove_data_question(dir), false) {
            tell!("Nothing was removed.");
            return 1;
        }
    }
    let plain_base = service::plain_path(&base);
    if let Some(refusal) = used_by_another(paths, &home, &plain_base) {
        return fail(&refusal);
    }
    // A service of this channel's name that starts a server on another folder is that server's, and stays.
    if let Some(refusal) = service_elsewhere(paths, "`uninstall` would remove it") {
        return fail(&refusal);
    }
    match service::remove(&home, &paths.channel) {
        Ok(Some(file)) => tell!("Removed the login service ({}).", file.display()),
        Ok(None) => {}
        Err(e) => return fail(&e),
    }
    let code = cmd_stop(paths, false);
    if code != 0 {
        return code;
    }
    for link in uninstall::links_into(&home.join(".local").join("bin"), &base) {
        match std::fs::remove_file(&link) {
            Ok(()) => tell!("Removed {}.", link.display()),
            Err(e) => return fail(&format!("cannot remove {}: {e}", link.display())),
        }
    }
    // The install script put one entry on the person's own PATH (Windows); it goes with the folder.
    #[cfg(windows)]
    match agentmux_common::user_path::remove_under_from_user_path(&service::plain_path(&base)) {
        Ok(true) => tell!("Removed the install folder from your PATH."),
        Ok(false) => {}
        Err(e) => warn!("{e}; remove the entry for {} by hand", base.display()),
    }
    let shown = service::plain_path(&base);
    match uninstall::remove_program_folder(&base, &exe) {
        Ok(uninstall::Removal::Gone) => tell!("Removed {}.", shown.display()),
        Ok(uninstall::Removal::RestAfterExit) => tell!("Removed {}; this program's own file goes as soon as this command has ended.", shown.display()),
        Ok(uninstall::Removal::RestIsYours) => tell!("Removed what could be removed of {}; delete that folder once this command has ended.", shown.display()),
        Err(e) => return fail(&e),
    }
    match data {
        Some(dir) => match std::fs::remove_dir_all(&dir) {
            Ok(()) => tell!("Removed {}.", dir.display()),
            Err(e) => return fail(&format!("cannot remove {}: {e}", dir.display())),
        },
        None => tell!("This channel's settings, key and log stay in {} (`--remove-data` deletes them, with the workspaces and files it keeps and any agents' folders inside it). Your agents, accounts and history are in the shared folder and were not touched.", paths.instance_dir.display()),
    }
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static ENV: Mutex<()> = Mutex::new(());

    /// The process's variables, for one test at a time. `context` drops the shell's, and with them the folder of its own that this
    /// test program was given: it is put back for the tests after it.
    struct Env(Option<std::ffi::OsString>, #[allow(dead_code)] std::sync::MutexGuard<'static, ()>);

    impl Drop for Env {
        fn drop(&mut self) {
            if let Some(folder) = &self.0 {
                std::env::set_var("AGENTMUX_DATA_HOME", folder);
            }
        }
    }

    fn env() -> Env {
        let lock = ENV.lock().unwrap_or_else(|e| e.into_inner());
        Env(std::env::var_os("AGENTMUX_DATA_HOME"), lock)
    }

    fn parse(args: &[&str]) -> Result<Cli, clap::Error> {
        Cli::try_parse_from([&["agentmux"], args].concat())
    }

    #[test]
    fn the_default_channel_is_headless_and_the_default_port_is_fixed() {
        let cli = parse(&["start"]).unwrap();
        assert_eq!(cli.channel, "headless");
        let Cmd::Start(args) = cli.command else { panic!("start") };
        assert_eq!(args.port, None, "the port is the one setup kept, else the default");
        assert_eq!(settings::DEFAULT_PORT, 7380);
    }

    #[test]
    fn a_port_outside_the_unprivileged_range_is_refused() {
        for bad in ["0", "80", "1023", "65535", "70000", "x"] {
            assert!(parse(&["start", "--port", bad]).is_err(), "{bad}");
        }
        for ok in ["1024", "7380", "65534"] {
            assert!(parse(&["start", "--port", ok]).is_ok(), "{ok}");
        }
    }

    #[test]
    fn the_channel_flag_works_before_or_after_the_command() {
        assert_eq!(parse(&["--channel", "work", "status"]).unwrap().channel, "work");
        assert_eq!(parse(&["status", "--channel", "work"]).unwrap().channel, "work");
    }

    #[test]
    fn doctor_checks_the_port_it_is_given() {
        assert!(matches!(parse(&["doctor", "--port", "7500"]).unwrap().command, Cmd::Doctor { port: Some(7500), .. }));
        assert!(matches!(parse(&["doctor"]).unwrap().command, Cmd::Doctor { port: None, .. }));
        assert!(parse(&["doctor", "--port", "80"]).is_err(), "a port below 1024 is refused, as for start and setup");
    }

    #[test]
    fn every_command_of_the_package_parses() {
        for args in [
            vec!["run"],
            vec!["start", "--port", "7400"],
            vec!["stop", "--force"],
            vec!["restart"],
            vec!["status", "--json"],
            vec!["doctor", "--json"],
            vec!["doctor", "--port", "7500"],
            vec!["setup", "--yes", "--port", "7380", "--secret-store", "file", "--service", "--no-open"],
            vec!["run", "--secret-store", "keychain", "--public-origin", "http://127.0.0.1:8080"],
            vec!["open", "--print"],
            vec!["open", "--origin", "http://127.0.0.1:8080"],
            vec!["logout"],
            vec!["sessions"],
            vec!["sessions", "--end", "3f9a1c2b"],
            vec!["logs", "--lines", "5", "-f"],
            vec!["logs", "--since", "1h"],
            vec!["logs", "--since", "30m", "--lines", "20"],
            vec!["version", "--json"],
            vec!["--home", "/data/am", "start"],
            vec!["status", "--home", "/data/am", "--json"],
            vec!["setup", "--yes", "--home", "/data/am", "--no-service"],
            vec!["--channel", "work", "--home", "/data/am", "doctor"],
            vec!["stop", "--home", "/data/am"],
            vec!["open", "--home", "/data/am", "--print"],
        ] {
            assert!(parse(&args).is_ok(), "{args:?}");
        }
        assert!(parse(&[]).is_err(), "a command is required");
        assert!(parse(&["nonsense"]).is_err());
    }

    /// The Windows service installer is a Windows program: `--help` offers it there and nowhere else (wish#72). Checked
    /// on the subcommand itself, not on the rendered help: other texts legitimately say "service" (setup's login service).
    #[test]
    fn the_service_installer_is_offered_only_on_windows() {
        use clap::CommandFactory;
        let cmd = Cli::command();
        let service = cmd.get_subcommands().find(|c| c.get_name() == "service").expect("the service subcommand exists");
        assert_eq!(service.is_hide_set(), !cfg!(windows), "hidden on every OS but Windows, where it installs the service");
        // Hidden, not removed: a script that calls it still gets the command's own answer (on another OS, the sentence
        // saying a Windows service is for Windows) instead of "unrecognized subcommand".
        assert!(parse(&["service", "status", "--json"]).is_ok());
    }

    /// The server's channel is its own, whatever the shell this runs in carries: a terminal inside a
    /// desktop AgentMux has that instance's channel and folders in its environment.
    #[test]
    fn the_channel_folders_ignore_the_environment_of_the_shell() {
        let _lock = env();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
        std::env::set_var("AGENTMUX_CHANNEL", "stable");
        std::env::set_var("AGENTMUX_DATA_DIR", "/the/desktops/data");
        std::env::set_var("AGENTMUX_AUTH_KEY", "a key of the desktop's");
        let paths = context("headless", None).unwrap();
        assert_eq!(paths.channel, "headless");
        assert_eq!(paths.instance_dir, home.path().join("channels").join("headless"));
        assert!(paths.data_dir.starts_with(home.path().join("channels").join("headless").join("versions")));
        assert!(std::env::var_os("AGENTMUX_DATA_DIR").is_none(), "the desktop's variables are dropped");
        assert!(std::env::var_os("AGENTMUX_AUTH_KEY").is_none());
        assert_eq!(context("work", None).unwrap().instance_dir, home.path().join("channels").join("work"));
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        std::env::remove_var("AGENTMUX_CHANNEL");
    }

    #[test]
    fn a_channel_name_that_would_leave_its_folder_is_refused() {
        let _lock = env();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
        for bad in ["..", "a/b", "shared", "channels"] {
            assert!(context(bad, None).is_err(), "{bad}");
        }
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        std::env::remove_var("AGENTMUX_CHANNEL");
    }

    /// `--home` moves the whole root (the channel folder, and the folder of agents, accounts and history that channels
    /// share), so a server given its own folder shares nothing with another. The server and the programs it starts
    /// inherit the variable, so the one flag is enough.
    #[test]
    fn a_home_flag_moves_the_channel_and_the_shared_folder_and_reaches_the_server() {
        let _lock = env();
        let (desktop, own) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", desktop.path());
        let paths = context("headless", Some(own.path())).unwrap();
        assert_eq!(paths.home_dir, own.path(), "the flag wins over the environment");
        assert_eq!(paths.instance_dir, own.path().join("channels").join("headless"));
        assert!(!paths.instance_dir.starts_with(desktop.path()) && !paths.data_dir.starts_with(desktop.path()), "nothing is under the other root");
        assert_eq!(data_home_override().as_deref(), Some(own.path()), "a service made by setup is given the same folder");
        assert_eq!(std::env::var_os("AGENTMUX_HOME_OVERRIDE").map(PathBuf::from).as_deref(), Some(own.path()), "the server inherits it");
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        std::env::remove_var("AGENTMUX_CHANNEL");
        assert_eq!(data_home_override(), None, "no flag and no variable: the default root, and a service with no --home");
    }

    #[test]
    fn a_home_that_is_relative_or_cannot_be_written_into_a_service_file_is_dealt_with() {
        assert!(checked_home(Path::new("data/am")).unwrap().is_absolute(), "a service and the server start elsewhere");
        for bad in ["", "a\"b", "a\nb", "a\rb"] {
            assert!(checked_home(Path::new(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn the_program_and_the_web_ui_are_found_beside_the_command_or_named() {
        let root = tempfile::tempdir().unwrap();
        let bin = root.path().join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        assert!(find_srv_in(&bin, None).is_err());
        assert!(find_web_in(&bin, None).is_err());
        let srv_name = if cfg!(windows) { "agentmux-srv.exe" } else { "agentmux-srv" };
        std::fs::write(bin.join(srv_name), b"").unwrap();
        std::fs::create_dir_all(root.path().join("web")).unwrap();
        std::fs::write(root.path().join("web").join("index.html"), b"<html>").unwrap();
        assert_eq!(find_srv_in(&bin, None).unwrap(), bin.join(srv_name).canonicalize().unwrap());
        assert!(find_web_in(&bin, None).is_ok(), "web is beside bin");
        let elsewhere = tempfile::tempdir().unwrap();
        assert!(find_web_in(&bin, Some(elsewhere.path())).is_err(), "a named folder without index.html is refused");
        assert!(find_srv_in(&bin, Some(&elsewhere.path().join("missing"))).is_err());
        let renamed = bin.join("srv-custom");
        std::fs::copy(bin.join(srv_name), &renamed).unwrap();
        let e = find_srv_in(&bin, Some(&renamed)).unwrap_err();
        assert!(e.contains("must be named"), "a program under another name would be left running unseen: {e}");
    }

    #[test]
    fn the_hints_of_a_check_name_the_command_as_it_was_run() {
        let check = doctor::Check { name: "service", level: doctor::Level::Warn, detail: "d".into(), fix: Some("`agentmux setup --service` points it here".into()) };
        let said = said(vec![check]);
        assert_eq!(said[0].fix.as_deref(), Some(say_as("`agentmux setup --service` points it here").as_str()));
        assert_eq!(said[0].detail, "d");
    }

    #[test]
    fn flags_that_say_how_to_start_are_seen() {
        assert!(!ServerArgs::default().any());
        assert!(ServerArgs { port: Some(7500), ..ServerArgs::default() }.any());
        assert!(ServerArgs { web_dir: Some("/w".into()), ..ServerArgs::default() }.any());
    }

    #[test]
    fn a_relative_program_or_web_folder_is_made_absolute() {
        let _lock = env();
        let root = tempfile::tempdir().unwrap();
        let srv_name = if cfg!(windows) { "agentmux-srv.exe" } else { "agentmux-srv" };
        std::fs::write(root.path().join(srv_name), b"").unwrap();
        std::fs::create_dir_all(root.path().join("web")).unwrap();
        std::fs::write(root.path().join("web").join("index.html"), b"<html>").unwrap();
        let before = std::env::current_dir().unwrap();
        std::env::set_current_dir(root.path()).unwrap();
        let srv = find_srv_in(Path::new("/nonexistent-bin"), Some(Path::new(srv_name)));
        let web = find_web_in(Path::new("/nonexistent-bin"), Some(Path::new("web")));
        std::env::set_current_dir(before).unwrap();
        assert!(srv.unwrap().is_absolute(), "a bare name is not looked up on PATH or left relative");
        assert!(web.unwrap().is_absolute());
    }

    #[test]
    fn a_restart_keeps_the_port_the_server_was_started_on_and_runs_the_installed_program() {
        let args = ServerArgs::default;
        let kept = restart_args(Some(record(1)), args());
        assert_eq!(kept.port, Some(record(1).web_port));
        assert!(kept.srv_bin.is_none(), "the program is the installed one, not the old version's folder");
        assert_eq!(restart_args(None, args()).port, None, "nothing running: the saved settings decide");
        let flagged = restart_args(Some(record(1)), ServerArgs { port: Some(7500), ..args() });
        assert_eq!(flagged.port, Some(7500), "a flag wins");
        let on_the_keychain = ServerState { secret_store: Some(SecretStore::Keychain), ..record(1) };
        assert_eq!(restart_args(Some(on_the_keychain), args()).secret_store, Some(SecretStore::Keychain));
    }

    fn with_channel<T>(f: impl FnOnce(&DataPaths) -> T) -> T {
        let _lock = env();
        let home = tempfile::tempdir().unwrap();
        std::env::set_var("AGENTMUX_HOME_OVERRIDE", home.path());
        let paths = context("headless", None).unwrap();
        paths.ensure_dirs().unwrap();
        let out = f(&paths);
        std::env::remove_var("AGENTMUX_HOME_OVERRIDE");
        std::env::remove_var("AGENTMUX_CHANNEL");
        out
    }

    fn record(pid: u32) -> ServerState {
        ServerState {
            pid,
            version: VERSION.into(),
            channel: "headless".into(),
            web_port: 7380,
            ws_port: 7381,
            started_unix: agentmux_common::time::now_secs_u64(),
            key_file: "/k".into(),
            data_dir: "/d".into(),
            srv: "/s/agentmux-srv".into(),
            secret_store: None,
            public_origin: None,
            supervisor: None,
        }
    }

    /// A record whose process is not the server is cleared and never signalled: this test process has
    /// the record's id, and is not `agentmux-srv`.
    #[test]
    fn a_restart_run_in_a_pane_is_never_stopped_by_that_pane() {
        assert_eq!(restart_way(false, true), RestartWay::Outside);
        assert_eq!(restart_way(true, true), RestartWay::Service);
        assert_eq!(restart_way(true, false), RestartWay::Service);
        assert_eq!(restart_way(false, false), RestartWay::Here);
    }

    #[test]
    fn stop_clears_a_record_whose_process_is_not_the_server() {
        with_channel(|paths| {
            state::write(&paths.instance_dir, &record(std::process::id())).unwrap();
            assert_eq!(cmd_stop(paths, false), 0);
            assert!(state::read(&paths.instance_dir).is_none());
            assert_eq!(cmd_stop(paths, false), 0, "stopping what is not running is done");
        });
    }

    #[test]
    fn status_says_not_running_without_a_server_and_exits_one() {
        with_channel(|paths| {
            assert_eq!(status::cmd_status(paths, false), 1);
            state::write(&paths.instance_dir, &record(std::process::id())).unwrap();
            assert_eq!(status::cmd_status(paths, true), 1, "a record of a process that is not the server is not a running server");
        });
    }

    #[test]
    fn a_refusal_beside_the_desktop_app_is_recorded_in_one_sentence_and_exits_clean() {
        with_channel(|paths| {
            assert_eq!(refused_beside_desktop(paths, "AgentMux 0.60.65 (stable)"), 0, "a clean exit: a service must not start it again by itself");
            let blocked = state::read_blocked(&paths.instance_dir).unwrap();
            assert!(blocked.desktop);
            assert_eq!(blocked.owner, "AgentMux 0.60.65 (stable)");
            assert!(blocked.sentence().contains("desktop app (AgentMux 0.60.65 (stable))"));
            let begun = Instant::now();
            assert_eq!(status::wait_for_server(paths, None), 3);
            assert!(begun.elapsed() < Duration::from_secs(5), "a start does not wait out its timeout on a refusal that is already known");
            assert_eq!(status::cmd_status(paths, true), 1);
            state::clear_blocked(&paths.instance_dir);
        });
    }

    #[test]
    fn a_refusal_beside_another_version_is_recorded_from_the_log_and_ends_a_waiting_start_at_once() {
        with_channel(|paths| {
            let line = agentmux_common::srv_stderr::shared_folder_held_line("AgentMux 0.60.27 (stable)", "29 migration(s) pending");
            std::fs::write(state::log_path(&paths.instance_dir), format!("noise\n{line}\nmore noise\n")).unwrap();
            assert_eq!(refusal::refused_beside_another(paths), 0, "a clean exit: a service must not start it again by itself");
            let blocked = state::read_blocked(&paths.instance_dir).unwrap();
            assert_eq!((blocked.owner.as_str(), blocked.reason.as_str()), ("AgentMux 0.60.27 (stable)", "29 migration(s) pending"));
            let begun = Instant::now();
            assert_eq!(status::wait_for_server(paths, None), 3);
            assert!(begun.elapsed() < Duration::from_secs(5), "a start does not wait out its timeout on a refusal that is already known");
            assert_eq!(status::cmd_status(paths, true), 1);
            state::clear_blocked(&paths.instance_dir);
            assert!(state::read_blocked(&paths.instance_dir).is_none());
        });
    }

    /// Another server answering on the port must not count for the one just started, which has ended (#51459).
    #[test]
    fn a_start_whose_server_has_ended_is_not_running_however_the_port_answers() {
        use std::io::{Read, Write};
        with_channel(|paths| {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let port = listener.local_addr().unwrap().port();
            std::thread::spawn(move || {
                for mut stream in listener.incoming().flatten() {
                    let _ = stream.read(&mut [0u8; 512]);
                    let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\n\r\nok");
                }
            });
            // A program that ends at once, standing for a server that could not take the port.
            let mut child = Command::new(std::env::current_exe().unwrap()).arg("--list").stdout(Stdio::null()).stderr(Stdio::null()).spawn().unwrap();
            child.wait().unwrap();
            state::write(&paths.instance_dir, &ServerState { web_port: port, ..record(child.id()) }).unwrap();
            assert_eq!(status::wait_for_server(paths, Some(child)), 3);
        });
    }

    #[test]
    fn update_and_uninstall_parse_and_remove_data_is_never_the_default() {
        match Cli::try_parse_from(["agentmux", "update"]).unwrap().command {
            Cmd::Update { check, yes, version, now, rollback } => assert!(!check && !yes && version.is_none() && !now && !rollback),
            _ => panic!("not update"),
        }
        match Cli::try_parse_from(["agentmux", "update", "--check", "--yes", "--now", "--version", "0.60.56"]).unwrap().command {
            Cmd::Update { check, yes, version, now, rollback } => assert_eq!((check, yes, version.as_deref(), now, rollback), (true, true, Some("0.60.56"), true, false)),
            _ => panic!("not update"),
        }
        assert_eq!(update_args(true, false, Some("0.60.56".into()), true, false), ["--check", "--now", "--version", "0.60.56"]);
        assert!(update_args(false, false, None, false, false).is_empty());
        assert_eq!(update_args(false, true, None, false, true), ["--yes", "--rollback"]);
        assert!(Cli::try_parse_from(["agentmux", "update", "--rollback", "--version", "0.60.54"]).is_err(), "a rollback names no release");
        match Cli::try_parse_from(["agentmux", "uninstall"]).unwrap().command {
            Cmd::Uninstall { remove_data, yes } => assert!(!remove_data && !yes),
            _ => panic!("not uninstall"),
        }
        match Cli::try_parse_from(["agentmux", "uninstall", "--remove-data", "--yes"]).unwrap().command {
            Cmd::Uninstall { remove_data, yes } => assert!(remove_data && yes),
            _ => panic!("not uninstall"),
        }
    }

    #[test]
    fn version_names_the_commit_when_the_build_has_one() {
        assert_eq!(version_line("agentmux", "stable", Some("3f9c2a1b7d")), format!("agentmux {VERSION} (channel stable, commit 3f9c2a1b7d)"));
        assert_eq!(version_line("agentmux", "stable", None), format!("agentmux {VERSION} (channel stable)"));
    }

    #[test]
    fn open_and_logout_need_a_running_server() {
        with_channel(|paths| {
            assert_eq!(client::cmd_client(paths, "open", &[]), 1);
            assert_eq!(client::cmd_client(paths, "logout", &[]), 1);
            assert_eq!(browsers::sessions(paths, None), 1);
            assert_eq!(browsers::sessions(paths, Some("3f9a1c2b")), 1, "ending one needs the server too");
        });
    }

    #[test]
    fn the_servers_own_folder_leads_the_path_once() {
        let sep = if cfg!(windows) { ";" } else { ":" };
        let existing = |dirs: &[&str]| Some(std::ffi::OsString::from(dirs.join(sep)));
        let got = path_with_dir(Some(Path::new("/i/bin")), existing(&["/usr/bin", "/i/bin", "/bin"]));
        assert_eq!(got.to_string_lossy(), ["/i/bin", "/usr/bin", "/bin"].join(sep));
        assert_eq!(path_with_dir(Some(Path::new("/i/bin")), None).to_string_lossy(), "/i/bin");
        assert_eq!(path_with_dir(None, existing(&["/usr/bin"])).to_string_lossy(), "/usr/bin");
    }
}

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
agentmux_common::checkout_guard!(agentmux_remote::CHECKOUT_DIR, agentmux_procstats::CHECKOUT_DIR);
