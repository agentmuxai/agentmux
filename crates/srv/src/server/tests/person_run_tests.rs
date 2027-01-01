// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The chains are the ones real systems show: GNOME with Ptyxis, KDE, ssh, a console, tmux, a container, WSL.

use super::super::tmux_stand::Tmux;
use super::*;

const SRV: u32 = 900;
const MANAGER: &str = "/user.slice/user-1000.slice/user@1000.service";

fn at(cgroup: &str) -> String {
    if cgroup.starts_with('/') { cgroup.to_string() } else { format!("{MANAGER}/{cgroup}") }
}

fn p(pid: u32, name: &str, cgroup: &str) -> Seen {
    let cgroup = at(cgroup);
    Seen { pid, ppid: pid + 1, name: name.into(), cgroup, ..Seen::default() }
}

fn on_tty(seen: Seen) -> Seen {
    Seen { tty: true, ..seen }
}

fn root(seen: Seen) -> Seen {
    Seen { root: true, ..seen }
}

/// The process a person's login session was opened for, which root runs.
fn login(seen: Seen) -> Seen {
    Seen { root: true, logged_in: true, ..seen }
}

fn terminal(seen: Seen) -> Seen {
    Seen { terminal: true, ..seen }
}

/// The user's service manager and pid 1, where every chain ends.
fn ends(mut chain: Vec<Seen>) -> Vec<Seen> {
    chain.push(p(2084, "systemd", "init.scope"));
    chain.push(root(Seen { ppid: 0, ..p(1, "systemd", "/init.scope") }));
    chain
}

fn ends_at_init(mut chain: Vec<Seen>) -> Vec<Seen> {
    chain.push(root(Seen { ppid: 0, ..p(1, "systemd", "/init.scope") }));
    chain
}

fn here() -> Here {
    Here { srv: SRV, srv_cgroup: at("app.slice/agentmux-srv-900.scope/srv"), sessions: true }
}

#[test]
fn a_command_in_the_desktops_terminal_is_the_persons() {
    let ptyxis = ends(vec![
        on_tty(p(10, "agentmux", "app.slice/ptyxis-spawn-43858cb9.scope")),
        on_tty(p(11, "bash", "app.slice/ptyxis-spawn-43858cb9.scope")),
        p(12, "ptyxis-agent", "session.slice/dbus.service"),
        terminal(p(13, "ptyxis", "session.slice/dbus.service")),
    ]);
    assert_eq!(shows_person(&ptyxis, &here()), Some(Proof::Terminal));
    let konsole = ends(vec![
        on_tty(p(10, "agentmux", "app.slice/app-org.kde.konsole@1f.service")),
        on_tty(p(11, "bash", "app.slice/app-org.kde.konsole@1f.service")),
        terminal(p(12, "konsole", "app.slice/app-org.kde.konsole@1f.service")),
    ]);
    assert_eq!(shows_person(&konsole, &here()), Some(Proof::Terminal));
}

#[test]
fn an_app_the_desktop_started_is_the_persons() {
    let shell = Seen { desktop_shell: true, ..p(12, "gnome-shell", "session.slice/org.gnome.Shell@ubuntu.service") };
    let launcher = ends(vec![p(10, "agentmux", "app.slice/app-gnome-agentmux-10.scope"), shell]);
    assert_eq!(shows_person(&launcher, &here()), Some(Proof::Desktop));
}

#[test]
fn a_command_over_ssh_or_at_a_console_is_the_persons() {
    let session = "/user.slice/user-1000.slice/session-7.scope";
    let ssh = ends_at_init(vec![
        p(10, "agentmux", session),
        p(11, "sshd-session", session),
        login(p(12, "sshd-session", session)),
        root(p(13, "sshd", "/system.slice/ssh.service")),
    ]);
    assert_eq!(shows_person(&ssh, &here()), Some(Proof::Ssh), "with or without a terminal");
    let no_session: Vec<Seen> = ssh.iter().map(|s| Seen { cgroup: "/system.slice/ssh.service".into(), ..s.clone() }).collect();
    assert_eq!(shows_person(&no_session, &here()), Some(Proof::Ssh), "an ssh server that opens no login session");
    let as_root: Vec<Seen> = ssh.iter().map(|s| root(s.clone())).collect();
    assert_eq!(shows_person(&as_root, &here()), Some(Proof::Login), "root's own login, by its session");
    let console = ends_at_init(vec![on_tty(p(10, "agentmux", session)), on_tty(p(11, "bash", session)), login(p(12, "login", session))]);
    assert_eq!(shows_person(&console, &here()), Some(Proof::Login));
    let window_manager = ends_at_init(vec![p(10, "agentmux", session), p(12, "sway", session), login(p(13, "gdm-session-wor", session))]);
    assert_eq!(shows_person(&window_manager, &here()), Some(Proof::Login), "a desktop that runs inside its login session");
    let its_terminal = ends_at_init(vec![on_tty(p(10, "agentmux", session)), on_tty(p(11, "bash", session)), terminal(p(12, "foot", session))]);
    assert_eq!(shows_person(&its_terminal, &here()), Some(Proof::Terminal), "a terminal that desktop started and let go");
}

