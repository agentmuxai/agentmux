// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What `agentmux setup` chose for this channel, kept in `agentmux-server.json` in the channel's folder
//! and read by `run` (so a service, which passes no arguments, starts the server the way the person
//! set it up). A flag on the command line wins over a value kept here; a missing file is the defaults.

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

pub const SETTINGS_FILE: &str = "agentmux-server.json";
/// The web port when none was chosen; the websocket port is the next one.
pub const DEFAULT_PORT: u16 = 7380;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum SecretStore {
    /// Owner-only files under `~/.agentmux/shared/secrets/`, for a machine with no keychain.
    File,
    /// The operating system's keychain, as the desktop app uses.
    Keychain,
}

impl SecretStore {
    pub fn flag(self) -> &'static str {
        match self {
            SecretStore::File => "file",
            SecretStore::Keychain => "keychain",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub port: u16,
    pub secret_store: SecretStore,
    /// The address a browser reaches the server on when it is not the server's own (`ssh -L`):
    /// `http://127.0.0.1:<port>`.
    pub public_origin: Option<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings { port: DEFAULT_PORT, secret_store: SecretStore::File, public_origin: None }
    }
}

impl Settings {
    /// The choices of a first run on this machine: the defaults, with the store that suits it.
    pub fn first_run() -> Settings {
        Settings { secret_store: default_secret_store(has_keychain()), ..Settings::default() }
    }
}

/// The store a first run takes when nobody chose: the operating system's own where there is one, else files.
pub fn default_secret_store(keychain: bool) -> SecretStore {
    if keychain { SecretStore::Keychain } else { SecretStore::File }
}

/// Does this machine have an operating-system keychain the server can use? Windows and macOS do; Linux only in a desktop session.
fn has_keychain() -> bool {
    if cfg!(any(windows, target_os = "macos")) {
        return true;
    }
    cfg!(target_os = "linux") && linux_desktop_keyring(|name| std::env::var_os(name).is_some_and(|v| !v.is_empty()))
}

/// A Linux desktop session (a session bus and a screen); `set` says whether a variable is set.
fn linux_desktop_keyring(set: impl Fn(&str) -> bool) -> bool {
    set("DBUS_SESSION_BUS_ADDRESS") && (set("DISPLAY") || set("WAYLAND_DISPLAY"))
}

pub fn settings_path(channel_dir: &Path) -> PathBuf {
    channel_dir.join(SETTINGS_FILE)
}

/// The kept settings: the defaults when there is no file (a server started with none keeps doing what it did), an error when the file is there and does not read.
pub fn read(channel_dir: &Path) -> Result<Settings, String> {
    let path = settings_path(channel_dir);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let settings: Settings = serde_json::from_str(&text).map_err(|e| format!("{} does not read ({e}); fix it or run `agentmux setup`", path.display()))?;
            check_port(settings.port).map_err(|e| format!("{}: {e}; fix it or run `agentmux setup`", path.display()))?;
            Ok(settings)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Settings::default()),
        Err(e) => Err(format!("cannot read {}: {e}", path.display())),
    }
}

/// The settings `setup` starts from: as [`read`], except that a channel whose server has never run (`never_ran`) and that has no
/// file starts from [`Settings::first_run`]. A server that has run with no file has been using the defaults, so its choice stays.
pub fn read_for_setup(channel_dir: &Path, never_ran: bool) -> Result<Settings, String> {
    if never_ran && !settings_path(channel_dir).exists() {
        return Ok(Settings::first_run());
    }
    read(channel_dir)
}

/// Has no server ever run on this channel? Judged by what outlives an upgrade: no data folder of any version (this one's, or one
/// under `versions/`) holds the server's key file, and the shared file store of secrets is absent or empty. A server that has run
/// before may have kept secrets in that store, and a first run's choice must not move them out of reach.
pub fn channel_never_ran(instance_dir: &Path, data_dir: &Path, shared_secrets: &Path, key_file_name: &str) -> bool {
    if data_dir.join(key_file_name).exists() {
        return false;
    }
    let versions = std::fs::read_dir(instance_dir.join("versions")).into_iter().flatten().flatten();
    if versions.into_iter().any(|v| v.path().join("data").join(key_file_name).exists()) {
        return false;
    }
    std::fs::read_dir(shared_secrets).map_or(true, |mut entries| entries.next().is_none())
}

/// Write the settings, by a temporary file and a rename.
pub fn write(channel_dir: &Path, settings: &Settings) -> std::io::Result<()> {
    let path = settings_path(channel_dir);
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?)?;
    std::fs::rename(&tmp, &path)
}

