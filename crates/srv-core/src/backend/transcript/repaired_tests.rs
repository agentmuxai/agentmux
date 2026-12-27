// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use damage::{incident_for, write_incident, CHECK_ZONE};

const ELM: &str = "agent:4d2a2b8c-1111:current";

fn rebuilt(at_ms: u64) -> Last {
    Last { at_ms, before_bytes: 9, after_bytes: 8, rows_copied: 48, original_verified: true, ..Default::default() }
}

fn open(dir: &Path) -> Vec<Incident> {
    incidents::read(&dir.join(incidents::FILE_NAME), 50).into_iter().filter(|i| i.acknowledged_at_ms.is_none()).collect()
}

#[test]
fn a_repair_that_worked_closes_the_notices_of_the_damage_and_says_what_came_of_it_once() {
    let dir = tempfile::tempdir().unwrap();
    write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).unwrap();
    let agents = write_incident(dir.path(), ELM, incident_for(ELM, "append")).unwrap();
    incidents::append(&dir.path().join(incidents::FILE_NAME), &Incident::new("renderer_crashed", "A window crashed", "host")).unwrap();

    let last = Last { rows_lost: 1, damaged_zones: vec![ELM.into()], kept_as: "/h/shared/agents/transcripts/filestore.db.damaged-7".into(), ..rebuilt(agents.at_ms + 1) };
    assert_eq!(settle(dir.path(), std::slice::from_ref(&last)).len(), 1);

    let left = open(dir.path());
    assert_eq!(left.iter().map(|i| i.kind.as_str()).collect::<Vec<_>>(), vec![REPAIRED_KIND, "renderer_crashed"], "another kind of notice is left alone");
    let did = left[0].did.join(" ");
    assert!(did.contains("rebuilt") && did.contains("filestore.db.damaged-7") && !did.contains("quit every"), "no restart is asked for: {did}");
    assert!(did.contains("put back any it found"), "nothing says that a copy was found: {did}");
    assert_eq!(left[0].lost, vec!["At least 1 piece of saved data on the damaged pages, from the saved history of agent 4d2a2b8c.".to_string()]);

    assert!(settle(dir.path(), &[last]).is_empty(), "the next start tells nothing new");
    assert_eq!(open(dir.path()).len(), 2);
}

#[test]
fn damage_found_after_the_repair_keeps_its_notice() {
    let dir = tempfile::tempdir().unwrap();
    let i = write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).unwrap();
    assert!(settle(dir.path(), &[rebuilt(i.at_ms - 1)]).is_empty());
    assert_eq!(open(dir.path()), vec![i]);
}

#[test]
fn only_a_repair_that_worked_and_is_finished_settles_a_notice() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let record = |last: &Last| std::fs::write(repair::Paths::for_db(&db).last, serde_json::to_vec(last).unwrap()).unwrap();
    let settling = |ran: Option<&Outcome>| settling(&db, ran, 5).iter().map(|l| l.at_ms).collect::<Vec<_>>();
    assert!(settling(None).is_empty(), "never repaired");
    assert_eq!(settling(Some(&Outcome::NotNeeded)), vec![5], "the store passed its check as it is");
    record(&Last { error: Some("no space".into()), ..rebuilt(3) });
    assert!(settling(None).is_empty(), "it was given up");
    record(&Last { restore_pending: true, ..rebuilt(3) });
    assert!(settling(None).is_empty(), "conversations are still to be put back");
    assert!(settling(Some(&Outcome::NotNeeded)).is_empty(), "the store is sound, but did not open to put them back");
    // Another version ran the repair: this start has nothing to do, and still knows of it.
    record(&rebuilt(3));
    assert_eq!(settling(None), vec![3]);
    // Cut off after the rebuilt store was moved in: the next start finds it sound, and the record says it was rebuilt.
    assert_eq!(settling(Some(&Outcome::NotNeeded)), vec![3, 5]);
    repair::request(&db, "quick_check", None, 4).unwrap();
    assert!(settling(Some(&Outcome::Failed("no swap".into()))).is_empty(), "the record is written before the swap, which may fail");
}

