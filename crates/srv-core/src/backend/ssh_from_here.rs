// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether this computer has an ssh connection to itself open: a connection on an ssh server's port whose other end is one of
//! this computer's own addresses. It is read each time it is asked, from the system's table of connections (Linux:
//! `/proc/net/tcp` and `tcp6`; macOS: `netstat`). The table names no session, so any such connection counts, and what can't
//! be read counts as one.
//!
//! The ports are what an ssh server is set up to listen on: 22, its configuration, its socket units and its command line.
//! Where a configuration is there and can't be read, every port root listens on counts.

use std::collections::BTreeSet;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::Path;

/// One TCP connection of the system's table, as this end has it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Connection {
    pub local_port: u16,
    /// The other end's address; `None` when the table's text for it can't be read.
    pub remote: Option<IpAddr>,
    pub remote_port: u16,
}

/// What is read of this computer at one moment.
#[derive(Debug, Clone, Default)]
pub struct Machine {
    pub connections: Vec<Connection>,
    pub ssh_ports: BTreeSet<u16>,
    /// The addresses of its own interfaces. Loopback counts whether or not it is among them.
    pub addresses: Vec<IpAddr>,
}

/// Whether an ssh connection from this computer to itself is open, or that can't be told.
pub fn open() -> bool {
    open_on(read().as_ref())
}

/// [`open`], for what was read of a computer: `None` when it could not be read.
pub fn open_on(machine: Option<&Machine>) -> bool {
    let Some(m) = machine else { return true };
    let here = |ip: IpAddr| {
        let ip = ip.to_canonical();
        ip.is_loopback() || ip.is_unspecified() || m.addresses.iter().any(|own| own.to_canonical() == ip)
    };
    let ssh = |c: &Connection| m.ssh_ports.contains(&c.local_port) || m.ssh_ports.contains(&c.remote_port);
    m.connections.iter().any(|c| ssh(c) && c.remote.is_none_or(here))
}

#[cfg(target_os = "linux")]
fn read() -> Option<Machine> {
    let (mut connections, mut root_listens) = parse_proc_net_tcp(&std::fs::read_to_string("/proc/net/tcp").ok()?)?;
    match std::fs::read_to_string("/proc/net/tcp6") {
        Ok(text) => {
            let (more, listens) = parse_proc_net_tcp(&text)?;
            connections.extend(more);
            root_listens.extend(listens);
        }
        // IPv6 is off.
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => return None,
    }
    let mut ssh_ports = BTreeSet::from([22]);
    let mut all_read = read_config(Path::new("/etc/ssh/sshd_config"), Path::new("/etc/ssh"), 0, &mut ssh_ports);
    for root in ["/etc", "/run", "/usr/lib", "/lib"] {
        for unit in ["ssh.socket", "sshd.socket"] {
            all_read &= read_socket_unit(&format!("{root}/systemd/system/{unit}"), &mut ssh_ports);
            all_read &= read_socket_unit(&format!("{root}/systemd/system/{unit}.d/*.conf"), &mut ssh_ports);
            all_read &= read_socket_unit(&format!("/run/systemd/generator/{unit}.d/*.conf"), &mut ssh_ports);
        }
    }
    all_read &= read_dropbear(&mut ssh_ports);
    all_read &= read_command_lines(&mut ssh_ports);
    if !all_read {
        ssh_ports.extend(root_listens);
    }
    Some(Machine { connections, ssh_ports, addresses: own_addresses()? })
}

