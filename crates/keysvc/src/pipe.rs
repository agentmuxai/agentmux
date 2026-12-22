// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The named pipe the server asks over. One request and one answer per connection, each connection on its own thread
//! that gives up after a few seconds, and only a few at a time. The identity of the asker (account and session) comes
//! from the pipe's impersonation; the process comes from the pipe's client process id; the decision is [`decide`].

use crate::caller;
use crate::handle::Owned;
use crate::handler::Handler;
use crate::register::{self, Shared};
use crate::store::Store;
use crate::wrap::Wrap;
use agentmux_common::keysvc::policy::{decide, Rules};
use agentmux_common::keysvc::protocol::{self, Request, Response, PIPE_NAME};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Duration;
use windows_sys::Win32::Foundation::{GetLastError, LocalFree, ERROR_PIPE_CONNECTED, HANDLE};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, RevertToSelf, TokenSessionId, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY,
    TOKEN_USER,
};
use windows_sys::Win32::Storage::FileSystem::{
    FlushFileBuffers, ReadFile, WriteFile, FILE_FLAG_FIRST_PIPE_INSTANCE, PIPE_ACCESS_DUPLEX,
};
use windows_sys::Win32::System::Pipes::{
    ConnectNamedPipe, CreateNamedPipeW, DisconnectNamedPipe, GetNamedPipeClientProcessId,
    ImpersonateNamedPipeClient, PIPE_READMODE_BYTE, PIPE_REJECT_REMOTE_CLIENTS, PIPE_TYPE_BYTE,
    PIPE_UNLIMITED_INSTANCES, PIPE_WAIT,
};
use windows_sys::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};
use windows_sys::Win32::System::IO::CancelIoEx;

/// The system and administrators may do anything with the pipe; any signed-in local user may read and write it, and may
/// not make another instance of it. Generic write includes the right to make an instance (it is the append bit), so the
/// users' rights are spelled out without it: read and write data, attributes and extended attributes, read control and
/// synchronize. Who may have the key is decided by the caller rules, not by this list.
const PIPE_SDDL: &str = "D:P(A;;GA;;;SY)(A;;GA;;;BA)(A;;0x12019b;;;AU)";
const MOST_AT_ONCE: usize = 16;
const GIVE_UP_AFTER: Duration = Duration::from_secs(10);

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// Serves the pipe until `stop` is set and a connection (made by [`wake`]) lets the loop see it.
pub fn serve<W, S>(
    handler: Arc<Handler<W, S>>,
    rules: Arc<Rules>,
    stop: Arc<AtomicBool>,
) -> Result<(), String>
where
    W: Wrap + Send + Sync + 'static,
    S: Store + Send + Sync + 'static,
{
    let busy = Arc::new(AtomicUsize::new(0));
    let shared = Arc::new(Shared::default());
    // The pipe's name must never be without an instance: the next one is made before a connected one is handed to its
    // thread, and one that did not connect is reused, never dropped. A gap would let another program make the name first.
    let mut next = create(true)?;
    while !stop.load(Ordering::SeqCst) {
        let pipe = next;
        // SAFETY: `pipe` is a pipe instance this program made; no overlapped structure, so the call waits for a client.
        let connected = unsafe { ConnectNamedPipe(pipe.0, std::ptr::null_mut()) } != 0
            || unsafe { GetLastError() } == ERROR_PIPE_CONNECTED;
        let admitted = connected && !stop.load(Ordering::SeqCst) && admit(&busy);
        if !admitted {
            if !connected {
                std::thread::sleep(Duration::from_millis(50));
            }
            // SAFETY: the instance is open; this drops any client on it and makes it listen again.
            unsafe { DisconnectNamedPipe(pipe.0) };
            next = pipe;
            continue;
        }
        next = create(false)?;
        let (handler, rules, busy, shared) =
            (handler.clone(), rules.clone(), busy.clone(), shared.clone());
        std::thread::spawn(move || {
            connection(pipe, &handler, &rules, &shared);
            busy.fetch_sub(1, Ordering::SeqCst);
        });
    }
    Ok(())
}

/// Takes one of the places for connections at once; false when they are all taken.
fn admit(busy: &AtomicUsize) -> bool {
    if busy.fetch_add(1, Ordering::SeqCst) >= MOST_AT_ONCE {
        busy.fetch_sub(1, Ordering::SeqCst);
        return false;
    }
    true
}

