// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent archives an entry or merges duplicate logins: restorable for 30 days, never a value, and the record says who
//! and why (docs/specs/SPEC_VAULT_AGENTS_FIND_CREDENTIALS_SAVE_WITHOUT_CARDS_TIDY_AND_IN_PANE_CARDS_2026_12_09.md §5).

use std::collections::{BTreeMap, HashMap};

use super::tidy::{archive, list, merge, purge, restore, ArchiveRequest, MergeRequest, KEEP_MS};
use super::vaults::VaultAgents;
use super::{agent_changes, create_in, expiry, history, reveal_confirmed, seal, shares, signins, vaults, versions, NewEntry, Store};
use crate::backend::storage::vault_versions::VaultVersionRow;

const SECRET: &str = "tidy-sentinel-5521";
const REASON: &str = "dead test login left from task 31020";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn login_in(s: &Store, label: &str, site: &str, user: &str, tags: &[&str], extra: &[(&str, &str)], vault: &str) -> String {
    let mut fields: BTreeMap<String, String> = [("site", site), ("username", user)].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    fields.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let entry = NewEntry { kind: "login".into(), label: label.into(), fields, tags: tags.iter().map(|t| t.to_string()).collect(), parts: seal::Parts([("password".to_string(), SECRET.to_string())].into()) };
    create_in(s, entry, vault).unwrap()
}

fn share(s: &Store, id: &str, uids: &[&str]) {
    for uid in uids {
        shares::add(s, id, uid).unwrap();
    }
}

fn login(s: &Store, label: &str, user: &str) -> String {
    login_in(s, label, "https://staging.example.com", user, &[], &[(signins::PROFILE, "personal")], "personal")
}

fn archive_req(id: &str, reason: Option<&str>, force: bool) -> ArchiveRequest {
    ArchiveRequest { id: id.into(), reason: reason.map(String::from), force }
}

fn merge_req(ids: &[&str], keep: Option<&str>, force: bool) -> MergeRequest {
    MergeRequest { ids: ids.iter().map(|i| i.to_string()).collect(), keep: keep.map(String::from), reason: Some(REASON.into()), force }
}

fn none() -> HashMap<String, Vec<String>> {
    HashMap::new()
}

fn lines(s: &Store, id: &str) -> Vec<(String, String, String)> {
    s.vault_activity_list(1000).unwrap().into_iter().filter(|r| r.entry_id == id).map(|r| (r.action, r.actor, r.reason)).collect()
}

#[test]
fn an_archived_entry_leaves_every_list_and_use_and_keeps_its_value_for_a_restore() {
    let s = store();
    let id = login(&s, "Old staging", "alexander");
    let link = super::link_ids(&s, &[id.as_str()]).unwrap()[&id].clone();
    assert_eq!(super::entry_of_link(&s, &link).unwrap().as_deref(), Some(id.as_str()));
    let origin = ["https://staging.example.com".to_string()];
    assert_eq!(signins::offered_for(&s, "personal", &origin).unwrap().len(), 1, "it is offered before");
    let done = archive(&s, &archive_req(&id, Some(REASON), false), "builder", None, &[]).unwrap();
    assert_eq!(done.entry.id, id);
    assert!(done.entry.removed_at > super::tidy::KEEP_MS, "removal is 30 days out");
    assert!(!serde_json::to_string(&done).unwrap().contains(SECRET), "no value in the answer");

    assert!(s.vault_get(&id).unwrap().is_none(), "no read of the Vault finds it");
    assert!(s.vault_list().unwrap().iter().all(|r| r.id != id));
    assert!(super::list_for_agent(&s, Some("builder")).unwrap().iter().all(|e| e.id != id), "an agent's list");
    assert!(super::list_for_pane(&s).unwrap().0.iter().all(|e| e.id != id), "the pane's list");
    assert!(signins::offered_for(&s, "personal", &origin).unwrap().is_empty(), "no sign-in offers it");
    assert!(super::entry_of_link(&s, &link).unwrap().is_none(), "its link opens nothing");
    assert_eq!(s.vault_entry_of_link(&link).unwrap().as_deref(), Some(id.as_str()), "sync still finds the entry a record names, so a record for it is not taken for a new one");
    assert!(s.vault_get_any(&id).unwrap().is_some());
    assert_eq!(list(&s).unwrap().iter().map(|e| e.id.as_str()).collect::<Vec<_>>(), [id.as_str()], "Recently archived has it");

    let label = restore(&s, &id).unwrap();
    assert_eq!(label, "Old staging");
    assert!(s.vault_get(&id).unwrap().is_some());
    assert_eq!(super::entry_of_link(&s, &link).unwrap().as_deref(), Some(id.as_str()), "and its link opens it again");
    assert_eq!(&*reveal_confirmed(&s, &id, "password", "revealed").unwrap(), SECRET, "the value came back as it was");
    assert!(list(&s).unwrap().is_empty());
}

