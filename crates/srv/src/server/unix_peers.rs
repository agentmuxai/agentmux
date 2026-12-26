// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which process holds the other end of a process's unix socket (Linux), from the kernel's own table of sockets
//! (`sock_diag(7)`). Nothing is asked of either process.

use std::collections::{HashMap, HashSet};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

const NETLINK_SOCK_DIAG: libc::c_int = 4;
const SOCK_DIAG_BY_FAMILY: u16 = 20;
const NLM_F_REQUEST_DUMP: u16 = 0x1 | 0x300;
const NLMSG_ERROR: u16 = 2;
const NLMSG_DONE: u16 = 3;
/// `1 << TCP_ESTABLISHED`: connected sockets only.
const CONNECTED: u32 = 1 << 1;
const SHOW_NAME_AND_PEER: u32 = 0x1 | 0x4;
const ATTR_NAME: u16 = 0;
const ATTR_PEER: u16 = 2;
/// A `nlmsghdr`, and a `unix_diag_msg` before its attributes.
const HEADER: usize = 16;
const BODY: usize = 16;

/// One end of a connected unix socket.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct End {
    /// The inode of the other end.
    peer: u32,
    /// It has an address, as the end a listener accepted does; the end that connected to it has none.
    named: bool,
}

/// The connected unix sockets of this machine, by inode.
pub(super) type Connected = HashMap<u32, End>;

/// Whether one of the sockets in `client` connected to a listener's socket in `server`, or is the other end of a pair `server`
/// holds, as the client that started a tmux server keeps one. The two ends of a pair are alike: the caller knows which process
/// is the server.
pub(super) fn is_client_of(client: &HashSet<u32>, server: &HashSet<u32>, connected: &Connected) -> bool {
    client.iter().filter_map(|inode| connected.get(inode)).any(|end| !end.named && server.contains(&end.peer) && connected.contains_key(&end.peer))
}

/// The inodes of the sockets process `pid` holds. Empty when they can't be read.
pub(super) fn sockets_of(pid: u32) -> HashSet<u32> {
    let Ok(files) = std::fs::read_dir(format!("/proc/{pid}/fd")) else { return HashSet::new() };
    files
        .flatten()
        .filter_map(|file| std::fs::read_link(file.path()).ok())
        .filter_map(|to| to.to_str()?.strip_prefix("socket:[")?.strip_suffix(']')?.parse().ok())
        .collect()
}

/// Every connected unix socket, as the kernel lists them.
pub(super) fn connected() -> io::Result<Connected> {
    // SAFETY: a new descriptor, owned here once it is known to be one.
    let socket = unsafe {
        let fd = libc::socket(libc::AF_NETLINK, libc::SOCK_RAW | libc::SOCK_CLOEXEC, NETLINK_SOCK_DIAG);
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        OwnedFd::from_raw_fd(fd)
    };
    let wait = libc::timeval { tv_sec: 2, tv_usec: 0 };
    let request = request();
    // SAFETY: the pointers and lengths are of `wait` and `request`, which outlive the calls.
    let sent = unsafe {
        libc::setsockopt(socket.as_raw_fd(), libc::SOL_SOCKET, libc::SO_RCVTIMEO, (&raw const wait).cast(), size_of_val(&wait) as libc::socklen_t);
        libc::send(socket.as_raw_fd(), request.as_ptr().cast(), request.len(), 0)
    };
    if sent < 0 {
        return Err(io::Error::last_os_error());
    }
    let mut found = Connected::new();
    let mut buffer = vec![0u8; 64 * 1024];
    loop {
        // SAFETY: the kernel writes at most `buffer.len()` bytes into it.
        let read = unsafe { libc::recv(socket.as_raw_fd(), buffer.as_mut_ptr().cast(), buffer.len(), 0) };
        match usize::try_from(read) {
            Ok(0) => return Err(io::ErrorKind::UnexpectedEof.into()),
            Ok(n) if take(&buffer[..n], &mut found)? => return Ok(found),
            Ok(_) => {}
            Err(_) => return Err(io::Error::last_os_error()),
        }
    }
}

/// A `nlmsghdr` and a `unix_diag_req` for every connected socket, with its address and its other end.
fn request() -> Vec<u8> {
    let mut out = Vec::with_capacity(HEADER + 24);
    out.extend(((HEADER + 24) as u32).to_ne_bytes());
    out.extend(SOCK_DIAG_BY_FAMILY.to_ne_bytes());
    out.extend(NLM_F_REQUEST_DUMP.to_ne_bytes());
    out.extend([1u32, 0].map(u32::to_ne_bytes).concat());
    out.extend([libc::AF_UNIX as u8, 0, 0, 0]);
    out.extend([CONNECTED, 0, SHOW_NAME_AND_PEER, 0, 0].map(u32::to_ne_bytes).concat());
    out
}

