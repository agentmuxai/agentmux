// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The tmux test harness: scripted tmux sessions and control-mode clients on a private server.
//!
//! `docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md` §12.1 asks for one harness that every part of the
//! tmux work tests on, and this crate is it. It is test-only: no release build links it. A part
//! opts in with a dev-dependency and one line at the top of a test:
//!
//! ```text
//! let _tmux = agentmux_tmux_testkit::require_tmux!();
//! let server = agentmux_tmux_testkit::TmuxServer::start();
//! server.new_session_running("work", "exec /bin/cat");
//! server.send_text("work", "hello\n");
//! server.wait_for_text("work", "hello", std::time::Duration::from_secs(5));
//! let mut client = agentmux_tmux_testkit::ControlClient::attach(&server, "work");
//! let sessions = client.command("list-sessions -F '#{session_name}'").unwrap();
//! ```
//!
//! # Isolation: a test never touches the person's tmux
//!
//! Every [`TmuxServer`] is a server of its own:
//!
//! * its own socket, `-L amx-test-<pid>-<n>` (the process id and a counter make it unique per test
//!   process, which is what `cargo nextest` gives each test);
//! * its own temporary `TMUX_TMPDIR`, so its socket is not in the person's socket directory;
//! * `-f /dev/null` on every command, so no `.tmux.conf` is read;
//! * `TMUX` and `TMUX_PANE` removed from the environment, so a test that runs inside a tmux pane
//!   still talks to its own server;
//! * [`TmuxServer`]'s `Drop` runs `kill-server` on that socket and nothing else. No test kills a
//!   server by name.
//!
//! # A missing tmux: failed in CI, skipped visibly locally
//!
//! [`require_tmux!`] fails the test when `CI` is set and tmux cannot be run, and skips the test with
//! the reason printed when it is not. Use it as the first statement of a test. `AGENTMUX_TMUX_BIN`
//! names an unusual binary.
//!
//! [`require_tmux_version!`] additionally skips when the tmux is older than the version the test
//! needs, **in CI too**, with the reason printed: the nightly matrix deliberately runs tmux 3.2a,
//! where the 3.4 features do not exist, and a skip there is the correct result rather than a
//! failure. Both macros are written for a test function (they `return` to skip).
//!
//! # The floor
//!
//! The fallback work (part 2) needs tmux 2.1. Control mode (part 3) needs 3.2: `-C`/`-CC`,
//! `refresh-client -C`, `pause-after`/`%pause`/`%continue`/`%extended-output` and `send-keys -H`.
//! [`ControlClient`] is for control-mode tests and with them assumes 3.2. `ubuntu-latest` (24.04)
//! ships 3.4 and Homebrew ships the latest release; the nightly matrix pins 3.2a, 3.3a, 3.4 and the
//! latest, built from source by `scripts/install-tmux.sh`.
//!
//! # Recording fixtures
//!
//! [`ControlClient::attach_recorded`] saves the raw byte stream of a `-C`/`-CC` attach, from the
//! first byte, to a file. #49263 uses it to record the parser's fixtures from a real tmux, and the
//! layout and quoting tests then run on those fixtures without a server (§12.1).

use std::fmt;
use std::path::PathBuf;
use std::process::Command;

pub mod server;

pub use server::{Pane, TmuxServer};

#[cfg(unix)]
pub mod control;

#[cfg(unix)]
pub use control::{ControlClient, ControlError, ControlMode};

#[cfg(test)]
mod tests;

/// The minimum tmux the fallback work (part 2) needs: `new-session -A`, `-L`, `prefix None`, `mouse`.
pub const FALLBACK_MIN: (u32, u32) = (2, 1);

/// The minimum tmux the control-mode work (part 3) needs: see the crate docs.
pub const CONTROL_MIN: (u32, u32) = (3, 2);

/// A tmux version, as `tmux -V` prints it (`tmux 3.4`, `tmux 3.2a`, `tmux next-3.5`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct TmuxVersion {
    pub major: u32,
    pub minor: u32,
    /// The patch number after a second dot (`3.5.1`); `0` when the release has none.
    pub patch: u32,
    /// The letter some tmux releases carry after the minor (`3.2a`).
    pub suffix: Option<char>,
}

impl TmuxVersion {
    /// Parse the output of `tmux -V`.
    pub fn parse(output: &str) -> Option<Self> {
        let text = output.trim();
        let text = text.strip_prefix("tmux ")?;
        // A development build prints `tmux next-3.5`.
        let text = text.strip_prefix("next-").unwrap_or(text);
        let mut rest = text;
        let major = take_digits(&mut rest)?;
        rest = rest.strip_prefix('.')?;
        let minor = take_digits(&mut rest)?;
        let mut patch = 0;
        let mut suffix = None;
        if let Some(c) = rest.chars().next() {
            if c == '.' {
                rest = rest.strip_prefix('.').expect("checked above");
                patch = take_digits(&mut rest)?;
            } else if c.is_ascii_alphabetic() {
                suffix = Some(c);
                rest = &rest[c.len_utf8()..];
                if let Some(tail) = rest.strip_prefix('.') {
                    rest = tail;
                    patch = take_digits(&mut rest)?;
                }
            }
        }
        if !rest.is_empty() {
            return None;
        }
        Some(Self {
            major,
            minor,
            patch,
            suffix,
        })
    }