#[test]
fn the_history_names_the_agent_and_its_reason_and_the_strip_offers_undo() {
    let s = store();
    let id = login(&s, "Old staging", "alexander");
    archive(&s, &archive_req(&id, Some(REASON), false), "builder", None, &[]).unwrap();
    let l = lines(&s, &id);
    assert!(l.iter().any(|(a, who, why)| a == "archived" && history::agent_of(who) == "builder" && why == REASON), "{l:?}");

    let changes = agent_changes::list(&s, None, false).unwrap();
    let c = changes.iter().find(|c| c.entry_id == id).expect("the person is told afterwards");
    assert_eq!((c.kind.as_str(), c.undo.as_str(), history::agent_of(c.agent.as_str())), ("archived", "restore archived", "builder"));
    agent_changes::undo(&s, c.seq).unwrap();
    assert!(s.vault_get(&id).unwrap().is_some(), "Undo puts it back");
    assert!(agent_changes::list(&s, None, false).unwrap().iter().all(|c| c.entry_id != id), "and the strip is clear");
    assert!(lines(&s, &id).iter().any(|(a, who, _)| a == "restored from archive" && who == "you"), "restoring is the person's own action");
}

#[test]
fn a_reason_is_required_and_an_entry_the_agent_may_not_use_is_not_there() {
    let s = store();
    let id = login(&s, "Old staging", "alexander");
    let long = "x".repeat(301);
    for bad in [None, Some("short"), Some(long.as_str())] {
        let err = archive(&s, &archive_req(&id, bad, false), "builder", None, &[]).unwrap_err();
        assert!(err.contains("reason"), "{err}");
    }
    assert!(s.vault_get(&id).unwrap().is_some(), "nothing was archived");

    let closed = vaults::create(&s, "Closed", VaultAgents::Named(vec!["someone-else".into()])).unwrap();
    let hidden = login_in(&s, "Hidden", "https://other.example.com", "bob", &[], &[], &closed.id);
    let err = archive(&s, &archive_req(&hidden, Some(REASON), false), "builder", None, &[]).unwrap_err();
    assert!(err.starts_with("no entry"), "{err}");
    assert!(s.vault_get(&hidden).unwrap().is_some());
}

#[test]
fn an_entry_others_share_or_use_needs_force_and_says_who() {
    let s = store();
    let shared = login_in(&s, "Shared", "https://staging.example.com", "alexander", &[], &[], "personal");
    share(&s, &shared, &["uid-me", "uid-other"]);
    let err = archive(&s, &archive_req(&shared, Some(REASON), false), "builder", Some("uid-me"), &[]).unwrap_err();
    assert!(err.contains("1 other agent") && err.contains("force"), "{err}");
    let all = login_in(&s, "Everyone", "https://all.example.com", "alexander", &[], &[], "personal");
    share(&s, &all, &[shares::EVERY_AGENT]);
    assert!(archive(&s, &archive_req(&all, Some(REASON), false), "builder", Some("uid-me"), &[]).unwrap_err().contains("every agent"));
    // Shared only with the asking agent: that is not another's use.
    let mine = login_in(&s, "Mine", "https://mine.example.com", "alexander", &[], &[], "personal");
    share(&s, &mine, &["uid-me"]);
    archive(&s, &archive_req(&mine, Some(REASON), false), "builder", Some("uid-me"), &[]).unwrap();

    let drone = vec!["the drone nightly deploy".to_string()];
    let routed = login(&s, "Read by a drone", "carol");
    assert!(archive(&s, &archive_req(&routed, Some(REASON), false), "builder", None, &drone).unwrap_err().contains("nightly deploy"));
    let done = archive(&s, &archive_req(&routed, Some(REASON), true), "builder", None, &drone).unwrap();
    assert_eq!(done.entry.id, routed);
    assert!(lines(&s, &routed).iter().any(|(a, _, _)| a == "archived"), "forced, and recorded");
    let key = super::create(&s, NewEntry { kind: "api-key".into(), label: "OpenRouter API key (team)".into(), fields: Default::default(), tags: vec![], parts: seal::Parts([("value".to_string(), SECRET.to_string())].into()) }).unwrap();
    assert!(archive(&s, &archive_req(&key, Some(REASON), false), "builder", None, &[]).unwrap_err().contains("model route"), "the key a model route reads");
}

