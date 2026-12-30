// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use std::cell::Cell;

const NONE: Duration = Duration::ZERO;

fn writer(pid: u32, started_s: u64, version: &str) -> Writer {
    Writer { pid, started_s, start_mark: None, version: version.to_string(), channel: String::new(), headless: false }
}

/// Put `w` in place `seq` as a running srv that registered then would be.
fn register_at(dir: &Path, seq: u64, w: &Writer) {
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(dir.join(format!("{seq}.json")), serde_json::to_vec(w).unwrap()).unwrap();
}

fn names(dir: &Path) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    names.sort();
    names
}

#[test]
fn an_earlier_srv_of_another_version_keeps_the_folder_and_this_one_runs_without_it() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = writer(10, 100, "0.60.10");
    register_at(tmp.path(), 1, &owner);
    let me = writer(20, 200, "0.60.12");
    assert_eq!(claim_in(tmp.path(), &me, &|_| true, NONE, NONE), Claim::Deferred(owner));
    assert_eq!(names(tmp.path()), ["1.json"], "a srv that gave the folder up leaves no file of its own");
}

#[test]
fn a_srv_that_gave_up_its_place_no_longer_holds_the_folder_for_a_later_one_of_another_version() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &writer(10, 100, "0.60.10"));
    register_at(tmp.path(), 2, &writer(30, 300, "0.60.10"));
    let me = writer(20, 200, "0.60.12");
    assert_eq!(release_in(tmp.path(), 10), 1, "only its own place goes");
    assert_eq!(names(tmp.path()), ["2.json"]);
    assert_eq!(release_in(tmp.path(), 10), 0);
    assert_eq!(release_in(&tmp.path().join("missing"), 10), 0);
    // The other srv of the old version still holds the folder; with the leaver gone from the list, a later one waits only for it.
    assert_eq!(claim_in(tmp.path(), &me, &|w| w.pid == 30, NONE, NONE), Claim::Deferred(writer(30, 300, "0.60.10")));
    assert_eq!(release_in(tmp.path(), 30), 1);
    assert_eq!(claim_in(tmp.path(), &me, &|_| true, NONE, NONE), Claim::Owner);
}

#[test]
fn srvs_of_one_version_share_the_folder_as_they_always_have() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &writer(10, 100, "0.60.12"));
    let me = writer(20, 200, "0.60.12");
    assert_eq!(claim_in(tmp.path(), &me, &|_| true, NONE, NONE), Claim::Owner);
    assert_eq!(names(tmp.path()), ["1.json", "2.json"]);
}

#[test]
fn a_srv_that_registers_later_never_makes_an_earlier_one_give_up() {
    let tmp = tempfile::tempdir().unwrap();
    let first = writer(10, 100, "0.60.10");
    assert_eq!(claim_in(tmp.path(), &first, &|_| true, NONE, NONE), Claim::Owner);
    let later = writer(20, 200, "0.60.12");
    assert_eq!(claim_in(tmp.path(), &later, &|_| true, NONE, NONE), Claim::Deferred(first.clone()));
    assert_eq!(claim_in(tmp.path(), &first, &|_| true, NONE, NONE), Claim::Owner, "and the first one still owns it when it looks again");
}

/// The order is that of registration, not of process age: the srv that started later but registered
/// first is the owner, and the one that started earlier but registered second gives way.
#[test]
fn the_first_to_register_owns_the_folder_whichever_process_is_older() {
    let tmp = tempfile::tempdir().unwrap();
    let (older, newer) = (writer(10, 100, "0.60.10"), writer(20, 200, "0.60.12"));
    assert_eq!(claim_in(tmp.path(), &newer, &|_| true, NONE, NONE), Claim::Owner);
    assert_eq!(claim_in(tmp.path(), &older, &|_| true, NONE, NONE), Claim::Deferred(newer));
}

#[test]
fn two_srvs_taking_the_same_place_get_different_ones() {
    let tmp = tempfile::tempdir().unwrap();
    let (a, b) = (writer(10, 100, "0.60.10"), writer(20, 100, "0.60.12"));
    assert_eq!(register(tmp.path(), &a).unwrap(), 1);
    assert_eq!(register(tmp.path(), &b).unwrap(), 2);
    assert_eq!(names(tmp.path()), ["1.json", "2.json"], "the file written aside is gone");
}

