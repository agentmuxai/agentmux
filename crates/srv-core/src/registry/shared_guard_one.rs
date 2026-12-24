// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One AgentMux per machine: a desktop app and an AgentMux Headless server of the same person do not run side by side.
//!
//! Both use the same shared folder (the agents, accounts and history), and a person who has both open sees two AgentMuxes that
//! each show part of the same things. The first one that is running wins, and the second says so and does not start:
//!
//! - a **desktop** srv that finds a live Headless srv exits [`agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT`], with the
//!   address that Headless answers on, and the launcher tells the person to use it in a browser or to stop it;
//! - a **Headless** is asked first by `agentmux run` (`desktop_beside_headless`), before anything is prepared or started: it leaves
//!   a note for `start`, `status` and `doctor` and exits 0, so a service does not start it again every few seconds. A Headless srv
//!   that finds a desktop only when it starts (the two started at once) prints [`agentmux_common::srv_stderr::DESKTOP_RUNNING_EXIT`]'s
//!   line and exits 0 for the same reason.
//!
//! "Live" is the guard's own test (a registered srv whose process is still there with the start time it wrote), so a crashed
//! server's leftover file never blocks anyone. A srv of the same kind is not touched by this: two Headless servers, or two desktops,
//! are the version guard's business. A build with its own home folder has its own shared folder and so its own list, which is why a
//! development build is never refused; `AGENTMUX_ALLOW_SIDE_BY_SIDE` is the explicit way to run both against one folder.

use std::path::Path;

use super::{follow, scan_others, Writer};

/// The variable that lets both kinds run against one shared folder.
pub(super) const ALLOW_ENV: &str = "AGENTMUX_ALLOW_SIDE_BY_SIDE";

/// The live srv of the other kind (a Headless for a desktop, a desktop for a Headless) that registered first, if there is one. It
/// only looks: no file is removed or written.
pub(super) fn other_kind(dir: &Path, me: &Writer, alive: &dyn Fn(&Writer) -> bool) -> Option<Writer> {
    let (mut live, _gone) = scan_others(dir, me.pid, alive);
    live.sort_by_key(|e| e.seq);
    live.into_iter().map(|e| e.writer).find(|w| w.headless != me.headless)
}

/// The address the Headless `owner` answers on, from its own record, or `None` when the record cannot be read.
pub(super) fn url_of(shared_root: &Path, owner: &Writer) -> Option<String> {
    follow::web_port_of(shared_root, owner).map(|port| format!("http://127.0.0.1:{port}"))
}

