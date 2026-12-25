// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn layout(root: &Path, running: &str) -> Layout {
    Layout { versions_root: root.join("versions"), running: running.into(), channel: "chan".into(), portable_parents: vec![root.join("desk")] }
}

/// A version folder with some data and a log in it.
fn version(l: &Layout, v: &str) -> PathBuf {
    let dir = l.versions_root.join(v);
    std::fs::create_dir_all(dir.join("data")).unwrap();
    std::fs::create_dir_all(dir.join("logs")).unwrap();
    std::fs::write(dir.join("data").join("objects.db"), vec![7u8; 1000]).unwrap();
    std::fs::write(dir.join("logs").join("srv.log"), b"log").unwrap();
    dir
}

/// A policy that finds a folder idle at once, so the guards under test are the only ones.
fn eager() -> Policy {
    Policy { idle: Duration::ZERO, ..Policy::default() }
}

fn nothing_running() -> InUse {
    InUse { agent_folders: Some(Vec::new()), procs: Some(Vec::new()) }
}

fn proc(pid: u32, name: &str, strings: &[&str]) -> ProcView {
    ProcView { pid, name: name.into(), strings: strings.iter().map(|s| s.to_string()).collect() }
}

fn names(dirs: &[PathBuf]) -> Vec<String> {
    let mut v: Vec<String> = dirs.iter().map(|d| d.file_name().unwrap().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

fn removable(p: &Plan) -> Vec<String> {
    names(&p.removable.iter().map(|c| c.dir.clone()).collect::<Vec<_>>())
}

fn kept_as(p: &Plan, v: &str) -> Option<Keep> {
    p.kept.iter().find(|(d, _)| d.file_name().is_some_and(|n| n == v)).map(|(_, k)| *k)
}

#[test]
fn the_running_version_a_newer_one_and_the_way_back_are_kept_and_older_ones_go() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.2", "0.60.4", "0.60.5", "0.60.6", "0.60.7"] {
        version(&l, v);
    }
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.60.6"), Some(Keep::Running), "the running version");
    assert_eq!(kept_as(&p, "0.60.7"), Some(Keep::NotOlder), "newer than ours: not ours to judge");
    assert_eq!(kept_as(&p, "0.60.5"), Some(Keep::Rollback), "the newest previous version");
    assert_eq!(removable(&p), ["0.60.1", "0.60.2", "0.60.4"]);
    assert_eq!(p.reclaimable_bytes(), 3 * 1003);
}

#[test]
fn versions_are_ordered_by_number_not_by_text() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.12");
    for v in ["0.60.2", "0.60.9", "0.60.10", "0.60.11", "0.60.12"] {
        version(&l, v);
    }
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.60.11"), Some(Keep::Rollback));
    assert_eq!(removable(&p), ["0.60.10", "0.60.2", "0.60.9"]);
}

#[test]
fn keep_previous_sets_how_many_older_versions_stay() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.2", "0.60.3", "0.60.4", "0.60.5", "0.60.6"] {
        version(&l, v);
    }
    let two = Policy { keep_previous: 2, ..eager() };
    let p = plan(&l, &two, SystemTime::now(), &nothing_running());
    assert_eq!(removable(&p), ["0.60.2", "0.60.3"]);
    assert_eq!(kept_as(&p, "0.60.4"), Some(Keep::Rollback));
}

#[test]
fn a_running_version_is_kept_whatever_its_age_when_a_live_srv_holds_its_lock() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.2", "0.60.3", "0.60.5", "0.60.6"] {
        version(&l, v);
    }
    // An older AgentMux still running beside this one: its srv.lock names its pid.
    std::fs::write(l.versions_root.join("0.60.2/data/srv.lock"), "4242").unwrap();
    // A stale lock: its pid is now some other program.
    std::fs::write(l.versions_root.join("0.60.3/data/srv.lock"), "4343").unwrap();
    let live = InUse { agent_folders: Some(Vec::new()), procs: Some(vec![proc(4242, "agentmux-srv-0.60.2-windows.x64.exe", &[]), proc(4343, "notepad.exe", &[])]) };
    let p = plan(&l, &eager(), SystemTime::now(), &live);
    assert_eq!(kept_as(&p, "0.60.2"), Some(Keep::InUse));
    assert_eq!(removable(&p), ["0.60.3"]);
}

#[test]
fn a_process_naming_the_folder_keeps_it_by_command_working_folder_program_or_environment() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.9");
    for v in ["0.60.1", "0.60.2", "0.60.3", "0.60.4", "0.60.8", "0.60.9"] {
        version(&l, v);
    }
    let at = |v: &str, rest: &str| format!("{}/{rest}", l.versions_root.join(v).display());
    let backslashed = |v: &str, rest: &str| at(v, rest).replace('/', "\\").to_ascii_uppercase();
    let live = InUse {
        agent_folders: Some(Vec::new()),
        procs: Some(vec![
            proc(1, "agentmux-mcp.exe", &[&format!("AGENTMUX_DATA_DIR={}", at("0.60.1", "data"))]),
            proc(2, "node.exe", &[&backslashed("0.60.2", "logs\\x.js")]),
            proc(3, "tail.exe", &[&at("0.60.3", "logs/srv.log")]),
            // The folder of a longer version number is not a mention of 0.60.4.
            proc(4, "agentmux-srv.exe", &[&at("0.60.40", "data")]),
        ]),
    };
    let p = plan(&l, &eager(), SystemTime::now(), &live);
    assert_eq!(kept_as(&p, "0.60.1"), Some(Keep::InUse), "environment");
    assert_eq!(kept_as(&p, "0.60.2"), Some(Keep::InUse), "other slashes and case");
    assert_eq!(kept_as(&p, "0.60.3"), Some(Keep::InUse), "argument");
    assert_eq!(removable(&p), ["0.60.4"], "0.60.40 does not keep 0.60.4");
}

