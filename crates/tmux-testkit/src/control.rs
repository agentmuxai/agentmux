// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A tmux control-mode client for tests: `tmux -C` over pipes, `tmux -CC` over a pty, with
//! `%begin`/`%end`/`%error` replies matched in order and the raw stream recorded to a fixture file.
//!
//! This is the harness, not the parser. It reads tmux's byte stream into lines, keeps them all for
//! assertions, and records the raw bytes when asked; #49263's parser tests use the fixtures this
//! records from a real tmux, so the parser's tests need no server at all (spec §12.1).

use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::server::TmuxServer;
use crate::TmuxVersion;

/// How the client is attached: `-C` over pipes, or `-CC` over a pty where `-C` is not enough (§5.2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ControlMode {
    /// `tmux -C`: the control protocol on stdin/stdout, no terminal.
    Pipes,
    /// `tmux -CC`: the same protocol wrapped in a DCS (`ESC P…p`), on a pty.
    ClientTerminal,
}

impl ControlMode {
    /// The tmux flag for this mode.
    pub fn flag(self) -> &'static str {
        match self {
            ControlMode::Pipes => "-C",
            ControlMode::ClientTerminal => "-CC",
        }
    }
}

/// What went wrong with a control-mode client.
#[derive(Debug)]
pub enum ControlError {
    /// Spawning the client, or writing a command to it, failed.
    Io(io::Error),
    /// The client sent nothing matching `what` before the timeout.
    TimedOut { what: String, tail: String },
    /// The client exited (a detach, `%exit`, or the tmux server went away).
    ClientExited { tail: String },
    /// tmux answered a command with `%error`.
    TmuxReply { command: String, reply: String },
    /// tmux is older than control mode needs (3.2).
    TooOld { version: TmuxVersion },
}

impl std::fmt::Display for ControlError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ControlError::Io(error) => write!(f, "{error}"),
            ControlError::TimedOut { what, tail } => write!(
                f,
                "the tmux control client sent nothing matching {what} before the timeout; its \
                 last lines were:\n{tail}"
            ),
            ControlError::ClientExited { tail } => write!(
                f,
                "the tmux control client exited (a detach, %exit, or the server or session \
                 ended); its last lines were:\n{tail}"
            ),
            ControlError::TmuxReply { command, reply } => {
                write!(f, "tmux answered {command:?} with %error: {reply}")
            }
            ControlError::TooOld { version } => write!(
                f,
                "tmux {version} is older than 3.2, so control mode cannot be used"
            ),
        }
    }
}

impl std::error::Error for ControlError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ControlError::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ControlError {
    fn from(error: io::Error) -> Self {
        ControlError::Io(error)
    }
}

/// One control-mode client, detached and ended when it drops.
pub struct ControlClient {
    mode: ControlMode,
    child: ClientChild,
    writer: Option<Box<dyn Write + Send>>,
    lines: Receiver<String>,
    seen: Vec<String>,
    wait_cursor: usize,
    recorder: Arc<Mutex<Option<RecordTarget>>>,
    // Joined in `detach` once the client has exited, so the last bytes are recorded.
    reader: Option<std::thread::JoinHandle<()>>,
    // The pty master must outlive the -CC client, or its terminal goes away under it.
    _master: Option<Box<dyn portable_pty::MasterPty + Send>>,
}

impl ControlClient {
    /// Attach over pipes (`tmux -C`), panicking with the reason when the client cannot start.
    #[track_caller]
    pub fn attach(server: &TmuxServer, session: &str) -> Self {
        Self::try_attach(server, session, ControlMode::Pipes)
            .unwrap_or_else(|error| panic!("cannot attach tmux -C to {session:?}: {error}"))
    }

    /// Attach over a pty (`tmux -CC`), panicking with the reason when the client cannot start.
    #[track_caller]
    pub fn attach_pty(server: &TmuxServer, session: &str) -> Self {
        Self::try_attach(server, session, ControlMode::ClientTerminal)
            .unwrap_or_else(|error| panic!("cannot attach tmux -CC to {session:?}: {error}"))
    }