/// The system records what each session is for: a person's login, or work in the background.
#[test]
fn a_job_in_a_session_nobody_logged_in_to_is_not_shown_to_be_the_persons() {
    let session = "/user.slice/user-1000.slice/session-c10.scope";
    let job = |logged_in: bool| {
        ends_at_init(vec![
            p(10, "agentmux", session),
            p(11, "sh", session),
            Seen { logged_in, ..root(p(12, "runner", session)) },
            root(p(13, "runner", "/system.slice/runner.service")),
        ])
    };
    assert_eq!(shows_person(&job(false), &here()), None);
    assert_eq!(shows_person(&job(false), &Here { srv_cgroup: session.into(), ..here() }), None, "the server was started by the job too");
    assert_eq!(shows_person(&job(true), &here()), Some(Proof::Login), "the record decides, not the group");
}

#[test]
fn a_session_is_a_persons_by_its_record() {
    let record = |class: &str| format!("# This is private data. Do not parse.\nUID=1000\nACTIVE=1\nTYPE=tty\nORIGINAL_TYPE=tty\nCLASS={class}\nSCOPE=session-c1.scope\nSERVICE=sshd\n");
    for class in ["user", "user-early", "user-light", "user-early-light"] {
        assert!(is_a_persons_login(&record(class)), "{class}");
    }
    for class in ["background", "background-light", "greeter", "lock-screen", "manager", "manager-early", "user-incomplete", "none", "", "users"] {
        assert!(!is_a_persons_login(&record(class)), "{class}");
    }
    assert!(!is_a_persons_login(""));
    assert!(!is_a_persons_login("SERVICE=CLASS=user\n"));
    let opened_for = |pid: u32| is_opened_for("CLASS=user\nLEADER_FD_SAVED=1\nLEADER=1994\nLEADER_PIDFDID=12529\n", pid);
    assert!(opened_for(1994) && !opened_for(1) && !opened_for(12529) && !opened_for(199));
    assert!(!is_opened_for("CLASS=user\n", 1994) && !is_opened_for("", 0));
    let greeter = |_: &str| "CLASS=greeter\nSTATE=active\nLEADER=12\n".to_string();
    assert!(!opened_a_login(12, true, "/user.slice/user-1000.slice/session-7.scope", greeter));
    let person = |_: &str| "CLASS=user\nSTATE=active\nLEADER=12\n".to_string();
    assert!(!opened_a_login(12, true, "/system.slice/ssh.service", person), "in no session");
    for state in ["opening", "online", "active"] {
        assert!(is_open(&format!("ACTIVE=0\nSTATE={state}\n")), "{state}");
    }
    for record in ["STATE=closing\n", "STATE=\n", "ACTIVE=1\n", ""] {
        assert!(!is_open(record), "{record:?}");
    }
}

/// A command whose parents reach process 12, in a login session opened for process 12.
fn a_command_in_the_session(root: bool, state: &str) -> Option<Proof> {
    let session = "/user.slice/user-1000.slice/session-7.scope";
    let record = |_: &str| format!("CLASS=user\nSTATE={state}\nLEADER=12\n");
    let twelve = Seen { root, logged_in: opened_a_login(12, root, session, record), ..p(12, "sh", session) };
    let chain = ends_at_init(vec![on_tty(p(10, "agentmux", session)), on_tty(p(11, "sh", session)), twelve]);
    shows_person(&chain, &Here { srv_cgroup: session.into(), ..here() })
}

#[test]
fn only_the_login_itself_shows_the_person() {
    assert_eq!(a_command_in_the_session(false, "active"), None);
    assert_eq!(a_command_in_the_session(true, "active"), Some(Proof::Login), "the login itself");
}

