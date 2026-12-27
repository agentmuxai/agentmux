// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether a server with no screen of its own outlives the person's logout on Linux, and what they are told about it.
//!
//! systemd ends a user's service manager, with everything in it, some seconds after their last logout, unless the user
//! lingers (`loginctl enable-linger`). The scope that gives agents a memory limit ([`super::cgroup_linux`]) is that manager's,
//! so a server started over ssh would end with the login it was started from. It stays in the login's own group instead, which
//! a logout leaves alone unless the machine is set to end it (`KillUserProcesses` of logind).

use std::path::Path;

/// Where the login service keeps a file for each user who lingers, by name.
const LINGER_DIR: &str = "/var/lib/systemd/linger";

/// Whether a server may move into a scope of the user's service manager. A desktop's server ends with the desktop, and one
/// that already runs in the manager (the login service, a desktop terminal) has nothing to lose by it.
pub(super) fn may_join_user_manager(headless: bool, cgroup: &str) -> bool {
    joins(headless, in_user_manager(cgroup, own_uid()), lingers)
}

fn joins(headless: bool, already_in: bool, lingers: impl FnOnce() -> bool) -> bool {
    !headless || already_in || lingers()
}

/// Whether a cgroup path is inside the service manager of user `uid`.
fn in_user_manager(cgroup: &str, uid: u32) -> bool {
    let manager = format!("user@{uid}.service");
    cgroup.split('/').any(|part| part == manager)
}

/// Whether a cgroup path is a login session's.
fn in_login_session(cgroup: &str) -> bool {
    cgroup.split('/').any(|part| part.starts_with("session-") && part.ends_with(".scope"))
}

/// What a logout does to a running server, and what its agents go without.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AtLogout {
    /// It is in the user's service manager, which ends.
    EndsWithManager,
    /// The same, and one started from here would go on.
    EndsUnlessRestarted,
    /// It is in a login session, which this machine ends whole.
    EndsWithSession,
    /// The same, although the user lingers: lingering moves no program that already runs.
    EndsWithOldSession,
    /// It goes on, outside the manager.
    GoesOn,
}

/// [`at_logout`], and for a user who lingers only a server left in a login session that this machine ends whole.
fn to_tell(cgroup: &str, uid: u32, lingers: bool, restart_leaves: bool, sessions_end_whole: impl FnOnce() -> bool) -> Option<AtLogout> {
    if lingers {
        return (in_login_session(cgroup) && sessions_end_whole()).then_some(AtLogout::EndsWithOldSession);
    }
    Some(at_logout(cgroup, uid, restart_leaves, sessions_end_whole))
}

/// `restart_leaves`: a restart from here would start the server outside the manager, in the login it is typed in.
/// `sessions_end_whole`: the machine ends that login whole, so only lingering keeps the server.
fn at_logout(cgroup: &str, uid: u32, restart_leaves: bool, sessions_end_whole: impl FnOnce() -> bool) -> AtLogout {
    if in_user_manager(cgroup, uid) {
        if restart_leaves && !sessions_end_whole() { AtLogout::EndsUnlessRestarted } else { AtLogout::EndsWithManager }
    } else if in_login_session(cgroup) && sessions_end_whole() {
        AtLogout::EndsWithSession
    } else {
        AtLogout::GoesOn
    }
}

fn line(what: AtLogout) -> &'static str {
    match what {
        AtLogout::EndsWithManager => "This server stops when you log out, until lingering is on (it lets your programs run while you are logged out). To turn it on: `loginctl enable-linger`",
        AtLogout::EndsUnlessRestarted => "This server stops when you log out. To keep it running: `agentmux restart` from this terminal, or `loginctl enable-linger` (it lets your programs run while you are logged out)",
        AtLogout::EndsWithSession => "This server stops when you log out, and its agents have no memory limit, until lingering is on (it lets your programs run while you are logged out). To turn it on: `loginctl enable-linger`, then `agentmux restart`",
        AtLogout::EndsWithOldSession => "This server stops when you log out, and its agents have no memory limit, because it still runs in the login it was started from. To change that: `agentmux restart`",
        AtLogout::GoesOn => "Agents have no memory limit until lingering is on (it lets your programs run while you are logged out). To turn it on: `loginctl enable-linger`, then `agentmux restart`",
    }
}