    /// Attach in `mode`, or say why not.
    pub fn try_attach(
        server: &TmuxServer,
        session: &str,
        mode: ControlMode,
    ) -> Result<Self, ControlError> {
        Self::open(server, session, mode, None)
    }

    /// Attach in `mode` and record every raw byte the client sends, from the first one, to `path`.
    ///
    /// This is how the parser's fixtures are recorded (`record(name)` in the harness plan): the
    /// file holds the `-CC` DCS wrapper and the whole protocol stream, so a replay test needs no
    /// tmux.
    pub fn attach_recorded(
        server: &TmuxServer,
        session: &str,
        mode: ControlMode,
        path: &Path,
    ) -> Result<Self, ControlError> {
        Self::open(server, session, mode, Some(path.to_path_buf()))
    }

    /// Start recording from now on; `path` is truncated.
    pub fn record_to(&mut self, path: &Path) -> Result<(), ControlError> {
        let target = RecordTarget::create(path)?;
        *self.recorder.lock().expect("recording lock") = Some(target);
        Ok(())
    }

    /// Stop recording, returning the file that holds what was recorded.
    pub fn stop_recording(&mut self) -> Option<PathBuf> {
        let target = self.recorder.lock().expect("recording lock").take();
        target.map(|mut target| {
            let _ = target.file.flush();
            target.path
        })
    }

    /// How this client is attached.
    pub fn mode(&self) -> ControlMode {
        self.mode
    }

    /// Send one tmux command line (no newline in it).
    pub fn send_command(&mut self, command: &str) -> Result<(), ControlError> {
        assert!(
            !command.contains('\n') && !command.contains('\r'),
            "a control-mode command is one line: {command:?}"
        );
        if self.writer.is_none() {
            return Err(ControlError::ClientExited {
                tail: self.seen_tail(),
            });
        }
        let writer = self.writer.as_mut().expect("writer checked above");
        writer.write_all(command.as_bytes())?;
        writer.write_all(b"\n")?;
        writer.flush()?;
        Ok(())
    }

    /// Send a command and return the text tmux prints between `%begin` and `%end`.
    ///
    /// `%error` is an error. Notifications that arrive while the command is in flight are kept in
    /// [`Self::all_output`] for later assertions; the reply is pipelined without waiting for
    /// anything else, as §5.6 asks. A reply line that only looks like a terminator (the command
    /// printed `%end …`) is payload: the terminator is matched by the frame's timestamp and number.
    pub fn command(&mut self, command: &str) -> Result<String, ControlError> {
        self.send_command(command)?;
        self.read_frame(command)
    }

    /// Read one `%begin`…`%end`/`%error` frame, returning its payload lines.
    fn read_frame(&mut self, command: &str) -> Result<String, ControlError> {
        let deadline = Instant::now() + Duration::from_secs(10);
        let mut frame: Option<FrameId> = None;
        let mut reply = Vec::new();
        loop {
            let line = self
                .next_line(deadline)
                .map_err(|error| with_what(error, &format!("a reply to {command:?}")))?;
            if frame.is_none() {
                // Before the frame opens, a line is a notification (`%output`, `%session-changed`):
                // it is kept in `seen` and the frame begins at the first `%begin`.
                frame = frame_id(&line, "%begin");
                continue;
            }
            if frame == frame_id(&line, "%end") {
                return Ok(reply.join("\n"));
            }
            if frame == frame_id(&line, "%error") {
                return Err(ControlError::TmuxReply {
                    command: command.to_string(),
                    reply: reply.join("\n"),
                });
            }
            reply.push(line);
        }
    }

    /// Wait until the client's output contains `needle`, anywhere from the last wait on.
    pub fn wait_for(&mut self, needle: &str, timeout: Duration) -> Result<(), ControlError> {
        let deadline = Instant::now() + timeout;
        loop {
            if let Some(cursor) = cursor_past_match(&self.seen, self.wait_cursor, needle) {
                self.wait_cursor = cursor;
                return Ok(());
            }
            self.next_line(deadline)
                .map_err(|error| with_what(error, &format!("{needle:?}")))?;
        }
    }

