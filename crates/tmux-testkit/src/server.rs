// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A private tmux server for one test: its own socket, its own temporary `TMUX_TMPDIR`, and
//! `-f /dev/null` on every command.
//!
//! See the crate docs for the isolation rules. Every method that runs a tmux command panics with
//! the command, its exit status and its stderr when it fails; a test helper is allowed to be blunt
//! about that, and the socket name in the message says which server it was.

use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::{probe, tmux_bin, TmuxUnavailable, TmuxVersion, FALLBACK_MIN};

/// The counter part of a socket name; one process runs many tests under `cargo test`, and
/// `cargo nextest` gives each test a process of its own.
static NEXT_SOCKET: AtomicU32 = AtomicU32::new(0);

/// A pane as `list-panes` reports it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pane {
    /// `%0`, `%1`, …
    pub id: String,
    pub width: u16,
    pub height: u16,
    pub dead: bool,
    /// `#{pane_current_command}`, the program tmux says runs in the pane.
    pub command: String,
}

/// One private tmux server, alive for as long as this value is.
///
/// Nothing is started until the first command: `new-session`, `new-window` or a `-C` client starts
/// the server, and `kill-server` (or `Drop`) ends it. A server whose last session ends exits by
/// itself, exactly as tmux does.
#[derive(Debug)]
pub struct TmuxServer {
    bin: PathBuf,
    socket: String,
    tmpdir: TempDir,
    version: TmuxVersion,
}

impl TmuxServer {
    /// Start a private server, panicking with the reason when tmux cannot be used.
    ///
    /// A test that reached here through [`crate::require_tmux!`] cannot fail this way.
    #[track_caller]
    pub fn start() -> Self {
        match Self::try_start() {
            Ok(server) => server,
            Err(reason) => panic!("cannot start a tmux test server: {reason}"),
        }
    }

    /// Start a private server, or say why not.
    pub fn try_start() -> Result<Self, TmuxUnavailable> {
        let version = probe()?;
        if !version.at_least(FALLBACK_MIN.0, FALLBACK_MIN.1) {
            return Err(TmuxUnavailable::CannotRun {
                program: tmux_bin().display().to_string(),
                detail: format!(
                    "tmux {version} is older than the fallback floor, {}.{}",
                    FALLBACK_MIN.0, FALLBACK_MIN.1
                ),
            });
        }
        let socket = format!(
            "amx-test-{}-{}",
            std::process::id(),
            NEXT_SOCKET.fetch_add(1, Ordering::Relaxed)
        );
        // `/tmp` keeps `$TMUX_TMPDIR/tmux-<uid>/<socket>` under the Unix socket path limit (104 bytes
        // on macOS); `temp_dir()` on macOS is a long /var/folders path.
        let tmpdir = tempfile::Builder::new()
            .prefix("amx-tmux-")
            .tempdir_in("/tmp")
            .or_else(|_| tempfile::Builder::new().prefix("amx-tmux-").tempdir())
            .map_err(|error| TmuxUnavailable::Environment {
                detail: error.to_string(),
            })?;
        Ok(Self {
            bin: tmux_bin(),
            socket,
            tmpdir,
            version,
        })
    }

    /// The tmux binary every command of this server runs.
    pub fn bin(&self) -> &Path {
        &self.bin
    }

    /// The tmux version this server's commands run.
    pub fn version(&self) -> TmuxVersion {
        self.version
    }

    /// The socket name (`-L`): `amx-test-<pid>-<n>`.
    pub fn socket(&self) -> &str {
        &self.socket
    }

    /// The private `TMUX_TMPDIR`, removed when this server value drops.
    pub fn tmpdir(&self) -> &Path {
        self.tmpdir.path()
    }

