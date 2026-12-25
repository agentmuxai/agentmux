// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::agent_off::{self, REFUSAL, TURNED_OFF, TURNED_ON};
use super::no_card::{decide, Verdict};
use super::uses::{Ended, UseRequest};
use super::{create, seal, NewEntry, Parts};
use crate::backend::storage::store::Store;

const NOW: i64 = 1_800_000_000_000;

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn entry(s: &Store, label: &str, tags: &[&str]) -> String {
    create(
        s,
        NewEntry {
            kind: "api-key".into(),
            label: label.into(),
            fields: Default::default(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parts: Parts([(super::kinds::kind("api-key").unwrap().parts[0].to_string(), "123456789".to_string())].into()),
        },
    )
    .unwrap()
}

fn command_use(agent: &str, id: &str) -> UseRequest {
    UseRequest { agent: agent.into(), entry_id: id.into(), command: "deploy".into(), agent_reason: "deploying the release".into(), ..Default::default() }
}

#[test]
fn an_agent_turned_off_is_refused_for_every_entry_and_another_agent_is_not() {
    let s = store();
    let (a, b) = (entry(&s, "Key A", &[]), entry(&s, "Key B", &["person-only"]));
    assert_eq!(decide(&s, &command_use("off-a", &a), NOW), Verdict::Go);
    agent_off::turn_off(&s, "off-a", "", NOW).unwrap();
    assert_eq!(decide(&s, &command_use("off-a", &a), NOW), Verdict::Off);
    // An entry kept behind a card is refused too, not asked: the switch is before every other rule.
    assert_eq!(decide(&s, &command_use("off-a", &b), NOW), Verdict::Off);
    assert_eq!(decide(&s, &command_use("off-other", &a), NOW), Verdict::Go);
    agent_off::turn_on(&s, "off-a", "").unwrap();
    assert_eq!(decide(&s, &command_use("off-a", &a), NOW), Verdict::Go);
}

#[test]
fn an_agent_turned_off_for_one_entry_is_refused_for_that_entry_only() {
    let s = store();
    let (a, b) = (entry(&s, "Key A", &[]), entry(&s, "Key B", &[]));
    agent_off::turn_off(&s, "off-b", &a, NOW).unwrap();
    assert_eq!(decide(&s, &command_use("off-b", &a), NOW), Verdict::Off);
    assert_eq!(decide(&s, &command_use("off-b", &b), NOW), Verdict::Go);
    // Turning it off for every entry, then back on for that one, leaves the other switch where it was.
    agent_off::turn_off(&s, "off-b", "", NOW).unwrap();
    agent_off::turn_on(&s, "off-b", &a).unwrap();
    assert_eq!(decide(&s, &command_use("off-b", &b), NOW), Verdict::Off);
}

#[test]
fn the_switch_names_the_agent_by_its_id_whether_or_not_the_row_writes_the_kind() {
    let s = store();
    let a = entry(&s, "Key A", &[]);
    agent_off::turn_off(&s, "agent:off-c", "", NOW).unwrap();
    assert_eq!(decide(&s, &command_use("off-c", &a), NOW), Verdict::Off);
    assert!(agent_off::turn_off(&s, "off-c", "no-such-entry", NOW).is_err(), "an entry that does not exist has no switch");
    assert!(agent_off::turn_off(&s, "  ", "", NOW).is_err());
}

#[test]
fn turning_an_agent_off_or_on_is_a_line_of_the_record_as_the_persons_action() {
    let s = store();
    let a = entry(&s, "Key A", &[]);
    agent_off::turn_off(&s, "off-d", &a, NOW).unwrap();
    // Doing it again writes nothing more.
    agent_off::turn_off(&s, "off-d", &a, NOW).unwrap();
    agent_off::turn_on(&s, "off-d", &a).unwrap();
    let lines: Vec<_> = s.vault_activity_all().unwrap().into_iter().filter(|r| r.action == TURNED_OFF || r.action == TURNED_ON).collect();
    assert_eq!(lines.iter().map(|l| (l.action.as_str(), l.actor.as_str())).collect::<Vec<_>>(), [(TURNED_OFF, "you"), (TURNED_ON, "you")]);
    assert!(lines.iter().all(|l| l.entry_id == a && l.target.contains("off-d")), "{lines:?}");
}

#[test]
fn the_list_has_the_agents_with_lines_and_the_agents_turned_off_with_none() {
    let s = store();
    let a = entry(&s, "Key A", &[]);
    super::record_line(&s, super::Line { entry_id: &a, label: "Key A", actor: "off-e", action: "asked to use it", target: "deploy", outcome: "done", reason: "deploying" });
    agent_off::turn_off(&s, "off-f", "", NOW).unwrap();
    agent_off::turn_off(&s, "off-e", &a, NOW).unwrap();
    let now = super::now_ms();
    let listed = agent_off::list(&s, now);
    let e = listed.iter().find(|u| u.agent == "off-e").expect("an agent with a line is listed");
    assert_eq!((e.lines, e.entries, e.off), (1, 1, false));
    assert_eq!(e.off_entries.iter().map(|o| o.label.as_str()).collect::<Vec<_>>(), ["Key A"]);
    let f = listed.iter().find(|u| u.agent == "off-f").expect("an agent turned off is listed with no lines");
    assert_eq!((f.lines, f.off), (0, true));
}

#[test]
fn a_refused_use_is_a_refusal_that_says_who_to_ask() {
    assert_eq!(Ended::Off.outcome(), "refused");
    assert!(!Ended::Off.allowed());
    let text = Ended::Off.refusal("nothing was typed");
    assert!(text.contains(REFUSAL) && text.contains("nothing was typed") && text.contains("ask the person"), "{text}");
    // Like the other refusals, it is noted at most a few times an hour per agent.
    assert!(Ended::Off.is_noted("off-g", NOW));
}

#[test]
fn a_use_by_no_agent_is_not_touched_and_a_drone_switched_off_is_refused() {
    let s = store();
    let a = entry(&s, "Key A", &[]);
    agent_off::turn_off(&s, "", "", NOW).unwrap_err();
    let mut anon = command_use("", &a);
    anon.agent = String::new();
    assert_ne!(decide(&s, &anon, NOW), Verdict::Off);
    // A drone is listed as an agent is, and its switch is honoured.
    // A drone always asks; switched off, it is refused instead.
    assert_eq!(decide(&s, &command_use("drone:off-h", &a), NOW), Verdict::Card);
    agent_off::turn_off(&s, "drone:off-h", "", NOW).unwrap();
    assert_eq!(decide(&s, &command_use("drone:off-h", &a), NOW), Verdict::Off);
}

const KEY: &str = "command:pulp:value";
const SITE: &str = "https://mail.example";

/// Entry `id`'s grant under `key`, given at `at`.
fn grant(s: &Store, id: &str, key: &str, at: i64) {
    let created = s.vault_get(id).unwrap().unwrap().created_at;
    s.vault_grant_add(id, key, at, created).unwrap();
}

fn set_tags(s: &Store, id: &str, tags: &[&str]) {
    let row = s.vault_get(id).unwrap().unwrap();
    let change = super::EntryChange {
        id: row.id.clone(),
        label: row.label.clone(),
        fields: super::signins::fields_of(&row),
        tags: tags.iter().map(|t| t.to_string()).collect(),
        parts: Parts::default(),
        clear: Vec::new(),
    };
    super::update(s, change).unwrap();
}

#[test]
fn turning_an_agent_off_ends_every_earlier_yes_for_good() {
    let s = store();
    let id = entry(&s, "Key A", &[]);
    let by_uid = super::agent_grants::key("u-1", super::agent_grants::COMMAND, "value");
    for key in [KEY, SITE, by_uid.as_str()] {
        grant(&s, &id, key, NOW);
    }
    assert!(agent_off::yes_stands(&s, "pulp", &id, KEY) && agent_off::yes_stands(&s, "pulp", &id, SITE));

    agent_off::turn_off(&s, "pulp", "", NOW + 1).unwrap();
    assert!(!agent_off::may_skip_card(&s, "pulp", &id));
    assert!(!agent_off::yes_stands(&s, "pulp", &id, KEY) && !agent_off::yes_stands(&s, "pulp", &id, SITE));
    assert!(!s.vault_grant_check(&id, KEY).unwrap(), "a grant under the agent's name is removed from the list");
    assert!(agent_off::yes_stands(&s, "kcont", &id, SITE), "a site's grant still stands for another agent");

    agent_off::turn_on(&s, "pulp", "").unwrap();
    assert!(agent_off::may_skip_card(&s, "pulp", &id));
    assert!(!agent_off::yes_stands(&s, "pulp", &id, SITE), "an earlier yes does not come back");
    grant(&s, &id, SITE, NOW + 2);
    assert!(agent_off::yes_stands(&s, "pulp", &id, SITE), "the person gave it again");

    agent_off::forget_yeses(&s, &["u-1".to_string()], "").unwrap();
    assert!(!s.vault_grant_check(&id, &by_uid).unwrap());
    assert!(s.vault_grant_check(&id, SITE).unwrap(), "a site's grant names no agent");
}

#[test]
fn turning_off_for_one_entry_leaves_the_others_grant() {
    let s = store();
    let (a, b) = (entry(&s, "Key A", &[]), entry(&s, "Key B", &[]));
    grant(&s, &a, KEY, NOW);
    grant(&s, &b, KEY, NOW);
    agent_off::turn_off(&s, "pulp", &a, NOW + 1).unwrap();
    assert!(!agent_off::yes_stands(&s, "pulp", &a, KEY));
    assert!(agent_off::yes_stands(&s, "pulp", &b, KEY));
}

#[test]
fn keeping_an_entry_behind_a_card_ends_its_grants_however_the_tag_changes() {
    for tag in ["person-only", "master", "Person-Only"] {
        let s = store();
        let id = entry(&s, "Key A", &[]);
        grant(&s, &id, KEY, NOW);
        set_tags(&s, &id, &[tag]);
        assert!(!agent_off::yes_stands(&s, "pulp", &id, KEY), "{tag}");
        grant(&s, &id, KEY, NOW + 1);
        assert!(!agent_off::yes_stands(&s, "pulp", &id, KEY), "{tag}: nothing stands while the entry is kept");
        set_tags(&s, &id, &[]);
        assert!(!s.vault_grant_check(&id, KEY).unwrap(), "{tag}: nor after the tag is taken off");
    }
}

#[test]
fn an_entry_that_cannot_be_read_is_never_used_without_its_card() {
    let s = store();
    assert!(!agent_off::may_skip_card(&s, "pulp", "no-such-entry"));
    assert!(agent_off::may_skip_card(&s, "pulp", ""), "a new account names no entry yet");
}