#[test]
fn when_the_processes_cannot_be_read_nothing_is_removable() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.2", "0.60.6"] {
        version(&l, v);
    }
    let blind = InUse { agent_folders: Some(Vec::new()), procs: None };
    let p = plan(&l, &eager(), SystemTime::now(), &blind);
    assert!(p.removable.is_empty());
    assert_eq!(kept_as(&p, "0.60.1"), Some(Keep::ScanFailed));
    let report = remove(&p, &l, &eager(), SystemTime::now(), &|| InUse { agent_folders: Some(Vec::new()), procs: None });
    assert!(report.removed.is_empty() && root.path().join("versions/0.60.1").is_dir());
}

#[test]
fn a_folder_written_to_lately_stays() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.5", "0.60.6"] {
        version(&l, v);
    }
    let lazy = Policy { idle: Duration::from_secs(3600), ..Policy::default() };
    let p = plan(&l, &lazy, SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.60.1"), Some(Keep::RecentlyActive));
    // The same folder, judged a day and a minute later, is idle.
    let later = SystemTime::now() + Duration::from_secs(25 * 3600);
    let p = plan(&l, &Policy::default(), later, &nothing_running());
    assert_eq!(removable(&p), ["0.60.1"]);
}

#[test]
fn a_database_written_deep_in_the_folder_keeps_it_though_no_folder_time_moved() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.2", "0.60.5", "0.60.6"] {
        version(&l, v);
    }
    // Two days on: everything was written long ago, except one existing database file, which was
    // rewritten ten minutes ago. Writing a file moves its own time and not its folder's.
    let judged_at = SystemTime::now() + Duration::from_secs(48 * 3600);
    let db = l.versions_root.join("0.60.1/data/db");
    std::fs::create_dir_all(&db).unwrap();
    let file = db.join("objects.db");
    std::fs::write(&file, b"x").unwrap();
    std::fs::File::options().write(true).open(&file).unwrap().set_modified(judged_at - Duration::from_secs(600)).unwrap();
    // Its databases are in the running version, copied after that write: only the time of the write can keep it.
    for (v, from) in [("0.60.5", "0.60.1"), ("0.60.6", "0.60.5")] {
        let db = l.versions_root.join(v).join("data/db");
        std::fs::create_dir_all(&db).unwrap();
        let record = db.join(crate::migrations::carry_forward::CARRIED_FROM_FILE);
        std::fs::write(&record, from).unwrap();
        std::fs::File::options().write(true).open(&record).unwrap().set_modified(judged_at - Duration::from_secs(300)).unwrap();
    }
    assert!(carried_chain(&l).is_some_and(|chain| chain.contains(&(0, 60, 1))));
    let day = Policy { idle: Duration::from_secs(24 * 3600), ..Policy::default() };
    let p = plan(&l, &day, judged_at, &nothing_running());
    assert_eq!(kept_as(&p, "0.60.1"), Some(Keep::RecentlyActive));
    assert_eq!(removable(&p), ["0.60.2"], "the folder without recent writes goes");
}

#[test]
fn names_that_are_not_plain_versions_and_symlinks_are_left_alone() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.5", "0.60.6", "latest", "0.60.2+gabc123", "0.60", "0.60.3.1"] {
        version(&l, v);
    }
    #[cfg(unix)]
    {
        let elsewhere = root.path().join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        std::os::unix::fs::symlink(&elsewhere, l.versions_root.join("0.60.0")).unwrap();
    }
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(removable(&p), ["0.60.1"]);
    for v in ["latest", "0.60.2+gabc123", "0.60", "0.60.3.1"] {
        assert_eq!(kept_as(&p, v), Some(Keep::NotOurs), "{v}");
    }
    #[cfg(unix)]
    assert_eq!(kept_as(&p, "0.60.0"), Some(Keep::NotOurs), "a symlink is never followed");
}

#[test]
fn a_running_version_that_is_not_a_release_gives_nothing_to_judge_by() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6+glocal");
    version(&l, "0.60.1");
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert!(p.removable.is_empty() && p.kept.is_empty());
}

#[test]
fn removal_deletes_the_folders_and_only_those_while_a_dry_run_deletes_nothing() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.2", "0.60.5", "0.60.6"] {
        version(&l, v);
    }
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(removable(&p), ["0.60.1", "0.60.2"]);
    assert!(l.versions_root.join("0.60.1").is_dir(), "planning removed nothing");

    let report = remove(&p, &l, &eager(), SystemTime::now(), &nothing_running);
    assert_eq!(names(&report.removed.iter().map(|(d, _)| d.clone()).collect::<Vec<_>>()), ["0.60.1", "0.60.2"]);
    assert!(report.skipped.is_empty(), "{:?}", report.skipped);
    let left = names(&std::fs::read_dir(&l.versions_root).unwrap().flatten().map(|e| e.path()).collect::<Vec<_>>());
    assert_eq!(left, ["0.60.5", "0.60.6"], "the running and the way back are still there, and no renamed leftovers");
}

#[test]
fn removal_asks_again_and_skips_what_has_started_being_used_since_the_plan() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.2", "0.60.5", "0.60.6"] {
        version(&l, v);
    }
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    let started = format!("{}/data", l.versions_root.join("0.60.2").display());
    let report = remove(&p, &l, &eager(), SystemTime::now(), &|| InUse { agent_folders: Some(Vec::new()), procs: Some(vec![proc(9, "agentmux-srv.exe", &[&started])]) });
    assert_eq!(report.removed.len(), 1);
    assert!(l.versions_root.join("0.60.2").is_dir(), "in use since the plan: kept");
    assert!(!l.versions_root.join("0.60.1").exists());
}

