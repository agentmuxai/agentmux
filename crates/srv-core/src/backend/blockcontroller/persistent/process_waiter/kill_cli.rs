// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Ending an agent's CLI and what it started, but for its calls in the background: those are its background work, which a
//! stop keeps. When that is to end too, the teardown ends it afterwards.
//!
//! Windows only. There the whole tree is ended by parent links, which reach a program that a background call runs
//! directly; a script went on only because the shell that runs it leaves no such link. Elsewhere the CLI's process group
//! is ended, and a call the agent makes in the background is in a session of its own.

use tokio::process::Child;

/// It waits for nothing before it begins to end them. A caller that is dropped at a wait, with the runtime for one, would
/// leave the CLI running.
pub(super) async fn kill_cli(child: &mut Child) {
    #[cfg(windows)]
    if child.id().is_some_and(windows::spare_background_calls) {
        // What there is to end is ended: the whole tree would take the calls with it.
        let _ = child.kill().await;
        let _ = child.wait().await;
        return;
    }
    let _ = agentmux_common::process::kill_child_and_group(child).await;
}

#[cfg(windows)]
mod windows {
    use agentmux_common::background_call::is_marked;
    use agentmux_procstats::ProcInfo;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{OpenProcess, TerminateProcess, PROCESS_TERMINATE};

    /// How often the tree is read again for what a process started just before it was ended.
    const ROUNDS: usize = 4;

    /// `root` and what it started, each process after the one that started it, but for each marked process and what that
    /// one started. Also whether there was a marked one.
    ///
    /// `ended` are processes that were in the tree and are gone: what they started is still in it, unless another process
    /// has their id by now.
    fn tree_without_calls(root: u32, ended: &[ProcInfo], now: &[ProcInfo], marked: impl Fn(u32) -> bool) -> (Vec<ProcInfo>, bool) {
        let gone = ended.iter().filter(|e| !now.iter().any(|p| p.pid == e.pid));
        let mut starters: Vec<ProcInfo> = gone.chain(now.iter().filter(|p| p.pid == root)).cloned().collect();
        let mut tree: Vec<ProcInfo> = starters.iter().filter(|p| now.contains(p)).cloned().collect();
        let mut spared = false;
        let mut next = 0;
        while let Some(starter) = starters.get(next).cloned() {
            next += 1;
            for p in now.iter().filter(|p| p.is_child_of(&starter)) {
                if starters.iter().any(|s| s.pid == p.pid) {
                    continue;
                }
                if marked(p.pid) {
                    spared = true;
                } else {
                    starters.push(p.clone());
                    tree.push(p.clone());
                }
            }
        }
        (tree, spared)
    }

    fn end(process: &ProcInfo) {
        // SAFETY: a handle of this function's own, closed here. While it is open its id is given to no other process, so
        // the start time read then is that of the process it ends.
        unsafe {
            let handle = OpenProcess(PROCESS_TERMINATE, 0, process.pid);
            if handle.is_null() {
                return;
            }
            if agentmux_procstats::is_running(process.key()) {
                TerminateProcess(handle, 1);
            }
            CloseHandle(handle);
        }
    }

    /// Ends the CLI `cli` and what it started, but for its calls in the background. When it has none it ends nothing and
    /// answers `false`.
    pub(super) fn spare_background_calls(cli: u32) -> bool {
        let mut ended: Vec<ProcInfo> = Vec::new();
        for round in 0..ROUNDS {
            let Ok(now) = agentmux_procstats::snapshot() else { return round > 0 };
            let (tree, spared) = tree_without_calls(cli, &ended, &now, is_marked);
            if round == 0 && !spared {
                return false;
            }
            // Gone but for its last handle: a process that was ended stays listed for a moment.
            let fresh: Vec<ProcInfo> = tree.into_iter().filter(|p| !ended.iter().any(|e| e.key() == p.key())).collect();
            if fresh.is_empty() {
                break;
            }
            // The CLI first, so that it starts nothing for the ones that end.
            fresh.iter().for_each(end);
            ended.extend(fresh);
        }
        tracing::info!(cli, ended = ended.len(), "the CLI is ended; its background calls go on");
        true
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use std::time::{Duration, Instant};
        use tokio::process::Child;

        fn process(pid: u32, ppid: u32, started: u64) -> ProcInfo {
            ProcInfo {
                pid,
                ppid: Some(ppid),
                start_key: started,
                started_at_ms: Some(started),
                name: format!("p{pid}"),
                cpu_ns: None,
                mem_private: None,
                mem_resident: None,
                mem_commit: None,
            }
        }

        fn pids(tree: &[ProcInfo]) -> Vec<u32> {
            tree.iter().map(|p| p.pid).collect()
        }

        #[test]
        fn a_background_call_and_what_it_started_are_not_in_the_tree() {
            // The CLI 10 started a server 11, a shell 12 with a call 13 that runs 14, and a shell 15 with a background call
            // 16 that runs 17, which started 18. 20 is somebody else's.
            let now = [(10, 1, 10), (11, 10, 11), (12, 10, 12), (13, 12, 13), (14, 13, 14), (15, 10, 15), (16, 15, 16), (17, 16, 17), (18, 17, 18), (20, 1, 5)]
                .map(|(pid, ppid, started)| process(pid, ppid, started));
            let (tree, spared) = tree_without_calls(10, &[], &now, |pid| pid == 16);
            assert!(spared);
            assert_eq!(pids(&tree), [10, 11, 12, 15, 13, 14], "each after the one that started it");
            let (tree, spared) = tree_without_calls(10, &[], &now, |_| false);
            assert!(!spared);
            assert_eq!(tree.len(), 9);
        }

        #[test]
        fn what_an_ended_process_started_is_still_found_but_not_what_its_ids_next_owner_did() {
            let ended = [process(10, 1, 10), process(12, 10, 12)];
            let (tree, _) = tree_without_calls(10, &ended, &[process(30, 12, 30)], |_| false);
            assert_eq!(pids(&tree), [30], "started just before 12 was ended");
            let (tree, _) = tree_without_calls(10, &ended, &[process(12, 1, 20), process(30, 12, 30)], |_| false);
            assert!(tree.is_empty(), "another process has the id 12 by now: {:?}", pids(&tree));
        }

        /// A stand-in for a CLI with two programs: `ping 127.0.0.41` directly, `ping 127.0.0.42` in a shell of its own.
        /// Returns it with the id of that shell.
        fn cli_with_two_programs() -> (Child, u32) {
            let cli = tokio::process::Command::new("cmd")
                .raw_arg("/C start /b cmd /c ping -n 60 127.0.0.42 & ping -n 60 127.0.0.41")
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::null())
                .kill_on_drop(true)
                .spawn()
                .unwrap();
            let root = cli.id().unwrap();
            let mut call = None;
            assert!(within(|| {
                call = pinging(root, "127.0.0.42").and_then(|p| p.ppid);
                call.is_some() && pinging(root, "127.0.0.41").is_some()
            }));
            (cli, call.unwrap())
        }

