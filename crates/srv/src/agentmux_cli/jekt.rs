// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `agentmux jekt`: send a message to another agent, or read the messages waiting for you, through the
//! running instance's per-user local endpoint (the tmux support spec §7.2 and §11).
//!
//! Identity is explicit: `--token-file` or `--token-fd` holds this agent's own token, and with it the
//! message carries the agent's real identity. With neither the message goes as unproven, labelled by
//! AgentMux (`TRUST=self-declared`, `TIER=info`, never sensitive). This command never reads an identity
//! from the environment: `AGENTMUX_*` is ignored, and said so when one is set.
//!
//! The tool finds the endpoint from the data home (`--channel`/`--home`), never from `AGENTMUX_*`. It
//! needs no instance key and gets no other MuxAPI access.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};

use agentmux_common::jekt_local;
use agentmux_common::DataPaths;
use clap::{Args, Subcommand};

/// A message is the same limit `Message` send applies; anything larger is refused before it is sent.
const MAX_MESSAGE_BYTES: usize = agentmux_common::jekt_local::MAX_MESSAGE_BYTES;
/// A token is small; a larger file is not one.
const MAX_TOKEN_BYTES: u64 = 64 * 1024;

#[derive(Args, Debug)]
pub(super) struct JektArgs {
    #[command(subcommand)]
    pub(super) command: JektCmd,
}

#[derive(Subcommand, Debug)]
pub(super) enum JektCmd {
    /// Send a message to one agent.
    Send {
        /// The agent's name (its AGENTMUX_AGENT_ID).
        #[arg(long)]
        to: String,
        /// The text to send.
        #[arg(long, conflicts_with = "file")]
        message: Option<String>,
        /// A file whose text is the message.
        #[arg(long, value_name = "FILE", conflicts_with = "message")]
        file: Option<PathBuf>,
        /// A file holding this agent's token. Without one the message is unproven.
        #[arg(long, value_name = "FILE", conflicts_with = "token_fd")]
        token_file: Option<PathBuf>,
        /// A descriptor (Unix) or pipe handle (Windows; 0 is stdin) holding this agent's token.
        #[arg(long, value_name = "N", conflicts_with = "token_file")]
        token_fd: Option<i64>,
        /// Refused: a token on the command line is visible to every process on this machine.
        #[arg(long, hide = true, value_name = "TOKEN")]
        token: Option<String>,
    },
    /// Read the messages waiting for you.
    Inbox {
        /// A file holding this agent's token; the inbox cannot be read without one.
        #[arg(long, value_name = "FILE", conflicts_with = "token_fd")]
        token_file: Option<PathBuf>,
        /// A descriptor (Unix) or pipe handle (Windows; 0 is stdin) holding this agent's token.
        #[arg(long, value_name = "N", conflicts_with = "token_file")]
        token_fd: Option<i64>,
        /// Show the waiting messages without marking them read.
        #[arg(long)]
        peek: bool,
        /// Refused: a token on the command line is visible to every process on this machine.
        #[arg(long, hide = true, value_name = "TOKEN")]
        token: Option<String>,
    },
}