    /// Everything the client has sent so far, one line per entry (for failure messages).
    pub fn all_output(&self) -> String {
        self.seen.join("\n")
    }

    /// Detach: send `detach-client`, close the client's input, and end the process.
    ///
    /// The tmux server and its sessions keep running; only this client goes. Dropping the value
    /// does the same.
    pub fn detach(&mut self) {
        let _ = self.send_command("detach-client");
        // Closing the input is the detach for a pipe client that ignored the command.
        self.writer = None;
        let deadline = Instant::now() + Duration::from_secs(2);
        let mut gone = false;
        while Instant::now() < deadline {
            if self.child.exited() {
                gone = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        if !gone {
            self.child.kill();
            gone = self.child.exited();
        }
        if gone {
            // The reader has its last bytes only once the client's stream has ended.
            if let Some(reader) = self.reader.take() {
                let _ = reader.join();
            }
        }
    }

    fn open(
        server: &TmuxServer,
        session: &str,
        mode: ControlMode,
        record: Option<PathBuf>,
    ) -> Result<Self, ControlError> {
        if !server.version().supports_control_mode() {
            return Err(ControlError::TooOld {
                version: server.version(),
            });
        }
        let recorder = match record {
            Some(path) => Some(RecordTarget::create(&path)?),
            None => None,
        };
        let recorder = Arc::new(Mutex::new(recorder));
        let (writer, reader, child, master) = match mode {
            ControlMode::Pipes => spawn_pipes(server, session)?,
            ControlMode::ClientTerminal => spawn_pty(server, session)?,
        };
        let (sender, lines) = mpsc::channel();
        let reader = spawn_reader(reader, sender, Arc::clone(&recorder));
        let mut client = Self {
            mode,
            child,
            writer: Some(writer),
            lines,
            seen: Vec::new(),
            wait_cursor: 0,
            recorder,
            reader: Some(reader),
            _master: master,
        };
        // The initial `%begin`/`%end` block of §5.4: consumed here so the first `command()` the test
        // sends is the one matched, and so nothing is written before tmux has its tty in raw mode
        // (a `-CC` client would otherwise echo the first command into its own stream).
        client.await_handshake()?;
        Ok(client)
    }

    /// Consume the attach handshake: the first `%begin`…`%end` block (spec §5.4 step 1).
    fn await_handshake(&mut self) -> Result<(), ControlError> {
        self.read_frame("attach-session").map(|_| ())
    }

    /// The next complete line from the client, kept in `seen` for assertions.
    fn next_line(&mut self, deadline: Instant) -> Result<String, ControlError> {
        let now = Instant::now();
        if now >= deadline {
            return Err(ControlError::TimedOut {
                what: String::new(),
                tail: self.seen_tail(),
            });
        }
        match self.lines.recv_timeout(deadline - now) {
            Ok(line) => {
                let line = strip_dcs_prefix(line);
                self.seen.push(line.clone());
                Ok(line)
            }
            Err(RecvTimeoutError::Timeout) => Err(ControlError::TimedOut {
                what: String::new(),
                tail: self.seen_tail(),
            }),
            Err(RecvTimeoutError::Disconnected) => Err(ControlError::ClientExited {
                tail: self.seen_tail(),
            }),
        }
    }

    fn seen_tail(&self) -> String {
        let start = self.seen.len().saturating_sub(30);
        self.seen[start..].join("\n")
    }
}

impl Drop for ControlClient {
    fn drop(&mut self) {
        self.detach();
    }
}

/// The client process, either a pipe child or a pty child.
enum ClientChild {
    Pipes(std::process::Child),
    Pty(Box<dyn portable_pty::Child + Send + Sync>),
}

impl ClientChild {
    fn exited(&mut self) -> bool {
        match self {
            ClientChild::Pipes(child) => matches!(child.try_wait(), Ok(Some(_))),
            ClientChild::Pty(child) => matches!(child.try_wait(), Ok(Some(_))),
        }
    }

    fn kill(&mut self) {
        let _ = match self {
            ClientChild::Pipes(child) => child.kill(),
            ClientChild::Pty(child) => child.kill(),
        };
    }
}

/// The raw stream tap: every chunk read, written here before it is split into lines.
struct RecordTarget {
    path: PathBuf,
    file: File,
}

impl RecordTarget {
    fn create(path: &Path) -> Result<Self, ControlError> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)?;
            }
        }
        let file = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(true)
            .open(path)?;
        Ok(Self {
            path: path.to_path_buf(),
            file,
        })
    }
}

