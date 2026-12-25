// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn connection(local_port: u16, remote: &str, remote_port: u16) -> Connection {
    Connection { local_port, remote: remote.parse().ok(), remote_port }
}

/// A computer with one LAN address of each family, whose ssh server listens on 22 and 2222.
fn machine(connections: Vec<Connection>) -> Machine {
    let addresses = ["198.51.100.5", "2001:db8::5"].iter().map(|a| a.parse().unwrap()).collect();
    Machine { connections, ssh_ports: BTreeSet::from([22, 2222]), addresses, ..Machine::default() }
}

#[test]
fn a_connection_with_both_ends_here_is_one_from_here() {
    for own in ["127.0.0.1", "127.0.1.1", "::1", "::ffff:127.0.0.1", "198.51.100.5", "::ffff:198.51.100.5", "2001:db8::5"] {
        for port in [22, 2222] {
            assert!(open_on(Some(&machine(vec![connection(port, own, 50000)]))), "the server's end, from {own} on {port}");
            assert!(open_on(Some(&machine(vec![connection(50000, own, port)]))), "the client's end, to {own} on {port}");
        }
    }
}

#[test]
fn a_connection_to_or_from_elsewhere_is_not() {
    let elsewhere = vec![connection(22, "192.0.2.9", 50000), connection(50001, "203.0.113.7", 22), connection(22, "2001:db8::9", 50002)];
    assert!(!open_on(Some(&machine(elsewhere))));
    assert!(!open_on(Some(&machine(vec![connection(8080, "127.0.0.1", 50000)]))), "not an ssh server's port");
    assert!(!open_on(Some(&machine(Vec::new()))));
}

#[test]
fn a_virtual_bridge_is_part_of_this_computer() {
    let address = |a: &str| a.parse::<IpAddr>().unwrap();
    let with_bridge = |remote: &str| Machine {
        bridges: vec![(address("198.51.100.1"), address("255.255.255.0")), (address("2001:db8:1::1"), address("ffff:ffff:ffff:ffff::"))],
        ..machine(vec![connection(22, remote, 50000)])
    };
    for guest in ["198.51.100.2", "::ffff:198.51.100.2", "2001:db8:1::2"] {
        assert!(open_on(Some(&with_bridge(guest))), "{guest}");
    }
    // In on any port the ssh server listens on; going out to a guest is not a way in, and doesn't hide one that is.
    let rows = |connections: Vec<Connection>| Machine { connections, ..with_bridge("192.0.2.9") };
    for guest in ["198.51.100.2", "::ffff:198.51.100.2"] {
        let (into_22, into_2222, out) = (connection(22, guest, 50000), connection(2222, guest, 50000), connection(50000, guest, 22));
        assert!(open_on(Some(&rows(vec![into_22]))) && open_on(Some(&rows(vec![into_2222]))), "{guest}");
        assert!(!open_on(Some(&rows(vec![out]))), "{guest}");
        assert!(open_on(Some(&rows(vec![out, into_22]))), "{guest}");
    }
    for elsewhere in ["192.0.2.9", "2001:db8:2::2"] {
        assert!(!open_on(Some(&with_bridge(elsewhere))), "{elsewhere}");
    }
    assert!(!same_subnet(address("192.0.2.9"), address("198.51.100.1"), address("0.0.0.0")), "a mask of nothing");
    for name in ["docker0", "br-4f2a9c", "podman1", "cni0", "virbr0", "lxcbr0"] {
        assert!(is_virtual_bridge(name, false), "{name}");
    }
    for name in ["eth0", "enp3s0", "br0", "wlan0", "lo"] {
        assert!(!is_virtual_bridge(name, false), "{name}");
    }
    for name in ["bridge100", "bridge101", "vmnet1", "vmnet8"] {
        assert!(is_virtual_bridge(name, true), "{name}");
    }
    for name in ["bridge0", "bridge99", "bridge", "en0", "lo0", "vmenet0", "utun3"] {
        assert!(!is_virtual_bridge(name, true), "{name}");
    }
}

#[test]
fn a_connection_to_an_ssh_servers_unix_socket_is_one_from_here() {
    let header = "Num       RefCount Protocol Flags    Type St Inode Path\n";
    let row = |flags: &str, state: &str, path: &str| format!("0000000000000000: 00000002 00000000 {flags} 0001 {state} 4242 {path}\n");
    let paths = BTreeSet::from(["/run/ssh-unix-local/socket".to_string()]);
    let listening = [header.to_string(), row("00010000", "01", "/run/ssh-unix-local/socket"), row("00000000", "03", "/run/other"), row("00000000", "03", "")].concat();
    assert_eq!(connected_to(&listening, &paths), Some(false));
    let accepted = format!("{listening}{}", row("00000000", "03", "/run/ssh-unix-local/socket"));
    assert_eq!(connected_to(&accepted, &paths), Some(true));
    assert_eq!(connected_to("", &paths), None);
    assert_eq!(connected_to(&format!("{header}garbage\n"), &paths), None);
    assert!(open_on(Some(&Machine { unix_ssh: true, ..machine(Vec::new()) })));
}