#[test]
fn a_folder_left_half_removed_is_finished_on_the_next_pass() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.5", "0.60.6"] {
        version(&l, v);
    }
    let leftover = version(&l, "0.60.1.removing-777");
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(p.removable.len(), 1);
    assert_eq!(p.removable[0].kind, Kind::VersionData);
    remove(&p, &l, &eager(), SystemTime::now(), &nothing_running);
    assert!(!leftover.exists());
}

#[test]
fn only_a_folder_a_removal_renamed_counts_as_a_leftover_and_a_portable_one_follows_the_portable_switch() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    version(&l, "0.60.6");
    // Beside the running portable, in the user's folder: not ours, whatever its name says.
    let desk = &l.portable_parents[0];
    let stranger = desk.join("backup.removing-1");
    let near_miss = desk.join("agentmux-notes.removing-1");
    let no_pid = desk.join("agentmux-0.60.2-x64-portable.removing-");
    for d in [&stranger, &near_miss, &no_pid] {
        std::fs::create_dir_all(d.join("sub")).unwrap();
    }
    // Inside the versions folder, a stranger is not ours either.
    let odd = version(&l, "scratch.removing-5");
    let half_portable = desk.join(if cfg!(windows) { "agentmux-0.60.2-x64-portable.removing-9" } else { "AgentMux-0.60.2.removing-9" });
    std::fs::create_dir_all(half_portable.join("runtime")).unwrap();

    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(p.removable.iter().map(|c| c.dir.clone()).collect::<Vec<_>>(), [half_portable.clone()]);
    assert_eq!(p.removable[0].kind, Kind::Portable);

    let off = remove(&p, &l, &eager(), SystemTime::now(), &nothing_running);
    assert!(off.removed.is_empty() && half_portable.is_dir(), "portable cleanup is off by default");
    let on = Policy { portables: true, ..eager() };
    remove(&p, &l, &on, SystemTime::now(), &nothing_running);
    assert!(!half_portable.exists());
    assert!(stranger.is_dir() && near_miss.is_dir() && no_pid.is_dir() && odd.is_dir(), "nothing else was touched");
}

#[test]
fn run_with_dry_run_reports_and_removes_nothing_and_only_limits_a_removal_to_what_was_shown() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    for v in ["0.60.1", "0.60.2", "0.60.5", "0.60.6"] {
        version(&l, v);
    }
    let dry = run(&l, &eager(), true, None, SystemTime::now(), &|| Some(Vec::new()));
    assert!(dry.report.is_none());
    assert!(dry.scan_ok, "the real process scan works on this machine");
    assert_eq!(removable(&dry.plan), ["0.60.1", "0.60.2"]);
    assert!(l.versions_root.join("0.60.1").is_dir() && l.versions_root.join("0.60.2").is_dir());

    let shown = vec![l.versions_root.join("0.60.1").to_string_lossy().into_owned()];
    let real = run(&l, &eager(), false, Some(&shown), SystemTime::now(), &|| Some(Vec::new()));
    assert_eq!(real.report.unwrap().removed.len(), 1);
    assert!(!l.versions_root.join("0.60.1").exists());
    assert!(l.versions_root.join("0.60.2").is_dir(), "not in the list that was shown");
}

#[test]
fn packaged_installs_remove_by_default_and_a_setting_of_false_still_wins() {
    let none = HashMap::new();
    assert!(Policy::from_extra(&none).clean, "a packaged install removes by default");
    assert!(Policy::from_extra_for(&none, false).clean);
    assert!(Policy::from_extra_for(&none, true).clean, "a hosted volume does too");
    let off = HashMap::from([(KEY_CLEAN.to_string(), serde_json::json!(false))]);
    assert!(!Policy::from_extra_for(&off, true).clean, "the explicit opt-out wins");
    assert!(!Policy::from_extra(&off).clean);
    let keep_two = HashMap::from([(KEY_KEEP_PREVIOUS.to_string(), serde_json::json!(2))]);
    let p = Policy::from_extra_for(&keep_two, true);
    assert_eq!((p.keep_previous, p.idle, p.portables), (2, Duration::from_secs(24 * 3600), false));
}

#[test]
fn an_old_folders_attachments_are_carried_forward_before_it_is_removed() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.35");
    for v in ["0.60.26", "0.60.33", "0.60.34", "0.60.35"] {
        version(&l, v);
    }
    let old_attachments = l.versions_root.join("0.60.26").join("data").join("attachments");
    std::fs::create_dir_all(&old_attachments).unwrap();
    std::fs::write(old_attachments.join("img-1.png"), b"png").unwrap();
    let report = remove(&plan(&l, &eager(), SystemTime::now(), &nothing_running()), &l, &eager(), SystemTime::now(), &nothing_running);
    assert!(report.removed.iter().any(|(d, _)| d.file_name().is_some_and(|n| n == "0.60.26")));
    assert!(!l.versions_root.join("0.60.26").exists());
    assert_eq!(
        std::fs::read(l.versions_root.join("0.60.35").join("data").join("attachments").join("img-1.png")).unwrap(),
        b"png",
        "the old conversation's image is now in the running version"
    );
}

#[cfg(unix)]
#[test]
fn a_symlinked_attachment_keeps_the_old_folder() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.35");
    for v in ["0.60.26", "0.60.33", "0.60.34", "0.60.35"] {
        version(&l, v);
    }
    let attachments = l.versions_root.join("0.60.26").join("data").join("attachments");
    std::fs::create_dir_all(&attachments).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", attachments.join("link.png")).unwrap();
    let report = remove(&plan(&l, &eager(), SystemTime::now(), &nothing_running()), &l, &eager(), SystemTime::now(), &nothing_running);
    assert!(l.versions_root.join("0.60.26").is_dir(), "kept: it holds a link we will not follow");
    assert!(report.skipped.iter().any(|(d, why)| d.file_name().is_some_and(|n| n == "0.60.26") && why.contains("attachments")));
}

