// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux-srv vault-key`: back up the Vault key to a `.vaultkey` file, or restore it from one, on a
//! host where the Vault pane is not available (`agentmux vault-key`, SPEC_VAULT_KEY_BACKUP_AND_RESTORE_2026_12_14.md).
//!
//! It runs as this program (not the CLI alone) so on macOS it is the code identity the Keychain item
//! trusts; on every platform it uses the secret store the server's settings name. Restore is run with the
//! server stopped: it checks the backup key against every sealed row in the data files before installing it,
//! so no writer can seal a row in between. Nothing here starts or stops the server.

use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use zeroize::Zeroizing;

use crate::config::SecretStoreKind;

pub(crate) fn run(
    action: String,
    file: PathBuf,
    secret_store: SecretStoreKind,
    shared_dir: PathBuf,
    data_dir: PathBuf,
    instance_dir: PathBuf,
    home_dir: PathBuf,
    passphrase_file: Option<PathBuf>,
) -> i32 {
    if secret_store == SecretStoreKind::File {
        if let Err(e) = crate::identity::secret_store::use_file_store(shared_dir.join("secrets")) {
            eprintln!("agentmux-srv vault-key: {e}");
            return 3;
        }
        crate::identity::secret_sealing::enable();
    }
    let identity_path = shared_dir.join("identity-store.db");
    let paths = crate::backend::storage::seal_probe::ProbePaths {
        home_dir: Some(home_dir),
        shared_dir: Some(shared_dir.clone()),
        extra: vec![
            identity_path.clone(),
            data_dir.join("db").join("objects.db"),
            instance_dir.join("wan-identity").join("wan.db"),
        ],
    };
    let file_name = file.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let backup = action == "backup";
    let passphrase = match passphrase_for(passphrase_file.as_deref(), backup) {
        Ok(p) => p,
        Err(e) => {
            eprintln!("agentmux-srv vault-key: {e}");
            return 1;
        }
    };
    match action.as_str() {
        "backup" => match crate::backend::vault::key_backup::backup_key(&file, &passphrase) {
            Ok(info) => {
                record(&identity_path, "backed up the Vault key", &info.file_name, "done");
                println!(
                    "Backed up the Vault key to {}.\nKeep it somewhere safe: with its passphrase it opens the Vault and this machine's sealed keys, and it does not contain your entries or data.",
                    info.file_name
                );
                0
            }
            Err(e) => {
                record(&identity_path, "backed up the Vault key", &file_name, &crate::backend::vault::key_backup::refused_outcome(&e));
                eprintln!("agentmux-srv vault-key: {e}");
                1
            }
        },
        "restore" => {
            let probe = |key: &crate::backend::vault::seal::Key| -> Result<crate::backend::storage::seal_probe::SealedProbe, String> {
                crate::backend::storage::seal_probe::probe_paths(&paths, key)
            };
            match crate::backend::vault::key_backup::restore_key(&file, &passphrase, &probe) {
                Ok(crate::backend::vault::key_backup::RestoreOutcome::AlreadyKey) => {
                    record(&identity_path, "restored the Vault key", &file_name, "already the key");
                    println!("This is already the Vault key on this machine. Nothing was changed.");
                    0
                }
                Ok(crate::backend::vault::key_backup::RestoreOutcome::Restored { replaced, checked }) => {
                    record(&identity_path, "restored the Vault key", &file_name, "done");
                    let what = if replaced { "replaced the stored Vault key" } else { "restored the Vault key" };
                    println!(
                        "AgentMux {what} (checked {checked} sealed rows).\nStart AgentMux Headless with `agentmux start`; its Vault and the machine's sealed keys open with it."
                    );
                    0
                }
                Err(e) => {
                    record(&identity_path, "restored the Vault key", &file_name, &crate::backend::vault::key_backup::refused_outcome(&e));
                    eprintln!("agentmux-srv vault-key: {e}");
                    1
                }
            }
        }
        _ => {
            eprintln!("agentmux-srv vault-key: use `backup <FILE>` or `restore <FILE>`");
            2
        }
    }
}