#[test]
fn archived_for_30_days_is_removed_and_not_before() {
    let s = store();
    let (old, recent) = (login(&s, "Old", "alexander"), login(&s, "Recent", "bob"));
    let day = 24 * 60 * 60 * 1000;
    let now = agentmux_common::time::now_ms();
    assert!(s.vault_archive(&old, now - KEEP_MS - day, "builder", REASON).unwrap());
    assert!(s.vault_archive(&recent, now - KEEP_MS + day, "builder", REASON).unwrap());
    purge(&s);
    assert!(s.vault_get_any(&old).unwrap().is_none(), "past 30 days it is deleted");
    assert!(s.vault_get_any(&recent).unwrap().is_some(), "a day short of 30 it is kept");
    assert!(restore(&s, &old).is_err(), "and what was deleted cannot be restored");
    restore(&s, &recent).unwrap();
    assert!(lines(&s, &old).iter().any(|(a, _, _)| a == "removed after 30 days archived"));
}

#[test]
fn an_entry_sync_set_aside_outlives_the_30_days_while_a_value_in_it_waits() {
    let s = store();
    let (waits, plain, by_an_agent) = (login(&s, "Waits", "alexander"), login(&s, "Plain", "bob"), login(&s, "Archived", "carol"));
    for id in [&waits, &by_an_agent] {
        let row = s.vault_get(id).unwrap().unwrap();
        let sent = VaultVersionRow { seq: 0, entry_id: row.id.clone(), entry_created_at: row.created_at, sealed: row.sealed.clone(), replaced_at: 1, replaced_by: "you".into(), how: "password change".into(), state: versions::SENT.into() };
        s.vault_version_add(&sent).unwrap();
    }
    let old = agentmux_common::time::now_ms() - KEEP_MS - 24 * 60 * 60 * 1000;
    assert!(s.vault_archive(&waits, old, expiry::ACTOR, REASON).unwrap());
    assert!(s.vault_archive(&plain, old, expiry::ACTOR, REASON).unwrap());
    assert!(s.vault_archive(&by_an_agent, old, "builder", REASON).unwrap());
    purge(&s);
    assert!(s.vault_get_any(&waits).unwrap().is_some(), "set aside by sync, with a value that waits");
    assert!(s.vault_get_any(&plain).unwrap().is_none());
    assert!(s.vault_get_any(&by_an_agent).unwrap().is_none(), "archived by choice: the 30 days hold");
}

#[test]
fn the_person_can_delete_an_archived_entry_for_good() {
    let s = store();
    let id = login(&s, "Old", "alexander");
    archive(&s, &archive_req(&id, Some(REASON), false), "builder", None, &[]).unwrap();
    super::delete(&s, &id).unwrap();
    assert!(s.vault_get_any(&id).unwrap().is_none() && list(&s).unwrap().is_empty());
}

#[test]
fn duplicate_logins_merge_into_the_one_kept_with_their_tags_and_shares() {
    let s = store();
    let site = "https://staging.example.com";
    let a = login_in(&s, "Staging A", site, "Alexander", &["ci", "old"], &[], "personal");
    share(&s, &a, &["uid-1", "uid-3"]);
    let b = login_in(&s, "Staging B", &format!("{site}/login"), "alexander", &["test", "ci"], &[], "personal");
    share(&s, &b, &["uid-2", "uid-1"]);
    s.vault_touch(&b, agentmux_common::time::now_ms() + 5).unwrap();
    let done = merge(&s, &merge_req(&[&a, &b], None, false), "builder", &none()).unwrap();
    assert_eq!((done.kept.as_str(), done.archived.len()), (b.as_str(), 1), "the most recently used stays");
    assert_eq!(done.archived[0].id, a);
    assert!(s.vault_get(&a).unwrap().is_none() && s.vault_get(&b).unwrap().is_some());
    let kept = s.vault_get(&b).unwrap().unwrap();
    let tags: Vec<String> = serde_json::from_str(&kept.tags).unwrap();
    assert_eq!(tags, ["test", "ci", "old"], "tags are added, none twice");
    assert_eq!(shares::listed(&signins::fields_of(&kept)), ["uid-2", "uid-1", "uid-3"], "shares are added, none twice");
    assert_eq!(&*reveal_confirmed(&s, &b, "password", "revealed").unwrap(), SECRET);
    assert!(lines(&s, &b).iter().any(|(a, who, why)| a == "merged duplicates" && history::agent_of(who) == "builder" && why == REASON), "{:?}", lines(&s, &b));
    let on_a = lines(&s, &a);
    assert!(on_a.iter().any(|(act, who, why)| act == "archived" && history::agent_of(who) == "builder" && why.starts_with("merged into Staging B")), "{on_a:?}");
}

