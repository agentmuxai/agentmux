// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn proc(pid: u32, parent: Option<u32>, exe: &str, command: &str, started_at_ms: u64) -> TrackedProcess {
    TrackedProcess {
        pid,
        command: command.into(),
        rss_bytes: 0,
        started_at_ms,
        parent_pid: parent,
        exe: exe.into(),
    }
}

/// Korp's dev instance, as its pane's job held it: the launching PowerShell
/// had exited, so the `bash -lc` running `task dev` is the root.
fn dev_instance() -> Vec<TrackedProcess> {
    vec![
        proc(10, Some(9), r"C:\Program Files\Git\bin\bash.exe", r#""C:\Program Files\Git\bin\bash.exe" -lc "cd /c/agentmux && task dev TITLE=KorpForms""#, 1_000),
        proc(11, Some(10), r"C:\tools\task.exe", "task dev TITLE=KorpForms", 1_100),
        proc(12, Some(11), r"C:\agentmux\dist\cef-dev-1\agentmux.exe", "agentmux.exe", 1_200),
        proc(13, Some(12), r"C:\agentmux\dist\cef-dev-1\runtime\agentmux-cef.exe", "agentmux-cef.exe", 1_300),
        proc(14, Some(13), r"C:\agentmux\dist\cef-dev-1\runtime\agentmux-cef.exe", "agentmux-cef.exe --type=renderer", 1_400),
        proc(15, Some(12), r"C:\agentmux\dist\cef-dev-1\runtime\agentmux-srv.exe", "agentmux-srv.exe", 1_300),
        proc(16, Some(11), r"C:\node\node.exe", "node vite --port 5301", 1_150),
    ]
}

#[test]
fn an_agents_dev_instance_is_one_tree_known_as_an_agentmux() {
    let work = trees("Korp", "uid-korp", &dev_instance());
    assert_eq!(work.len(), 1, "{work:?}");
    let w = &work[0];
    assert!(w.agentmux);
    assert_eq!((w.agent.as_str(), w.key.as_str(), w.started_at_ms), ("Korp", "uid-korp", 1_000));
    assert!(w.label.contains("task dev TITLE=KorpForms"), "{}", w.label);
    assert_eq!(w.hosts, vec![13], "its host, asked to save its windows; not its CEF helpers");
}

#[test]
fn separate_trees_are_separate_items_and_plumbing_is_not_an_agentmux() {
    let mut members = vec![
        proc(20, Some(1), r"C:\node\node.exe", "node server.js", 5_000),
        proc(21, Some(1), r"C:\cargo\cargo.exe", "cargo watch -x test", 4_000),
        // An agent's own plumbing that list_block lets through under a shell.
        proc(22, Some(21), r"C:\am\runtime\tools\bin\agentmux-bashwrap.exe", "agentmux-bashwrap", 4_100),
        proc(23, Some(21), r"C:\am\runtime\agentmux-mcp.exe", "agentmux-mcp.exe", 4_200),
    ];
    // A pid that is its own parent (a reused pid) doesn't loop.
    members.push(proc(24, Some(24), "sleep", "sleep 600", 6_000));
    let work = trees("Naki-2", "naki-2", &members);
    let labels: Vec<&str> = work.iter().map(|w| w.label.as_str()).collect();
    assert_eq!(labels, ["cargo watch -x test", "node server.js", "sleep 600"], "oldest first");
    assert!(work.iter().all(|w| !w.agentmux && w.hosts.is_empty()));
}

#[test]
fn a_long_command_is_cut_to_one_short_line() {
    let long = format!("bash -lc \"{}\"", "x".repeat(300));
    let w = &trees("A", "a", &[proc(1, None, "", &format!("{long}\n  --flag"), 0)])[0];
    assert_eq!(w.label.chars().count(), MAX_LABEL);
    assert!(w.label.ends_with('…') && !w.label.contains('\n'));
}

#[test]
fn the_user_reads_who_left_what_running_and_for_how_long() {
    let w = &trees("Korp", "uid-korp", &dev_instance())[0];
    let nine_hours = 1_000 + 9 * 3_600_000 + 5 * 60_000;
    let line = describe(w, nine_hours);
    assert!(line.starts_with("Korp: an AgentMux instance (`"), "{line}");
    assert!(line.ends_with("), running 9 h"), "{line}");
    let plain = Work { agentmux: false, label: "node server.js".into(), started_at_ms: 0, ..w.clone() };
    assert_eq!(describe(&plain, nine_hours), "Korp: `node server.js`");
    assert_eq!(ran_for(1_000, 1_000 + 35 * 60_000).as_deref(), Some("35 min"));
    assert_eq!(ran_for(1_000, 1_500).as_deref(), Some("a moment"));
}

#[test]
fn the_agent_is_told_what_the_quit_stopped() {
    let w = trees("Korp", "uid-korp", &dev_instance()).remove(0);
    let text = note_text(&[w.clone(), Work { agentmux: false, label: "node server.js".into(), started_at_ms: 0, ..w }], 0);
    assert!(text.starts_with("[AgentMux] When AgentMux quit"), "{text}");
    assert!(text.contains("an AgentMux instance (`"), "{text}");
    assert!(text.contains("; `node server.js`."), "{text}");
    assert!(text.ends_with("Start it again if you still need it."), "{text}");
}

#[test]
fn the_agent_is_told_a_window_close_stopped_it_not_a_quit() {
    let w = Work { window_closed: true, ..trees("Korp", "uid-korp", &dev_instance()).remove(0) };
    let text = note_text(std::slice::from_ref(&w), 0);
    assert!(text.starts_with("[AgentMux] When your window was closed"), "{text}");
    assert!(!text.contains("quit"), "{text}");
    let both = note_text(&[w.clone(), Work { window_closed: false, label: "node server.js".into(), ..w.clone() }], 0);
    assert!(both.starts_with("[AgentMux] When your window was closed or AgentMux quit"), "{both}");
    // It is still a window close after a restart.
    let dir = tempfile::tempdir().unwrap();
    keep(dir.path(), &[w], 7);
    assert!(pending(dir.path(), 7)[0].window_closed);
}

#[test]
fn an_agent_told_before_is_told_of_what_a_later_window_close_stopped() {
    let state = State { dir: PathBuf::new(), items: Default::default(), telling: Mutex::new(HashSet::from(["uid-korp".to_string()])) };
    let w = trees("Korp", "uid-korp", &dev_instance()).remove(0);
    remember(&state, &[w.clone(), w]);
    assert_eq!(state.items.lock().unwrap().len(), 1, "the same work once");
    assert!(state.telling.lock().unwrap().is_empty());
}

#[test]
fn the_record_round_trips_and_an_empty_one_is_removed() {
    let dir = tempfile::tempdir().unwrap();
    let record = Record { at_ms: 7, items: trees("Korp", "uid-korp", &dev_instance()) };
    write(dir.path(), &record);
    let back = read(dir.path()).unwrap();
    assert_eq!((back.at_ms, back.items.len()), (7, 1));
    assert!(back.items[0].hosts.is_empty(), "pids aren't kept: they mean nothing after a restart");
    write(dir.path(), &Record { at_ms: 8, items: Vec::new() });
    assert!(!record_path(dir.path()).exists());
}

const DAY_MS: i64 = 24 * 60 * 60 * 1000;

fn one(agent: &str, label: &str) -> Work {
    Work {
        agent: agent.into(),
        key: format!("uid-{agent}"),
        label: label.into(),
        agentmux: false,
        started_at_ms: 1_000,
        hosts: Vec::new(),
        stopped_at_ms: 0,
        window_closed: false,
    }
}

fn labels(items: &[Work]) -> Vec<&str> {
    items.iter().map(|w| w.label.as_str()).collect()
}

#[test]
fn a_stop_that_lasts_days_is_still_told() {
    let dir = tempfile::tempdir().unwrap();
    keep(dir.path(), &[one("Korp", "node server.js")], 5_000);
    let later = pending(dir.path(), 5_000 + 2 * DAY_MS);
    assert_eq!(labels(&later), ["node server.js"]);
    assert_eq!(later[0].stopped_at_ms, 5_000);
    assert!(pending(dir.path(), 5_000 + 15 * DAY_MS).is_empty(), "not for ever");
}

#[test]
fn a_stop_that_finds_nothing_keeps_what_the_quit_recorded() {
    let dir = tempfile::tempdir().unwrap();
    keep(dir.path(), &[one("Korp", "node server.js")], 5_000);
    keep(dir.path(), &[], 6_000);
    assert_eq!(labels(&pending(dir.path(), 7_000)), ["node server.js"]);
}

#[test]
fn a_later_record_adds_to_the_earlier_one_without_repeating_an_item() {
    let dir = tempfile::tempdir().unwrap();
    keep(dir.path(), &[one("Korp", "a"), one("Korp", "b")], 5_000);
    keep(dir.path(), &[one("Korp", "b"), one("Naki", "c")], 6_000);
    let items = pending(dir.path(), 7_000);
    assert_eq!(labels(&items), ["a", "b", "c"]);
    assert_eq!(items.iter().map(|w| w.stopped_at_ms).collect::<Vec<_>>(), [5_000, 6_000, 6_000]);
}

#[test]
fn what_was_told_leaves_the_record_and_the_rest_stays() {
    let dir = tempfile::tempdir().unwrap();
    keep(dir.path(), &[one("Korp", "a"), one("Naki", "c")], 5_000);
    forget(dir.path(), &[one("Korp", "a")]);
    assert_eq!(labels(&pending(dir.path(), 6_000)), ["c"]);
    forget(dir.path(), &[one("Naki", "c")]);
    assert!(!record_path(dir.path()).exists());
}

#[test]
fn a_record_from_an_older_build_takes_the_records_own_time() {
    let dir = tempfile::tempdir().unwrap();
    write(dir.path(), &Record { at_ms: 9_000, items: vec![one("Korp", "a")] });
    assert_eq!(pending(dir.path(), 10_000)[0].stopped_at_ms, 9_000);
}

/// A note waits for the agent's next message, in memory only: a stop before
/// that message records its items again.
#[test]
fn a_note_the_agent_has_not_read_is_recorded_again() {
    use crate::backend::reactive::held_notes;
    let block = "background-work-test-unread-note";
    let item = Work { stopped_at_ms: 5_000, ..one("Unread", "a") };
    TOLD_NOT_READ.lock().unwrap().push((block.to_string(), vec![item.clone()]));
    held_notes::hold(block, NOTE_KEY, "[AgentMux] note");
    assert!(still_unread().contains(&item));
    held_notes::forget_key(block, NOTE_KEY);
    assert!(!still_unread().contains(&item), "sent with a message");
}

#[test]
fn a_note_names_the_day_when_the_stop_was_not_today() {
    let now = agentmux_common::time::now_ms();
    let item = one("Korp", "a");
    let older = note_text(std::slice::from_ref(&item), now - 3 * DAY_MS);
    assert!(older.starts_with("[AgentMux] When AgentMux quit on "), "{older}");
    let today = note_text(&[item], now);
    assert!(today.starts_with("[AgentMux] When AgentMux quit at "), "{today}");
}

#[test]
fn work_stopped_while_a_note_was_on_its_way_is_still_to_be_told() {
    let state = State { dir: PathBuf::new(), items: Mutex::new(vec![one("Korp", "a")]), telling: Default::default() };
    remember(&state, &[one("Korp", "b")]);
    drop_told(&state, &[one("Korp", "a")]);
    let left = state.items.lock().unwrap();
    assert_eq!(labels(&left), vec!["b"]);
}

#[test]
fn a_note_that_replaces_an_unread_one_says_what_that_one_said() {
    use crate::backend::reactive::held_notes;
    let block = "block-replaced-note";
    TOLD_NOT_READ.lock().unwrap().push((block.to_string(), vec![one("Korp", "a")]));
    held_notes::hold(block, NOTE_KEY, "[AgentMux] note");
    assert_eq!(labels(&with_unread(block, "uid-Korp", vec![one("Korp", "b")])), vec!["a", "b"]);
    // Once it has been read, only what is new is told.
    held_notes::forget_key(block, NOTE_KEY);
    assert_eq!(labels(&with_unread(block, "uid-Korp", vec![one("Korp", "b")])), vec!["b"]);
    TOLD_NOT_READ.lock().unwrap().retain(|(b, _)| b != block);
}

/// What a call left on Windows, as its pane's job holds it: the wrapper that owns the terminal, with its starter gone, and
/// what `held` adds.
fn left_by_a_call(held: Vec<TrackedProcess>) -> Vec<Work> {
    let mut members = vec![
        proc(30, Some(29), "", r"C:\am\runtime\tools\bin\agentmux-bashwrap.exe", 2_000),
        proc(31, Some(30), "", r"C:\Windows\System32\conhost.exe", 2_010),
    ];
    members.extend(held);
    trees("Naki-2", "naki-2", &crate::backend::process_tracker::agent_started(members, &HashSet::new()))
}

/// The owner of a terminal keeps what a call left running. The person and the agent read of that, not of the owner.
#[test]
fn what_a_call_left_is_listed_under_its_own_command() {
    let job = proc(33, Some(32), "", "node server.js", 2_100);
    let its_shell_is_gone = left_by_a_call(vec![job.clone()]);
    assert_eq!(its_shell_is_gone.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["node server.js"]);
    let shell = proc(32, Some(30), "", r"C:\Program Files\Git\usr\bin\bash.exe", 2_050);
    let with_its_shell = left_by_a_call(vec![shell, job]);
    assert_eq!(with_its_shell.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), [r"C:\Program Files\Git\usr\bin\bash.exe"]);
    assert_eq!(left_by_a_call(vec![]), vec![], "an owner with nothing to hold is on its way out");
}