/// The one line for the person about the server `pid`, which runs as this user: that it stops when they log out, or that its
/// agents have no memory limit, and the command that changes it. None where systemd does not run, and
/// when the user lingers, unless the server still ends with the login it was started from.
/// `service`: the server is started by the login service, so a restart leaves it in the user's service manager.
pub fn notice(pid: u32, service: bool) -> Option<&'static str> {
    now(pid, service).map(line)
}

/// [`notice`], only for a server that stops when the person logs out.
pub fn stop_notice(pid: u32, service: bool) -> Option<&'static str> {
    now(pid, service).filter(|what| *what != AtLogout::GoesOn).map(line)
}

fn now(pid: u32, service: bool) -> Option<AtLogout> {
    if !Path::new("/run/systemd/system").is_dir() {
        return None;
    }
    let cgroup = cgroup_of(&pid.to_string())?;
    let uid = own_uid();
    let restart_leaves = !service && cgroup_of("self").is_some_and(|own| !in_user_manager(&own, uid));
    to_tell(&cgroup, uid, lingers(), restart_leaves, sessions_end_whole)
}

/// The cgroup v2 path of a process, by its id or `self`.
fn cgroup_of(process: &str) -> Option<String> {
    let text = std::fs::read_to_string(format!("/proc/{process}/cgroup")).ok()?;
    text.lines().find_map(|l| l.strip_prefix("0::")).map(str::to_string)
}

/// Whether this machine ends what is left of a login session at the logout. Root is left out of it, as logind does by itself.
/// False when the login service does not say.
fn sessions_end_whole() -> bool {
    own_uid() != 0 && std::thread::spawn(ask_login_service).join().ok().flatten().unwrap_or(false)
}

/// `KillUserProcesses` of the login service. On a thread of its own, because the caller may be inside a runtime.
fn ask_login_service() -> Option<bool> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    let ask = async {
        let bus = zbus::Connection::system().await.ok()?;
        let name = Some("org.freedesktop.login1");
        let of = ("org.freedesktop.login1.Manager", "KillUserProcesses");
        let answer = bus.call_method(name, "/org/freedesktop/login1", Some("org.freedesktop.DBus.Properties"), "Get", &of).await.ok()?;
        bool::try_from(answer.body().deserialize::<zbus::zvariant::OwnedValue>().ok()?).ok()
    };
    runtime.block_on(async { tokio::time::timeout(std::time::Duration::from_secs(2), ask).await.ok().flatten() })
}

fn own_uid() -> u32 {
    // SAFETY: getuid(2) takes nothing and cannot fail.
    unsafe { libc::getuid() }
}

fn lingers() -> bool {
    own_name().is_some_and(|name| lingers_in(Path::new(LINGER_DIR), &name))
}

fn lingers_in(dir: &Path, name: &str) -> bool {
    !name.is_empty() && !name.contains('/') && dir.join(name).is_file()
}