#[test]
fn a_file_the_running_version_wrote_is_never_replaced_by_the_old_copy() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.35");
    for v in ["0.60.26", "0.60.33", "0.60.34", "0.60.35"] {
        version(&l, v);
    }
    let old_attachments = l.versions_root.join("0.60.26").join("data").join("attachments");
    std::fs::create_dir_all(&old_attachments).unwrap();
    std::fs::write(old_attachments.join("sessions.json"), br#"{"inline_bytes": 90}"#).unwrap();
    let running = l.versions_root.join("0.60.35").join("data").join("attachments");
    std::fs::create_dir_all(&running).unwrap();
    std::fs::write(running.join("sessions.json"), br#"{"inline_bytes": 1}"#).unwrap();

    let report = remove(&plan(&l, &eager(), SystemTime::now(), &nothing_running()), &l, &eager(), SystemTime::now(), &nothing_running);
    assert!(report.removed.iter().any(|(d, _)| d.file_name().is_some_and(|n| n == "0.60.26")));
    assert_eq!(
        std::fs::read(running.join("sessions.json")).unwrap(),
        br#"{"inline_bytes": 1}"#,
        "the running store's newer file keeps the name"
    );
}

#[test]
fn a_publish_keeps_a_destination_that_appeared_after_the_check() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("img-1.png");
    let tmp = dir.path().join(".img-1.png.copying-1");
    std::fs::write(&tmp, b"from the old version").unwrap();
    // The running store created the same file after the caller's `exists` check.
    std::fs::write(&to, b"newer, written by the running store").unwrap();

    assert!(!publish(&tmp, &to).unwrap(), "the newer file keeps the name");
    assert_eq!(std::fs::read(&to).unwrap(), b"newer, written by the running store");
    assert!(!tmp.exists(), "the temporary copy is gone");
}

#[test]
fn a_publish_takes_a_name_only_when_nothing_has_it() {
    let dir = tempfile::tempdir().unwrap();
    let to = dir.path().join("img-1.png");
    let tmp = dir.path().join(".img-1.png.copying-1");
    std::fs::write(&tmp, b"the old version's copy").unwrap();

    assert!(publish(&tmp, &to).unwrap());
    assert_eq!(std::fs::read(&to).unwrap(), b"the old version's copy");
    assert!(!tmp.exists(), "the temporary copy is gone");
}

#[test]
fn a_publish_that_cannot_take_the_name_leaves_neither_file() {
    let dir = tempfile::tempdir().unwrap();
    let tmp = dir.path().join(".img-1.png.copying-1");
    std::fs::write(&tmp, b"the old version's copy").unwrap();
    let to = dir.path().join("missing").join("img-1.png");

    let err = publish(&tmp, &to).err().expect("no parent folder, so the link fails");
    assert!(!tmp.exists(), "the temporary copy is gone");
    assert!(!to.exists(), "nothing was written under the real name");
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

#[test]
fn a_hosted_pass_leaves_the_running_version_and_the_one_it_carried_from_whatever_else_goes() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.35");
    for v in ["0.60.26", "0.60.33", "0.60.34", "0.60.35"] {
        version(&l, v);
    }
    let hosted = Policy { clean: true, ..eager() };
    let run = run(&l, &hosted, false, None, SystemTime::now(), &|| Some(Vec::new()));
    assert_eq!(run.report.unwrap().removed.len(), 2);
    assert!(l.versions_root.join("0.60.35").is_dir(), "the running version");
    assert!(l.versions_root.join("0.60.34").is_dir(), "the way back, the version it carried from");
    assert!(!l.versions_root.join("0.60.33").exists() && !l.versions_root.join("0.60.26").exists());
}

/// Run 76, update to 87, go back to 76 and work, update to 89: 89 copied 76, so 76 is a way back as much as 87 is.
#[test]
fn the_version_this_one_copied_its_data_from_is_kept_although_a_higher_one_is_older_too() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.89");
    for v in ["0.60.75", "0.60.76", "0.60.87", "0.60.89"] {
        version(&l, v);
    }
    let db = l.versions_root.join("0.60.89").join("data").join("db");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join(crate::migrations::carry_forward::CARRIED_FROM_FILE), "0.60.76\n").unwrap();
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.60.76"), Some(Keep::Rollback), "where this version's data came from");
    assert_eq!(kept_as(&p, "0.60.87"), Some(Keep::Rollback), "the newest older one stays as before");
    assert_eq!(removable(&p), ["0.60.75"]);
}

/// [`version`] with databases, recorded as copied from `from`. Versions below 0.60.42 count as having run.
fn with_data(l: &Layout, v: &str, from: Option<&str>) {
    let db = version(l, v).join("data").join("db");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join("objects.db"), "").unwrap();
    if let Some(from) = from {
        std::fs::write(db.join(crate::migrations::carry_forward::CARRIED_FROM_FILE), from).unwrap();
    }
}

/// One folder missing in the middle: what the chain still reaches goes, what lies beyond the gap stays.
#[test]
fn a_gap_in_the_middle_keeps_what_is_behind_it_and_does_not_stop_the_rest() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.91");
    with_data(&l, "0.59.49", None);
    for (v, from) in [("0.59.60", "0.59.59"), ("0.59.62", "0.59.60"), ("0.59.90", "0.59.62"), ("0.59.91", "0.59.90")] {
        with_data(&l, v, Some(from));
    }
    assert!(carried_chain(&l).is_some(), "the daily pass goes on");
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(removable(&p), ["0.59.60", "0.59.62"]);
    assert_eq!(kept_as(&p, "0.59.49"), Some(Keep::NotCarried));
    assert_eq!(kept_as(&p, "0.59.90"), Some(Keep::Rollback));
}

