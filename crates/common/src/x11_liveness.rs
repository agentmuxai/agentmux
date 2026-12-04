// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Does the X server behind `DISPLAY` answer? On a Wayland desktop that starts Xwayland itself
// (Hyprland, Sway, Mutter), the compositor keeps listening on the X sockets, and if its Xwayland
// has died or cannot start, nothing accepts: a plain `connect()` to the socket waits for the
// listener's backlog forever and an accepted-but-unanswered handshake waits forever too. Both
// the launcher (its splash probes X) and the CEF host (Chromium's X11 init) then stop in
// `unix_wait_for_peer` and no window ever opens, on a desktop that works without X.
//
// So the process asks once, with a deadline, before it starts anything that would connect: a
// server that answers the first bytes of the X handshake (any answer, even a refusal) is alive;
// one that doesn't is dropped from this process's environment (`DISPLAY`), so the launcher's
// children, the host and Chromium use Wayland only.

use std::time::Duration;

/// How long the X server may take to answer the handshake. A live Xwayland answers in
/// milliseconds; one the compositor starts on the first connection needs a moment more.
pub const X11_ANSWER_DEADLINE: Duration = Duration::from_millis(1500);

/// What asking the server found.
#[derive(Debug, PartialEq, Eq)]
pub enum X11Liveness {
    /// `DISPLAY` is unset or empty: nothing to ask.
    NoDisplay,
    /// A remote or abstract-only display, or one this probe cannot judge: left alone.
    NotChecked,
    /// The server answered the handshake, or refused the connection at once (nothing to wait on).
    Responsive,
    /// The socket exists but nothing answers within the deadline: any connect or handshake waits.
    Unresponsive,
}

/// The unix socket path for a local `DISPLAY` (`:0`, `:0.0`, `unix:0`), or `None` for a remote
/// or unparsable one.
pub fn display_socket_path(display: &str) -> Option<String> {
    let rest = display.strip_prefix("unix:").or_else(|| display.strip_prefix(':'))?;
    let num = rest.split('.').next()?;
    (!num.is_empty() && num.bytes().all(|b| b.is_ascii_digit())).then(|| format!("/tmp/.X11-unix/X{num}"))
}

/// Ask the server for `deadline`. Never blocks longer than that.
#[cfg(target_os = "linux")]
pub fn probe_display(display: &str, deadline: Duration) -> X11Liveness {
    if display.trim().is_empty() {
        return X11Liveness::NoDisplay;
    }
    match display_socket_path(display.trim()) {
        Some(path) => probe_path(std::path::Path::new(&path), deadline),
        None => X11Liveness::NotChecked,
    }
}