    /// Whether this version is at least `major.minor`.
    pub fn at_least(&self, major: u32, minor: u32) -> bool {
        (self.major, self.minor) >= (major, minor)
    }

    /// Whether this version is at least the control-mode floor (3.2).
    pub fn supports_control_mode(&self) -> bool {
        self.at_least(CONTROL_MIN.0, CONTROL_MIN.1)
    }
}

impl fmt::Display for TmuxVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.major, self.minor)?;
        if let Some(suffix) = self.suffix {
            write!(f, "{suffix}")?;
        }
        if self.patch > 0 {
            write!(f, ".{}", self.patch)?;
        }
        Ok(())
    }
}

fn take_digits(text: &mut &str) -> Option<u32> {
    let len = text.chars().take_while(|c| c.is_ascii_digit()).count();
    if len == 0 {
        return None;
    }
    let (digits, rest) = text.split_at(len);
    *text = rest;
    digits.parse().ok()
}

/// Why tmux cannot be used here, with what to do about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TmuxUnavailable {
    /// `tmux` was not on `PATH` (or was not the name `AGENTMUX_TMUX_BIN` gives).
    NotFound { program: String },
    /// tmux is there but could not be run, or `tmux -V` failed.
    CannotRun { program: String, detail: String },
    /// `tmux -V` printed something this harness does not understand.
    Unparseable { program: String, output: String },
    /// A private temporary directory could not be made.
    Environment { detail: String },
}

impl fmt::Display for TmuxUnavailable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            TmuxUnavailable::NotFound { program } => write!(
                f,
                "`{program}` is not installed (or not on PATH). Install tmux 3.2 or newer; on \
                 Windows tmux runs only in WSL or on another computer, so these tests run on Linux \
                 and macOS. AGENTMUX_TMUX_BIN names an unusual binary."
            ),
            TmuxUnavailable::CannotRun { program, detail } => {
                write!(f, "`{program}` could not be run: {detail}")
            }
            TmuxUnavailable::Unparseable { program, output } => write!(
                f,
                "`{program} -V` printed {output:?}, which is not a tmux version this harness reads \
                 (expected `tmux 3.2a`, `tmux 3.4` or `tmux next-3.5`)"
            ),
            TmuxUnavailable::Environment { detail } => {
                write!(
                    f,
                    "a private tmux temporary directory could not be made: {detail}"
                )
            }
        }
    }
}

impl std::error::Error for TmuxUnavailable {}

/// The tmux binary: `AGENTMUX_TMUX_BIN` when set, else `tmux`.
pub fn tmux_bin() -> PathBuf {
    std::env::var_os("AGENTMUX_TMUX_BIN")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("tmux"))
}

/// Run `tmux -V` and read the version, or say why it cannot be used.
pub fn probe() -> Result<TmuxVersion, TmuxUnavailable> {
    let bin = tmux_bin();
    let program = bin.display().to_string();
    let output = Command::new(&bin).arg("-V").output().map_err(|error| {
        if error.kind() == std::io::ErrorKind::NotFound {
            TmuxUnavailable::NotFound {
                program: program.clone(),
            }
        } else {
            TmuxUnavailable::CannotRun {
                program: program.clone(),
                detail: error.to_string(),
            }
        }
    })?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(TmuxUnavailable::CannotRun {
            program,
            detail: format!("`tmux -V` exited {}: {}", output.status, stderr.trim()),
        });
    }
    TmuxVersion::parse(&stdout).ok_or(TmuxUnavailable::Unparseable {
        program,
        output: stdout.trim().to_string(),
    })
}

/// Whether this process runs under CI, where a missing tmux is a failure rather than a skip.
pub fn is_ci() -> bool {
    matches!(std::env::var("CI"), Ok(value) if !value.is_empty() && value != "false")
}

/// Fail a test in CI when tmux is missing, and skip it with the reason printed when it is not.
///
/// ```text
/// #[test]
/// fn a_session_takes_keys() {
///     let _tmux = agentmux_tmux_testkit::require_tmux!();
///     // ...
/// }
/// ```
#[macro_export]
macro_rules! require_tmux {
    () => {
        match $crate::probe() {
            Ok(version) => {
                eprintln!(
                    "tmux {version} at {} (socket isolation: one server per test)",
                    $crate::tmux_bin().display()
                );
                version
            }
            Err(reason) => {
                if $crate::is_ci() {
                    panic!("tmux is required in CI but cannot be used: {reason}");
                }
                // There is no runtime skip in Rust: a test that returns normally has passed, and the
                // printed reason is the record. `scripts/tmux-tests.sh` runs with output shown.
                eprintln!("SKIP (tmux unavailable): {reason}");
                return;
            }
        }
    };
}

/// [`require_tmux!`], and skip when the tmux is older than `major.minor` (in CI too: the nightly
/// matrix runs 3.2a, where later features do not exist).
///
/// ```text
/// #[test]
/// fn pause_after_is_honoured() {
///     let _tmux = agentmux_tmux_testkit::require_tmux_version!(3, 3);
///     // ...
/// }
/// ```
#[macro_export]
macro_rules! require_tmux_version {
    ($major:literal, $minor:literal) => {{
        let version = $crate::require_tmux!();
        if !version.at_least($major, $minor) {
            eprintln!(
                "SKIP (tmux {}): this test needs tmux {}.{} or newer",
                version, $major, $minor
            );
            return;
        }
        version
    }};
}