fn spawn_pipes(
    server: &TmuxServer,
    session: &str,
) -> Result<
    (
        Box<dyn Write + Send>,
        Box<dyn Read + Send>,
        ClientChild,
        Option<Box<dyn portable_pty::MasterPty + Send>>,
    ),
    ControlError,
> {
    let mut command = server.command();
    command
        .args(["-C", "attach-session", "-t", session])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::inherit());
    let mut child = command.spawn()?;
    let writer = child.stdin.take().expect("a piped client stdin");
    let reader = child.stdout.take().expect("a piped client stdout");
    Ok((
        Box::new(writer),
        Box::new(reader),
        ClientChild::Pipes(child),
        None,
    ))
}

fn spawn_pty(
    server: &TmuxServer,
    session: &str,
) -> Result<
    (
        Box<dyn Write + Send>,
        Box<dyn Read + Send>,
        ClientChild,
        Option<Box<dyn portable_pty::MasterPty + Send>>,
    ),
    ControlError,
> {
    let system = portable_pty::native_pty_system();
    let pair = system
        .openpty(portable_pty::PtySize {
            rows: 24,
            cols: 80,
            pixel_width: 0,
            pixel_height: 0,
        })
        .map_err(|error| ControlError::Io(io::Error::other(error.to_string())))?;
    let mut command = portable_pty::CommandBuilder::new(server.bin());
    command.args([
        "-L",
        server.socket(),
        "-f",
        "/dev/null",
        "-CC",
        "attach-session",
        "-t",
        session,
    ]);
    command.env("TMUX_TMPDIR", server.tmpdir());
    command.env_remove("TMUX");
    command.env_remove("TMUX_PANE");
    let child = pair
        .slave
        .spawn_command(command)
        .map_err(|error| ControlError::Io(io::Error::other(error.to_string())))?;
    let portable_pty::PtyPair { slave, master } = pair;
    drop(slave);
    let reader = master
        .try_clone_reader()
        .map_err(|error| ControlError::Io(io::Error::other(error.to_string())))?;
    let writer = master
        .take_writer()
        .map_err(|error| ControlError::Io(io::Error::other(error.to_string())))?;
    Ok((writer, reader, ClientChild::Pty(child), Some(master)))
}

/// Read the client's stream, tap it into the recording, and hand complete lines over the channel.
fn spawn_reader(
    mut reader: Box<dyn Read + Send>,
    lines: mpsc::Sender<String>,
    recorder: Arc<Mutex<Option<RecordTarget>>>,
) -> std::thread::JoinHandle<()> {
    std::thread::Builder::new()
        .name("tmux-testkit-control".to_string())
        .spawn(move || {
            let mut partial: Vec<u8> = Vec::new();
            let mut buffer = [0u8; 8192];
            loop {
                let read = match reader.read(&mut buffer) {
                    Ok(0) => break,
                    Ok(read) => read,
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                };
                let chunk = &buffer[..read];
                if let Ok(mut recording) = recorder.lock() {
                    if let Some(recording) = recording.as_mut() {
                        let _ = recording.file.write_all(chunk);
                        let _ = recording.file.flush();
                    }
                }
                partial.extend_from_slice(chunk);
                while let Some(newline) = partial.iter().position(|byte| *byte == b'\n') {
                    let mut line: Vec<u8> = partial.drain(..=newline).collect();
                    line.pop();
                    if line.last() == Some(&b'\r') {
                        line.pop();
                    }
                    if lines
                        .send(String::from_utf8_lossy(&line).into_owned())
                        .is_err()
                    {
                        return;
                    }
                }
            }
            if !partial.is_empty() {
                let _ = lines.send(String::from_utf8_lossy(&partial).into_owned());
            }
        })
        .expect("spawn the tmux control reader thread")
}