#[test]
fn a_version_folder_with_an_agents_folder_in_it_is_kept() {
    let tmp = tempfile::tempdir().unwrap();
    let l = layout(tmp.path(), "0.60.3");
    let named = version(&l, "0.60.0");
    let moved = version(&l, "0.60.1");
    version(&l, "0.60.2");
    version(&l, "0.60.3");
    std::fs::create_dir_all(moved.join("data/agents/moved-in/site")).unwrap();
    let agents = vec![named.join("data/work/notes")];
    let knows = InUse { agent_folders: Some(agents), procs: Some(Vec::new()) };

    let p = plan(&l, &eager(), SystemTime::now(), &knows);
    assert_eq!(kept_as(&p, "0.60.0"), Some(Keep::HoldsAgentFolder));
    assert_eq!(kept_as(&p, "0.60.1"), Some(Keep::HoldsAgentFolder));

    let unread = InUse { agent_folders: None, procs: Some(Vec::new()) };
    let p = plan(&l, &eager(), SystemTime::now(), &unread);
    assert!(removable(&p).is_empty(), "with the agents unread nothing goes");
}

#[test]
fn an_agents_folder_named_after_the_plan_still_keeps_its_version() {
    let tmp = tempfile::tempdir().unwrap();
    let l = layout(tmp.path(), "0.60.3");
    let old = version(&l, "0.60.0");
    version(&l, "0.60.2");
    version(&l, "0.60.3");
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(removable(&p), ["0.60.0"]);

    let folder = old.join("data/agents/moved-in/site");
    std::fs::create_dir_all(&folder).unwrap();
    let report = remove(&p, &l, &eager(), SystemTime::now(), &nothing_running);
    assert!(report.removed.is_empty());
    assert!(folder.is_dir());
}

/// Work done on a version that was rolled back from is nowhere else, so its folder stays.
#[test]
fn a_version_that_was_rolled_back_from_keeps_its_databases() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.90");
    with_data(&l, "0.59.75", None);
    for (v, from) in [("0.59.76", "0.59.75"), ("0.59.87", "0.59.76"), ("0.59.89", "0.59.76"), ("0.59.90", "0.59.89")] {
        with_data(&l, v, Some(from));
    }
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.59.87"), Some(Keep::NotCarried));
    assert_eq!(removable(&p), ["0.59.75", "0.59.76"]);
}

/// A copy an update left without running on it holds nothing of its own.
#[test]
fn a_copy_that_never_ran_goes_when_what_it_was_copied_from_is_in_the_running_version() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.33");
    with_data(&l, "0.59.30", None);
    for (v, from) in [("0.59.31", "0.59.30"), ("0.59.32", "0.59.30"), ("0.59.33", "0.59.32")] {
        with_data(&l, v, Some(from));
    }
    let unfinished = l.versions_root.join("0.59.31").join("data").join("db").join(crate::migrations::carry_forward::UNFINISHED_FILE);
    std::fs::write(unfinished, "0.59.30").unwrap();
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(removable(&p), ["0.59.30", "0.59.31"]);
}

/// A database file of `v` written after everything set up so far.
fn written_later(l: &Layout, v: &str, file: &str, bytes: &[u8]) {
    let path = l.versions_root.join(v).join("data").join("db").join(file);
    std::fs::write(&path, bytes).unwrap();
    let later = SystemTime::now() + Duration::from_secs(60);
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(later).unwrap();
}

/// 76, update to 87, back to 76 and work, start 87 again (installed, so nothing is copied), update to 89: what was done on
/// 76 after 87 copied it is in no other folder.
#[test]
fn work_done_on_a_version_after_it_was_copied_keeps_its_folder() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.89");
    with_data(&l, "0.59.75", None);
    with_data(&l, "0.59.76", Some("0.59.75"));
    with_data(&l, "0.59.87", Some("0.59.76"));
    written_later(&l, "0.59.76", "objects.db-wal", b"work");
    // A read-only look at a database can leave an empty -wal behind: that is not a write.
    written_later(&l, "0.59.75", "objects.db-wal", b"");
    with_data(&l, "0.59.89", Some("0.59.87"));
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.59.76"), Some(Keep::NotCarried));
    assert_eq!(kept_as(&p, "0.59.87"), Some(Keep::Rollback));
    assert_eq!(removable(&p), ["0.59.75"]);
}

/// A damaged folder that has only some of its databases still has databases.
#[test]
fn any_database_file_counts_as_databases() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.35");
    with_data(&l, "0.59.34", None);
    with_data(&l, "0.59.35", Some("0.59.34"));
    let db = version(&l, "0.59.33").join("data").join("db");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join("filestore.db"), "panes").unwrap();
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.59.33"), Some(Keep::NotCarried));
}

/// With no record in the running version, no older databases are shown to be in it: the old folders may hold the only copy.
#[test]
fn a_running_version_with_no_record_removes_no_databases() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.35");
    with_data(&l, "0.59.33", None);
    with_data(&l, "0.59.34", None);
    with_data(&l, "0.59.35", None);
    assert_eq!(carried_chain(&l), None);
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert!(p.removable.is_empty(), "{:?}", p.removable);
}

/// Data that began before versions had their own folders has a record too, with no older link.
#[test]
fn a_copy_of_the_data_from_before_version_folders_is_a_record() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.35");
    with_data(&l, "0.59.35", Some(crate::migrations::carry_forward::PRE_VERSIONING));
    assert!(carried_chain(&l).is_some_and(|chain| chain.is_empty()));
}

