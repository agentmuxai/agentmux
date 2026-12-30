// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The macOS Keychain entry Claude Code keeps an account's login in: its name, and the tool that reaches it. Only
//! used to delete the entry of an account the person removes (`remove`); nothing is read or copied for a container
//! (`own_login`).

#[cfg(target_os = "macos")]
use zeroize::Zeroizing;

pub(crate) mod remove;

/// The service name Claude Code uses on macOS for the login of `config_dir` (an absolute path, as
/// `CLAUDE_CONFIG_DIR` holds it).
pub(crate) fn service_name(config_dir: &str) -> String {
    use sha2::{Digest, Sha256};
    let digest = Sha256::digest(config_dir.as_bytes());
    format!("Claude Code-credentials-{}", hex::encode(&digest[..4]))
}

/// The real Keychain, through `/usr/bin/security`: the entries Claude Code writes allow that tool to read them
/// without a prompt.
#[cfg(target_os = "macos")]
pub(crate) struct SecurityCli;

#[cfg(target_os = "macos")]
impl SecurityCli {
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(10);

    fn user() -> Result<String, String> {
        std::env::var("USER")
            .ok()
            .filter(|u| !u.is_empty())
            .ok_or_else(|| "no USER in the environment".to_string())
    }

    /// Runs `security` with `args` (and `stdin` when given), waits at most [`Self::LIMIT`], and returns the exit
    /// code and stdout. Polls rather than spending a thread on the wait.
    fn run(args: &[&str], stdin: Option<&str>) -> Result<(i32, Zeroizing<String>), String> {
        use std::io::{Read as _, Write as _};
        use std::process::{Command, Stdio};
        // A test finds no login in the person's Keychain and puts none there.
        #[cfg(any(test, feature = "test-support"))]
        if !crate::identity::secret_store::stand_in::real_is_asked_for() {
            return if args.first() == Some(&"find-generic-password") { Ok((44, Zeroizing::default())) } else { Err("a test doesn't change the login Keychain".to_string()) };
        }
        let mut command = Command::new("/usr/bin/security");
        command
            .args(args)
            .stdin(if stdin.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        // The tool needs nothing of this instance's identity.
        crate::backend::pane_env::sanitize_external_std_command(&mut command);
        let mut child = command.spawn().map_err(|e| e.to_string())?;
        if let (Some(text), Some(mut pipe)) = (stdin, child.stdin.take()) {
            pipe.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        }
        let deadline = std::time::Instant::now() + Self::LIMIT;
        let status = loop {
            if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
                break status;
            }
            if std::time::Instant::now() >= deadline {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the Keychain didn't answer in time".to_string());
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        };
        let mut out = Zeroizing::new(String::new());
        if let Some(mut pipe) = child.stdout.take() {
            let _ = pipe.read_to_string(&mut out);
        }
        Ok((status.code().unwrap_or(-1), out))
    }
}