#[test]
fn a_login_that_has_ended_shows_no_person() {
    assert_eq!(a_command_in_the_session(true, "closing"), None);
    assert_eq!(a_command_in_the_session(true, "online"), Some(Proof::Login), "a login that goes on");
}

#[test]
fn a_command_through_the_service_manager_is_not_shown_to_be_the_persons() {
    for group in ["app.slice/run-p482963-i492065.service", "app.slice/run-p483093-i466707.scope", "app.slice/mine.service"] {
        assert_eq!(shows_person(&ends(vec![p(10, "agentmux", group)]), &here()), None, "{group}");
        assert_eq!(shows_person(&ends(vec![on_tty(p(10, "agentmux", group)), on_tty(p(11, "script", group))]), &here()), None, "{group}, on a terminal");
    }
    let named_like_a_session = "app.slice/session-7.scope";
    assert_eq!(shows_person(&ends(vec![on_tty(p(10, "agentmux", named_like_a_session))]), &here()), None);
    assert_eq!(shows_person(&ends_at_init(vec![root(p(10, "sh", "/system.slice/cron.service")), root(p(11, "cron", "/system.slice/cron.service"))]), &here()), None);
}

#[test]
fn a_terminal_among_the_parents_counts_only_for_a_process_on_one() {
    let chain = ends(vec![p(10, "agentmux", "app.slice/x.scope"), terminal(p(11, "ptyxis", "session.slice/dbus.service"))]);
    assert_eq!(shows_person(&chain, &here()), None);
    assert_eq!(shows_person(&ends(vec![terminal(on_tty(p(10, "ptyxis", "app.slice/x.scope")))]), &here()), None, "the sender itself is no parent");
}

/// The person started the server in their terminal; that does not make what runs below the server theirs.
#[test]
fn what_runs_below_this_server_or_another_is_not_shown_to_be_the_persons() {
    let below = |srv: u32| {
        ends(vec![
            on_tty(p(10, "agentmux", "app.slice/x.scope")),
            on_tty(p(srv, "agentmux-srv", "app.slice/x.scope")),
            on_tty(p(12, "bash", "app.slice/ptyxis-spawn-1.scope")),
            terminal(p(13, "ptyxis", "session.slice/dbus.service")),
        ])
    };
    assert_eq!(shows_person(&below(SRV), &here()), None);
    assert_eq!(shows_person(&below(901), &here()), None);
    let left_by_another = ends(vec![
        on_tty(p(10, "agentmux", "app.slice/agentmux-srv-901.scope/agent-1")),
        terminal(p(13, "ptyxis", "session.slice/dbus.service")),
    ]);
    assert_eq!(shows_person(&left_by_another, &here()), None);
}

/// `agentmux-srv open` and `agentmux-srv update` are run by the person, and have the name of the server's program.
#[test]
fn the_servers_own_commands_are_the_persons_where_another_command_is() {
    for name in ["agentmux-srv", "agentmux-srv-0."] {
        let in_terminal = ends(vec![
            on_tty(p(10, name, "app.slice/ptyxis-spawn-1.scope")),
            on_tty(p(11, "bash", "app.slice/ptyxis-spawn-1.scope")),
            terminal(p(12, "ptyxis", "session.slice/dbus.service")),
        ]);
        assert_eq!(shows_person(&in_terminal, &here()), Some(Proof::Terminal), "{name}");
        let session = "/user.slice/user-1000.slice/session-7.scope";
        let ssh = ends_at_init(vec![on_tty(p(10, name, session)), on_tty(p(11, "bash", session)), root(p(12, "sshd-session", session))]);
        assert_eq!(shows_person(&ssh, &here()), Some(Proof::Ssh), "{name}");
        let in_tmux = ends(vec![on_tty(p(10, name, "app.slice/tmux-spawn-1.scope")), p(12, "tmux: server", "app.slice/ptyxis-spawn-1.scope")]);
        assert_eq!(tmux_server_of(&in_tmux, &here()), Some(12), "{name}");
        let below_another = ends(vec![
            on_tty(p(10, name, "app.slice/x.scope")),
            p(901, "agentmux-srv", "app.slice/x.scope"),
            terminal(p(12, "ptyxis", "session.slice/dbus.service")),
        ]);
        assert_eq!(shows_person(&below_another, &here()), None, "{name}, run by another server");
        let in_anothers_group = ends(vec![on_tty(p(10, name, "app.slice/agentmux-srv-901.scope/agent-1")), terminal(p(12, "ptyxis", "session.slice/dbus.service"))]);
        assert_eq!(shows_person(&in_anothers_group, &here()), None, "{name}, in another server's group");
    }
}