#[test]
fn what_cant_be_read_counts_as_one() {
    assert!(open_on(None));
    assert!(open_on(Some(&machine(vec![connection(22, "not an address", 50000)]))));
}

#[test]
fn reads_the_linux_table() {
    // Words as a little-endian machine prints them.
    if cfg!(target_endian = "big") {
        return;
    }
    let header = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n";
    let row = |local: &str, remote: &str, state: &str, uid: u32| format!("   0: {local} {remote} {state} 00000000:00000000 00:00000000 00000000 {uid} 0 1234\n");
    let text = [
        header.to_string(),
        row("00000000:0016", "00000000:0000", "0A", 0),
        row("0100007F:1F90", "00000000:0000", "0A", 1000),
        row("056433C6:0016", "090200C0:C350", "01", 0),
        row("0100007F:C351", "0100007F:0016", "06", 0),
    ]
    .concat();
    let (connections, root_listens) = parse_proc_net_tcp(&text).unwrap();
    assert_eq!(connections, vec![connection(22, "192.0.2.9", 50000)]);
    assert_eq!(root_listens, BTreeSet::from([22]));
    let v6 = [header.to_string(), row("00000000000000000000000001000000:0016", "0000000000000000FFFF00000100007F:C350", "01", 0)].concat();
    assert_eq!(parse_proc_net_tcp(&v6).unwrap().0, vec![connection(22, "::ffff:127.0.0.1", 50000)]);
    assert_eq!(parse_proc_net_tcp(&format!("{header}garbage\n")), None);
}

#[test]
fn reads_netstat() {
    let text = "Active Internet connections (including servers)\n\
                Proto Recv-Q Send-Q  Local Address          Foreign Address        (state)\n\
                tcp4       0      0  127.0.0.1.22           127.0.0.1.50112        ESTABLISHED\n\
                tcp6       0      0  fe80::1%lo0.22         fe80::1%lo0.50113      CLOSE_WAIT\n\
                tcp46      0      0  *.22                   *.*                    LISTEN\n\
                tcp4       0      0  192.0.2.2.50114         192.0.2.3.22            TIME_WAIT\n";
    assert_eq!(parse_netstat(text), Some(vec![connection(22, "127.0.0.1", 50112), connection(22, "fe80::1", 50113)]));
    assert_eq!(parse_netstat("netstat: not permitted\n"), None);
}

#[test]
fn reads_the_ports_an_ssh_server_is_set_up_with() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sshd_config.d")).unwrap();
    let main = "# Port 1\nInclude sshd_config.d/*.conf\nport 2222\nListenAddress 0.0.0.0:2200\nListenAddress ::\nListenAddress [::]:2201\n";
    std::fs::write(dir.path().join("sshd_config"), main).unwrap();
    std::fs::write(dir.path().join("sshd_config.d/10-more.conf"), "Port=\"2022\"\n").unwrap();
    std::fs::write(dir.path().join("ssh.socket"), "[Socket]\nListenStream=\nListenStream=[::]:2300\nListenStream=/run/sshd.sock\n").unwrap();
    let mut ports = BTreeSet::new();
    assert!(read_config(&dir.path().join("sshd_config"), dir.path(), 0, &mut ports));
    let mut sockets = BTreeSet::new();
    assert!(read_socket_unit(dir.path().join("ssh.socket").to_str().unwrap(), &mut ports, &mut sockets));
    assert_eq!(sockets, BTreeSet::from(["/run/sshd.sock".to_string()]));
    assert!(read_arguments("sshd: /usr/sbin/sshd -D -p 2400 -p2401 [listener]", &mut ports));
    assert_eq!(ports, BTreeSet::from([2022, 2200, 2201, 2222, 2300, 2400, 2401]));
    assert!(read_config(&dir.path().join("none"), dir.path(), 0, &mut ports), "nothing there is nothing to read");
}

/// A folder where a file should be stands for a file this process can't read.
#[test]
fn says_when_a_configuration_cant_be_read() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("sshd_config"), "Include more\n").unwrap();
    std::fs::create_dir(dir.path().join("more")).unwrap();
    assert!(!read_config(&dir.path().join("sshd_config"), dir.path(), 0, &mut BTreeSet::new()));
}