#[test]
fn a_merge_does_not_carry_the_test_account_tag_to_the_login_that_stays() {
    let s = store();
    let site = "https://staging.example.com";
    let real = login_in(&s, "Real", site, "alexander", &["ci"], &[], "personal");
    let test = login_in(&s, "Test", site, "alexander", &["Test-Account ", "old"], &[], "personal");
    let done = merge(&s, &merge_req(&[&real, &test], Some(&real), false), "builder", &none()).unwrap();
    assert_eq!(done.kept, real);
    let tags: Vec<String> = serde_json::from_str(&s.vault_get(&real).unwrap().unwrap().tags).unwrap();
    assert_eq!(tags, ["ci", "old"], "the other tags come over, the test-account tag does not");
    let (kept_test, gone) = (login_in(&s, "Test keeps", site, "bo", &["test-account"], &[], "personal"), login_in(&s, "Plain", site, "bo", &["x"], &[], "personal"));
    merge(&s, &merge_req(&[&kept_test, &gone], Some(&kept_test), false), "builder", &none()).unwrap();
    let tags: Vec<String> = serde_json::from_str(&s.vault_get(&kept_test).unwrap().unwrap().tags).unwrap();
    assert_eq!(tags, ["test-account", "x"], "a login that has the tag keeps it");
}

fn tags_of(s: &Store, id: &str) -> Vec<String> {
    serde_json::from_str(&s.vault_get(id).unwrap().unwrap().tags).unwrap()
}

#[test]
fn a_merge_keeps_the_login_that_is_offered_and_carries_no_mark_of_another() {
    let s = store();
    let site = "https://staging.example.com";
    let good = login_in(&s, "Good", site, "alexander", &[], &[(signins::PROFILE, "personal")], "personal");
    let marks = [signins::REFUSED, "refused at https://sso.example.com", super::signups::UNCONFIRMED, signins::APPROVED_USE];
    let refused = login_in(&s, "Refused", site, "alexander", &marks, &[(signins::PROFILE, "personal")], "personal");
    s.vault_touch(&refused, agentmux_common::time::now_ms() + 5).unwrap();
    let err = merge(&s, &merge_req(&[&good, &refused], Some(&refused), false), "builder", &none()).unwrap_err();
    assert!(err.starts_with("Good is offered") && s.vault_get(&good).unwrap().is_some(), "{err}");
    let done = merge(&s, &merge_req(&[&good, &refused], None, false), "builder", &none()).unwrap();
    assert_eq!(done.kept, good, "the offered one stays, although the other was used later");
    assert!(tags_of(&s, &good).is_empty(), "{:?}", tags_of(&s, &good));
    assert_eq!(signins::offered_for(&s, "personal", &[site.to_string()]).unwrap().len(), 1, "and it is still offered");
}

#[test]
fn a_merge_never_archives_the_only_code_key_or_password() {
    let s = store();
    let site = "https://staging.example.com";
    let with = |label: &str, parts: &[(&str, &str)]| {
        let fields = [("site", site), ("username", "alexander")].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        let parts = seal::Parts(parts.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect());
        create_in(&s, NewEntry { kind: "login".into(), label: label.into(), fields, tags: vec![], parts }, "personal").unwrap()
    };
    let plain = with("Plain", &[("password", SECRET)]);
    let both = with("Both", &[("password", SECRET), ("totp", "JBSWY3DPEHPK3PXP")]);
    let code_only = with("Code", &[("totp", "JBSWY3DPEHPK3PXP")]);
    s.vault_touch(&plain, agentmux_common::time::now_ms() + 5).unwrap();

    let err = merge(&s, &merge_req(&[&plain, &both], Some(&plain), false), "builder", &none()).unwrap_err();
    assert!(err.starts_with("Both holds a one-time code key"), "{err}");
    let err = merge(&s, &merge_req(&[&plain, &code_only], None, false), "builder", &none()).unwrap_err();
    assert!(err.starts_with("Code holds a one-time code key"), "neither holds both: {err}");
    assert!([&plain, &both, &code_only].iter().all(|id| s.vault_get(id).unwrap().is_some()), "nothing was archived by a refusal");
    let done = merge(&s, &merge_req(&[&plain, &both], None, false), "builder", &none()).unwrap();
    assert_eq!(done.kept, both);
}

