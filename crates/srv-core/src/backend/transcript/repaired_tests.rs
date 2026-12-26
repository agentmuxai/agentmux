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
    settle(dir.path(), &last).expect("told");

    let left = open(dir.path());
    assert_eq!(left.iter().map(|i| i.kind.as_str()).collect::<Vec<_>>(), vec![REPAIRED_KIND, "renderer_crashed"], "another kind of notice is left alone");
    let did = left[0].did.join(" ");
    assert!(did.contains("rebuilt") && did.contains("filestore.db.damaged-7") && !did.contains("quit every"), "no restart is asked for: {did}");
    assert!(did.contains("put back any it found"), "nothing says that a copy was found: {did}");
    assert_eq!(left[0].lost, vec!["At least 1 piece of saved data on the damaged pages, from the saved history of agent 4d2a2b8c.".to_string()]);

    assert!(settle(dir.path(), &last).is_none(), "the next start tells nothing new");
    assert_eq!(open(dir.path()).len(), 2);
}

#[test]
fn damage_found_after_the_repair_keeps_its_notice() {
    let dir = tempfile::tempdir().unwrap();
    let i = write_incident(dir.path(), CHECK_ZONE, incident_for(CHECK_ZONE, "quick_check")).unwrap();
    assert!(settle(dir.path(), &rebuilt(i.at_ms - 1)).is_none());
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