/// Makes the loop in [`serve`] come round once by connecting to the pipe. It fails when no instance is waiting at that
/// moment, so the caller repeats it until `serve` has returned.
pub fn wake() {
    let _ = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(PIPE_NAME);
}

fn create(first: bool) -> Result<Owned, String> {
    let sddl = wide(PIPE_SDDL);
    let mut descriptor = std::ptr::null_mut();
    // SAFETY: `sddl` is NUL-terminated and outlives the call; the descriptor Windows makes is freed below.
    if unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl.as_ptr(),
            SDDL_REVISION_1,
            &mut descriptor,
            std::ptr::null_mut(),
        )
    } == 0
    {
        return Err("could not make the pipe's access list".into());
    }
    let attributes = SECURITY_ATTRIBUTES {
        nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: descriptor,
        bInheritHandle: 0,
    };
    let name = wide(PIPE_NAME);
    let open = PIPE_ACCESS_DUPLEX
        | if first {
            FILE_FLAG_FIRST_PIPE_INSTANCE
        } else {
            0
        };
    let mode = PIPE_TYPE_BYTE | PIPE_READMODE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS;
    let max = protocol::MAX_FRAME as u32;
    // SAFETY: `name` and `attributes` live through the call.
    let pipe = unsafe {
        CreateNamedPipeW(
            name.as_ptr(),
            open,
            mode,
            PIPE_UNLIMITED_INSTANCES,
            max,
            max,
            0,
            &attributes,
        )
    };
    // SAFETY: the descriptor came from Windows above and is not used after this.
    unsafe { LocalFree(descriptor) };
    Owned::valid(pipe)
        .ok_or_else(|| "could not make the pipe (is another program using its name?)".to_string())
}

fn connection<W: Wrap, S: Store>(
    pipe: Owned,
    handler: &Handler<W, S>,
    rules: &Rules,
    shared: &Arc<Shared>,
) {
    let (done, watch) = watchdog(pipe.0);
    if let Some(response) = answer(&pipe, handler, rules, shared) {
        if let Ok(frame) = protocol::encode(&response) {
            write_all(pipe.0, &frame);
            // SAFETY: the pipe is open; the flush waits until the client has read the answer.
            unsafe { FlushFileBuffers(pipe.0) };
        }
    }
    drop(done);
    let _ = watch.join();
    // SAFETY: the pipe is open and this thread is its only user.
    unsafe { DisconnectNamedPipe(pipe.0) };
}

/// Cancels a read or write that is still waiting after [`GIVE_UP_AFTER`], so a client that says nothing holds no thread.
/// The returned sender ends the watch the moment it is dropped; the handle is closed only after the watch has been joined.
fn watchdog(pipe: HANDLE) -> (mpsc::Sender<()>, std::thread::JoinHandle<()>) {
    let (done, waiting) = mpsc::channel::<()>();
    let raw = pipe as usize;
    let thread = std::thread::spawn(move || {
        // A cancel ends only what is waiting at that moment, so it is repeated until the connection is over.
        let mut wait = GIVE_UP_AFTER;
        while let Err(mpsc::RecvTimeoutError::Timeout) = waiting.recv_timeout(wait) {
            // SAFETY: the connection joins this thread before it closes the handle, so the handle is still open.
            unsafe { CancelIoEx(raw as HANDLE, std::ptr::null()) };
            wait = Duration::from_millis(100);
        }
    });
    (done, thread)
}

/// The answer to the request on `pipe`, or `None` when there is nobody to answer.
fn answer<W: Wrap, S: Store>(
    pipe: &Owned,
    handler: &Handler<W, S>,
    rules: &Rules,
    shared: &Arc<Shared>,
) -> Option<Response> {
    let bytes = read_frame(pipe.0)?;
    let request = match protocol::decode::<Request>(&bytes) {
        Ok((request, _)) => request,
        Err(_) => {
            return Some(Response::Error {
                message: "not a request".into(),
            })
        }
    };
    let mut pid = 0u32;
    // SAFETY: `pid` is a live u32 for the call.
    if unsafe { GetNamedPipeClientProcessId(pipe.0, &mut pid) } == 0 {
        return Some(Response::Error {
            message: "could not tell who is asking".into(),
        });
    }
    let Some((user, session)) = identify(pipe.0) else {
        return Some(Response::Error {
            message: "could not tell who is asking".into(),
        });
    };
    let client = caller::inspect(pid, session);
    if let Request::Register { pid: child } = request {
        return Some(register::register(shared, rules, &client, session, child));
    }
    let mut facts = client.caller;
    facts.started_by_service = client
        .identity
        .is_some_and(|who| shared.registry().is_registered(who));
    let verdict = decide(rules, &facts);
    Some(handler.handle(&user, verdict, &request))
}