        /// The process below `root`, which may be gone, that pings `address`.
        fn pinging(root: u32, address: &str) -> Option<ProcInfo> {
            let now = agentmux_procstats::snapshot().unwrap();
            let shells: Vec<u32> = now.iter().filter(|p| p.ppid == Some(root)).map(|p| p.pid).chain([root]).collect();
            now.into_iter().find(|p| {
                p.name.to_ascii_lowercase().starts_with("ping")
                    && p.ppid.is_some_and(|parent| shells.contains(&parent))
                    && agentmux_procstats::command_line(p.pid).is_some_and(|line| line.contains(address))
            })
        }

        fn within(mut done: impl FnMut() -> bool) -> bool {
            let asked = Instant::now();
            while asked.elapsed() < Duration::from_secs(15) {
                if done() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        }

        /// The fault this is for: a program that a background call runs directly ended with its agent.
        #[tokio::test]
        async fn a_stop_leaves_a_background_call_running_and_ends_the_rest() {
            let (mut cli, call) = cli_with_two_programs();
            let root = cli.id().unwrap();
            let (kept, other) = (pinging(root, "127.0.0.42").unwrap(), pinging(root, "127.0.0.41").unwrap());
            let mark = agentmux_common::background_call::mark(call).unwrap();
            super::super::kill_cli(&mut cli).await;
            assert!(cli.try_wait().unwrap().is_some(), "the CLI is still there");
            assert!(within(|| !agentmux_procstats::is_running(other.key())), "what the CLI ran besides goes on");
            std::thread::sleep(Duration::from_millis(500));
            let goes_on = agentmux_procstats::is_running(kept.key());
            agentmux_common::process::kill_tree(call);
            drop(mark);
            assert!(goes_on, "the background call's program ended with the CLI");
        }

        /// With no background call, and with one.
        #[tokio::test]
        async fn a_stop_that_is_dropped_at_its_first_wait_ends_the_cli_all_the_same() {
            for in_the_background in [false, true] {
                let (mut cli, call) = cli_with_two_programs();
                let other = pinging(cli.id().unwrap(), "127.0.0.41").unwrap();
                let mark = in_the_background.then(|| agentmux_common::background_call::mark(call).unwrap());
                let _ = tokio::time::timeout(Duration::ZERO, super::super::kill_cli(&mut cli)).await;
                let ended = within(|| !agentmux_procstats::is_running(other.key()) && cli.try_wait().unwrap().is_some());
                agentmux_common::process::kill_tree(call);
                drop(mark);
                assert!(ended, "it goes on, in_the_background {in_the_background}");
            }
        }

        #[tokio::test]
        async fn a_stop_ends_everything_when_nothing_is_in_the_background() {
            let (mut cli, _) = cli_with_two_programs();
            let root = cli.id().unwrap();
            let programs = ["127.0.0.41", "127.0.0.42"].map(|address| pinging(root, address).unwrap());
            super::super::kill_cli(&mut cli).await;
            assert!(cli.try_wait().unwrap().is_some(), "the CLI is still there");
            assert!(within(|| programs.iter().all(|p| !agentmux_procstats::is_running(p.key()))));
        }
    }
}
