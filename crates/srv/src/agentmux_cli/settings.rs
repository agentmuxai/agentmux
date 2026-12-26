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
    /// The choices of a first run on this machine: the defaults, with `secret_store`.
    pub fn first_run(secret_store: SecretStore) -> Settings {
        Settings { secret_store, ..Settings::default() }
    }
}

/// The store a first run starts from: the one `--secret-store` named, without trying the keychain (a person who chose files must
/// not wait on a keyring that may be locked), else what `find` finds.
pub fn first_run_store_unless_named(named: Option<SecretStore>, find: impl FnOnce() -> (SecretStore, Option<String>)) -> (SecretStore, Option<String>) {
    match named {
        Some(store) => (store, None),
        None => find(),
    }
}

/// The store a first run takes when nobody chose, and when it is files the one line that says why: the operating system's own
/// keychain wherever one works, owner-only files only where none does. Windows and macOS have one. Linux is tried (a session bus
/// and a screen prove nothing: a bare window-manager session has both and no Secret Service): the server's own probe stores,
/// reads back and deletes a test entry, and the keychain is taken only if that worked. `srv_flag` is `--srv-bin`.
pub fn first_run_store(srv_flag: Option<&Path>) -> (SecretStore, Option<String>) {
    if cfg!(any(windows, target_os = "macos")) {
        return (SecretStore::Keychain, None);
    }
    if cfg!(target_os = "linux") {
        let probe = match super::exe_dir().and_then(|dir| super::find_srv_in(&dir, srv_flag)) {
            Ok(srv) => super::keyring_probe::run(&srv),
            Err(_) => super::keyring_probe::Probe::Unknown("no server program".into()),
        };
        return super::keyring_probe::store_for(&probe);
    }
    (SecretStore::File, Some("this system has no keychain AgentMux can use".to_string()))
}