/// The update a newer server asks this one for (`shared_guard_follow`): whoever started that server, the update is its own.
#[test]
fn an_update_another_server_started_is_not_shown_to_be_the_persons() {
    let update = || on_tty(p(10, "agentmux-srv", "app.slice/x.scope"));
    let shell = Seen { desktop_shell: true, ..p(13, "gnome-shell", "session.slice/org.gnome.Shell@ubuntu.service") };
    let from_the_desktop = ends(vec![update(), p(901, "agentmux-srv", "app.slice/x.scope"), p(12, "agentmux", "app.slice/x.scope"), shell]);
    assert_eq!(shows_person(&from_the_desktop, &here()), None);
    let from_a_terminal = ends(vec![update(), on_tty(p(901, "agentmux-srv", "app.slice/x.scope")), terminal(p(12, "ptyxis", "session.slice/dbus.service"))]);
    assert_eq!(shows_person(&from_a_terminal, &here()), None);
}

/// The server's own processes stay told apart from the person's login, in the session the server is in and in any other.
#[test]
fn in_any_login_session_the_chain_must_reach_the_login() {
    let (own, other) = ("/user.slice/user-1000.slice/session-7.scope", "/user.slice/user-1000.slice/session-8.scope");
    let in_own_session = Here { srv_cgroup: own.into(), ..here() };
    for session in [own, other] {
        for here in [&in_own_session, &here()] {
            // Both sessions were opened for process 12, by the system's record.
            let read = |chain: Vec<Seen>| -> Vec<Seen> {
                let record = |_: &str| "CLASS=user\nSTATE=active\nLEADER=12\n".to_string();
                chain.into_iter().map(|s| Seen { logged_in: opened_a_login(s.pid, s.root, &s.cgroup, record), ..s }).collect()
            };
            let as_root = |chain: &[Seen]| -> Vec<Seen> { chain.iter().map(|s| root(s.clone())).collect() };
            let left = read(ends_at_init(vec![on_tty(p(10, "agentmux", session)), on_tty(p(11, "sh", session))]));
            assert_eq!(shows_person(&left, here), None, "left behind by its parents, in {session}");
            assert_eq!(shows_person(&as_root(&left), here), None, "all of it run by root, in {session}");
            let shell = read(ends_at_init(vec![on_tty(p(10, "agentmux", session)), on_tty(p(11, "bash", session)), root(p(12, "gdm-session-wor", session))]));
            assert_eq!(shows_person(&shell, here), Some(Proof::Login), "the person's shell, in {session}");
            assert_eq!(shows_person(&as_root(&shell), here), Some(Proof::Login), "root's own shell, in {session}");
            let below = |srv: u32| read(ends_at_init(vec![p(10, "agentmux", session), p(srv, "agentmux-srv", session), on_tty(p(11, "bash", session)), root(p(12, "login", session))]));
            assert_eq!(shows_person(&below(SRV), here), None, "below this server, in {session}");
            assert_eq!(shows_person(&below(901), here), None, "below another, in {session}");
        }
    }
}

#[test]
fn a_command_from_outside_the_container_is_the_persons() {
    let here = Here { srv: 1, srv_cgroup: "/".into(), sessions: false };
    assert_eq!(shows_person(&[Seen { ppid: 0, ..p(40, "agentmux", "/") }], &here), Some(Proof::OutsideContainer), "docker exec");
    let left = [p(40, "agentmux", "/"), root(Seen { ppid: 0, ..p(1, "tini", "/") })];
    assert_eq!(shows_person(&left, &Here { srv: 7, ..here }), None, "left behind inside it");
}