/// Ask the X socket at `path` for `deadline`.
#[cfg(target_os = "linux")]
pub fn probe_path(path: &std::path::Path, deadline: Duration) -> X11Liveness {
    use std::io::{Read, Write};
    let Some(path) = path.to_str() else { return X11Liveness::NotChecked };
    let mut stream = match connect_with_deadline(path, deadline) {
        Connect::Connected(stream) => stream,
        Connect::Gone => return X11Liveness::Responsive,
        Connect::Hung => return X11Liveness::Unresponsive,
    };
    // The fixed 12-byte setup request (little endian, protocol 11.0, no authorization). A server
    // answers it with success, a refusal or "authorization required"; all three are alive.
    let request: [u8; 12] = [b'l', 0, 11, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let _ = stream.set_write_timeout(Some(deadline));
    let _ = stream.set_read_timeout(Some(deadline));
    if stream.write_all(&request).is_err() {
        return X11Liveness::Responsive; // closed on us: it is answering, not hanging
    }
    let mut first = [0u8; 1];
    match stream.read(&mut first) {
        Ok(_) => X11Liveness::Responsive,
        Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => X11Liveness::Unresponsive,
        Err(_) => X11Liveness::Responsive,
    }
}

/// How a non-blocking connect ended.
#[cfg(target_os = "linux")]
enum Connect {
    Connected(std::os::unix::net::UnixStream),
    /// The socket is missing or refuses: the failure is immediate, nothing waits on it.
    Gone,
    /// `EAGAIN` for the whole deadline: the listener's backlog is full and nothing accepts.
    Hung,
}

/// A non-blocking `connect()`, so a full backlog (EAGAIN) cannot hold us.
#[cfg(target_os = "linux")]
fn connect_with_deadline(path: &str, deadline: Duration) -> Connect {
    use std::os::fd::{FromRawFd, OwnedFd};
    let bytes = path.as_bytes();
    // SAFETY: plain libc socket calls on a descriptor this function owns (wrapped in an
    // `OwnedFd` at once); the address is built in a zeroed `sockaddr_un` and `path` is checked
    // to fit it.
    unsafe {
        let mut addr: libc::sockaddr_un = std::mem::zeroed();
        if bytes.len() >= addr.sun_path.len() {
            return Connect::Gone;
        }
        addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
        for (dst, src) in addr.sun_path.iter_mut().zip(bytes) {
            *dst = *src as libc::c_char;
        }
        let fd = libc::socket(libc::AF_UNIX, libc::SOCK_STREAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC, 0);
        if fd < 0 {
            return Connect::Gone;
        }
        let owned = OwnedFd::from_raw_fd(fd);
        let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
        let step = Duration::from_millis(25);
        let mut waited = Duration::ZERO;
        loop {
            if libc::connect(fd, &addr as *const _ as *const libc::sockaddr, len) == 0 {
                // Back to blocking mode: the caller bounds its reads and writes with timeouts.
                let flags = libc::fcntl(fd, libc::F_GETFL);
                libc::fcntl(fd, libc::F_SETFL, flags & !libc::O_NONBLOCK);
                return Connect::Connected(std::os::unix::net::UnixStream::from(owned));
            }
            let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if errno != libc::EAGAIN && errno != libc::EINTR {
                return Connect::Gone;
            }
            if waited >= deadline {
                return Connect::Hung;
            }
            std::thread::sleep(step);
            waited += step;
        }
    }
}

/// Probe `DISPLAY` and, when its server is hung, remove it from this
/// process's environment so nothing started from here waits on it. Returns the
/// display that was dropped. Call while the process is single-threaded, before anything that
/// inherits the environment is started.
#[cfg(target_os = "linux")]
pub fn drop_display_if_unresponsive(deadline: Duration) -> Option<String> {
    let display = std::env::var("DISPLAY").ok()?;
    if probe_display(&display, deadline) != X11Liveness::Unresponsive {
        return None;
    }
    std::env::remove_var("DISPLAY");
    Some(display)
}

/// The start of the launcher and of the CEF host: drop `DISPLAY` when its X server is hung, and tell
/// `report` so the log says why. Only the browser process decides; the helper processes Chromium
/// starts (`--type=...`) inherit its environment. Does nothing off Linux.
pub fn drop_hung_display_at_start(report: impl Fn(&str)) {
    #[cfg(target_os = "linux")]
    {
        if std::env::args().any(|a| a.starts_with("--type=")) {
            return;
        }
        if let Some(display) = drop_display_if_unresponsive(X11_ANSWER_DEADLINE) {
            report(&format!("x11: DISPLAY={display} does not answer; starting without it (Wayland only)"));
        }
    }
    #[cfg(not(target_os = "linux"))]
    let _ = report;
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    #[test]
    fn display_names_map_to_sockets() {
        assert_eq!(display_socket_path(":0").as_deref(), Some("/tmp/.X11-unix/X0"));
        assert_eq!(display_socket_path(":12.1").as_deref(), Some("/tmp/.X11-unix/X12"));
        assert_eq!(display_socket_path("unix:3").as_deref(), Some("/tmp/.X11-unix/X3"));
        assert_eq!(display_socket_path("host:0"), None);
        assert_eq!(display_socket_path(":"), None);
        assert_eq!(display_socket_path(":a"), None);
    }

    #[test]
    fn unset_and_remote_displays_are_left_alone() {
        assert_eq!(probe_display("", Duration::from_millis(50)), X11Liveness::NoDisplay);
        assert_eq!(probe_display("somehost:0", Duration::from_millis(50)), X11Liveness::NotChecked);
    }

    #[test]
    fn a_missing_socket_answers_at_once() {
        let started = std::time::Instant::now();
        assert_eq!(probe_display(":98765", Duration::from_secs(5)), X11Liveness::Responsive);
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    /// The listener the compositor holds when its Xwayland is gone: it never calls accept.
    /// The handshake is queued and never answered.
    #[test]
    fn a_listener_that_never_accepts_is_unresponsive_within_the_deadline() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("X0");
        let _listener = UnixListener::bind(&sock).unwrap();
        let started = std::time::Instant::now();
        assert_eq!(probe_path(&sock, Duration::from_millis(300)), X11Liveness::Unresponsive);
        assert!(started.elapsed() < Duration::from_secs(3), "took {:?}", started.elapsed());
    }

    #[test]
    fn a_server_that_answers_is_responsive() {
        let dir = tempfile::tempdir().unwrap();
        let sock = dir.path().join("X0");
        let listener = UnixListener::bind(&sock).unwrap();
        let server = std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut c, _) = listener.accept().unwrap();
            let mut req = [0u8; 12];
            c.read_exact(&mut req).unwrap();
            c.write_all(&[0, 0, 0, 0]).unwrap(); // a refusal is still an answer
        });
        assert_eq!(probe_path(&sock, Duration::from_secs(2)), X11Liveness::Responsive);
        server.join().unwrap();
    }
}
