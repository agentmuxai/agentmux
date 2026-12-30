// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Listening sockets that no program started from here inherits.
//!
//! Tokio's own `bind` makes an inheritable handle on Windows. A program started while such a socket is open gets a copy of it, so
//! the port stays taken after the socket is closed here, and what arrives there is read by nobody. The standard library's sockets
//! are private, so these make one of those and hand it to tokio. They are behind `lan::reachable`'s door like any such socket.

use std::io;
use std::net::{SocketAddr, ToSocketAddrs};

/// The addresses `addr` names, each passed through the door for a socket other computers can reach.
fn opened(addr: impl ToSocketAddrs) -> io::Result<Vec<SocketAddr>> {
    let addrs: Vec<SocketAddr> = addr.to_socket_addrs()?.collect();
    for a in &addrs {
        crate::backend::lan::reachable::opening_at(a.ip(), "a listening socket");
    }
    Ok(addrs)
}

/// `tokio::net::TcpListener::bind`, with a socket that is not inherited.
pub fn bind_tcp(addr: impl ToSocketAddrs) -> io::Result<tokio::net::TcpListener> {
    let listener = std::net::TcpListener::bind(&opened(addr)?[..])?;
    listener.set_nonblocking(true)?;
    tokio::net::TcpListener::from_std(listener)
}

/// `tokio::net::UdpSocket::bind`, with a socket that is not inherited.
pub fn bind_udp(addr: impl ToSocketAddrs) -> io::Result<tokio::net::UdpSocket> {
    let socket = std::net::UdpSocket::bind(&opened(addr)?[..])?;
    socket.set_nonblocking(true)?;
    tokio::net::UdpSocket::from_std(socket)
}

#[cfg(test)]
mod tests {
    use super::*;
    use agentmux_common::win32::NoWindow;
    use std::process::{Command, Stdio};

    /// A program that only waits, started as most are, with a stream piped: it gets every inheritable handle.
    fn waiting_program() -> std::process::Child {
        let (program, args): (&str, &[&str]) = if cfg!(windows) { ("ping", &["-n", "30", "127.0.0.1"]) } else { ("sleep", &["30"]) };
        Command::new(program).args(args).stdin(Stdio::null()).stdout(Stdio::piped()).no_window().spawn().expect("start a program")
    }

    #[tokio::test]
    async fn a_port_closed_here_is_free_while_a_program_started_meanwhile_still_runs() {
        let udp = bind_udp("127.0.0.1:0").unwrap();
        let tcp = bind_tcp("127.0.0.1:0").unwrap();
        let (udp_at, tcp_at) = (udp.local_addr().unwrap(), tcp.local_addr().unwrap());
        let mut program = waiting_program();
        drop((udp, tcp));
        let (udp_again, tcp_again) = (std::net::UdpSocket::bind(udp_at), std::net::TcpListener::bind(tcp_at));
        let _ = program.kill();
        let _ = program.wait();
        assert!(udp_again.is_ok(), "the UDP port is still taken: {:?}", udp_again.err());
        assert!(tcp_again.is_ok(), "the TCP port is still taken: {:?}", tcp_again.err());
    }
}