#[test]
fn without_login_sessions_a_parent_run_by_root_and_a_terminal_show_the_person() {
    let here = Here { sessions: false, srv_cgroup: "/".into(), ..here() };
    let wsl = |tty: bool| {
        let sender = Seen { tty, ..p(30, "agentmux", "/") };
        [sender, p(12, "bash", "/"), root(p(11, "Relay(12)", "/")), root(p(10, "SessionLeader", "/")), root(Seen { ppid: 0, ..p(1, "init", "/") })]
    };
    assert_eq!(shows_person(&wsl(true), &here), Some(Proof::Login));
    assert_eq!(shows_person(&wsl(false), &here), None);
    assert_eq!(shows_person(&[on_tty(p(30, "agentmux", "/")), root(Seen { ppid: 0, ..p(1, "init", "/") })], &here), None, "pid 1 alone shows nothing");
    let all_root = [on_tty(root(p(30, "agentmux", "/"))), root(p(29, "script", "/")), root(Seen { ppid: 0, ..p(1, "init", "/") })];
    assert_eq!(shows_person(&all_root, &here), None, "where root runs everything, a parent run by root shows nothing");
    let named_sshd = [on_tty(root(p(30, "agentmux", "/"))), root(p(29, "sshd", "/")), root(Seen { ppid: 0, ..p(1, "init", "/") })];
    assert_eq!(shows_person(&named_sshd, &here), None, "nor does its name");
}

#[test]
fn a_tmux_server_is_told_by_its_name() {
    let pane = ends(vec![on_tty(p(10, "agentmux", "app.slice/tmux-spawn-dc92.scope")), on_tty(p(11, "bash", "app.slice/tmux-spawn-dc92.scope")), p(12, "tmux: server", "app.slice/ptyxis-spawn-1.scope")]);
    assert_eq!(tmux_server_of(&pane, &here()), Some(12));
    assert_eq!(shows_person(&pane, &here()), None, "its clients are asked about");
    assert!(is_tmux("tmux: client") && is_tmux("tmux") && !is_tmux("tmuxinator"));
    assert_eq!(tmux_server_of(&ends(vec![p(10, "tmux: client", "app.slice/x.scope")]), &here()), None, "the sender itself is no parent");
}

#[test]
fn the_files_under_proc_are_read() {
    assert_eq!(parse_stat("12 (tmux: server (x)) S 2084 12 12 0 -1 4194368"), Some(("tmux: server (x)".into(), 2084, false)));
    assert_eq!(parse_stat("12 (bash) S 11 12 12 34817 12 4194304"), Some(("bash".into(), 11, true)));
    assert_eq!(parse_stat("12 (bash"), None);
    assert_eq!(real_uid("Name:\tx\nUid:\t1000\t0\t0\t0\n"), Some(1000));
    assert_eq!(cgroup_in("0::/user.slice/a\n").as_deref(), Some("/user.slice/a"));
    assert_eq!(cgroup_in("4:memory:/m\n1:name=systemd:/user.slice/b\n0::/\n").as_deref(), Some("/user.slice/b"), "v1, or both");
    assert_eq!(present_path("/usr/bin/ptyxis (deleted)".into()), PathBuf::from("/usr/bin/ptyxis"));
    assert_eq!(login_session("/user.slice/user-1000.slice/session-c2.scope/x"), Some("session-c2.scope"));
    assert_eq!(login_session("/user.slice/user-1000.slice/user@1000.service/session-7.scope"), None);
    assert_eq!(login_session("/system.slice/session-7.scope"), None);
}

#[test]
fn a_desktop_entry_names_a_terminal_or_an_editor() {
    let entry = |body: &str| terminal_program(&format!("[Desktop Entry]\nName=X\n{body}\n[Desktop Action new]\nExec=other\n"));
    assert_eq!(entry("Exec=ptyxis --tab\nCategories=GNOME;System;TerminalEmulator;").as_deref(), Some("ptyxis"));
    assert_eq!(entry("Exec=/usr/share/code/code %F\nCategories=TextEditor;Development;IDE;").as_deref(), Some("/usr/share/code/code"));
    assert_eq!(entry("Exec=vim %F\nTerminal=true\nCategories=TextEditor;IDE;"), None, "it runs in a terminal");
    assert_eq!(entry("Exec=/usr/bin/python3\nCategories=Development;"), None);
    assert_eq!(entry("Categories=TerminalEmulator;"), None);
}

/// Only entries root installed count: this test's own are not.
#[test]
fn an_entry_the_user_can_write_does_not_count() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("x.desktop"), "[Desktop Entry]\nExec=/bin/sh\nCategories=TerminalEmulator;\n").unwrap();
    // SAFETY: geteuid(2) has no preconditions.
    if unsafe { libc::geteuid() } != 0 {
        assert!(InstalledApps::read(&[dir.path()]).programs.is_empty());
    }
    assert!(!only_root_writes(&dir.path().join("x.desktop")) || unsafe { libc::geteuid() } == 0);
}