#[test]
fn the_notice_claims_no_loss_and_no_rebuild_that_was_not_there() {
    let whole = notice(&rebuilt(1));
    assert!(whole.lost.is_empty() && !whole.did.join(" ").contains("kept as"), "{whole:?}");
    let cut_off = notice(&Last { after_bytes: 0, ..rebuilt(1) });
    assert_eq!(cut_off.what, "The shared history database was repaired", "the record of a repair that was cut off after its swap");
    let unsure = notice(&Last { original_verified: false, ..rebuilt(1) });
    assert!(unsure.lost.len() == 1 && unsure.lost[0].starts_with("Perhaps nothing."), "{unsure:?}");
    let sound = notice(&Last { at_ms: 1, ..Default::default() });
    assert_eq!(sound.what, "The shared history database is sound again");
    assert!(sound.lost.is_empty() && sound.did.join(" ").contains("not rebuilt"), "{sound:?}");
}

#[test]
fn a_long_list_of_agents_is_cut_short() {
    let zones = |ids: &[&str]| ids.iter().flat_map(|id| [format!("agent:{id}:current"), format!("agent:{id}:archive:1")]).collect::<Vec<_>>();
    let two = lost(&Last { rows_lost: 2, damaged_zones: zones(&["aa", "bb"]), ..rebuilt(1) });
    assert_eq!(two, "At least 2 pieces of saved data on the damaged pages, from the saved history of agent aa and the saved history of agent bb.");
    let five = lost(&Last { rows_lost: 9, damaged_zones: zones(&["aa", "bb", "cc", "dd", "ee"]), ..rebuilt(1) });
    assert!(five.ends_with("the saved history of agent cc and 2 more."), "{five}");
    let whose = |zone: &str| lost(&Last { rows_lost: 2, damaged_zones: vec![zone.into()], ..rebuilt(1) });
    assert!(whose("agent-uid:aa:bundle").ends_with("from other saved data."), "a bundle's id is no history");
    assert!(whose("agent-uid:aa:provider").ends_with("from the saved history of agent aa."));
    assert_eq!(lost(&Last { rows_lost: 1, ..rebuilt(1) }), "At least 1 piece of saved data on the damaged pages.");
}

#[test]
fn a_put_back_that_failed_is_said_once_beside_the_damage_and_closed_when_it_is_done() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let record = |restore_pending: bool| {
        let last = Last { at_ms: 3, restore_pending, damaged_zones: vec![ELM.into()], ..Default::default() };
        std::fs::write(repair::Paths::for_db(&db).last, serde_json::to_vec(&last).unwrap()).unwrap();
    };
    let kinds = || open(dir.path()).into_iter().map(|i| i.kind).collect::<Vec<_>>();
    record(true);
    say_if_owed(dir.path(), &db, true, 5);
    assert!(kinds().is_empty(), "this version knows of no damage");
    write_incident(dir.path(), ELM, incident_for(ELM, "read")).unwrap();
    say_if_owed(dir.path(), &db, false, 6);
    assert_eq!(kinds(), vec![INCIDENT_KIND], "this start did not try");
    say_if_owed(dir.path(), &db, true, 7);
    say_if_owed(dir.path(), &db, true, 8);
    assert_eq!(kinds(), vec![WAITING_KIND, INCIDENT_KIND]);
    assert!(open(dir.path())[0].did[0].contains("tries again the next time it starts"));
    record(false);
    say_if_owed(dir.path(), &db, true, 9);
    assert_eq!(kinds(), vec![INCIDENT_KIND], "the damage notice is left to the repair's record");
}