/// A srv that chose place 1 and stalled while another srv took place 2 does not rank ahead of it.
#[test]
fn a_srv_that_stalled_before_linking_takes_a_place_after_the_ones_taken_meanwhile() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 2, &writer(30, 300, "0.60.12"));
    let aside = tmp.path().join("10.tmp");
    std::fs::write(&aside, serde_json::to_vec(&writer(10, 100, "0.60.10")).unwrap()).unwrap();
    assert_eq!(settle(tmp.path(), &aside, 1).unwrap(), 3);
    assert_eq!(names(tmp.path()), ["10.tmp", "2.json", "3.json"], "the place it gave back is free again");
}

#[test]
fn a_file_left_by_a_srv_that_is_gone_is_not_a_writer() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &writer(10, 100, "0.60.10"));
    let me = writer(20, 200, "0.60.12");
    assert_eq!(claim_in(tmp.path(), &me, &|_| false, NONE, NONE), Claim::Owner);
    assert_eq!(names(tmp.path()), ["2.json"], "the stale file is removed");
}

#[test]
fn a_srv_that_is_leaving_is_waited_for() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &writer(10, 100, "0.60.10"));
    let me = writer(20, 200, "0.60.12");
    let looks = Cell::new(0);
    let alive = |_: &Writer| {
        looks.set(looks.get() + 1);
        looks.get() < 3
    };
    assert_eq!(claim_in(tmp.path(), &me, &alive, Duration::from_secs(5), Duration::from_millis(1)), Claim::Owner);
    assert_eq!(looks.get(), 3);
}

#[test]
fn a_registration_still_being_written_aside_is_not_read() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::write(tmp.path().join("10.tmp"), "{\"pid\":10,").unwrap();
    let me = writer(20, 200, "0.60.12");
    assert_eq!(claim_in(tmp.path(), &me, &|_| true, NONE, NONE), Claim::Owner);
    assert_eq!(names(tmp.path()), ["1.json", "10.tmp"]);
}

#[test]
fn the_person_is_told_who_has_the_folder_and_what_to_do() {
    let owner = Writer { channel: "stable".into(), ..writer(10, 100, "0.60.10") };
    let me = writer(20, 200, "0.60.12");
    let i = deferred_incident(&me, &owner, false);
    assert_eq!(i.kind, "shared_stores_in_use");
    assert!(i.what.contains("AgentMux 0.60.10 (stable)") && i.what.contains("AgentMux 0.60.12") && i.what.contains("Update AgentMux 0.60.10 (stable) to 0.60.12"), "{}", i.what);
    // A Headless that is behind and could not be asked: the command that updates it.
    let behind = Writer { headless: true, channel: "headless".into(), ..writer(10, 100, "0.60.10") };
    assert!(deferred_incident(&me, &behind, false).what.contains("agentmux update"), "{}", deferred_incident(&me, &behind, false).what);
    // A Headless that is ahead of this srv: this one is the one to update.
    let ahead = Writer { headless: true, ..writer(10, 100, "0.60.20") };
    assert!(deferred_incident(&me, &ahead, false).what.contains("Update AgentMux 0.60.12 to 0.60.20"), "{}", deferred_incident(&me, &ahead, false).what);
    // This srv asked the Headless to update and it has not finished.
    let i = deferred_incident(&me, &behind, true);
    assert!(i.what.contains("is being updated to 0.60.12") && i.what.contains("restart this one"), "{}", i.what);
    let i = too_new_incident("store.db", 9, 7, &me);
    assert_eq!(i.kind, "shared_store_newer");
    assert!(i.what.contains("older than your data") && i.what.contains("Update AgentMux"), "{}", i.what);
}

#[test]
fn a_srv_that_starts_something_that_makes_the_owner_leave_waits_longer_and_takes_the_folder_when_it_goes() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &headless_writer(10, "0.60.58"));
    let me = writer(20, 200, "0.60.59");
    let (told, polls) = (Cell::new(0), Cell::new(0));
    // The owner is gone after three looks, which is after the plain wait (none here) and inside the longer one.
    let alive = |_: &Writer| {
        polls.set(polls.get() + 1);
        polls.get() <= 3
    };
    let claim = claim_in_with(tmp.path(), &me, &alive, NONE, NONE, &mut |owner| {
        told.set(told.get() + 1);
        assert_eq!(owner.pid, 10);
        Some(Extension { wait: Duration::from_secs(5), failed: Box::new(|| false) })
    });
    assert_eq!(claim, Claim::Owner);
    assert_eq!(told.get(), 1, "it is told once, not at every look");
}