pub(super) fn cmd_jekt(paths: &DataPaths, args: JektArgs) -> i32 {
    let endpoint = jekt_local::endpoint(&paths.instance_runtime_dir);
    match args.command {
        JektCmd::Send { to, message, file, token, token_file, token_fd } => {
            if token.is_some() {
                warn!("a token on the command line is visible to every process on this machine; pass it with --token-file or --token-fd");
                return 2;
            }
            let text = match message_text(message, file) {
                Ok(text) => text,
                Err(why) => {
                    warn!("{why}");
                    return 2;
                }
            };
            let token = match read_token(token_file.as_deref(), token_fd) {
                Ok(token) => token,
                Err(why) => {
                    warn!("{why}");
                    return 2;
                }
            };
            let request = serde_json::json!({ "op": "send", "to": to, "message": text, "token": token });
            match ask(&endpoint, &request) {
                Ok(answer) => {
                    if answer.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                        match answer.get("result").and_then(|v| v.as_str()) {
                            Some(result) => tell!("{result}"),
                            None => tell!("sent"),
                        }
                        0
                    } else {
                        warn!("{}", answer.get("error").and_then(|v| v.as_str()).unwrap_or("the message was not sent"));
                        1
                    }
                }
                Err(why) => {
                    warn!("cannot reach AgentMux on this channel: {why}. Is it running?");
                    3
                }
            }
        }
        JektCmd::Inbox { token, token_file, token_fd, peek } => {
            if token.is_some() {
                warn!("a token on the command line is visible to every process on this machine; pass it with --token-file or --token-fd");
                return 2;
            }
            let token = match read_token(token_file.as_deref(), token_fd) {
                Ok(Some(token)) => token,
                Ok(None) => {
                    warn!("the inbox needs this agent's token: pass --token-file or --token-fd. Without one there is no agent to read for.");
                    return 2;
                }
                Err(why) => {
                    warn!("{why}");
                    return 2;
                }
            };
            let request = serde_json::json!({ "op": "inbox", "token": token, "peek": peek });
            match ask(&endpoint, &request) {
                Ok(answer) if answer.get("ok").and_then(|v| v.as_bool()) == Some(true) => {
                    let messages = answer.get("messages").and_then(|v| v.as_array()).cloned().unwrap_or_default();
                    if messages.is_empty() {
                        tell!("No messages waiting.");
                        return 0;
                    }
                    for message in &messages {
                        if let Some(marker) = message.get("marker").and_then(|v| v.as_str()) {
                            tell!("{marker}");
                        }
                        if message.get("status").and_then(|v| v.as_str()) == Some("waiting for the person") {
                            tell!("Status: waiting for the person — the body is withheld until the person decides; nothing here releases it.");
                        }
                        tell!("");
                    }
                    if !peek {
                        tell!("(Read: these messages are marked read and will not be delivered again. Use --peek to look without marking.)");
                    } else {
                        tell!("(Peek: these messages are not marked read and will be returned again.)");
                    }
                    0
                }
                Ok(answer) => {
                    warn!("{}", answer.get("error").and_then(|v| v.as_str()).unwrap_or("the inbox was not read"));
                    1
                }
                Err(why) => {
                    warn!("cannot reach AgentMux on this channel: {why}. Is it running?");
                    3
                }
            }
        }
    }
}

/// Say, once, that the environment is not an identity. Called before the CLI takes `AGENTMUX_*` out of
/// the environment, so it sees what the shell carried.
pub(super) fn warn_ignored_env() {
    let mut names: Vec<String> = std::env::vars_os()
        .map(|(name, _)| name.to_string_lossy().into_owned())
        .filter(|name| name.starts_with("AGENTMUX_") && name != "AGENTMUX_HOME_OVERRIDE")
        .collect();
    if names.is_empty() {
        return;
    }
    names.sort();
    names.dedup();
    warn!(
        "jekt does not take an identity from the environment; ignored {}. Pass --token-file or --token-fd to send as an agent.",
        names.join(", ")
    );
}

/// The message from `--message` or `--file`; exactly one is accepted.
fn message_text(message: Option<String>, file: Option<PathBuf>) -> Result<String, String> {
    match (message, file) {
        (Some(message), None) => {
            if message.trim().is_empty() {
                return Err("--message is empty; there is nothing to send".to_string());
            }
            if message.len() > MAX_MESSAGE_BYTES {
                return Err(format!("--message is longer than {} bytes; that is not a message", MAX_MESSAGE_BYTES));
            }
            Ok(message)
        }
        (None, Some(path)) => {
            let file = std::fs::File::open(&path).map_err(|e| format!("cannot open {}: {e}", path.display()))?;
            let mut text = String::new();
            let mut limited = file.take(MAX_MESSAGE_BYTES as u64 + 1);
            limited
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
            if text.len() > MAX_MESSAGE_BYTES {
                return Err(format!("{} is larger than {} bytes; that is not a message", path.display(), MAX_MESSAGE_BYTES));
            }
            if text.trim().is_empty() {
                return Err(format!("{} is empty; there is nothing to send", path.display()));
            }
            Ok(text)
        }
        (Some(_), Some(_)) => Err("give one of --message and --file, not both".to_string()),
        (None, None) => Err("give the message with --message <text> or --file <path>".to_string()),
    }
}

/// The agent's token, from the file or descriptor it was given in; `None` when neither was given.
fn read_token(file: Option<&Path>, fd: Option<i64>) -> Result<Option<String>, String> {
    let token = match (file, fd) {
        (Some(path), None) => read_token_file(path)?,
        (None, Some(fd)) => read_token_fd(fd)?,
        (Some(_), Some(_)) => return Err("give one of --token-file and --token-fd, not both".to_string()),
        (None, None) => return Ok(None),
    };
    let token = token.trim().to_string();
    if token.is_empty() {
        return Err("the token is empty".to_string());
    }
    if token.len() as u64 > MAX_TOKEN_BYTES {
        return Err("the token is larger than any token this AgentMux issues".to_string());
    }
    Ok(Some(token))
}