#[test]
fn a_later_start_that_rebuilds_nothing_still_tells_what_the_rebuild_lost() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    rusqlite::Connection::open(&db).unwrap().execute_batch("CREATE TABLE t (v TEXT)").unwrap();
    let damaged = write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).unwrap();
    // A rebuild that lost rows, which this version has not told of yet.
    let rebuild = Last { rows_lost: 5, kept_as: "filestore.db.damaged-7".into(), ..rebuilt(damaged.at_ms + 1) };
    std::fs::write(repair::Paths::for_db(&db).last, serde_json::to_vec(&rebuild).unwrap()).unwrap();
    // Later a conversation does not decode: the store passes its check and that one is put back.
    repair::request(&db, "read", Some(ELM), damaged.at_ms + 2).unwrap();
    let ran = repair::run_at_start(&db, || None, |_, _| {}, damaged.at_ms + 3);
    settle(dir.path(), &settling(&db, Some(&ran), damaged.at_ms + 3));
    let left = open(dir.path());
    assert_eq!(left.len(), 1, "{left:?}");
    assert!(left[0].did.join(" ").contains("filestore.db.damaged-7"), "the kept copy is named: {left:?}");
    assert_eq!(left[0].lost, vec!["At least 5 pieces of saved data on the damaged pages.".to_string()]);
}

#[test]
fn a_repair_that_was_given_up_is_said_by_every_notice_that_asked_for_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let agents = write_incident(dir.path(), ELM, incident_for(ELM, "append")).unwrap();
    let checks = write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).unwrap();
    let given_up = |at_ms: u64| {
        let last = Last { at_ms, error: Some("no space".into()), ..Default::default() };
        std::fs::write(repair::Paths::for_db(&db).last, serde_json::to_vec(&last).unwrap()).unwrap();
    };
    let restarts = || open(dir.path()).iter().filter(|i| i.did.join(" ").contains("quit every AgentMux window")).count();

    given_up(agents.at_ms - 1);
    say_if_given_up(dir.path(), &db);
    assert_eq!(restarts(), 2, "written since the repair was given up: it has a request of its own");
    given_up(checks.at_ms + 1);
    repair::request(&db, "read", Some(ELM), checks.at_ms + 2).unwrap();
    say_if_given_up(dir.path(), &db);
    assert_eq!(restarts(), 2, "a repair is asked for again");
    repair::cancel(&db).unwrap();
    say_if_given_up(dir.path(), &db);
    say_if_given_up(dir.path(), &db);
    let left = open(dir.path());
    assert_eq!((left.len(), restarts()), (2, 0), "{left:?}");
    assert!(left.iter().all(|i| i.kind == INCIDENT_KIND && i.did.join(" ").contains("The last repair of this database failed")), "{left:?}");
    let whats: BTreeSet<&str> = left.iter().map(|i| i.what.as_str()).collect();
    assert_eq!(whats, BTreeSet::from([agents.what.as_str(), checks.what.as_str()]));
}

#[test]
fn what_a_given_up_repair_owes_keeps_a_notice_open_that_says_when_it_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let record = |restore_pending: bool, error: Option<&str>| {
        let last = Last { at_ms: 3, restore_pending, error: error.map(String::from), damaged_zones: vec![ELM.into()], ..Default::default() };
        std::fs::write(repair::Paths::for_db(&db).last, serde_json::to_vec(&last).unwrap()).unwrap();
    };
    let said = || open(dir.path()).into_iter().filter(|i| i.kind == WAITING_KIND).map(|i| i.did.join(" ")).collect::<Vec<_>>();
    write_incident(dir.path(), ELM, incident_for(ELM, "read")).unwrap();
    record(true, None);
    say_if_owed(dir.path(), &db, true, 5);
    record(true, Some("no space"));
    say_if_owed(dir.path(), &db, true, 6);
    say_if_owed(dir.path(), &db, false, 7);
    let now = said();
    assert!(now.len() == 1 && now[0].contains("after a repair that works") && !now[0].contains("next time it starts"), "{now:?}");
    assert!(settling(&db, None, 8).is_empty(), "nothing is closed while something is owed");
    record(false, Some("no space"));
    say_if_owed(dir.path(), &db, true, 9);
    assert!(said().is_empty());
}