/// The copy of an empty fresh start has a record too: what that start did not copy stays.
#[test]
fn what_an_empty_fresh_start_did_not_copy_stays() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.59.36");
    with_data(&l, "0.59.33", None);
    with_data(&l, "0.59.34", None);
    with_data(&l, "0.59.35", Some("0.59.34"));
    with_data(&l, "0.59.36", Some("0.59.35"));
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.59.33"), Some(Keep::NotCarried));
    assert_eq!(removable(&p), ["0.59.34"]);
}

/// An unpacked portable of `v`, as the updater leaves it, recording `channel` when there is one.
fn portable(l: &Layout, v: &str, channel: Option<&str>) -> PathBuf {
    let dir = l.portable_parents[0].join(if cfg!(windows) { format!("agentmux-{v}-x64-portable") } else { format!("AgentMux-{v}") });
    crate::backend::update::download::fake_portable(&dir, v);
    if let Some(c) = channel {
        let at = if cfg!(windows) { dir.join("runtime") } else { dir.clone() };
        std::fs::write(at.join(agentmux_common::runtime_mode::RECORDED_CHANNEL_FILE), format!("{c}\n")).unwrap();
    }
    dir
}

#[test]
fn only_portables_the_updater_unpacked_for_this_channel_are_candidates_and_only_when_turned_on() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    version(&l, "0.60.6");
    let old = portable(&l, "0.60.2", Some("chan"));
    let rollback = portable(&l, "0.60.5", Some("chan"));
    let running = portable(&l, "0.60.6", Some("chan"));
    let other_channel = portable(&l, "0.60.1", Some("someone-elses"));
    let by_hand = portable(&l, "0.60.0", None);
    std::fs::create_dir_all(l.portable_parents[0].join("Documents")).unwrap();

    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(p.removable.iter().map(|c| c.dir.clone()).collect::<Vec<_>>(), [old.clone()]);
    assert_eq!(p.removable[0].kind, Kind::Portable);
    assert_eq!(p.kept.iter().find(|(d, _)| *d == rollback).map(|k| k.1), Some(Keep::Rollback));
    assert_eq!(p.kept.iter().find(|(d, _)| *d == running).map(|k| k.1), Some(Keep::Running));
    assert_eq!(p.kept.iter().find(|(d, _)| *d == other_channel).map(|k| k.1), Some(Keep::NotOurs));
    assert_eq!(p.kept.iter().find(|(d, _)| *d == by_hand).map(|k| k.1), Some(Keep::NotOurs));
    assert!(p.kept.iter().all(|(d, _)| d.file_name().unwrap() != "Documents"), "unrelated folders are not even listed");

    let off = remove(&p, &l, &eager(), SystemTime::now(), &nothing_running);
    assert!(off.removed.is_empty() && old.is_dir(), "portable cleanup is off by default");
    let on = Policy { portables: true, ..eager() };
    let report = remove(&p, &l, &on, SystemTime::now(), &nothing_running);
    assert_eq!(report.removed.len(), 1);
    assert!(!old.exists() && rollback.is_dir() && running.is_dir() && other_channel.is_dir() && by_hand.is_dir());
}

#[test]
fn a_portable_whose_program_is_running_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.6");
    version(&l, "0.60.6");
    portable(&l, "0.60.5", Some("chan"));
    let in_use = portable(&l, "0.60.2", Some("chan"));
    let exe = in_use.join("runtime").join("agentmux-srv.exe").to_string_lossy().into_owned();
    let live = InUse { agent_folders: Some(Vec::new()), procs: Some(vec![proc(5, "agentmux-srv.exe", &[&exe])]) };
    let p = plan(&l, &eager(), SystemTime::now(), &live);
    assert!(p.removable.is_empty());
    assert_eq!(p.kept.iter().find(|(d, _)| *d == in_use).map(|k| k.1), Some(Keep::InUse));
}

#[test]
fn the_policy_reads_the_settings_and_never_keeps_fewer_than_one_previous_version() {
    let extra: HashMap<String, serde_json::Value> = serde_json::from_str(
        r#"{"oldversions:clean": true, "oldversions:keep_previous": 0, "oldversions:idle_hours": 2, "oldversions:portables": true}"#,
    )
    .unwrap();
    let p = Policy::from_extra(&extra);
    assert!(p.clean && p.portables);
    assert_eq!(p.keep_previous, 1, "zero would delete the way back");
    assert_eq!(p.idle, Duration::from_secs(7200));
    assert_eq!(Policy::from_extra(&HashMap::new()), Policy::default());
    assert!(Policy::default().clean, "packaged installs remove by default");
    let bad: HashMap<String, serde_json::Value> = serde_json::from_str(r#"{"oldversions:keep_previous": "many", "oldversions:idle_hours": -3}"#).unwrap();
    assert_eq!(Policy::from_extra(&bad), Policy::default());
}

/// An attachment as the store keeps it: an original under `blobs/ab/`, its metadata under `derived/ab/`.
fn attach(l: &Layout, v: &str, id: &str, bytes: &[u8]) -> PathBuf {
    let root = l.versions_root.join(v).join("data").join("attachments");
    let blob = root.join("blobs").join(&id[..2]).join(format!("{id}.png"));
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, bytes).unwrap();
    let meta = root.join("derived").join(&id[..2]).join(format!("{id}.json"));
    std::fs::create_dir_all(meta.parent().unwrap()).unwrap();
    std::fs::write(&meta, format!("{{\"from\":\"{v}\"}}")).unwrap();
    blob
}

const ID_A: &str = "aa11111111111111111111111111111111111111111111111111111111111111";
const ID_B: &str = "bb22222222222222222222222222222222222222222222222222222222222222";
const ID_C: &str = "cc33333333333333333333333333333333333333333333333333333333333333";