#[test]
fn keep_names_the_login_that_stays_and_other_user_names_never_merge() {
    let s = store();
    let (a, b) = (login(&s, "A", "alexander"), login(&s, "B", "alexander"));
    let done = merge(&s, &merge_req(&[&a, &b], Some(&a), false), "builder", &none()).unwrap();
    assert_eq!(done.kept, a);
    assert!(merge(&s, &merge_req(&[&a, "no-such"], Some("elsewhere"), false), "builder", &none()).is_err());

    let (c, d) = (login(&s, "C", "carol"), login(&s, "D", "dave"));
    let err = merge(&s, &merge_req(&[&c, &d], None, false), "builder", &none()).unwrap_err();
    assert!(err.contains("not the same account") && err.contains("user name"), "{err}");
    let other_site = login_in(&s, "E", "https://other.example.com", "carol", &[], &[], "personal");
    assert!(merge(&s, &merge_req(&[&c, &other_site], None, false), "builder", &none()).is_err(), "another site");
    let prompt = login_in(&s, "F", "https://staging.example.com", "carol", &[], &[("realm", "admin")], "personal");
    assert!(merge(&s, &merge_req(&[&c, &prompt], None, false), "builder", &none()).is_err(), "an HTTP prompt login is another account");
    assert!(s.vault_get(&c).unwrap().is_some() && s.vault_get(&d).unwrap().is_some() && s.vault_get(&other_site).unwrap().is_some(), "nothing was archived by a refusal");
    assert!(merge(&s, &merge_req(&[&c], None, false), "builder", &none()).is_err(), "one entry is nothing to merge");
    let (p1, p2) = (login_in(&s, "P1", "https://p.example.com", "pat", &[], &[(signins::PROFILE, "personal")], "personal"), login_in(&s, "P2", "https://p.example.com", "pat", &[], &[(signins::PROFILE, "profile:agent-builder-0123abcd")], "personal"));
    assert!(merge(&s, &merge_req(&[&p1, &p2], None, false), "builder", &none()).unwrap_err().contains("browser profile"), "a login for another browser profile is another sign-in");
    let fleet = vaults::create(&s, "Fleet", VaultAgents::All).unwrap();
    let elsewhere = login_in(&s, "P3", "https://p.example.com", "pat", &[], &[(signins::PROFILE, "personal")], &fleet.id);
    assert!(merge(&s, &merge_req(&[&p1, &elsewhere], None, false), "builder", &none()).is_err(), "nor is one in another Vault");
    assert!(s.vault_get(&p1).unwrap().is_some() && s.vault_get(&p2).unwrap().is_some() && s.vault_get(&elsewhere).unwrap().is_some());
}

#[test]
fn a_merge_needs_a_reason_and_only_what_the_agent_may_use() {
    let s = store();
    let (a, b) = (login(&s, "A", "alexander"), login(&s, "B", "alexander"));
    let mut req = merge_req(&[&a, &b], None, false);
    req.reason = None;
    assert!(merge(&s, &req, "builder", &none()).unwrap_err().contains("reason"));
    let closed = vaults::create(&s, "Closed", VaultAgents::Named(vec!["someone-else".into()])).unwrap();
    let hidden = login_in(&s, "Hidden", "https://staging.example.com", "alexander", &[], &[], &closed.id);
    assert!(merge(&s, &merge_req(&[&a, &hidden], None, false), "builder", &none()).unwrap_err().starts_with("no entry"));
    let used: HashMap<String, Vec<String>> = [(b.clone(), vec!["the drone nightly".to_string()])].into();
    assert!(merge(&s, &merge_req(&[&a, &b], Some(&a), false), "builder", &used).unwrap_err().contains("nightly"), "an archive of one a drone reads needs force");
    merge(&s, &merge_req(&[&a, &b], Some(&a), true), "builder", &used).unwrap();
    assert!(s.vault_get(&b).unwrap().is_none());
}

#[test]
fn a_new_entry_never_takes_the_id_of_an_archived_one() {
    let s = store();
    let old = login(&s, "Old staging", "alexander");
    archive(&s, &archive_req(&old, Some(REASON), false), "builder", None, &[]).unwrap();
    let fresh = login(&s, "Old staging", "alexander");
    assert_ne!(fresh, old, "the archived entry keeps its id, so the same kind and label is given another");
    restore(&s, &old).unwrap();
    assert!(s.vault_get(&old).unwrap().is_some() && s.vault_get(&fresh).unwrap().is_some(), "both are there");
}