fn read_token_file(path: &Path) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|e| format!("cannot open the token file {}: {e}", path.display()))?;
    let mut text = String::new();
    let mut limited = file.take(MAX_TOKEN_BYTES + 1);
    limited
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read the token file {}: {e}", path.display()))?;
    Ok(text)
}

#[cfg(unix)]
fn read_token_fd(fd: i64) -> Result<String, String> {
    use std::os::unix::io::FromRawFd;
    let fd = i32::try_from(fd).map_err(|_| format!("--token-fd {fd} is not a file descriptor"))?;
    if fd < 0 {
        return Err(format!("--token-fd {fd} is not a file descriptor"));
    }
    // SAFETY: the descriptor is the caller's, and `ManuallyDrop` means this process never closes it.
    let file = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(fd) });
    let reader: &std::fs::File = &file;
    let mut text = String::new();
    let mut limited = reader.take(MAX_TOKEN_BYTES + 1);
    limited
        .read_to_string(&mut text)
        .map_err(|e| format!("cannot read the token from descriptor {fd}: {e}"))?;
    Ok(text)
}

#[cfg(windows)]
fn read_token_fd(fd: i64) -> Result<String, String> {
    use std::os::windows::io::FromRawHandle;
    let mut text = String::new();
    match fd {
        // A standard stream, as a script that feeds the token through stdin does.
        0 => {
            std::io::stdin()
                .lock()
                .take(MAX_TOKEN_BYTES + 1)
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read the token from stdin: {e}"))?;
        }
        1 | 2 => return Err("--token-fd 1 and 2 are for output, not a token".to_string()),
        // Any other number is a pipe handle the caller inherited (a decimal handle number).
        _ => {
            let handle = parse_handle(fd)?;
            // SAFETY: the handle is the caller's, and `ManuallyDrop` means this process never closes it.
            let file = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_handle(handle) });
            let reader: &std::fs::File = &file;
            let mut limited = reader.take(MAX_TOKEN_BYTES + 1);
            limited
                .read_to_string(&mut text)
                .map_err(|e| format!("cannot read the token from handle {fd}: {e}"))?;
        }
    }
    Ok(text)
}

#[cfg(windows)]
fn parse_handle(fd: i64) -> Result<*mut std::ffi::c_void, String> {
    if fd < 0 {
        return Err(format!("--token-fd {fd} is not a pipe handle"));
    }
    Ok(fd as usize as *mut std::ffi::c_void)
}

/// One request line, one answer line, over the endpoint's own transport. No instance key is sent.
fn ask(endpoint: &jekt_local::Endpoint, request: &serde_json::Value) -> Result<serde_json::Value, String> {
    let line = round_trip(endpoint, &request.to_string())?;
    serde_json::from_str(&line).map_err(|e| format!("the answer from AgentMux could not be read: {e}"))
}

#[cfg(unix)]
fn round_trip(endpoint: &jekt_local::Endpoint, request: &str) -> Result<String, String> {
    use std::time::Duration;
    verify_the_endpoint_socket(endpoint)?;
    let mut stream = std::os::unix::net::UnixStream::connect(endpoint.socket_path()).map_err(|e| format!("{e}"))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(300)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(10)));
    writeln!(stream, "{request}").map_err(|e| format!("{e}"))?;
    stream.flush().map_err(|e| format!("{e}"))?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).map_err(|e| format!("{e}"))?;
    Ok(line)
}

/// Before anything is written: the runtime folder is this user's and private, and the socket is this
/// user's. A socket another account owns is not this AgentMux, whatever it calls itself.
#[cfg(unix)]
fn verify_the_endpoint_socket(endpoint: &jekt_local::Endpoint) -> Result<(), String> {
    use std::os::unix::fs::{FileTypeExt, MetadataExt};
    let path = endpoint.socket_path();
    let dir = path.parent().ok_or_else(|| "the AgentMux endpoint path has no folder".to_string())?;
    let dir_meta = std::fs::metadata(dir).map_err(|e| format!("cannot read the AgentMux runtime folder: {e}"))?;
    // SAFETY: geteuid has no preconditions.
    let me = unsafe { libc::geteuid() };
    if dir_meta.uid() != me || dir_meta.mode() & 0o077 != 0 {
        return Err("the AgentMux runtime folder is not private to this user; refusing to connect".to_string());
    }
    let meta = std::fs::metadata(path).map_err(|e| format!("cannot read the AgentMux endpoint socket: {e}"))?;
    if !meta.file_type().is_socket() || meta.uid() != me {
        return Err("the AgentMux endpoint is not this user's socket; refusing to connect".to_string());
    }
    Ok(())
}