#[test]
fn every_rebuild_since_the_damage_was_noticed_is_told_and_a_check_only_for_what_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let damaged = write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).unwrap();
    let after = |ms: u64, rows_lost: u64, name: &str| Last { rows_lost, kept_as: name.into(), ..rebuilt(damaged.at_ms + ms) };
    let sound = Last { at_ms: damaged.at_ms + 3, ..Default::default() };
    let told = settle(dir.path(), &[after(1, 5, "filestore.db.damaged-7"), after(2, 3, "filestore.db.damaged-9"), sound]);
    let said = told.iter().map(|i| format!("{} {}", i.did.join(" "), i.lost.join(" "))).collect::<Vec<_>>();
    assert_eq!(said.len(), 2, "each rebuild, and no word of a check that had nothing left to close: {said:?}");
    assert!(said[0].contains("damaged-7") && said[0].contains("At least 5"), "{said:?}");
    assert!(said[1].contains("damaged-9") && said[1].contains("At least 3"), "{said:?}");
    assert!(open(dir.path()).iter().all(|i| i.kind == REPAIRED_KIND), "the damage notice is closed");

    // Damage found after the last rebuild is left to the check that found the store sound.
    let dir = tempfile::tempdir().unwrap();
    for (zone, at_ms) in [(CHECK_ZONE, 10), (ELM, 30)] {
        let notice = Incident { at_ms, ..incident_for(zone, "read") };
        incidents::append(&dir.path().join(incidents::FILE_NAME), &notice).unwrap();
    }
    let told = settle(dir.path(), &[rebuilt(20), Last { at_ms: 40, ..Default::default() }]);
    let whats = told.iter().map(|i| i.what.as_str()).collect::<Vec<_>>();
    assert_eq!(whats, ["The shared history database was repaired", "The shared history database is sound again"]);
}

#[test]
fn a_loss_is_not_laid_on_an_agent_that_is_only_owed_a_put_back() {
    let (lost_in, owed) = ("agent:aa:current".to_string(), "agent:bb:current".to_string());
    let last = Last { rows_lost: 2, damaged_zones: vec![lost_in, owed.clone()], put_back_only: vec![owed], ..rebuilt(1) };
    assert_eq!(lost(&last), "At least 2 pieces of saved data on the damaged pages, from the saved history of agent aa.");
    assert!(notice(&last).did.join(" ").contains("put back any it found"), "both were looked for");
    let older: Last = serde_json::from_str(r#"{"at_ms":1,"damaged_zones":["agent:aa:current"]}"#).unwrap();
    assert!(older.put_back_only.is_empty(), "a record without the field still reads");
}

#[test]
fn a_tried_again_line_is_corrected_by_a_start_that_tried_nothing_once_the_repair_was_given_up() {
    let dir = tempfile::tempdir().unwrap();
    let db = dir.path().join("filestore.db");
    let record = |error: Option<&str>| {
        let last = Last { at_ms: 3, restore_pending: true, error: error.map(String::from), damaged_zones: vec![ELM.into()], ..Default::default() };
        std::fs::write(repair::Paths::for_db(&db).last, serde_json::to_vec(&last).unwrap()).unwrap();
    };
    let said = || open(dir.path()).into_iter().filter(|i| i.kind == WAITING_KIND).map(|i| i.did.join(" ")).collect::<Vec<_>>();
    write_incident(dir.path(), ELM, incident_for(ELM, "read")).unwrap();
    record(None);
    say_if_owed(dir.path(), &db, true, 5);
    // Another version tries the repair and gives it up; this one has nothing to try.
    record(Some("no space"));
    say_if_owed(dir.path(), &db, false, 6);
    let now = said();
    assert!(now.len() == 1 && now[0].contains("after a repair that works"), "{now:?}");
}