/// What the person is told, and the line the supervisor reads, for `me` that does not start beside `owner`; the exit code for it.
pub(super) fn refuse(me: &Writer, owner: &Writer, shared_root: Option<&Path>) -> i32 {
    if me.headless {
        eprintln!("agentmux-srv: the AgentMux desktop app ({}) is running on this computer. Quit it, then start AgentMux Headless again.", owner.label());
        eprintln!("{}", agentmux_common::srv_stderr::desktop_running_line(&owner.label()));
        return agentmux_common::srv_stderr::DESKTOP_RUNNING_EXIT;
    }
    let url = shared_root.and_then(|root| url_of(root, owner)).unwrap_or_default();
    let at = if url.is_empty() { String::new() } else { format!(" at {url}") };
    eprintln!("agentmux-srv: AgentMux Headless ({}) is running on this computer{at}. Open it in your browser, or stop it (`agentmux stop`) to use the desktop app.", owner.label());
    eprintln!("{}", agentmux_common::srv_stderr::headless_running_line(&owner.label(), &url));
    agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::shared_guard::{register, writers_dir};

    fn writer(pid: u32, headless: bool) -> Writer {
        Writer { pid, started_s: 1, start_mark: None, version: "0.60.65".into(), channel: if headless { "headless" } else { "stable" }.into(), headless }
    }

    fn all_alive(_: &Writer) -> bool {
        true
    }

    #[test]
    fn a_desktop_finds_a_live_headless_and_a_headless_a_live_desktop() {
        let root = tempfile::tempdir().unwrap();
        let dir = writers_dir(root.path());
        register(&dir, &writer(10, true)).unwrap();
        register(&dir, &writer(20, false)).unwrap();
        assert_eq!(other_kind(&dir, &writer(30, false), &all_alive).map(|w| w.pid), Some(10));
        assert_eq!(other_kind(&dir, &writer(30, true), &all_alive).map(|w| w.pid), Some(20));
    }

    #[test]
    fn a_headless_start_does_not_take_its_own_data_copy_for_a_desktop_app() {
        use crate::registry::shared_guard::counts_as_headless;
        let root = tempfile::tempdir().unwrap();
        let dir = writers_dir(root.path());
        // `migrate --prepare` is no server of either kind by itself; a Headless says it runs it for a Headless.
        register(&dir, &writer(10, counts_as_headless(false, Some(std::ffi::OsStr::new("1"))))).unwrap();
        assert_eq!(other_kind(&dir, &writer(30, true), &all_alive), None, "a Headless starts beside it");
        register(&dir, &writer(20, counts_as_headless(false, None))).unwrap();
        assert_eq!(other_kind(&dir, &writer(30, true), &all_alive).map(|w| w.pid), Some(20), "a desktop's copy is a desktop's");
    }

    #[test]
    fn a_server_of_the_same_kind_and_a_process_that_is_gone_do_not_count() {
        let root = tempfile::tempdir().unwrap();
        let dir = writers_dir(root.path());
        register(&dir, &writer(10, true)).unwrap();
        register(&dir, &writer(11, false)).unwrap();
        // Two Headless servers are the version guard's business, not this one's.
        assert_eq!(other_kind(&dir, &writer(30, true), &|w: &Writer| w.pid == 10), None);
        // A crashed Headless left its file: nothing is blocked by it.
        assert_eq!(other_kind(&dir, &writer(30, false), &|w: &Writer| w.pid == 11), None);
        // The srv itself is not "another".
        assert_eq!(other_kind(&dir, &writer(10, false), &all_alive).map(|w| w.pid), None);
        assert!(dir.join("1.json").exists(), "looking leaves the files of a gone srv where they are");
    }

    #[test]
    fn the_first_of_two_others_is_the_one_named() {
        let root = tempfile::tempdir().unwrap();
        let dir = writers_dir(root.path());
        register(&dir, &writer(40, true)).unwrap();
        register(&dir, &writer(41, true)).unwrap();
        assert_eq!(other_kind(&dir, &writer(30, false), &all_alive).map(|w| w.pid), Some(40));
    }

    /// `<home>/shared` and `<home>/channels/headless/server.json` for a Headless on port 7391.
    fn headless_install(home: &Path, pid: u32) -> std::path::PathBuf {
        let chan = home.join("channels").join("headless");
        std::fs::create_dir_all(&chan).unwrap();
        std::fs::create_dir_all(home.join("shared")).unwrap();
        let (srv, key) = (chan.join("agentmux-srv"), chan.join("key"));
        std::fs::write(&srv, "").unwrap();
        std::fs::write(&key, "").unwrap();
        let json = serde_json::json!({
            "pid": pid, "version": "0.60.65", "channel": "headless", "web_port": 7391, "ws_port": 7392, "started_unix": 1,
            "key_file": key, "data_dir": chan, "srv": srv,
        });
        std::fs::write(chan.join("server.json"), json.to_string()).unwrap();
        home.join("shared")
    }

    #[test]
    fn the_refusals_say_who_and_the_desktops_one_carries_the_address() {
        let home = tempfile::tempdir().unwrap();
        let shared = headless_install(home.path(), 10);
        assert_eq!(url_of(&shared, &writer(10, true)).as_deref(), Some("http://127.0.0.1:7391"));
        assert_eq!(url_of(&shared, &writer(99, true)), None, "a record of another process is not this Headless's");
        assert_eq!(refuse(&writer(30, false), &writer(10, true), Some(&shared)), agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT);
        assert_eq!(refuse(&writer(30, false), &writer(10, true), None), agentmux_common::srv_stderr::HEADLESS_RUNNING_EXIT);
        assert_eq!(refuse(&writer(30, true), &writer(20, false), Some(&shared)), agentmux_common::srv_stderr::DESKTOP_RUNNING_EXIT);
    }
}