/// Before anything is written: the process on the other end of the pipe must run as this user. A pipe
/// another account created is not this AgentMux, whatever it calls itself, and the token must not go
/// to it.
#[cfg(windows)]
fn verify_the_endpoint_pipe(stream: &std::fs::File) -> Result<(), String> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, HANDLE};
    use windows_sys::Win32::Security::Authorization::ConvertSidToStringSidW;
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

    const NOT_OURS: &str = "the program on the AgentMux endpoint is not running as you, so it is not this AgentMux; nothing was sent";
    // SAFETY: every handle is closed on the paths below; the token buffer is as long as the call asked
    // for, and it is read as TOKEN_USER only after that call succeeded.
    unsafe {
        let mut pid = 0u32;
        if GetNamedPipeServerProcessId(stream.as_raw_handle() as HANDLE, &mut pid) == 0 {
            return Err(NOT_OURS.to_string());
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if process.is_null() {
            return Err(NOT_OURS.to_string());
        }
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
            CloseHandle(process);
            return Err(NOT_OURS.to_string());
        }
        let mut size = 0u32;
        GetTokenInformation(token, TokenUser, std::ptr::null_mut(), 0, &mut size);
        // `TOKEN_USER` needs pointer alignment: a `u64` buffer, as `owner_only::user_sid` uses.
        let mut buf = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let mut got = 0u32;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut got) != 0;
        let server_rid = token_integrity_rid(token);
        CloseHandle(token);
        CloseHandle(process);
        if !ok {
            return Err(NOT_OURS.to_string());
        }
        let user = &*(buf.as_ptr() as *const TOKEN_USER);
        let mut raw: *mut u16 = std::ptr::null_mut();
        if ConvertSidToStringSidW(user.User.Sid, &mut raw) == 0 || raw.is_null() {
            return Err(NOT_OURS.to_string());
        }
        let mut len = 0usize;
        while *raw.add(len) != 0 {
            len += 1;
        }
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(raw, len));
        LocalFree(raw as *mut _);
        let same_user = matches!(agentmux_common::owner_only::user_sid(), Some(ours) if ours.eq_ignore_ascii_case(&sid));
        // A lower-integrity process is not this AgentMux either: it could be a sandboxed stand-in.
        let integrity = match (server_rid, self_integrity_rid()) {
            (Some(server), Some(caller)) => integrity_ok(server, caller),
            _ => false,
        };
        if same_user && integrity {
            Ok(())
        } else {
            Err(NOT_OURS.to_string())
        }
    }
}

/// The integrity RID (`TokenIntegrityLevel`) of an open token.
#[cfg(windows)]
fn token_integrity_rid(token: windows_sys::Win32::Foundation::HANDLE) -> Option<u32> {
    use windows_sys::Win32::Security::{GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TokenIntegrityLevel, TOKEN_MANDATORY_LABEL};

    // SAFETY: `buf` is 8-byte aligned and as long as the call asked for; the label is read only after
    // the call succeeded, and its SID pointers belong to that buffer.
    unsafe {
        let mut size = 0u32;
        GetTokenInformation(token, TokenIntegrityLevel, std::ptr::null_mut(), 0, &mut size);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).div_ceil(8).max(1)];
        let mut got = 0u32;
        if GetTokenInformation(token, TokenIntegrityLevel, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32, &mut got) == 0 {
            return None;
        }
        let label = &*(buf.as_ptr() as *const TOKEN_MANDATORY_LABEL);
        let count = *GetSidSubAuthorityCount(label.Label.Sid);
        if count == 0 {
            return None;
        }
        Some(*GetSidSubAuthority(label.Label.Sid, (count - 1) as u32))
    }
}

#[cfg(windows)]
fn self_integrity_rid() -> Option<u32> {
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::Security::TOKEN_QUERY;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

    // SAFETY: the token is this process's and is closed here.
    unsafe {
        let mut token: HANDLE = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let rid = token_integrity_rid(token);
        CloseHandle(token);
        rid
    }
}

/// The server may run at the caller's integrity or higher, never lower.
#[cfg(windows)]
fn integrity_ok(server: u32, caller: u32) -> bool {
    server >= caller
}