/// A call in the background that a stop kept has its first wrapper above it still, and no shell above that.
#[test]
fn a_call_that_goes_on_after_a_stop_is_named_after_its_command() {
    let kept = left_by_a_call(vec![
        proc(29, Some(28), "", r"C:\am\runtime\tools\bin\agentmux-bashwrap.exe", 1_990),
        proc(33, Some(30), "", "node server.js", 2_100),
    ]);
    assert_eq!(kept.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(), ["node server.js"]);
}

/// The list for the launcher can hold a password typed on a command line.
#[cfg(unix)]
#[test]
fn the_launchers_list_is_a_file_its_owner_alone_may_read() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("updates").join("stopping.txt");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(&path, "an older one").unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
    write_list(&path, &["Build: `deploy --token abc`".to_string()]).unwrap();
    assert_eq!(std::fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "Build: `deploy --token abc`");
}

#[test]
fn a_start_removes_the_lists_that_were_left_in_every_version() {
    let dir = tempfile::tempdir().unwrap();
    let list = |version: &str| dir.path().join(version).join("data").join("updates").join("stopping.txt");
    for version in ["0.60.1", "0.60.2"] {
        std::fs::create_dir_all(list(version).parent().unwrap()).unwrap();
        std::fs::write(list(version), "Build: `x`").unwrap();
    }
    let other = list("0.60.1").with_file_name("other.txt");
    std::fs::write(&other, "kept").unwrap();
    forget_lists(dir.path());
    assert!(!list("0.60.1").exists() && !list("0.60.2").exists() && other.exists());
}