/// The person's tmux elsewhere says nothing of what runs in another one.
#[test]
fn only_a_client_attached_to_the_tmux_a_process_runs_in_is_asked_about() {
    let dir = tempfile::tempdir().unwrap();
    let (Some(alone), Some(attached)) = (Tmux::start(dir.path().join("alone"), &[]), Tmux::start(dir.path().join("attached"), &[])) else {
        eprintln!("person_run tests: tmux is not installed, skipping");
        return;
    };
    let on = attached.attach();
    assert_eq!(clients_on(&attached), [on.client]);
    assert_eq!(clients_on(&alone), [0u32; 0], "nobody is attached to it");
}

/// The clients found for what runs in `tmux`.
fn clients_on(tmux: &Tmux) -> Vec<u32> {
    let chain = crate::server::confirm_peer::with_ancestors(tmux.pane());
    clients_of(tmux_server(&chain, &Here::of_this_server()).expect("its server"), &chain).iter().map(|chain| chain[0]).collect()
}

/// `tmux` typed in a terminal starts the server and is its first client.
#[test]
fn the_client_that_started_a_tmux_is_asked_about_too() {
    let dir = tempfile::tempdir().unwrap();
    let Some((tmux, first)) = Tmux::start_attached(dir.path().join("new")) else {
        eprintln!("person_run tests: tmux is not installed, skipping");
        return;
    };
    assert_eq!(clients_on(&tmux), [first.client]);
}

/// The person started the server in their tmux, and is attached to it: what the server starts is not theirs for that.
#[test]
fn what_runs_below_this_server_is_not_asked_about_by_the_tmux_the_server_is_in() {
    let below = |srv: u32| {
        ends(vec![
            on_tty(p(10, "agentmux", "app.slice/tmux-spawn-dc92.scope")),
            on_tty(p(srv, "agentmux-srv", "app.slice/tmux-spawn-dc92.scope")),
            on_tty(p(11, "bash", "app.slice/tmux-spawn-dc92.scope")),
            p(12, "tmux: server", "app.slice/ptyxis-spawn-1.scope"),
        ])
    };
    assert_eq!(tmux_server_of(&below(SRV), &here()), None, "this server");
    assert_eq!(tmux_server_of(&below(901), &here()), None, "another");
}

/// The shell of `docker run -it` is no proof to a server.
#[test]
fn the_shell_a_container_was_started_with_shows_nothing_to_a_server() {
    let beside = Here { sessions: false, srv_cgroup: "/".into(), ..here() };
    for as_root in [true, false] {
        let who = |seen: Seen| Seen { root: as_root, ..on_tty(seen) };
        let shell = [who(p(6, "agentmux", "/")), who(Seen { ppid: 0, ..p(1, "bash", "/") })];
        assert_eq!(shows_person(&shell, &beside), None);
        let below_init = [who(p(8, "agentmux", "/")), who(p(7, "bash", "/")), who(Seen { ppid: 0, ..p(1, "docker-init", "/") })];
        assert_eq!(shows_person(&below_init, &beside), None);
    }
}

/// A command that asks about itself while no server runs is not the server the rule sets apart.
#[test]
fn with_no_server_the_asking_process_is_not_taken_for_one() {
    let none = Here::with_no_server();
    assert_eq!((none.srv, none.srv_cgroup.as_str()), (0, ""));
    let me = std::process::id();
    let chain = ends(vec![on_tty(p(me, "agentmux-srv", "app.slice/x.scope")), terminal(p(12, "konsole", "app.slice/x.scope"))]);
    assert_eq!(shows_person(&chain, &Here { sessions: true, ..none.clone() }), Some(Proof::Terminal));
    assert_eq!(shows_person(&chain, &Here { srv: me, sessions: true, ..none }), None, "a server's own process");
}

/// While no server runs, no server's control group is the asking command's own.
#[test]
fn with_no_server_a_servers_group_is_nobodys_own() {
    let group = at("app.slice/agentmux-srv-900.scope/agent");
    let left = ends(vec![on_tty(p(10, "agentmux-srv", &group)), terminal(p(12, "konsole", &group))]);
    let none = Here { sessions: true, ..Here::with_no_server() };
    assert_eq!(shows_person(&left, &none), None);
    assert!(shows_person(&left, &Here { srv_cgroup: group, ..none }).is_some(), "a server's own group");
}