    /// A `Command` with the socket, `/dev/null` config and the private environment already set.
    ///
    /// Callers add the tmux command and arguments; the harness itself never builds a shell string.
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.bin);
        command
            .arg("-L")
            .arg(&self.socket)
            .arg("-f")
            .arg("/dev/null")
            .env("TMUX_TMPDIR", self.tmpdir.path())
            .env_remove("TMUX")
            .env_remove("TMUX_PANE")
            .stdin(Stdio::null());
        command
    }

    /// Run one tmux command against this server.
    pub fn run(&self, args: &[&str]) -> io::Result<Output> {
        self.command().args(args).output()
    }

    /// Run one tmux command and return its stdout, panicking with the failure when it fails.
    #[track_caller]
    pub fn run_ok(&self, args: &[&str]) -> String {
        let output = match self.run(args) {
            Ok(output) => output,
            Err(error) => panic!(
                "tmux {} on socket {} could not be run: {error}",
                args.join(" "),
                self.socket
            ),
        };
        if !output.status.success() {
            panic!(
                "tmux {} on socket {} failed ({}): {}",
                args.join(" "),
                self.socket,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        String::from_utf8_lossy(&output.stdout).into_owned()
    }

    /// Run one tmux command and say whether it succeeded; for commands that fail by design
    /// (`has-session` on a session that is gone).
    pub fn succeeded(&self, args: &[&str]) -> bool {
        matches!(self.run(args), Ok(output) if output.status.success())
    }

    /// `new-session -d -s <name> -x 80 -y 24`, with the default shell.
    pub fn new_session(&self, name: &str) {
        self.run_ok(&["new-session", "-d", "-s", name, "-x", "80", "-y", "24"]);
    }

    /// `new-session -d -s <name> -x 80 -y 24 <command>`; the command is a shell command line, as
    /// tmux runs it (`exec /bin/cat`, `cat -v`).
    pub fn new_session_running(&self, name: &str, command: &str) {
        self.run_ok(&[
            "new-session",
            "-d",
            "-s",
            name,
            "-x",
            "80",
            "-y",
            "24",
            command,
        ]);
    }

    /// `new-window` in `target`, printing the new window id (`@1`).
    pub fn new_window(&self, target: &str) -> String {
        self.run_ok(&["new-window", "-t", target, "-P", "-F", "#{window_id}"])
            .trim()
            .to_string()
    }

    /// `split-window` in `target`, printing the new pane id (`%1`).
    pub fn split_window(&self, target: &str) -> String {
        self.run_ok(&["split-window", "-t", target, "-P", "-F", "#{pane_id}"])
            .trim()
            .to_string()
    }

    /// Type text as keystrokes, without tmux's command parser ever seeing it.
    ///
    /// This is `send-keys -H`: every byte of `bytes` is one hexadecimal argument, so a `;`, a
    /// quote, a backslash or a `$(` reaches the program exactly as written (spec §3.4). Bytes are
    /// batched at 1024 per command, as §5.5 asks of the mirror.
    #[track_caller]
    pub fn send_bytes(&self, target: &str, bytes: &[u8]) {
        for chunk in bytes.chunks(1024) {
            let mut args: Vec<String> = vec![
                "send-keys".to_string(),
                "-t".to_string(),
                target.to_string(),
                "-H".to_string(),
            ];
            args.extend(chunk.iter().map(|byte| format!("{byte:02x}")));
            let refs: Vec<&str> = args.iter().map(String::as_str).collect();
            self.run_ok(&refs);
        }
    }

    /// Type text as keystrokes (`send_bytes` of its UTF-8).
    #[track_caller]
    pub fn send_text(&self, target: &str, text: &str) {
        self.send_bytes(target, text.as_bytes());
    }

    /// Press one tmux key name (`Enter`, `Escape`, `Tab`, `BSpace`, `C-c`, `Up`), not text.
    #[track_caller]
    pub fn send_key(&self, target: &str, key: &str) {
        self.run_ok(&["send-keys", "-t", target, key]);
    }

    /// The visible screen of a pane, as `capture-pane -p` prints it.
    pub fn capture(&self, target: &str) -> String {
        self.run_ok(&["capture-pane", "-p", "-t", target])
    }

    /// The screen and history from `start` (`-` is the start of the history), `capture-pane -p -S`.
    pub fn capture_from(&self, target: &str, start: &str) -> String {
        self.run_ok(&["capture-pane", "-p", "-S", start, "-t", target])
    }

    /// Wait until a pane's screen contains `needle`, returning the screen.
    ///
    /// Polls every 20 ms; on timeout it panics with the last screen, which is the failure message a
    /// test wants.
    #[track_caller]
    pub fn wait_for_text(&self, target: &str, needle: &str, timeout: Duration) -> String {
        self.wait_for_screen(target, &format!("{needle:?}"), timeout, |screen| {
            screen.contains(needle)
        })
    }

    /// Wait until `matches` accepts a pane's screen, returning the screen.
    #[track_caller]
    pub fn wait_for_screen(
        &self,
        target: &str,
        what: &str,
        timeout: Duration,
        mut matches: impl FnMut(&str) -> bool,
    ) -> String {
        let deadline = Instant::now() + timeout;
        loop {
            let screen = self.capture(target);
            if matches(&screen) {
                return screen;
            }
            if Instant::now() >= deadline {
                panic!(
                    "tmux pane {target} on socket {} did not show {what} within {timeout:?}; the \
                     screen was:\n{screen}",
                    self.socket
                );
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// `display-message -p -t <target> <format>`.
    pub fn display(&self, target: &str, format: &str) -> String {
        self.run_ok(&["display-message", "-p", "-t", target, format])
            .trim_end_matches('\n')
            .to_string()
    }

    /// The pane's size in cells, as tmux has it (`#{pane_width}x#{pane_height}`).
    pub fn pane_size(&self, target: &str) -> (u16, u16) {
        parse_two_u16(&self.display(target, "#{pane_width} #{pane_height}"))
            .unwrap_or_else(|| panic!("tmux reported an unreadable pane size for {target}"))
    }

    /// The window's size in cells (`#{window_width}x#{window_height}`).
    pub fn window_size(&self, target: &str) -> (u16, u16) {
        parse_two_u16(&self.display(target, "#{window_width} #{window_height}"))
            .unwrap_or_else(|| panic!("tmux reported an unreadable window size for {target}"))
    }

    /// `resize-window -t <target> -x <cols> -y <rows>`, as a tab's size change sends
    /// `refresh-client -C @W:<cols>x<rows>` (spec §5.5).
    pub fn resize_window(&self, target: &str, cols: u16, rows: u16) {
        let cols = cols.to_string();
        let rows = rows.to_string();
        self.run_ok(&["resize-window", "-t", target, "-x", &cols, "-y", &rows]);
    }

    /// `resize-pane -t <target> -x <cols> -y <rows>`, as a dragged divider does (spec §5.5).
    pub fn resize_pane(&self, target: &str, cols: u16, rows: u16) {
        let cols = cols.to_string();
        let rows = rows.to_string();
        self.run_ok(&["resize-pane", "-t", target, "-x", &cols, "-y", &rows]);
    }

    /// Every pane of every session (`list-panes -a`).
    pub fn list_panes(&self) -> Vec<Pane> {
        let stdout = self.run_ok(&[
            "list-panes",
            "-a",
            "-F",
            "#{pane_id} #{pane_width} #{pane_height} #{pane_dead} #{pane_current_command}",
        ]);
        stdout.lines().filter_map(parse_pane).collect()
    }

    /// Every session name.
    pub fn list_sessions(&self) -> Vec<String> {
        self.run_ok(&["list-sessions", "-F", "#{session_name}"])
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// Whether a session of that name exists.
    pub fn has_session(&self, name: &str) -> bool {
        self.succeeded(&["has-session", "-t", name])
    }

    /// `kill-session -t <name>`.
    pub fn kill_session(&self, name: &str) {
        self.run_ok(&["kill-session", "-t", name]);
    }

    /// `kill-pane -t <target>`.
    pub fn kill_pane(&self, target: &str) {
        self.run_ok(&["kill-pane", "-t", target]);
    }

    /// `kill-server` on this server's socket, and no other.
    pub fn kill_server(&self) {
        let _ = self.run(&["kill-server"]);
    }

    /// Whether a server answers on this socket.
    pub fn is_alive(&self) -> bool {
        self.succeeded(&["list-sessions"])
    }
}

impl Drop for TmuxServer {
    fn drop(&mut self) {
        self.kill_server();
    }
}

fn parse_pane(line: &str) -> Option<Pane> {
    let mut fields = line.splitn(5, ' ');
    Some(Pane {
        id: fields.next()?.to_string(),
        width: fields.next()?.parse().ok()?,
        height: fields.next()?.parse().ok()?,
        dead: fields.next()? == "1",
        command: fields.next().unwrap_or_default().to_string(),
    })
}

fn parse_two_u16(text: &str) -> Option<(u16, u16)> {
    let mut fields = text.split_whitespace();
    Some((fields.next()?.parse().ok()?, fields.next()?.parse().ok()?))
}