/// Do setup's first-run choices apply? Only to a channel whose server never ran, and never with a folder of its own
/// (`--home`): the keychain is the machine's, one for every server on it, so an isolated server that took it would share its
/// secrets with the normal install.
pub fn first_run_applies(home_override: bool, never_ran: bool) -> bool {
    never_ran && !home_override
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
/// file starts from [`Settings::first_run`] with the store `named` on the command line, else the one `find` finds (asked only
/// then), and the line that says why when that is files. A server that has run with no file has been using the defaults, so its
/// choice stays.
///
/// A file that is there and does not read is what the error tells a person to run `setup` for, so setup gets past it: a copy is
/// kept beside it, the line says so, and the choices start over from the store `find` finds, to be asked again. Not from the
/// `named` one: that is where the person wants to go, and taken as where the secrets are now it would move them unasked.
pub fn read_for_setup(channel_dir: &Path, never_ran: bool, named: Option<SecretStore>, find: impl FnOnce() -> (SecretStore, Option<String>)) -> Result<(Settings, Option<String>), String> {
    let path = settings_path(channel_dir);
    if never_ran && !path.exists() {
        let (store, why) = first_run_store_unless_named(named, find);
        return Ok((Settings::first_run(store), why));
    }
    match read(channel_dir) {
        Ok(s) => Ok((s, None)),
        Err(e) if std::fs::read(&path).is_ok() => {
            let copy = path.with_extension("json.damaged");
            std::fs::copy(&path, &copy).map_err(|c| format!("{e} (and no copy of it could be kept: {c})"))?;
            println!("{} did not read. A copy is kept in {}; check the port and where secrets are kept.", path.display(), copy.display());
            let (store, why) = find();
            Ok((Settings::first_run(store), why))
        }
        Err(e) => Err(e),
    }
}

/// The store setup starts from when the kept settings give none. Files where secrets are already kept in files, so a damaged
/// settings file can't move this server to a store that lacks them; files too for a server kept apart in a folder of its own
/// (`--home`), since the keychain is the person's, one for every server on the machine. Else what `find` finds.
pub fn store_to_start_from(files_hold: bool, home_override: bool, find: impl FnOnce() -> (SecretStore, Option<String>)) -> (SecretStore, Option<String>) {
    if files_hold || home_override {
        return (SecretStore::File, None);
    }
    find()
}

/// Is there a settings file here that does not read?
pub fn is_damaged(channel_dir: &Path) -> bool {
    std::fs::read(settings_path(channel_dir)).is_ok() && read(channel_dir).is_err()
}

/// Why setup must not go on, or `None`. A damaged file on a server that has run may have named the keychain: with nothing
/// saved in files, a probe that answers files can't be told from a keychain that is locked just then (over ssh, say). So with
/// no store named and nobody to ask, setup stops instead of guessing.
pub fn store_unknown(damaged: bool, ran: bool, files_hold: bool, named: Option<SecretStore>, asking: bool, found: SecretStore) -> Option<String> {
    let guessed = damaged && ran && !files_hold && named.is_none() && !asking && found == SecretStore::File;
    guessed.then(|| {
        "where this server kept its secrets can't be told: its settings file did not read. Run setup again with --secret-store keychain or --secret-store file.".to_string()
    })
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

/// Write the settings, by a temporary file that is on disk before it is renamed, so a power cut can't leave an empty file.
pub fn write(channel_dir: &Path, settings: &Settings) -> std::io::Result<()> {
    let path = settings_path(channel_dir);
    let tmp = path.with_extension("json.tmp");
    let mut file = std::fs::File::create(&tmp)?;
    std::io::Write::write_all(&mut file, serde_json::to_string_pretty(settings).map_err(std::io::Error::other)?.as_bytes())?;
    file.sync_all()?;
    drop(file);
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
    fn setup_gets_past_a_damaged_file_and_keeps_a_copy_of_it() {
        for damaged in ["{ not json", ""] {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(settings_path(dir.path()), damaged).unwrap();
            let (start, _) = read_for_setup(dir.path(), false, None, || (SecretStore::Keychain, None)).unwrap();
            assert_eq!(start, Settings::first_run(SecretStore::Keychain));
            assert_eq!(std::fs::read_to_string(settings_path(dir.path()).with_extension("json.damaged")).unwrap(), damaged);
            assert!(read(dir.path()).is_err(), "the file stays as it was until setup writes the new choices");
        }
    }

    #[test]
    fn a_store_named_for_a_damaged_file_is_not_taken_for_the_one_in_use() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(settings_path(dir.path()), "{ not json").unwrap();
        for never_ran in [false, true] {
            let (start, _) = read_for_setup(dir.path(), never_ran, Some(SecretStore::Keychain), || (SecretStore::File, None)).unwrap();
            assert_eq!(start.secret_store, SecretStore::File, "never_ran={never_ran}");
        }
    }

    #[test]
    fn with_nobody_to_ask_a_damaged_file_and_a_probe_that_answers_files_stop_setup() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(settings_path(dir.path()), "{ not json").unwrap();
        assert!(is_damaged(dir.path()));
        let (start, _) = read_for_setup(dir.path(), false, None, || (SecretStore::File, Some("no keychain".to_string()))).unwrap();
        let why = store_unknown(true, true, false, None, false, start.secret_store).unwrap();
        assert!(why.contains("--secret-store keychain") && why.contains("--secret-store file"), "{why}");
        // Each of these settles it: a store named, a person to ask, secrets in files, a keychain that answered, a server
        // that never ran, a file that reads.
        assert_eq!(store_unknown(true, true, false, Some(SecretStore::Keychain), false, SecretStore::File), None);
        assert_eq!(store_unknown(true, true, false, None, true, SecretStore::File), None);
        assert_eq!(store_unknown(true, true, true, None, false, SecretStore::File), None);
        assert_eq!(store_unknown(true, true, false, None, false, SecretStore::Keychain), None);
        assert_eq!(store_unknown(true, false, false, None, false, SecretStore::File), None);
        assert_eq!(store_unknown(false, true, false, None, false, SecretStore::File), None);
        std::fs::write(settings_path(dir.path()), "{}").unwrap();
        assert!(!is_damaged(dir.path()));
    }

    #[test]
    fn a_server_in_a_folder_of_its_own_does_not_start_from_the_keychain() {
        for (files_hold, home) in [(false, true), (true, false), (true, true)] {
            let found = store_to_start_from(files_hold, home, || panic!("nothing is probed"));
            assert_eq!(found, (SecretStore::File, None), "files_hold={files_hold} home={home}");
        }
        assert_eq!(store_to_start_from(false, false, || (SecretStore::Keychain, None)), (SecretStore::Keychain, None));
    }

    #[test]
    fn the_port_pair_has_to_fit() {
        assert!(check_port(7380).is_ok() && check_port(1024).is_ok() && check_port(65534).is_ok());
        assert!(check_port(1023).is_err() && check_port(65535).is_err() && check_port(0).is_err());
    }

    #[test]
    fn a_first_run_keeps_secrets_in_the_keychain_where_there_is_one_and_in_files_where_there_is_not() {
        assert_eq!(Settings::first_run(SecretStore::Keychain).secret_store, SecretStore::Keychain);
        assert_eq!(Settings::first_run(SecretStore::File), Settings::default());
        assert_eq!(first_run_store_unless_named(Some(SecretStore::File), || panic!("a named store is not probed for")), (SecretStore::File, None));
        assert_eq!(first_run_store_unless_named(None, || (SecretStore::Keychain, None)), (SecretStore::Keychain, None));
        #[cfg(any(windows, target_os = "macos"))]
        assert_eq!(first_run_store(None), (SecretStore::Keychain, None), "the OS has one");
        // A folder of its own keeps files, whatever the machine has and whether or not the channel ever ran.
        assert!(first_run_applies(false, true));
        assert!(!first_run_applies(true, true), "an isolated home never takes the machine's keychain");
        assert!(!first_run_applies(false, false), "a server that has run keeps what it used");
        assert!(!first_run_applies(true, false));
        // Setup starts from the first run's choices only for a channel whose server never ran and that kept no file.
        let dir = tempfile::tempdir().unwrap();
        let (first, why) = read_for_setup(dir.path(), true, None, || (SecretStore::File, Some("no keychain".to_string()))).unwrap();
        assert_eq!((first, why), (Settings::first_run(SecretStore::File), Some("no keychain".to_string())));
        let (keychain, why) = read_for_setup(dir.path(), true, Some(SecretStore::Keychain), || panic!("a named store is not probed for")).unwrap();
        assert_eq!((keychain.secret_store, why), (SecretStore::Keychain, None));
        let (kept, why) = read_for_setup(dir.path(), false, None, || panic!("a server that has run is not asked again")).unwrap();
        assert_eq!((kept, why), (Settings::default(), None), "a server that has run keeps what it used");
        // A choice an earlier run kept is read back as it is, whatever the machine has.
        std::fs::write(settings_path(dir.path()), r#"{ "secret_store": "file" }"#).unwrap();
        assert_eq!(read_for_setup(dir.path(), true, None, || panic!("a kept choice is not asked again")).unwrap().0.secret_store, SecretStore::File);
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