/// Adds the sockets one answer of the kernel lists; true once it said the list is complete.
fn take(mut answer: &[u8], found: &mut Connected) -> io::Result<bool> {
    while let (Some(len), Some(kind)) = (u32_at(answer, 0), u16_at(answer, 4)) {
        let len = len as usize;
        let Some(message) = answer.get(HEADER..len) else { return Err(io::ErrorKind::InvalidData.into()) };
        match kind {
            NLMSG_DONE => return Ok(true),
            NLMSG_ERROR => return Err(io::Error::from_raw_os_error(u32_at(message, 0).map_or(0, |code| (code as i32).wrapping_neg()))),
            _ => {
                if let (Some(inode), Some(attributes)) = (u32_at(message, 4), message.get(BODY..)) {
                    if let Some(end) = end_of(attributes) {
                        found.insert(inode, end);
                    }
                }
            }
        }
        answer = answer.get(aligned(len)..).unwrap_or_default();
    }
    Ok(false)
}

fn end_of(mut attributes: &[u8]) -> Option<End> {
    let (mut peer, mut named) = (None, false);
    while let (Some(len), Some(kind)) = (u16_at(attributes, 0), u16_at(attributes, 2)) {
        let len = usize::from(len);
        let value = attributes.get(4..len)?;
        match kind {
            ATTR_NAME => named = !value.is_empty(),
            ATTR_PEER => peer = u32_at(value, 0),
            _ => {}
        }
        attributes = attributes.get(aligned(len)..).unwrap_or_default();
    }
    peer.map(|peer| End { peer, named })
}

fn aligned(len: usize) -> usize {
    (len + 3) & !3
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_ne_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_ne_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::{UnixListener, UnixStream};

    fn inode(socket: &impl AsRawFd) -> HashSet<u32> {
        let to = std::fs::read_link(format!("/proc/self/fd/{}", socket.as_raw_fd())).unwrap();
        HashSet::from([to.to_str().unwrap().trim_start_matches("socket:[").trim_end_matches(']').parse().unwrap()])
    }

    #[test]
    fn a_client_is_told_from_its_server_and_from_the_client_of_another() {
        let dir = tempfile::tempdir().unwrap();
        let pair = |name: &str| {
            let listener = UnixListener::bind(dir.path().join(name)).unwrap();
            let client = UnixStream::connect(dir.path().join(name)).unwrap();
            (client, listener.accept().unwrap().0)
        };
        let ((client, server), (other_client, other_server)) = (pair("a"), pair("b"));
        let all = connected().unwrap();
        assert!(is_client_of(&inode(&client), &inode(&server), &all));
        assert!(is_client_of(&inode(&other_client), &inode(&other_server), &all));
        assert!(!is_client_of(&inode(&client), &inode(&other_server), &all), "of another server");
        assert!(!is_client_of(&inode(&server), &inode(&client), &all), "the server is not its client's client");
        assert!(sockets_of(std::process::id()).is_superset(&inode(&client)));
    }

    #[test]
    fn the_ends_of_a_pair_belong_together_and_to_no_other() {
        let ((one, two), (other, _its_end)) = (UnixStream::pair().unwrap(), UnixStream::pair().unwrap());
        let all = connected().unwrap();
        assert!(is_client_of(&inode(&one), &inode(&two), &all) && is_client_of(&inode(&two), &inode(&one), &all));
        assert!(!is_client_of(&inode(&other), &inode(&two), &all));
    }

    #[test]
    fn an_answer_that_is_cut_short_or_an_error_is_no_list() {
        let mut found = Connected::new();
        assert!(!take(&[], &mut found).unwrap());
        assert!(take(&[60, 0, 0, 0, 20, 0, 0, 0], &mut found).is_err());
        let mut refused = vec![0u8; 20];
        refused[..4].copy_from_slice(&20u32.to_ne_bytes());
        refused[4..6].copy_from_slice(&NLMSG_ERROR.to_ne_bytes());
        refused[16..].copy_from_slice(&(-libc::ENOENT).to_ne_bytes());
        assert_eq!(take(&refused, &mut found).unwrap_err().raw_os_error(), Some(libc::ENOENT));
        assert!(found.is_empty());
    }
}