#[cfg(windows)]
fn round_trip(endpoint: &jekt_local::Endpoint, request: &str) -> Result<String, String> {
    use std::time::{Duration, Instant};
    let name = endpoint.pipe_name();
    let started = Instant::now();
    let mut options = std::fs::OpenOptions::new();
    options.read(true).write(true);
    // Identification-level impersonation only: the server cannot act as this client.
    {
        use std::os::windows::fs::OpenOptionsExt;
        options.security_qos_flags(0x0010_0000 | 0x0001_0000); // SECURITY_SQOS_PRESENT | SECURITY_IDENTIFICATION
    }
    let mut stream = loop {
        match options.open(name) {
            Ok(stream) => break stream,
            // ERROR_PIPE_BUSY: the server is between instances; retry briefly as any client does.
            Err(e) if e.raw_os_error() == Some(231) && started.elapsed() < Duration::from_secs(2) => {
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(format!("{e}")),
        }
    };
    verify_the_endpoint_pipe(&stream)?;
    writeln!(stream, "{request}").map_err(|e| format!("{e}"))?;
    stream.flush().map_err(|e| format!("{e}"))?;
    let mut line = String::new();
    BufReader::new(stream).read_line(&mut line).map_err(|e| format!("{e}"))?;
    Ok(line)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exactly_one_message_source_is_accepted() {
        assert_eq!(message_text(Some("hello".into()), None).unwrap(), "hello");
        assert!(message_text(None, None).is_err());
        assert!(message_text(Some(" ".into()), None).is_err());
        let dir = std::env::temp_dir().join(format!("amx-jekt-cli-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("message.txt");
        std::fs::write(&file, "from a file\n").unwrap();
        assert_eq!(message_text(None, Some(file.clone())).unwrap(), "from a file\n");
        std::fs::write(dir.join("empty.txt"), "  \n").unwrap();
        assert!(message_text(None, Some(dir.join("empty.txt"))).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_token_file_is_trimmed_and_an_empty_one_is_refused() {
        let dir = std::env::temp_dir().join(format!("amx-jekt-token-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let token = dir.join("token");
        std::fs::write(&token, "  tok-1\n").unwrap();
        assert_eq!(read_token(Some(&token), None).unwrap(), Some("tok-1".to_string()));
        std::fs::write(&token, "\n").unwrap();
        assert!(read_token(Some(&token), None).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A descriptor is read as it is, and is never closed by this process.
    #[cfg(unix)]
    #[test]
    fn a_token_from_a_descriptor_is_read() {
        use std::io::{Seek, SeekFrom};
        use std::os::unix::io::IntoRawFd;
        let mut file = tempfile::tempfile().unwrap();
        file.write_all(b"tok-fd\n").unwrap();
        file.flush().unwrap();
        // The write left the offset at EOF; the reader reads from the descriptor's position.
        file.seek(SeekFrom::Start(0)).unwrap();
        let fd = file.into_raw_fd();
        let token = read_token(None, Some(fd as i64)).unwrap();
        assert_eq!(token, Some("tok-fd".to_string()));
        // The reader left the descriptor open, so closing it here is safe (a double close could hit another's number).
        unsafe { libc::close(fd) };
    }

    /// The socket path is only this AgentMux if its folder is this user's and private, and the socket is
    /// this user's: a socket another account owns is refused before anything is written.
    #[cfg(unix)]
    #[test]
    fn the_endpoint_socket_must_be_this_users_and_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("amx-jekt-owner-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let socket = dir.join("jekt.sock");
        let _listener = std::os::unix::net::UnixListener::bind(&socket).unwrap();
        let endpoint = jekt_local::Endpoint::Socket(socket.clone());
        assert!(verify_the_endpoint_socket(&endpoint).is_ok());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(verify_the_endpoint_socket(&endpoint).is_err(), "a shared folder is refused");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_file(&socket).unwrap();
        std::fs::write(&socket, b"not a socket").unwrap();
        assert!(verify_the_endpoint_socket(&endpoint).is_err(), "a plain file is refused");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The server may run at the caller's integrity or higher, never lower.
    #[cfg(windows)]
    #[test]
    fn the_endpoint_must_not_run_at_lower_integrity() {
        assert!(integrity_ok(0x3000, 0x2000), "system serving a medium caller is fine");
        assert!(integrity_ok(0x2000, 0x2000), "the same level is fine");
        assert!(!integrity_ok(0x1000, 0x2000), "a low-integrity stand-in is not this AgentMux");
    }

    #[test]
    fn only_an_agentmux_variable_is_a_warning_and_the_home_override_is_not() {
        // The filter itself, not `warn_ignored_env` (which reads this process's environment).
        let names = ["AGENTMUX_AGENT_TOKEN", "AGENTMUX_HOME_OVERRIDE", "PATH"];
        let mut ignored: Vec<&str> = names
            .into_iter()
            .filter(|name| name.starts_with("AGENTMUX_") && *name != "AGENTMUX_HOME_OVERRIDE")
            .collect();
        ignored.sort();
        assert_eq!(ignored, ["AGENTMUX_AGENT_TOKEN"]);
    }
}