#[test]
fn an_upgrade_keeps_the_files_of_the_history_the_older_versions_stored() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.59", "0.60.62", "0.60.63"] {
        version(&l, v);
    }
    attach(&l, "0.60.59", ID_A, b"attached before the upgrade");
    attach(&l, "0.60.62", ID_B, b"attached under 0.60.62");
    attach(&l, "0.60.63", ID_C, b"attached now");
    let adopted = adopt_attachments(&l);
    assert_eq!((adopted.folders, adopted.failed.len()), (2, 0), "{adopted:?}");
    let now = l.versions_root.join("0.60.63").join("data").join("attachments");
    // The running version's own store opens every one, the history's files among them.
    let store = crate::backend::attachments::store::Store::new(now);
    for (id, want) in [(ID_A, &b"attached before the upgrade"[..]), (ID_B, b"attached under 0.60.62"), (ID_C, b"attached now")] {
        assert!(store.has_blob(id), "{id} is not in the running version's store");
        assert_eq!(store.blob_len(id), Some(want.len() as u64), "{id} is the file that was attached");
    }
    // Nothing was taken from where it was.
    assert!(l.versions_root.join("0.60.59").join("data").join("attachments").join("blobs").join("aa").join(format!("{ID_A}.png")).exists());
}

#[test]
fn adoption_is_idempotent_keeps_the_running_versions_own_file_and_skips_newer_versions_and_partial_copies() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.59", "0.60.60", "0.60.63", "0.60.70"] {
        version(&l, v);
    }
    attach(&l, "0.60.59", ID_A, b"old copy");
    attach(&l, "0.60.60", ID_A, b"newer old copy");
    attach(&l, "0.60.63", ID_B, b"mine");
    attach(&l, "0.60.59", ID_B, b"an older copy of the same id");
    attach(&l, "0.60.70", ID_C, b"another build's");
    let first = adopt_attachments(&l);
    assert_eq!(first.folders, 2);
    let now = l.versions_root.join("0.60.63").join("data").join("attachments");
    let read = |p: PathBuf| std::fs::read_to_string(p).unwrap();
    assert_eq!(read(now.join("blobs").join("bb").join(format!("{ID_B}.png"))), "mine", "the running version's file is the newer one");
    assert_eq!(read(now.join("blobs").join("aa").join(format!("{ID_A}.png"))), "newer old copy", "the newest older version wins between older ones");
    assert!(!now.join("blobs").join("cc").exists(), "a newer version is another build's");
    let again = adopt_attachments(&l);
    assert_eq!((again.folders, again.bytes, again.failed.len()), (0, 0, 0), "a second pass finds every version adopted");
}

#[test]
fn what_the_running_store_deletes_after_the_adoption_does_not_come_back_and_only_originals_and_derived_files_are_adopted() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.59", "0.60.63"] {
        version(&l, v);
    }
    let old = attach(&l, "0.60.59", ID_A, b"a file the history names");
    let root = l.versions_root.join("0.60.59").join("data").join("attachments");
    for (folder, name) in [("named", "x/photo.png"), ("sessions", "s.json"), ("incoming", "y.part")] {
        let file = root.join(folder).join(name);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, b"state of the old store").unwrap();
    }
    adopt_attachments(&l);
    let now = l.versions_root.join("0.60.63").join("data").join("attachments");
    for folder in ["named", "sessions", "incoming"] {
        assert!(!now.join(folder).exists(), "{folder} is the running store's own");
    }
    // The running store's retention sweep removes the file; the next start must not copy it back.
    let blob = now.join("blobs").join("aa").join(format!("{ID_A}.png"));
    assert!(blob.exists());
    std::fs::remove_file(&blob).unwrap();
    let next = adopt_attachments(&l);
    assert_eq!(next.folders, 0);
    assert!(!blob.exists(), "a deleted file stays deleted");
    assert!(old.exists(), "and the older folder is as it was");
}

/// A version's store with one original that nothing has been derived from, marked as not opened.
fn attach_unread(l: &Layout, v: &str, id: &str) {
    let root = l.versions_root.join(v).join("data").join("attachments");
    let blob = root.join("blobs").join(&id[..2]).join(format!("{id}.bin"));
    std::fs::create_dir_all(blob.parent().unwrap()).unwrap();
    std::fs::write(&blob, b"not opened").unwrap();
    std::fs::create_dir_all(root.join("unread")).unwrap();
    std::fs::write(root.join("unread").join(id), b"").unwrap();
}

#[test]
fn a_file_not_opened_before_the_upgrade_is_still_not_opened_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.59", "0.60.63"] {
        version(&l, v);
    }
    attach_unread(&l, "0.60.59", ID_A);
    attach(&l, "0.60.59", ID_B, b"opened");
    adopt_attachments(&l);
    let store = crate::backend::attachments::store::Store::new(l.versions_root.join("0.60.63").join("data").join("attachments"));
    assert!(store.has_blob(ID_A));
    assert!(store.is_unread(ID_A), "the mark came with the file");
    assert!(!store.is_unread(ID_B), "an opened file gets no mark");
}

#[test]
fn the_marks_are_carried_before_the_originals() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.59", "0.60.63"] {
        version(&l, v);
    }
    attach_unread(&l, "0.60.59", ID_A);
    // A file where the originals' folder belongs: the copy of the originals fails.
    let now = l.versions_root.join("0.60.63").join("data").join("attachments");
    std::fs::create_dir_all(&now).unwrap();
    std::fs::write(now.join("blobs"), b"in the way").unwrap();
    let adopted = adopt_attachments(&l);
    assert_eq!(adopted.failed.len(), 1, "{adopted:?}");
    assert!(now.join("unread").join(ID_A).is_file(), "the mark is there before any original");
}