#[test]
fn an_update_that_ends_with_the_owner_still_there_drops_the_longer_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = headless_writer(10, "0.60.58");
    register_at(tmp.path(), 1, &owner);
    let me = writer(20, 200, "0.60.59");
    // It ends at the first look and the owner is still there: the srv gives the folder up at once, not after five seconds.
    let started = Instant::now();
    let claim = claim_in_with(tmp.path(), &me, &|_| true, NONE, NONE, &mut |_| Some(Extension { wait: Duration::from_secs(5), failed: Box::new(|| true) }));
    assert_eq!(claim, Claim::Deferred(owner));
    assert!(started.elapsed() < Duration::from_secs(2), "{:?}", started.elapsed());
}

#[test]
fn a_srv_that_starts_nothing_gives_the_folder_up_at_the_plain_wait() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = headless_writer(10, "0.60.58");
    register_at(tmp.path(), 1, &owner);
    let me = writer(20, 200, "0.60.59");
    let told = Cell::new(0);
    assert_eq!(
        claim_in_with(tmp.path(), &me, &|_| true, NONE, NONE, &mut |_| {
            told.set(told.get() + 1);
            None
        }),
        Claim::Deferred(owner)
    );
    assert_eq!(told.get(), 1);
}

#[test]
fn migrate_beside_another_version_stops_only_when_the_data_needs_preparing() {
    let owner = writer(10, 100, "0.60.10");
    assert_eq!(migrate_exit_code(&owner, None), 0);
    assert_eq!(migrate_exit_code(&owner, Some("pending migrations".into())), agentmux_common::srv_stderr::SHARED_FOLDER_HELD_EXIT);
}

#[test]
fn only_a_live_srv_of_another_version_is_beside_a_new_one() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &writer(10, 100, "0.60.54"));
    register_at(tmp.path(), 2, &writer(11, 100, "0.60.56"));
    register_at(tmp.path(), 3, &writer(12, 100, "0.60.50"));
    register_at(tmp.path(), 4, &writer(13, 100, "0.60.54"));
    let alive = |w: &Writer| w.pid != 12;
    // This process (pid 13) is not beside itself, a srv of the version asked about is not another one, and a dead one is gone.
    assert_eq!(others_in(tmp.path(), 13, "0.60.56", &alive), ["AgentMux 0.60.54"]);
    assert_eq!(others_in(tmp.path(), 13, "0.60.54", &alive), ["AgentMux 0.60.56"]);
    assert!(!tmp.path().join("3.json").exists(), "the file of a srv that is gone is removed, as the claim does");
    assert!(others_in(tmp.path(), 99, "0.60.56", &|_| false).is_empty());
}

#[test]
fn the_refusal_names_who_holds_the_folder_and_what_to_do() {
    assert_eq!(refusal_text(&[], "0.60.56"), None);
    let text = refusal_text(&["AgentMux 0.60.54".to_string(), "AgentMux 0.60.48 (beta)".to_string()], "0.60.56").unwrap();
    assert!(text.starts_with("AgentMux 0.60.54 and AgentMux 0.60.48 (beta) is using the shared folder"), "{text}");
    assert!(text.contains("update it to 0.60.56 too, or close it, then try again"), "{text}");
}

#[test]
fn the_hint_about_a_desktop_beside_matches_the_direction_and_the_versions() {
    // An upgrade to 0.60.66 from 0.60.65, a desktop that is behind it: updating the desktop first is the right thing to say.
    let behind = desktop_hint(&[writer(1, 100, "0.60.64")], "0.60.66", "0.60.65").unwrap();
    assert!(behind.contains("updated first"), "{behind}");
    // Only Headless servers beside: no desktop to talk about.
    assert_eq!(desktop_hint(&[Writer { headless: true, ..writer(2, 100, "0.60.64") }], "0.60.66", "0.60.65"), None);
    // Going back to 0.60.65 from 0.60.66: a newer desktop would bring the Headless forward again, so both must match.
    let back = desktop_hint(&[writer(1, 100, "0.60.66")], "0.60.65", "0.60.66").unwrap();
    assert!(back.contains("going back to 0.60.65 needs every AgentMux on 0.60.65"), "{back}");
    assert!(!back.contains("updated first"), "{back}");
    // An upgrade to 0.60.66 while the desktop is already on 0.60.70: nothing to update there, and it says which side is newer.
    let ahead = desktop_hint(&[writer(1, 100, "0.60.70")], "0.60.66", "0.60.65").unwrap();
    assert!(ahead.contains("0.60.70") && ahead.contains("newer than 0.60.66"), "{ahead}");
    assert!(!ahead.contains("updated first"), "{ahead}");
    // A version that cannot be read keeps the old words.
    assert!(desktop_hint(&[writer(1, 100, "dev")], "0.60.66", "0.60.65").unwrap().contains("updated first"));
}

