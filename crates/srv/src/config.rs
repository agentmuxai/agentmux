// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0


use std::path::PathBuf;

use clap::{Parser, Subcommand};

#[derive(Parser, Debug, Default)]
#[command(name = "agentmux-srv", about = "AgentMux Rust backend server")]
pub struct CliArgs {
    /// Path to wave data directory (overrides AGENTMUX_DATA_HOME)
    #[arg(long = "wavedata")]
    pub wavedata: Option<PathBuf>,

    /// Instance identifier (used for multi-version coexistence)
    #[arg(long = "instance", default_value = "default")]
    pub instance: String,

    /// Run without a launcher or desktop host (container, server, CI).
    /// Read early by `headless::prepare_env`; see
    /// docs/specs/SPEC_SRV_HEADLESS_MODE_2026_09_26.md.
    #[arg(long = "headless")]
    pub headless: bool,

    /// Which of Desktop, Headless or AgentMux Web this srv is (`desktop`, `headless`, `web`); the same as
    /// `AGENTMUX_SERVER_KIND`. Read early by `headless::launch_kind`, which holds the rules
    /// (docs/specs/SPEC_SERVER_KINDS_DESKTOP_HEADLESS_WEB_2026_12_04.md).
    #[arg(long = "server-kind", value_name = "KIND")]
    pub server_kind: Option<String>,

    /// A test build: copy the test account's Vault entries (only those) from `stable` on this computer at start
    /// (docs/specs/SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md section 4.3). A launcher passes it as
    /// `AGENTMUX_IMPORT_TEST_ACCOUNT=1`, which every server it starts inherits. Read by `bootstrap::import_test_account`.
    #[arg(long = "import-test-account", hide = true)]
    pub import_test_account: bool,

    /// Headless: read the auth key from this file instead of generating one.
    #[arg(long = "auth-key-file")]
    pub auth_key_file: Option<PathBuf>,

    /// Headless: fixed loopback port for the web listener (default: OS-chosen).
    #[arg(long = "web-port")]
    pub web_port: Option<u16>,

    /// Headless: fixed loopback port for the websocket listener (default: OS-chosen).
    #[arg(long = "ws-port")]
    pub ws_port: Option<u16>,

    /// Headless: serve the built frontend (a directory holding index.html)
    /// at `/`; health stays at `/health`.
    #[arg(long = "frontend-dir")]
    pub frontend_dir: Option<PathBuf>,

    /// Headless: also accept this browser origin (e.g. https://app.example.com)
    /// for CORS and the /ws check, beside loopback. Repeatable. A launcher that
    /// starts srv per run can give the one origin as `AGENTMUX_ALLOWED_ORIGIN`
    /// instead (https, nothing else allowed); if both are given they must agree.
    #[arg(long = "allowed-origin")]
    pub allowed_origins: Vec<String>,

    /// Headless: the key file of an external host whose attestations srv accepts (the person's window,
    /// vouched for by a separate host process). Read once at boot; there is no way to register another
    /// later. Without it srv accepts no external attestation.
    #[arg(long = "external-host-key-file")]
    pub external_host_key_file: Option<PathBuf>,

    /// Headless, with `--frontend-dir`: the one origin a browser reaches the UI on when it is not
    /// srv's own port, e.g. through `ssh -L 8080:127.0.0.1:7380`. Must be `http://127.0.0.1:<port>`.
    #[arg(long = "public-origin")]
    pub public_origin: Option<String>,

    /// Headless: where srv keeps secrets (API keys, OAuth accounts, cloud
    /// credentials). Default `file`: owner-only files under the shared dir,
    /// for machines with no OS keychain.
    #[arg(long = "secret-store", value_enum)]
    pub secret_store: Option<SecretStoreKind>,

    #[command(subcommand)]
    pub command: Option<SrvCommand>,
}

/// `--secret-store`: see `identity::secret_store`.
#[derive(clap::ValueEnum, Clone, Copy, Debug, PartialEq, Eq)]
pub enum SecretStoreKind {
    /// The OS keychain, as the desktop app uses.
    Keychain,
    /// Owner-only files, one per secret.
    File,
}