/// This user's name in the user database, not from the environment, which a service or a script may leave out.
fn own_name() -> Option<String> {
    let mut buffer = vec![0 as libc::c_char; 16 * 1024];
    // SAFETY: an all-zero passwd is a valid value for the call to fill in.
    let mut entry: libc::passwd = unsafe { std::mem::zeroed() };
    let mut found: *mut libc::passwd = std::ptr::null_mut();
    // SAFETY: getpwuid_r writes into the buffers given and sets `found` to `entry` or null.
    let rc = unsafe { libc::getpwuid_r(own_uid(), &mut entry, buffer.as_mut_ptr(), buffer.len(), &mut found) };
    if rc != 0 || found.is_null() || entry.pw_name.is_null() {
        return None;
    }
    // SAFETY: on success pw_name is a NUL-terminated string inside `buffer`, which is still alive.
    unsafe { std::ffi::CStr::from_ptr(entry.pw_name) }.to_str().ok().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SSH: &str = "/user.slice/user-1000.slice/session-7.scope";
    const SCOPE: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/agentmux-srv-4242.scope/srv";
    const SERVICE: &str = "/user.slice/user-1000.slice/user@1000.service/app.slice/agentmux.service";
    const SYSTEM: &str = "/system.slice/mine.service";

    #[test]
    fn only_a_headless_server_whose_user_does_not_linger_stays_out() {
        assert!(!joins(true, false, || false), "started over ssh: the logout would end it");
        assert!(joins(true, false, || true));
        assert!(joins(false, false, || false), "a desktop's server keeps its agents' limits");
        assert!(joins(true, true, || false), "already in the manager: nothing to lose");
    }

    #[test]
    fn the_user_manager_is_told_by_its_own_name() {
        assert!(in_user_manager(SCOPE, 1000) && in_user_manager(SERVICE, 1000));
        assert!(!in_user_manager(SSH, 1000) && !in_user_manager(SYSTEM, 1000) && !in_user_manager(SCOPE, 100));
    }

    #[test]
    fn a_server_in_the_manager_ends_with_the_logout() {
        assert_eq!(at_logout(SCOPE, 1000, false, || false), AtLogout::EndsWithManager);
        assert_eq!(at_logout(SERVICE, 1000, false, || true), AtLogout::EndsWithManager);
        assert_eq!(at_logout(SCOPE, 1000, true, || false), AtLogout::EndsUnlessRestarted, "left there by an update from an earlier version");
        assert_eq!(at_logout(SCOPE, 1000, true, || true), AtLogout::EndsWithManager, "a restart would leave it in a login that ends whole");
    }

    #[test]
    fn a_server_in_a_session_ends_only_where_sessions_end_whole() {
        assert_eq!(at_logout(SSH, 1000, true, || false), AtLogout::GoesOn);
        assert_eq!(at_logout(SSH, 1000, true, || true), AtLogout::EndsWithSession);
        assert_eq!(at_logout(SYSTEM, 1000, true, || true), AtLogout::GoesOn, "a system service is in no session");
    }

    #[test]
    fn a_user_who_lingers_hears_only_of_a_server_left_in_a_session_that_ends_whole() {
        assert_eq!(to_tell(SSH, 1000, true, true, || true), Some(AtLogout::EndsWithOldSession), "started before lingering was on");
        assert_eq!(to_tell(SSH, 1000, true, true, || false), None);
        for elsewhere in [SCOPE, SERVICE, SYSTEM] {
            assert_eq!(to_tell(elsewhere, 1000, true, true, || true), None, "{elsewhere}");
        }
        assert_eq!(to_tell(SSH, 1000, false, true, || true), Some(AtLogout::EndsWithSession), "without lingering the line is as before");
        let told = line(AtLogout::EndsWithOldSession);
        assert!(told.contains("stops when you log out") && told.contains("`agentmux restart`") && !told.contains("loginctl"), "{told}");
    }

    #[test]
    fn without_lingering_every_line_names_the_command_and_only_a_server_that_ends_says_it_stops() {
        for what in [AtLogout::EndsWithManager, AtLogout::EndsUnlessRestarted, AtLogout::EndsWithSession, AtLogout::GoesOn] {
            assert!(line(what).contains("`loginctl enable-linger`") && !line(what).contains('\n'));
            assert_eq!(line(what).contains("stops when you log out"), what != AtLogout::GoesOn);
            assert_eq!(line(what).contains("no memory limit"), matches!(what, AtLogout::EndsWithSession | AtLogout::GoesOn));
        }
    }

    #[test]
    fn lingering_is_the_users_own_file() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("joe"), "").unwrap();
        assert!(lingers_in(dir.path(), "joe"));
        assert!(!lingers_in(dir.path(), "ann") && !lingers_in(dir.path(), "") && !lingers_in(dir.path(), "../joe"));
        assert!(!lingers_in(&dir.path().join("none"), "joe"));
    }
}