/// `-CC` wraps its stream in a DCS (`ESC P…p` … `ESC \`); the harness reads the protocol, so the
/// introducer on the first line is dropped here. The raw bytes are recorded before this point.
fn strip_dcs_prefix(line: String) -> String {
    let Some(rest) = line.strip_prefix("\u{1b}P") else {
        return line;
    };
    match rest.find('p') {
        Some(end) => rest[end + 1..].to_string(),
        None => line,
    }
}

/// The timestamp and command number that identify one control-mode reply frame.
///
/// `%begin 1796493128 265 0` and `%end 1796493128 265 0` are one frame; matching on both is what
/// keeps a command's output line that starts with `%end ` from ending the frame early.
#[derive(Debug, Clone, PartialEq, Eq)]
struct FrameId {
    timestamp: String,
    number: String,
}

/// Where a wait leaves the cursor: just past the first line at or after `from` that contains
/// `needle`. Lines that arrived after it (a second notification, or a reply read while a command
/// was in flight) stay for a later [`ControlClient::wait_for`], which would otherwise time out on an
/// event the client already received.
fn cursor_past_match(seen: &[String], from: usize, needle: &str) -> Option<usize> {
    let rest = seen.get(from..)?;
    rest.iter().position(|line| line.contains(needle)).map(|found| from + found + 1)
}

/// The frame `line` opens or terminates (`"%begin"`, `"%end"`, `"%error"`), if it is that marker.
fn frame_id(line: &str, marker: &str) -> Option<FrameId> {
    let mut parts = line.split_whitespace();
    if parts.next()? != marker {
        return None;
    }
    let timestamp = parts.next()?.to_string();
    let number = parts.next()?.to_string();
    Some(FrameId { timestamp, number })
}

fn with_what(error: ControlError, what: &str) -> ControlError {
    match error {
        ControlError::TimedOut { tail, .. } => ControlError::TimedOut {
            what: what.to_string(),
            tail,
        },
        other => other,
    }
}

#[cfg(test)]
mod cursor_tests {
    use super::cursor_past_match;

    fn lines(texts: &[&str]) -> Vec<String> {
        texts.iter().map(|text| text.to_string()).collect()
    }

    #[test]
    fn a_wait_stops_just_past_its_own_line_so_later_notifications_stay() {
        // A command read three notifications while it waited for its reply; a test then waits for
        // two of them in sequence.
        let seen = lines(&["%output %0 first", "%output %0 second", "%output %0 third"]);
        let after_first = cursor_past_match(&seen, 0, "first").expect("the first event is there");
        assert_eq!(after_first, 1, "the cursor stops just past the matching line");
        // Before the fix the cursor would have jumped to `seen.len()` and this second wait would
        // have timed out on an event the client had already received.
        assert_eq!(cursor_past_match(&seen, after_first, "second"), Some(2));
        assert_eq!(cursor_past_match(&seen, 2, "third"), Some(3));
        assert_eq!(cursor_past_match(&seen, 3, "third"), None, "nothing is left after the last wait");
    }

    #[test]
    fn a_wait_does_not_see_lines_before_its_cursor() {
        let seen = lines(&["%output a", "%output b"]);
        assert_eq!(cursor_past_match(&seen, 1, "a"), None);
        assert_eq!(cursor_past_match(&seen, 2, "b"), None);
        assert_eq!(cursor_past_match(&seen, 3, "b"), None, "a cursor at or past the end matches nothing");
    }
}