/// `agentmux-srv pack`: see `pack_cli`.
#[derive(Subcommand, Debug)]
pub enum PackAction {
    /// Say what a pack folder holds, or what is wrong with it.
    Check { folder: PathBuf },
    /// Check a pack folder and write its pack.sig.
    Sign {
        folder: PathBuf,
        /// A key file as `agentmux-widget keygen` writes it.
        #[arg(long, value_name = "FILE")]
        key: PathBuf,
    },
}

#[derive(Subcommand, Debug)]
pub enum SrvCommand {
    /// Run pending data migrations and exit. Invoked by the launcher before
    /// starting the daemon so the srv always starts with clean migrated state.
    Migrate {
        /// Print pending migrations without applying them.
        #[arg(long)]
        dry_run: bool,
        /// List all migrations and their applied/pending status.
        #[arg(long)]
        list: bool,
        /// Check every APPLIED migration post-condition (row counts, marker
        /// files) instead of running anything. Exit 0 if every check holds or
        /// is not verifiable, 3 if any is a mismatch or errored (2 is clap usage-error, so a typoed flag never reads as a data finding). This is the
        /// doctor pass from SPEC_MIGRATION_SYSTEM_HARDENING_2026_08_03 Phase 1:
        /// db_migrations only records that up() returned Ok, never that it
        /// wrote what it was meant to.
        #[arg(long)]
        verify: bool,
        /// Prepare this version's data for its first start, with srv stopped:
        /// copy the previous version's data forward when this version has
        /// none, back up, and run the pending migrations, each reported on
        /// stderr for the splash. The upgrade step of
        /// SPEC_FAST_STARTUP_UPGRADE_OWNS_MIGRATIONS_AND_UPDATES_2026_09_15 §10.
        /// It writes, so it can't be combined with the read-only flags.
        #[arg(long, conflicts_with_all = ["dry_run", "list", "verify"])]
        prepare: bool,
    },
    /// Open a browser at a headless srv that serves its own UI (`--frontend-dir`): mint a one-time
    /// code, open the browser at it, show the check phrase and ask whether it is the page you opened.
    /// Run by the same user, in a terminal. SPEC_HEADLESS_SERVER_PACKAGE_AND_LOCAL_WEB_UI §3.
    Open {
        /// The server's web port (`--web-port`). By default `open` reads it from the file the server
        /// writes beside its key file.
        #[arg(long)]
        port: Option<u16>,
        /// The server's key file (default: `srv-auth-key` in its data folder).
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
        /// Print the one-time line for your own browser instead of opening one.
        #[arg(long)]
        print: bool,
        /// The address the browser reaches the server on, when it is not `http://127.0.0.1:<port>`
        /// (the other end of a tunnel; it must match the server's `--public-origin`).
        #[arg(long)]
        origin: Option<String>,
    },
    /// Disconnect every browser from a headless srv that serves its own UI. Proves the key to the
    /// server the way `open` does, and sends nothing but that proof. Run by the same user.
    Logout {
        /// The server's web port (`--web-port`). By default read from the file the server writes
        /// beside its key file.
        #[arg(long)]
        port: Option<u16>,
        /// The server's key file (default: `srv-auth-key` in its data folder).
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
    },
    /// The AgentMux account of a running headless srv: say whether one is connected (`status`), connect one in the browser
    /// (`sign-in`) or sign out (`sign-out`). Proves the key to the server the way `open` does; the server decides whether this
    /// run is the person's own, and an agent's run changes nothing. Run by the same user.
    Account {
        /// The server's web port (`--web-port`). By default read from the file the server writes beside its key file.
        #[arg(long)]
        port: Option<u16>,
        /// The server's key file (default: `srv-auth-key` in its data folder).
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
        #[arg(value_parser = ["status", "sign-in", "sign-out"], default_value = "status")]
        action: String,
        /// `status`: the server's answer as one line of JSON.
        #[arg(long)]
        json: bool,
        /// `sign-in`: go straight to this provider (`Google` or `SignInWithApple`) instead of the email sign-in.
        #[arg(long, value_name = "NAME")]
        provider: Option<String>,
        /// `sign-in`: only print the sign-in page's address; do not open a browser.
        #[arg(long)]
        print: bool,
        /// `sign-out`: do not ask first.
        #[arg(long)]
        yes: bool,
    },
    /// Upgrade a running headless srv to the latest release: print what would happen, ask, start it and follow the restart to the
    /// new version (or to the reason it did not start). Proves the key to the server the way `open` does; the server decides
    /// whether this run is the person's own. Run by the same user, in a terminal.
    Update {
        /// The server's web port (`--web-port`). By default read from the file the server writes beside its key file.
        #[arg(long)]
        port: Option<u16>,
        /// The server's key file (default: `srv-auth-key` in its data folder).
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
        /// Only print what would happen; change nothing.
        #[arg(long)]
        check: bool,
        /// Do not ask first.
        #[arg(long)]
        yes: bool,
        /// The release to install: only the latest release, and only when it is newer than the running one.
        #[arg(long, value_name = "X.Y.Z")]
        version: Option<String>,
        /// Do not wait for agents to finish their turns.
        #[arg(long)]
        now: bool,
        /// Go back to the version that was current before the last upgrade, instead of upgrading.
        #[arg(long, conflicts_with = "version")]
        rollback: bool,
        /// No server runs: do the check, the download and the question here, and leave the plan for `agentmux` to carry out
        /// (`--port` is then the port the server will start on). Only `agentmux update` sends it.
        #[arg(long, hide = true)]
        offline: bool,
    },
    /// Print the browsers signed in to a headless srv that serves its own UI: one number, then one line per live session (its
    /// label, when it was signed in, when it was last used and when it ends), then the recent confirms. Proves the key to the
    /// server the way `open` does. Run by the same user; `agentmux sessions` and `agentmux status` show it.
    Sessions {
        /// The server's web port (`--web-port`). By default read from the file the server writes
        /// beside its key file.
        #[arg(long)]
        port: Option<u16>,
        /// The server's key file (default: `srv-auth-key` in its data folder).
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
        /// End the one live session this label names (from a `sessions` listing), instead of listing them.
        #[arg(long, value_name = "LABEL")]
        end: Option<String>,
    },
    /// Try the operating system's keychain the way the server would use it: store, read back and delete one test entry, waiting
    /// a few seconds at most and showing no prompt. Prints one word (`works`, `absent`, `no-answer` or `failed`), then
    /// optionally `: why`. Run by `agentmux setup` on Linux to choose between the keychain and owner-only files.
    ProbeKeychain,
    /// Check or sign a pack folder, for the person who makes one. No server is started and nothing is installed.
    Pack {
        #[command(subcommand)]
        action: PackAction,
    },
    /// Back up the Vault key to a `.vaultkey` file, or restore it from one. Run by `agentmux vault-key`; it
    /// runs as this program so the OS keychain item (macOS) is the one it is trusted for. No server is started.
    VaultKey {
        #[arg(value_parser = ["backup", "restore"])]
        action: String,
        /// The backup file to write (backup) or read (restore).
        #[arg(value_name = "FILE")]
        file: PathBuf,
        /// Which secret store the server uses.
        #[arg(long, value_enum)]
        secret_store: SecretStoreKind,
        /// The shared folder (identity store and file-store secrets).
        #[arg(long, value_name = "DIR")]
        shared_dir: PathBuf,
        /// The channel's versioned data folder (db/objects.db).
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
        /// The channel's instance folder (wan-identity/wan.db).
        #[arg(long, value_name = "DIR")]
        instance_dir: PathBuf,
        /// The AgentMux home folder (every channel and version's stores are under it).
        #[arg(long, value_name = "DIR")]
        home_dir: PathBuf,
        /// A file holding the passphrase (its first line), instead of typing it at the terminal.
        #[arg(long, value_name = "FILE")]
        passphrase_file: Option<PathBuf>,
    },
    /// Copy accounts, agents, memory and Vault entries from another channel on this computer into this one, once. Run by
    /// `agentmux channel import`; it runs as this program so the OS keychain items are the ones it is trusted for.
    ChannelImport {
        /// The channel to copy from (`stable`, or another channel's name).
        #[arg(long)]
        from: String,
        #[arg(long)]
        accounts: bool,
        /// Also copy a provider's own sign-in (it can sign the original out); by default those are signed in again here.
        #[arg(long)]
        copy_oauth: bool,
        #[arg(long)]
        agents: bool,
        #[arg(long)]
        memory: bool,
        /// Vault entries to copy: `all`, `tag:<tag>`, `kind:<kind>` or `id:<entry id>`.
        #[arg(long, value_name = "FILTER")]
        vault: Option<String>,
        /// Answer yes to every question (the person's own to type).
        #[arg(long)]
        yes: bool,
        #[arg(long, value_enum)]
        secret_store: SecretStoreKind,
        /// This channel's user-state folder.
        #[arg(long, value_name = "DIR")]
        state_dir: PathBuf,
        /// This channel's versioned data folder (db/objects.db).
        #[arg(long, value_name = "DIR")]
        data_dir: PathBuf,
        /// The AgentMux home folder.
        #[arg(long, value_name = "DIR")]
        home_dir: PathBuf,
    },
    /// Ask a headless srv that serves its own UI to shut down, as a termination signal does (`agentmux stop` on
    /// Windows, which has no such signal). Proves the key to the server the way `open` does. Run by the same user.
    Shutdown {
        /// The server's web port (`--web-port`). By default read from the file the server writes
        /// beside its key file.
        #[arg(long)]
        port: Option<u16>,
        /// The server's key file (default: `srv-auth-key` in its data folder).
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
    },
    /// Ask a headless srv to start `agentmux restart` outside its panes (`agentmux restart` run inside one, which
    /// could not start the server again after stopping it). Proves the key to the server the way `open` does.
    Restart {
        /// The server's web port (`--web-port`). By default read from the file the server writes
        /// beside its key file.
        #[arg(long)]
        port: Option<u16>,
        /// The server's key file (default: `srv-auth-key` in its data folder).
        #[arg(long, value_name = "FILE")]
        key_file: Option<PathBuf>,
    },
    /// Give pre-fix forks the agent id `fork_slug` gives, keeping the old one
    /// as a former slug (SPEC_FORK_SLUG_MIGRATION_2026_10_22.md §4 Phase 2).
    /// With no flag, or `--plan`, prints what would change and changes nothing.
    MigrateForkSlugs {
        /// Print the plan (the default).
        #[arg(long, conflicts_with_all = ["apply", "rollback", "restore"])]
        plan: bool,
        /// Migrate, or resume a run that stopped.
        #[arg(long, conflicts_with_all = ["rollback", "restore"])]
        apply: bool,
        /// Undo a run from its journal.jsonl, step by step.
        #[arg(long, value_name = "JOURNAL", conflicts_with = "restore")]
        rollback: Option<String>,
        /// Put a run's backup back, only while nothing has changed since.
        #[arg(long, value_name = "JOURNAL")]
        restore: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct Config {
    pub auth_key: String,
    /// A separate, narrowly-scoped credential for LAN peer discovery
    /// (mDNS TXT record + UDP broadcast responder) — NOT `auth_key`.
    /// Minted fresh per-launch, internal to srv only (never needs to
    /// leave this process except via the LAN broadcast itself, unlike
    /// `auth_key` which the launcher/frontend also need — see
    /// `LanDiscovery`'s doc comment). Broadcasting the full-access
    /// `auth_key` to anything that can receive an mDNS multicast packet
    /// or send a UDP probe used to mean a passive LAN listener got
    /// standing access to the ENTIRE local `/agentmux/service` surface,
    /// not just LAN-forwarding — this key is accepted only by the two
    /// routes LAN peer forwarding actually needs
    /// (`lan_or_full_auth_middleware` in `server/mod.rs`), so a captured
    /// value's blast radius shrinks to "can forward jekts to this
    /// instance and query which agents live here."
    pub lan_key: String,
    /// Shared secret proving a `host_ipc.Register` caller is really the
    /// paired CEF host, not an agent process (agents share `auth_key` too
    /// — see `host_ipc.rs::handle_register`'s doc comment). `None` when
    /// nobody set `AGENTMUX_HOST_REG_SECRET` — `handle_register` then
    /// refuses every registration rather than accepting one unauthenticated,
    /// since there's nothing to check the caller against. Sourced from the
    /// launcher (`agentmux-launcher::srv_spawner::SrvSpawnResult::host_reg_secret`,
    /// minted once and reused across host-only crash-restarts, exactly
    /// like `auth_key`) or, in host-owned-spawn/dev mode, from the host
    /// itself (`crates/cef/src/sidecar.rs::spawn_backend`, which
    /// generates it alongside its own `auth_key`).
    pub host_reg_secret: Option<String>,
    /// Empty when unset. Paths stay `PathBuf` (read with `var_os`) so a home
    /// directory that isn't valid UTF-8 still reaches the stores intact
    /// (Codex P2 on #3893).
    pub data_home: PathBuf,
    pub config_home: PathBuf,
    pub app_path: String,
    #[allow(dead_code)]
    pub is_dev: bool,
    pub version: &'static str,
    pub build_time: &'static str,
    pub instance_id: String,
}

impl Config {
    /// Build config from env vars + CLI args.
    /// Removes AGENTMUX_AUTH_KEY from the environment after reading (matching Go behavior).
    pub fn from_env_and_args(args: &CliArgs) -> Result<Self, String> {
        // `take` also wipes the value from the environment block that
        // /proc/<pid>/environ (and `ps eww`) read, which remove_var alone does not.
        let auth_key = agentmux_common::secret_env::take("AGENTMUX_AUTH_KEY")
            .ok_or_else(|| "AGENTMUX_AUTH_KEY environment variable is required".to_string())?;

        if auth_key.is_empty() {
            return Err("AGENTMUX_AUTH_KEY must not be empty".to_string());
        }

        // CLI flag wins over env. The launcher sets the canonical
        // `AGENTMUX_DATA_DIR` and `AGENTMUX_CONFIG_DIR` via
        // `agentmux_common::DataPaths::to_env_vars`. Pre-unification
        // names (`AGENTMUX_DATA_HOME`, `AGENTMUX_CONFIG_HOME`) are no
        // longer set — no fallback (symmetry; partial-rollout isn't a
        // supported scenario per spec §3.4 "no migration").
        // An empty `--wavedata ""` counts as absent, as it does for the lock
        // headless takes (`headless::effective_data_dir`) — otherwise the lock
        // and the stores would pick different directories (Codex P2 on #3893).
        let data_home = args
            .wavedata
            .clone()
            .filter(|p| !p.as_os_str().is_empty())
            .or_else(|| std::env::var_os("AGENTMUX_DATA_DIR").map(PathBuf::from))
            .unwrap_or_default();

        let config_home = std::env::var_os("AGENTMUX_CONFIG_DIR").map(PathBuf::from).unwrap_or_default();
        let app_path = std::env::var("AGENTMUX_APP_PATH").unwrap_or_default();
        // is_dev is now derived from AGENTMUX_RUNTIME_MODE (the
        // canonical env var emitted by the unified DataPaths layer).
        // Legacy AGENTMUX_DEV is no longer set by the launcher.
        let is_dev = matches!(
            agentmux_common::RuntimeMode::from_env(),
            Some(agentmux_common::RuntimeMode::Dev { .. })
        );

        // Two v4 UUIDs concatenated for margin over a single UUID's 122 bits
        // of randomness — same "avoid a rand/getrandom dependency just for
        // this" reasoning as agent_jekt_keys.rs's random_key_bytes(), but
        // kept as a plain string here (not raw bytes) since this only ever
        // travels as a String — an mDNS TXT record value / UDP JSON field /
        // HTTP header — never binary-serialized or HMAC-keyed.
        let lan_key = format!("{}{}", uuid::Uuid::new_v4(), uuid::Uuid::new_v4());

        // Optional — only set by a launcher/host that knows about this
        // credential. Scrub it from the env the same way AGENTMUX_AUTH_KEY
        // is scrubbed above, so it can't be read back out of this
        // process's own environment later (e.g. by a shell tool an agent
        // asks this process to run — not applicable to srv itself, but
        // matching the auth_key precedent costs nothing).
        let host_reg_secret = agentmux_common::secret_env::take("AGENTMUX_HOST_REG_SECRET").filter(|s| !s.is_empty());

        // The instance's keys are never written into a transcript.
        for key in [Some(&auth_key), Some(&lan_key), host_reg_secret.as_ref()].into_iter().flatten() {
            crate::backend::transcript::withhold::register(key);
        }

        Ok(Config {
            auth_key,
            lan_key,
            host_reg_secret,
            data_home,
            config_home,
            app_path,
            is_dev,
            version: env!("CARGO_PKG_VERSION"),
            build_time: option_env!("BUILD_TIME").unwrap_or("dev"),
            instance_id: args.instance.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VARS: [&str; 9] = [
        "AGENTMUX_AUTH_KEY",
        "AGENTMUX_DATA_DIR",
        "AGENTMUX_DATA_HOME",
        "AGENTMUX_CONFIG_DIR",
        "AGENTMUX_CONFIG_HOME",
        "AGENTMUX_APP_PATH",
        "AGENTMUX_RUNTIME_MODE",
        "AGENTMUX_DEV",
        "AGENTMUX_HOST_REG_SECRET",
    ];

    /// The process's variables, for one test at a time. They are put back when it ends: a later test in the same process still
    /// needs the folder of its own that `AGENTMUX_DATA_HOME` names.
    struct Env {
        saved: [Option<std::ffi::OsString>; VARS.len()],
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl Drop for Env {
        fn drop(&mut self) {
            for (k, v) in VARS.iter().zip(&self.saved) {
                match v {
                    Some(v) => std::env::set_var(k, v),
                    None => std::env::remove_var(k),
                }
            }
        }
    }

    fn lock() -> Env {
        let lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        Env { saved: VARS.map(|k| std::env::var_os(k)), _lock: lock }
    }

    /// Clear every env var our config reads so each test starts from
    /// a known state, regardless of leakage from prior tests.
    fn clear_env() {
        VARS.iter().for_each(|k| std::env::remove_var(k));
    }

    #[test]
    fn missing_auth_key_errors() {
        let _lock = lock();
        clear_env();
        let args = CliArgs { wavedata: None, instance: "default".to_string(), command: None, ..Default::default() };
        let result = Config::from_env_and_args(&args);
        assert!(result.is_err());
        assert!(result.unwrap_err().contains("AGENTMUX_AUTH_KEY"));
    }

    #[test]
    fn empty_auth_key_errors() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "");
        let args = CliArgs { wavedata: None, instance: "default".to_string(), command: None, ..Default::default() };
        let result = Config::from_env_and_args(&args);
        assert!(result.is_err());
        clear_env();
    }

    #[test]
    fn cli_wavedata_overrides_env() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-12345");
        std::env::set_var("AGENTMUX_DATA_DIR", "/from/env");
        let args = CliArgs {
            wavedata: Some("/from/cli".into()),
            instance: "default".to_string(),
            command: None,
            ..Default::default()
        };
        let config = Config::from_env_and_args(&args).unwrap();
        assert_eq!(config.data_home, PathBuf::from("/from/cli"));
        assert!(std::env::var("AGENTMUX_AUTH_KEY").is_err());
        clear_env();
    }

    #[test]
    fn empty_cli_wavedata_counts_as_absent() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-empty-wavedata");
        std::env::set_var("AGENTMUX_DATA_DIR", "/from/env");
        let args = CliArgs { wavedata: Some(PathBuf::new()), ..Default::default() };
        let config = Config::from_env_and_args(&args).unwrap();
        assert_eq!(config.data_home, PathBuf::from("/from/env"));
        clear_env();
    }

    #[test]
    fn env_var_parsing() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-67890");
        std::env::set_var("AGENTMUX_DATA_DIR", "/data");
        std::env::set_var("AGENTMUX_CONFIG_DIR", "/config");
        std::env::set_var("AGENTMUX_APP_PATH", "/app");
        std::env::set_var("AGENTMUX_RUNTIME_MODE", "dev:main");
        let args = CliArgs { wavedata: None, instance: "default".to_string(), command: None, ..Default::default() };
        let config = Config::from_env_and_args(&args).unwrap();
        assert_eq!(config.data_home, PathBuf::from("/data"));
        assert_eq!(config.config_home, PathBuf::from("/config"));
        assert_eq!(config.app_path, "/app");
        assert!(config.is_dev);
        clear_env();
    }

    /// A data or config dir that isn't valid UTF-8 (a Unix home with such a
    /// name) is kept byte for byte, not dropped: `std::env::var` would call it
    /// absent, and the stores would open under the default root instead.
    #[cfg(unix)]
    #[test]
    fn non_utf8_dirs_are_kept() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let _lock = lock();
        clear_env();
        let data = OsStr::from_bytes(b"/home/caf\xe9/data");
        let conf = OsStr::from_bytes(b"/home/caf\xe9/config");
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-non-utf8");
        std::env::set_var("AGENTMUX_DATA_DIR", data);
        std::env::set_var("AGENTMUX_CONFIG_DIR", conf);
        let config = Config::from_env_and_args(&CliArgs::default()).unwrap();
        assert_eq!(config.data_home.as_os_str(), data);
        assert_eq!(config.config_home.as_os_str(), conf);
        clear_env();
    }