fn headless_writer(pid: u32, version: &str) -> Writer {
    Writer { headless: true, ..writer(pid, 100, version) }
}

#[test]
fn a_sharing_srv_does_not_build_the_deferral_line() {
    assert!(!deferred());
    assert_eq!(deferred_line(), None);
}

#[test]
fn deferred_facts_name_the_owner_with_its_advice_and_line() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = Writer { headless: true, channel: "headless".into(), ..writer(10, 100, "0.60.10") };
    register_at(tmp.path(), 1, &owner);
    let me = writer(20, 200, "0.60.12");
    let facts = facts_in(tmp.path(), &me, false, &|_| true);
    assert!(!facts.shared);
    let d = facts.deferred.expect("a deferred owner");
    assert_eq!(
        (d.label.as_str(), d.pid, d.version.as_str(), d.channel.as_str(), d.headless),
        ("AgentMux 0.60.10 (headless)", 10, "0.60.10", "headless", true)
    );
    assert!(d.advice.contains("agentmux update"), "{}", d.advice);
    assert!(
        d.line().starts_with("running without your accounts: AgentMux 0.60.10 (headless) (pid 10) holds the shared folder."),
        "{}",
        d.line()
    );
    assert!(facts_in(tmp.path(), &me, true, &|_| true).deferred.is_none(), "a sharing srv has no deferred owner");
}

#[test]
fn boot_deferred_owner_is_preserved_when_the_owner_is_gone() {
    let tmp = tempfile::tempdir().unwrap();
    let owner = Writer { headless: true, channel: "headless".into(), ..writer(10, 100, "0.60.10") };
    let me = writer(20, 200, "0.60.12");
    let boot_owner = deferred_of(&me, &owner, false);
    let facts = facts_in(tmp.path(), &me, false, &|_| false);
    let facts = with_boot_deferred_owner(facts, Some(boot_owner));
    let deferred = facts.deferred.expect("boot owner remains visible after it exits");
    assert_eq!(deferred.label, "AgentMux 0.60.10 (headless)");
    assert!(deferred.advice.contains("agentmux update"), "{}", deferred.advice);
}

#[test]
fn a_live_holder_takes_precedence_over_the_boot_deferred_owner() {
    let tmp = tempfile::tempdir().unwrap();
    let boot_owner = writer(10, 100, "0.60.10");
    let live_owner = writer(30, 300, "0.60.30");
    register_at(tmp.path(), 1, &live_owner);
    let me = writer(20, 200, "0.60.12");
    let facts = facts_in(tmp.path(), &me, false, &|_| true);
    let facts = with_boot_deferred_owner(facts, Some(deferred_of(&me, &boot_owner, false)));
    let deferred = facts.deferred.expect("live holder remains visible");
    assert_eq!(deferred.version, "0.60.30");
    assert_eq!(deferred.pid, 30);
}

#[test]
fn facts_name_the_other_srvs_in_the_order_they_registered_and_say_when_a_desktop_and_a_headless_server_share() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 2, &writer(30, 100, "0.60.12"));
    register_at(tmp.path(), 1, &headless_writer(20, "0.60.11"));
    let facts = facts_in(tmp.path(), &writer(10, 100, "0.60.12"), true, &|_| true);
    let versions: Vec<_> = facts.others.iter().map(|u| (u.version.as_str(), u.headless)).collect();
    assert_eq!(versions, [("0.60.11", true), ("0.60.12", false)]);
    assert!(facts.shared && facts.desktop_and_headless);
    assert_eq!(facts.own.version, "0.60.12");
}