fn read_frame(pipe: HANDLE) -> Option<Vec<u8>> {
    let mut frame = vec![0u8; 4];
    read_exact(pipe, &mut frame)?;
    let n = protocol::payload_len([frame[0], frame[1], frame[2], frame[3]]).ok()?;
    frame.resize(4 + n, 0);
    read_exact(pipe, &mut frame[4..])?;
    Some(frame)
}

fn read_exact(pipe: HANDLE, buf: &mut [u8]) -> Option<()> {
    let mut at = 0;
    while at < buf.len() {
        let mut got = 0u32;
        let rest = &mut buf[at..];
        // SAFETY: `rest` is a live buffer of the length given; no overlapped structure.
        let ok = unsafe {
            ReadFile(
                pipe,
                rest.as_mut_ptr().cast(),
                rest.len() as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || got == 0 {
            return None;
        }
        at += got as usize;
    }
    Some(())
}

fn write_all(pipe: HANDLE, bytes: &[u8]) {
    let mut at = 0;
    while at < bytes.len() {
        let mut put = 0u32;
        let rest = &bytes[at..];
        // SAFETY: `rest` is a live buffer of the length given; no overlapped structure.
        let ok = unsafe {
            WriteFile(
                pipe,
                rest.as_ptr().cast(),
                rest.len() as u32,
                &mut put,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 || put == 0 {
            return;
        }
        at += put as usize;
    }
}

/// The account (as SID text) and interactive session of whoever is on the pipe, by impersonating them for the reads.
fn identify(pipe: HANDLE) -> Option<(String, u32)> {
    // SAFETY: the pipe is connected; the impersonation is ended below on this same thread.
    if unsafe { ImpersonateNamedPipeClient(pipe) } == 0 {
        return None;
    }
    let found = token_facts();
    // SAFETY: ends the impersonation begun above. If it fails the answer is dropped, and the thread ends with the connection.
    let reverted = unsafe { RevertToSelf() } != 0;
    if reverted {
        found
    } else {
        None
    }
}

fn token_facts() -> Option<(String, u32)> {
    let mut token: HANDLE = std::ptr::null_mut();
    // SAFETY: opens the impersonation token of this thread for reading; closed by `Owned`.
    if unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, 1, &mut token) } == 0 {
        return None;
    }
    let token = Owned::valid(token)?;
    let mut session = 0u32;
    let mut len = 0u32;
    // SAFETY: `session` is four bytes, as the class needs.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenSessionId,
            (&mut session as *mut u32).cast(),
            4,
            &mut len,
        )
    } == 0
    {
        return None;
    }
    // SAFETY: the first call only asks how many bytes the user record needs.
    unsafe { GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len) };
    if len == 0 || len > 4096 {
        return None;
    }
    let mut record = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `record` is at least `len` bytes and aligned for the record Windows writes into it.
    if unsafe {
        GetTokenInformation(
            token.0,
            TokenUser,
            record.as_mut_ptr().cast(),
            len,
            &mut len,
        )
    } == 0
    {
        return None;
    }
    // SAFETY: Windows wrote a TOKEN_USER at the start of `record`; its SID points inside `record`.
    let sid = unsafe { (*record.as_ptr().cast::<TOKEN_USER>()).User.Sid };
    let mut text: *mut u16 = std::ptr::null_mut();
    // SAFETY: `sid` is valid while `record` lives; the string Windows makes is read once and freed.
    unsafe {
        if ConvertSidToStringSidW(sid, &mut text) == 0 || text.is_null() {
            return None;
        }
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let user = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Some((user, session))
    }
}

#[cfg(test)]
mod tests {
    use super::PIPE_SDDL;
    use agentmux_common::keysvc::protocol::CLIENT_ACCESS;

    #[test]
    fn the_access_list_gives_users_the_rights_the_client_opens_with() {
        assert!(PIPE_SDDL.contains(&format!("(A;;{CLIENT_ACCESS:#x};;;AU)")));
    }
}