    #[test]
    fn host_reg_secret_defaults_to_none_when_unset() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-host-reg-1");
        let args = CliArgs { wavedata: None, instance: "default".to_string(), command: None, ..Default::default() };
        let config = Config::from_env_and_args(&args).unwrap();
        assert_eq!(config.host_reg_secret, None);
        clear_env();
    }

    #[test]
    fn host_reg_secret_is_read_and_scrubbed_from_env() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-host-reg-2");
        std::env::set_var("AGENTMUX_HOST_REG_SECRET", "the-shared-secret");
        let args = CliArgs { wavedata: None, instance: "default".to_string(), command: None, ..Default::default() };
        let config = Config::from_env_and_args(&args).unwrap();
        assert_eq!(config.host_reg_secret, Some("the-shared-secret".to_string()));
        assert!(std::env::var("AGENTMUX_HOST_REG_SECRET").is_err());
        clear_env();
    }

    #[test]
    fn lan_key_is_generated_nonempty_and_distinct_from_auth_key() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-67890");
        let args = CliArgs { wavedata: None, instance: "default".to_string(), command: None, ..Default::default() };
        let config = Config::from_env_and_args(&args).unwrap();
        assert!(!config.lan_key.is_empty());
        assert_ne!(
            config.lan_key, config.auth_key,
            "the LAN-broadcast credential must never equal the full-access auth_key"
        );
        clear_env();
    }

    #[test]
    fn lan_key_is_freshly_generated_per_call_not_a_fixed_constant() {
        let _lock = lock();
        clear_env();
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-67890");
        let args = CliArgs { wavedata: None, instance: "default".to_string(), command: None, ..Default::default() };
        let first = Config::from_env_and_args(&args).unwrap().lan_key;
        std::env::set_var("AGENTMUX_AUTH_KEY", "test-key-67890");
        let second = Config::from_env_and_args(&args).unwrap().lan_key;
        assert_ne!(first, second, "each process launch must mint its own lan_key");
        clear_env();
    }

    #[test]
    fn a_test_builds_flag_is_accepted_and_not_listed_in_the_help() {
        use clap::{CommandFactory, Parser};
        let help = CliArgs::command().render_long_help().to_string();
        assert!(help.contains("--headless") && !help.contains("import-test-account"), "{help}");
        assert!(CliArgs::try_parse_from(["agentmux-srv", "--import-test-account"]).unwrap().import_test_account);
    }

    #[test]
    fn migrate_prepare_refuses_the_read_only_flags() {
        use clap::Parser;
        for flag in ["--dry-run", "--list", "--verify"] {
            let parsed = CliArgs::try_parse_from(["agentmux-srv", "migrate", "--prepare", flag]);
            assert!(parsed.is_err(), "--prepare {flag} must be refused");
        }
        assert!(CliArgs::try_parse_from(["agentmux-srv", "migrate", "--prepare"]).is_ok());
    }

    #[test]
    fn migrate_fork_slugs_takes_one_mode() {
        use clap::Parser;
        for ok in [vec![], vec!["--plan"], vec!["--apply"], vec!["--rollback", "j.jsonl"], vec!["--restore", "j.jsonl"]] {
            let args = [vec!["agentmux-srv", "migrate-fork-slugs"], ok.clone()].concat();
            assert!(CliArgs::try_parse_from(args).is_ok(), "{ok:?}");
        }
        for bad in [vec!["--apply", "--plan"], vec!["--apply", "--rollback", "j"], vec!["--rollback", "j", "--restore", "j"]] {
            let args = [vec!["agentmux-srv", "migrate-fork-slugs"], bad.clone()].concat();
            assert!(CliArgs::try_parse_from(args).is_err(), "{bad:?} is refused");
        }
    }
}
