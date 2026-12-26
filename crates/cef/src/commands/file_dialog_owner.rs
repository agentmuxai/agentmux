// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The owner of a `zenity` file dialog on X11, set by the helper that started it (`file_dialog_helper`).
//!
//! `rfd` runs `zenity` when the desktop portal refuses, and its file dialog takes no owner in the versions in use
//! (3.28 and later, and 4): one click in the app put it behind the app. So the helper waits for that dialog's window
//! and writes the owner on it itself. Only a window of a process this helper started is touched. A dialog the portal
//! shows gets its owner through the portal and is no child of the helper.

/// The parent of a process, from the text of its `/proc/<pid>/stat`: `pid (name) state parent …`. The name can hold
/// spaces and brackets, so it ends at the last bracket.
fn parent_in_stat(stat: &str) -> Option<u32> {
    stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()
}

#[cfg(target_os = "linux")]
pub(super) use x11::keep_in_front_of;

#[cfg(target_os = "linux")]
mod x11 {
    use std::error::Error;
    use std::time::{Duration, Instant};

    use x11rb::connection::Connection;
    use x11rb::protocol::xproto::{AtomEnum, ConnectionExt as _, PropMode};
    use x11rb::wrapper::ConnectionExt as _;

    /// How long to look for the dialog's window, and how often.
    const LOOK_FOR: Duration = Duration::from_secs(15);
    const LOOK_EVERY: Duration = Duration::from_millis(50);
    /// The most windows of the desktop looked through.
    const MAX_WINDOWS: u32 = 4096;

    /// Makes the X11 window `owner` the owner of the dialog this process is about to start, on a thread of its own.
    /// When it can't, the dialog is shown without one.
    pub(in crate::commands) fn keep_in_front_of(owner: u32) {
        std::thread::spawn(move || {
            let _ = own_the_childs_window(owner);
        });
    }

    fn own_the_childs_window(owner: u32) -> Result<(), Box<dyn Error>> {
        let (conn, screen) = x11rb::connect(None)?;
        let root = conn.setup().roots.get(screen).ok_or("no X screen")?.root;
        let clients = conn.intern_atom(false, b"_NET_CLIENT_LIST")?.reply()?.atom;
        let pid_of = conn.intern_atom(false, b"_NET_WM_PID")?.reply()?.atom;
        let until = Instant::now() + LOOK_FOR;
        while Instant::now() < until {
            let list = conn.get_property(false, root, clients, AtomEnum::WINDOW, 0, MAX_WINDOWS)?.reply()?;
            let windows: Vec<u32> = list.value32().map(Iterator::collect).unwrap_or_default();
            for window in windows {
                // A window can close between the two questions: that one is passed over.
                let Ok(reply) = conn.get_property(false, window, pid_of, AtomEnum::CARDINAL, 0, 1)?.reply() else { continue };
                if reply.value32().and_then(|mut pids| pids.next()).is_some_and(is_our_child) {
                    conn.change_property32(PropMode::REPLACE, window, AtomEnum::WM_TRANSIENT_FOR, AtomEnum::WINDOW, &[owner])?.check()?;
                    return Ok(());
                }
            }
            std::thread::sleep(LOOK_EVERY);
        }
        Ok(())
    }

    fn is_our_child(pid: u32) -> bool {
        std::fs::read_to_string(format!("/proc/{pid}/stat")).ok().and_then(|stat| super::parent_in_stat(&stat)) == Some(std::process::id())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_a_process_this_one_started_is_its_child() {
            let mut child = std::process::Command::new("sleep").arg("30").spawn().unwrap();
            let ours = is_our_child(child.id());
            let _ = child.kill();
            let _ = child.wait();
            assert!(ours);
            assert!(!is_our_child(std::process::id()));
            assert!(!is_our_child(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::parent_in_stat;

    #[test]
    fn the_parent_is_read_after_a_name_with_spaces_and_brackets() {
        assert_eq!(parent_in_stat("4242 (zenity) S 4200 4242 4200 0 -1"), Some(4200));
        assert_eq!(parent_in_stat("7 (a (b) c) d) R 12 7 7 0"), Some(12));
        for not_one in ["", "4242", "4242 (zenity)", "4242 (zenity) S", "4242 (zenity) S x"] {
            assert_eq!(parent_in_stat(not_one), None, "{not_one:?}");
        }
    }
}