#[test]
fn a_blob_the_running_store_holds_under_another_extension_is_not_stored_twice() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.59", "0.60.63"] {
        version(&l, v);
    }
    attach(&l, "0.60.59", ID_A, b"as an image");
    let mine = l.versions_root.join("0.60.63").join("data").join("attachments").join("blobs").join("aa");
    std::fs::create_dir_all(&mine).unwrap();
    std::fs::write(mine.join(format!("{ID_A}.bin")), b"as a file").unwrap();
    adopt_attachments(&l);
    let names: Vec<String> = std::fs::read_dir(&mine).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert_eq!(names, [format!("{ID_A}.bin")], "one original for the id");
}

#[test]
fn an_old_folders_removal_still_carries_everything_it_holds_including_what_adoption_leaves() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.59", "0.60.63"] {
        version(&l, v);
    }
    let part = l.versions_root.join("0.60.59").join("data").join("attachments").join("named").join("n").join("f.png");
    std::fs::create_dir_all(part.parent().unwrap()).unwrap();
    std::fs::write(&part, b"named copy").unwrap();
    let carried = carry_attachments(&l.versions_root.join("0.60.59"), &l.versions_root.join("0.60.63").join("data"), &Carry::ALL).unwrap();
    assert_eq!(carried, 10);
    assert!(l.versions_root.join("0.60.63").join("data").join("attachments").join("named").join("n").join("f.png").exists());
}

#[cfg(unix)]
#[test]
fn a_symlink_in_one_folder_stops_that_folder_and_not_the_others() {
    let dir = tempfile::tempdir().unwrap();
    let l = layout(dir.path(), "0.60.63");
    for v in ["0.60.58", "0.60.59", "0.60.63"] {
        version(&l, v);
    }
    attach(&l, "0.60.58", ID_A, b"kept");
    let bad = l.versions_root.join("0.60.59").join("data").join("attachments");
    std::fs::create_dir_all(&bad).unwrap();
    std::os::unix::fs::symlink("/etc/hosts", bad.join("link.png")).unwrap();
    let adopted = adopt_attachments(&l);
    assert_eq!((adopted.folders, adopted.failed.len()), (1, 1), "{adopted:?}");
    assert!(l.versions_root.join("0.60.63").join("data").join("attachments").join("blobs").join("aa").join(format!("{ID_A}.png")).exists());
}

#[test]
fn a_copy_left_by_a_failed_update_does_not_take_the_way_backs_place() {
    let root = tempfile::tempdir().unwrap();
    let l = layout(root.path(), "0.60.92");
    for v in ["0.60.89", "0.60.90", "0.60.92"] {
        version(&l, v);
    }
    let db = version(&l, "0.60.91").join("data").join("db");
    std::fs::create_dir_all(&db).unwrap();
    std::fs::write(db.join(crate::migrations::carry_forward::UNFINISHED_FILE), "0.60.90").unwrap();

    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.60.91"), Some(Keep::Rollback), "nothing is removed for it");
    assert_eq!(kept_as(&p, "0.60.90"), Some(Keep::Rollback), "the version used before it stays the way back");
    assert_eq!(removable(&p), ["0.60.89"]);
}

/// What the settings file tells a person the default is has to be what an upgrade does.
#[test]
fn the_schema_states_the_default_the_clean_up_really_has() {
    let schema: serde_json::Value = serde_json::from_str(include_str!("../../../../schema/settings.json")).unwrap();
    let stated = schema.pointer("/$defs/SettingsType/properties").and_then(|p| p[KEY_CLEAN].get("default"));
    assert_eq!(stated.and_then(serde_json::Value::as_bool), Some(Policy::default().clean), "{stated:?}");
}

/// Four versions in one chain: without anything else the two oldest are removable.
fn a_chain_of_four(root: &Path) -> Layout {
    let l = layout(root, "0.59.91");
    with_data(&l, "0.59.88", None);
    for (v, from) in [("0.59.89", "0.59.88"), ("0.59.90", "0.59.89"), ("0.59.91", "0.59.90")] {
        with_data(&l, v, Some(from));
    }
    l
}

#[test]
fn a_folder_with_work_from_an_undone_update_is_never_removed() {
    for name in ["db.undone", "db.undone.2"] {
        let root = tempfile::tempdir().unwrap();
        let l = a_chain_of_four(root.path());
        let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
        assert_eq!(removable(&p), ["0.59.88", "0.59.89"], "without it, as before");

        std::fs::create_dir_all(l.versions_root.join("0.59.88").join("data").join(name)).unwrap();
        let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
        assert_eq!(kept_as(&p, "0.59.88"), Some(Keep::HoldsUndoneWork), "{name}");
        assert_eq!(removable(&p), ["0.59.89"], "{name}");

        // A removal that had started on it is not finished either.
        let started = l.versions_root.join("0.59.88.removing-4242");
        std::fs::rename(l.versions_root.join("0.59.88"), &started).unwrap();
        let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
        assert_eq!(kept_as(&p, "0.59.88.removing-4242"), Some(Keep::HoldsUndoneWork), "{name}");
    }
}

#[test]
fn a_folder_whose_data_cannot_be_read_is_kept() {
    let root = tempfile::tempdir().unwrap();
    let l = a_chain_of_four(root.path());
    let data = l.versions_root.join("0.59.88").join("data");
    std::fs::remove_dir_all(&data).unwrap();
    std::fs::write(&data, b"not a folder").unwrap();
    let p = plan(&l, &eager(), SystemTime::now(), &nothing_running());
    assert_eq!(kept_as(&p, "0.59.88"), Some(Keep::HoldsUndoneWork));
}