/// The port pair a start uses: the websocket port is the next one, so the web port can be at most 65534.
pub fn check_port(port: u16) -> Result<u16, String> {
    if (1024..=65534).contains(&port) { Ok(port) } else { Err(format!("port {port}: choose one from 1024 to 65534")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kept_port_that_cannot_be_used_is_refused_where_it_is_read() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [0u16, 80, 65535] {
            std::fs::write(settings_path(dir.path()), format!("{{\"port\": {bad}, \"secret_store\": \"file\"}}")).unwrap();
            let err = read(dir.path()).unwrap_err();
            assert!(err.contains("agentmux setup"), "{err}");
        }
    }

    #[test]
    fn no_file_is_the_defaults_and_a_written_file_is_read_back() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read(dir.path()).unwrap(), Settings::default(), "a server started with no file keeps the store it has been using");
        assert_eq!(Settings::default().port, 7380);
        let chosen = Settings { port: 7500, secret_store: SecretStore::Keychain, public_origin: Some("http://127.0.0.1:8080".into()) };
        write(dir.path(), &chosen).unwrap();
        assert_eq!(read(dir.path()).unwrap(), chosen);
        assert!(!dir.path().join("agentmux-server.json.tmp").exists());
    }

    #[test]
    fn a_file_with_only_some_choices_keeps_the_defaults_for_the_rest() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(settings_path(dir.path()), r#"{ "port": 7401 }"#).unwrap();
        assert_eq!(read(dir.path()).unwrap(), Settings { port: 7401, ..Settings::default() });
    }

    #[test]
    fn a_file_that_does_not_read_is_an_error_not_the_defaults() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(settings_path(dir.path()), "{ not json").unwrap();
        let e = read(dir.path()).unwrap_err();
        assert!(e.contains("agentmux-server.json") && e.contains("agentmux setup"), "{e}");
        std::fs::write(settings_path(dir.path()), r#"{ "secret_store": "vault" }"#).unwrap();
        assert!(read(dir.path()).is_err(), "an unknown store is refused");
    }

    #[test]
    fn the_port_pair_has_to_fit() {
        assert!(check_port(7380).is_ok() && check_port(1024).is_ok() && check_port(65534).is_ok());
        assert!(check_port(1023).is_err() && check_port(65535).is_err() && check_port(0).is_err());
    }

    #[test]
    fn a_first_run_keeps_secrets_in_the_keychain_where_there_is_one_and_in_files_where_there_is_not() {
        assert_eq!(default_secret_store(true), SecretStore::Keychain);
        assert_eq!(default_secret_store(false), SecretStore::File);
        let has = |names: &'static [&'static str]| move |n: &str| names.contains(&n);
        assert!(linux_desktop_keyring(has(&["DBUS_SESSION_BUS_ADDRESS", "WAYLAND_DISPLAY"])));
        assert!(linux_desktop_keyring(has(&["DBUS_SESSION_BUS_ADDRESS", "DISPLAY"])));
        assert!(!linux_desktop_keyring(has(&["DBUS_SESSION_BUS_ADDRESS"])), "a bus with no screen is a server");
        assert!(!linux_desktop_keyring(has(&["DISPLAY"])), "a screen with no session bus has no keyring");
        assert!(!linux_desktop_keyring(has(&[])));
        // Setup starts from the first run's choices only for a channel whose server never ran and that kept no file.
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(read_for_setup(dir.path(), true).unwrap(), Settings::first_run());
        assert_eq!(read_for_setup(dir.path(), false).unwrap(), Settings::default(), "a server that has run keeps what it used");
        // A choice an earlier run kept is read back as it is, whatever the machine has.
        std::fs::write(settings_path(dir.path()), r#"{ "secret_store": "file" }"#).unwrap();
        assert_eq!(read_for_setup(dir.path(), true).unwrap().secret_store, SecretStore::File);
        assert_eq!(read(dir.path()).unwrap().secret_store, SecretStore::File);
    }

    #[test]
    fn a_channel_never_ran_only_when_nothing_that_outlives_an_upgrade_says_otherwise() {
        let root = tempfile::tempdir().unwrap();
        let (instance, secrets) = (root.path().join("channels").join("headless"), root.path().join("shared").join("secrets"));
        let data = instance.join("versions").join("0.60.50").join("data");
        assert!(channel_never_ran(&instance, &data, &secrets, "srv-auth-key"), "nothing is there");
        // A file store with something in it: a server kept secrets there, whichever version it was.
        std::fs::create_dir_all(&secrets).unwrap();
        assert!(channel_never_ran(&instance, &data, &secrets, "srv-auth-key"), "an empty store is nothing");
        std::fs::write(secrets.join("a-secret"), b"x").unwrap();
        assert!(!channel_never_ran(&instance, &data, &secrets, "srv-auth-key"));
        std::fs::remove_file(secrets.join("a-secret")).unwrap();
        // A key file in this version's data folder, or in the folder of an earlier version.
        let earlier = instance.join("versions").join("0.60.48").join("data");
        std::fs::create_dir_all(&earlier).unwrap();
        assert!(channel_never_ran(&instance, &data, &secrets, "srv-auth-key"));
        std::fs::write(earlier.join("srv-auth-key"), b"k").unwrap();
        assert!(!channel_never_ran(&instance, &data, &secrets, "srv-auth-key"), "an earlier version ran here");
        std::fs::remove_file(earlier.join("srv-auth-key")).unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("srv-auth-key"), b"k").unwrap();
        assert!(!channel_never_ran(&instance, &data, &secrets, "srv-auth-key"), "this version ran here");
    }

    #[test]
    fn the_store_flag_is_what_the_server_takes() {
        assert_eq!(SecretStore::File.flag(), "file");
        assert_eq!(SecretStore::Keychain.flag(), "keychain");
    }
}