/// One activity line for the attempt, when the identity store exists (never a key byte).
fn record(identity_path: &Path, action: &str, file_name: &str, outcome: &str) {
    if !identity_path.exists() {
        return;
    }
    match crate::backend::storage::store::Store::open_identity_store(identity_path) {
        Ok(store) => crate::backend::vault::key_backup::record_activity(&store, action, file_name, outcome),
        Err(e) => eprintln!("agentmux-srv vault-key: could not record the attempt in the Vault's activity ({e})"),
    }
}

/// The passphrase: from the file named (a person's own script), else typed at the terminal without echo
/// (twice on backup). Never from an argument.
fn passphrase_for(file: Option<&Path>, backup: bool) -> Result<Zeroizing<String>, String> {
    if let Some(path) = file {
        return passphrase_from_file(path);
    }
    let first = read_hidden("Passphrase: ")?;
    if backup {
        let again = read_hidden("Type it again: ")?;
        if first.as_str() != again.as_str() {
            return Err("the two passphrases did not match".to_string());
        }
    }
    Ok(first)
}

fn passphrase_from_file(path: &Path) -> Result<Zeroizing<String>, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let md = std::fs::metadata(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
        if md.is_file() && md.permissions().mode() & 0o077 != 0 {
            return Err(format!(
                "{} is readable by other users; make it owner-only (chmod 600) first",
                path.display()
            ));
        }
    }
    let text = Zeroizing::new(std::fs::read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?);
    let first = text.lines().next().unwrap_or("").trim_end_matches('\r');
    if first.is_empty() {
        return Err(format!("{} holds no passphrase", path.display()));
    }
    Ok(Zeroizing::new(first.to_string()))
}

fn read_hidden(prompt: &str) -> Result<Zeroizing<String>, String> {
    use std::io::IsTerminal;
    if !std::io::stdin().is_terminal() {
        return Err("the passphrase must be typed at a terminal, or given with --passphrase-file".to_string());
    }
    let mut out = std::io::stdout();
    let _ = write!(out, "{prompt}");
    let _ = out.flush();
    let echo = EchoOff::new()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line).map_err(|e| format!("could not read the passphrase: {e}"))?;
    drop(echo);
    println!();
    let trimmed = line.trim_end_matches(|c| c == '\r' || c == '\n').to_string();
    Ok(Zeroizing::new(trimmed))
}

#[cfg(unix)]
struct EchoOff {
    saved: libc::termios,
    fd: i32,
}

#[cfg(unix)]
impl EchoOff {
    fn new() -> Result<Self, String> {
        unsafe {
            let fd = 0;
            let mut term: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut term) != 0 {
                return Err("could not read the terminal's settings".to_string());
            }
            let saved = term;
            term.c_lflag &= !libc::ECHO;
            if libc::tcsetattr(fd, libc::TCSANOW, &term) != 0 {
                return Err("could not turn off the terminal's echo".to_string());
            }
            Ok(Self { saved, fd })
        }
    }
}

#[cfg(unix)]
impl Drop for EchoOff {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.saved);
        }
    }
}

#[cfg(windows)]
struct EchoOff {
    handle: windows_sys::Win32::Foundation::HANDLE,
    mode: u32,
}

#[cfg(windows)]
impl EchoOff {
    fn new() -> Result<Self, String> {
        use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, SetConsoleMode, ENABLE_ECHO_INPUT, STD_INPUT_HANDLE};
        unsafe {
            let handle = GetStdHandle(STD_INPUT_HANDLE);
            let mut mode: u32 = 0;
            if GetConsoleMode(handle, &mut mode) == 0 {
                return Err("could not read the console's settings".to_string());
            }
            if SetConsoleMode(handle, mode & !ENABLE_ECHO_INPUT) == 0 {
                return Err("could not turn off the console's echo".to_string());
            }
            Ok(Self { handle, mode })
        }
    }
}

#[cfg(windows)]
impl Drop for EchoOff {
    fn drop(&mut self) {
        unsafe {
            windows_sys::Win32::System::Console::SetConsoleMode(self.handle, self.mode);
        }
    }
}

#[cfg(not(any(unix, windows)))]
struct EchoOff;

#[cfg(not(any(unix, windows)))]
impl EchoOff {
    fn new() -> Result<Self, String> {
        Err("typing a hidden passphrase is not supported on this system; use --passphrase-file".to_string())
    }
}