#[cfg(target_os = "macos")]
fn read() -> Option<Machine> {
    let mut netstat = std::process::Command::new("/usr/sbin/netstat");
    crate::backend::pane_env::sanitize_external_std_command(&mut netstat);
    // `-W` keeps long addresses whole.
    let out = netstat.args(["-anW", "-p", "tcp"]).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let connections = parse_netstat(&String::from_utf8_lossy(&out.stdout))?;
    let mut ssh_ports = BTreeSet::from([22]);
    if !read_config(Path::new("/etc/ssh/sshd_config"), Path::new("/etc/ssh"), 0, &mut ssh_ports) {
        return None;
    }
    Some(Machine { connections, ssh_ports, addresses: own_addresses()? })
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn read() -> Option<Machine> {
    None
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn own_addresses() -> Option<Vec<IpAddr>> {
    Some(if_addrs::get_if_addrs().ok()?.iter().map(|i| i.ip()).collect())
}

/// The connections in the text of `/proc/net/tcp` or `tcp6`, and the ports root listens on there. `None` for a text with a row
/// that can't be read.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn parse_proc_net_tcp(text: &str) -> Option<(Vec<Connection>, BTreeSet<u16>)> {
    let end = |s: &str| -> Option<(Option<IpAddr>, u16)> {
        let (ip, port) = s.split_once(':')?;
        // The kernel prints each 32-bit word of the address as this machine holds it.
        let word = |at: usize| ip.get(at..at + 8).and_then(|w| u32::from_str_radix(w, 16).ok()).map(u32::to_ne_bytes);
        let address = match ip.len() {
            8 => word(0).map(IpAddr::from),
            32 => [0, 8, 16, 24].into_iter().map(word).collect::<Option<Vec<_>>>().and_then(|w| <[u8; 16]>::try_from(w.concat()).ok()).map(IpAddr::from),
            _ => None,
        };
        Some((address, u16::from_str_radix(port, 16).ok()?))
    };
    let (mut connections, mut root_listens) = (Vec::new(), BTreeSet::new());
    for line in text.lines().skip(1).filter(|l| !l.trim().is_empty()) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let (local, remote, state, uid) = (end(f.get(1)?)?, end(f.get(2)?)?, *f.get(3)?, *f.get(7)?);
        match state {
            "0A" if uid == "0" => {
                root_listens.insert(local.1);
            }
            // Listening, waiting out a closed connection, or closed.
            "0A" | "06" | "07" => {}
            _ => connections.push(Connection { local_port: local.1, remote: remote.0, remote_port: remote.1 }),
        }
    }
    Some((connections, root_listens))
}

/// The connections in the text of macOS's `netstat -an`: an address and its port are joined by the last dot. `None` for a text
/// with no TCP row, or one that can't be read.
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn parse_netstat(text: &str) -> Option<Vec<Connection>> {
    let mut rows = text.lines().filter(|l| l.starts_with("tcp")).peekable();
    rows.peek()?;
    let mut connections = Vec::new();
    for line in rows {
        let f: Vec<&str> = line.split_whitespace().collect();
        if matches!(*f.get(5)?, "LISTEN" | "TIME_WAIT" | "CLOSED") {
            continue;
        }
        let (_, local_port) = f[3].rsplit_once('.')?;
        let (address, remote_port) = f[4].rsplit_once('.')?;
        connections.push(Connection {
            local_port: local_port.parse().ok()?,
            remote: address.split('%').next().and_then(|a| a.parse().ok()),
            remote_port: remote_port.parse().ok()?,
        });
    }
    Some(connections)
}

/// The port of `22`, `host:22` or `[::]:22`; none for an address without one.
fn port_of(value: &str) -> Option<u16> {
    if let Ok(port) = value.parse() {
        return Some(port);
    }
    let (host, port) = value.rsplit_once(':')?;
    (host.ends_with(']') || !host.contains(':')).then(|| port.parse().ok()).flatten()
}

/// The files a path names, `*` in its last part standing for anything. `None` when they can't be listed.
fn files(pattern: &str) -> Option<Vec<std::path::PathBuf>> {
    let path = Path::new(pattern);
    let name = path.file_name()?.to_str()?;
    let dir = path.parent()?;
    if dir.to_str()?.contains(['*', '?', '[']) || name.contains(['?', '[']) {
        return None;
    }
    let Some((before, after)) = name.split_once('*') else { return Some(vec![path.to_path_buf()]) };
    if after.contains('*') {
        return None;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Some(Vec::new()),
        Err(_) => return None,
    };
    let matches = |n: &str| n.len() >= before.len() + after.len() && n.starts_with(before) && n.ends_with(after);
    Some(entries.flatten().filter(|e| e.file_name().to_str().is_some_and(matches)).map(|e| e.path()).collect())
}