#[test]
fn facts_with_only_desktops_or_only_headless_servers_are_not_mixed() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &writer(20, 100, "0.60.12"));
    assert!(!facts_in(tmp.path(), &writer(10, 100, "0.60.12"), true, &|_| true).desktop_and_headless);
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &headless_writer(20, "0.60.12"));
    assert!(!facts_in(tmp.path(), &headless_writer(10, "0.60.12"), true, &|_| true).desktop_and_headless);
    // This srv gave the folder up: it does not count as one of the users.
    assert!(!facts_in(tmp.path(), &writer(10, 100, "0.60.13"), false, &|_| true).desktop_and_headless);
}

#[test]
fn facts_leave_out_a_srv_that_is_gone_and_a_file_from_before_the_headless_field_reads_as_a_desktop() {
    let tmp = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(tmp.path()).unwrap();
    std::fs::write(tmp.path().join("1.json"), br#"{"pid":20,"started_s":100,"version":"0.60.9","channel":"stable"}"#).unwrap();
    register_at(tmp.path(), 2, &writer(30, 100, "0.60.12"));
    let facts = facts_in(tmp.path(), &writer(10, 100, "0.60.12"), true, &|w| w.pid == 20);
    assert_eq!(facts.others.len(), 1);
    assert_eq!((facts.others[0].version.as_str(), facts.others[0].headless), ("0.60.9", false));
}

#[test]
fn reading_the_facts_leaves_the_files_of_srvs_that_are_gone_in_place() {
    let tmp = tempfile::tempdir().unwrap();
    register_at(tmp.path(), 1, &writer(20, 100, "0.60.9"));
    register_at(tmp.path(), 2, &writer(30, 100, "0.60.12"));
    let facts = facts_in(tmp.path(), &writer(10, 100, "0.60.12"), true, &|w| w.pid == 30);
    assert_eq!(facts.others.len(), 1);
    assert_eq!(names(tmp.path()), ["1.json", "2.json"]);
}

#[test]
fn a_clock_that_was_set_does_not_make_a_running_srv_look_gone() {
    let w = Writer { start_mark: Some("boot:12345".into()), ..writer(10, 100, "0.60.10") };
    assert!(same_start(&w, 3700, Some("boot:12345")), "the same boot and ticks are the same process, whatever the seconds say");
    assert!(!same_start(&w, 100, Some("boot:99999")), "a reused pid");
    assert!(!same_start(&w, 100, Some("later:12345")), "another boot");
    // A file from before the mark was recorded, and a system without one, still go by the seconds.
    assert!(same_start(&writer(10, 100, "0.60.10"), 101, Some("boot:12345")));
    assert!(!same_start(&writer(10, 100, "0.60.10"), 3700, None));
}

#[cfg(target_os = "linux")]
#[test]
fn a_process_has_the_same_start_mark_each_time_it_is_read() {
    let mine = start_mark(std::process::id()).expect("a mark for this process");
    assert_eq!(start_mark(std::process::id()).as_deref(), Some(mine.as_str()));
    let ticks = mine.rsplit_once(':').expect("boot id and ticks").1;
    assert!(ticks.parse::<u64>().is_ok(), "{mine}");
}

/// The server an upgrade replaces stays a zombie where nothing collects it (a container with no init). It must not keep
/// the new version from starting.
#[cfg(target_os = "linux")]
#[test]
fn a_srv_that_has_exited_but_was_never_collected_is_not_running() {
    let dir = tempfile::tempdir().unwrap();
    // A process is named after the file it was started by, so a link gives one the server's name.
    let link = dir.path().join("agentmux-srv-exited");
    std::os::unix::fs::symlink("/bin/true", &link).unwrap();
    let mut child = std::process::Command::new(&link).spawn().unwrap();
    let pid = child.id();
    let exited = || std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| s.rsplit_once(") ").is_some_and(|(_, rest)| rest.starts_with('Z')));
    for _ in 0..500 {
        if exited() {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(exited(), "the child did not exit");
    let sys = crate::backend::transcript::framer::scan_processes();
    let started_s = crate::backend::transcript::framer::start_time(&sys, pid).expect("a zombie is still in the process table");
    let w = Writer { start_mark: start_mark(pid), ..writer(pid, started_s, "0.60.10") };
    let held = running(&sys, &w);
    child.wait().unwrap();
    assert!(!held);
}