/// The text of a file that is there: `Some(None)` when there is none, `None` when it can't be read.
fn text_of(path: &Path) -> Option<Option<String>> {
    match std::fs::read_to_string(path) {
        Ok(text) => Some(Some(text)),
        Err(e) if e.kind() == ErrorKind::NotFound => Some(None),
        Err(_) => None,
    }
}

/// Adds the ports of an ssh server's configuration and of what it includes (relative to `base`). False when a part of it is
/// there and can't be read.
fn read_config(path: &Path, base: &Path, depth: u8, ports: &mut BTreeSet<u16>) -> bool {
    let text = match text_of(path) {
        Some(Some(text)) => text,
        Some(None) => return true,
        None => return false,
    };
    let mut all = true;
    for line in text.lines().map(str::trim).filter(|l| !l.starts_with('#')) {
        let mut words = line.split(|c: char| c.is_whitespace() || c == '=').filter(|w| !w.is_empty()).map(|w| w.trim_matches('"'));
        let Some(key) = words.next() else { continue };
        if key.eq_ignore_ascii_case("port") || key.eq_ignore_ascii_case("listenaddress") {
            ports.extend(words.next().and_then(port_of));
        } else if key.eq_ignore_ascii_case("include") {
            for included in words {
                let pattern = base.join(included);
                match pattern.to_str().and_then(files) {
                    Some(found) if depth < 4 => found.iter().for_each(|f| all &= read_config(f, base, depth + 1, ports)),
                    _ => all = false,
                }
            }
        }
    }
    all
}

/// Adds the ports of the socket units at `pattern`.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn read_socket_unit(pattern: &str, ports: &mut BTreeSet<u16>) -> bool {
    let Some(found) = files(pattern) else { return false };
    let mut all = true;
    for path in found {
        match text_of(&path) {
            Some(text) => ports.extend(text.iter().flat_map(|t| t.lines()).filter_map(|l| port_of(l.trim().strip_prefix("ListenStream=")?.trim()))),
            None => all = false,
        }
    }
    all
}

#[cfg(target_os = "linux")]
fn read_dropbear(ports: &mut BTreeSet<u16>) -> bool {
    let Some(text) = text_of(Path::new("/etc/default/dropbear")) else { return false };
    ports.extend(text.iter().flat_map(|t| t.lines()).filter_map(|l| port_of(l.trim().strip_prefix("DROPBEAR_PORT=")?.trim_matches('"'))));
    true
}

/// Adds the ports the running ssh servers were started with (`-p`, and those of a configuration named with `-f`).
#[cfg(target_os = "linux")]
fn read_command_lines(ports: &mut BTreeSet<u16>) -> bool {
    let Ok(processes) = std::fs::read_dir("/proc") else { return false };
    let mut all = true;
    for dir in processes.flatten().map(|e| e.path()) {
        let comm = std::fs::read_to_string(dir.join("comm")).unwrap_or_default();
        if !matches!(comm.trim(), "sshd" | "dropbear") {
            continue;
        }
        // A server that has renamed itself has its whole command line in one piece.
        let line = std::fs::read(dir.join("cmdline")).unwrap_or_default();
        all &= read_arguments(&String::from_utf8_lossy(&line).replace('\0', " "), ports);
    }
    all
}

/// Adds the ports of one ssh server's command line.
#[cfg_attr(not(any(target_os = "linux", test)), allow(dead_code))]
fn read_arguments(line: &str, ports: &mut BTreeSet<u16>) -> bool {
    let mut all = true;
    let mut words = line.split_whitespace();
    while let Some(word) = words.next() {
        match word {
            "-p" => ports.extend(words.next().and_then(port_of)),
            "-f" => match words.next() {
                Some(config) => all &= read_config(Path::new(config), Path::new("/etc/ssh"), 0, ports),
                None => all = false,
            },
            _ => ports.extend(word.strip_prefix("-p").and_then(port_of)),
        }
    }
    all
}

#[cfg(test)]
#[path = "ssh_from_here_tests.rs"]
mod tests;
