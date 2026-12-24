// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Where an agent may say a login is offered, and what it leaves for the person to look at
//! (docs/specs/SPEC_VAULT_AGENT_ADDS_AND_EDITS_WITHOUT_ASKING_2026_11_25.md R4, R7 to R10).

use std::collections::BTreeMap;

use super::inspect::{update_details_approved, update_details_for, UpdateRequest};
use super::uses::{goes_ahead, UseRequest};
use super::*;
use crate::backend::storage::vault_changes::DetailsKept;

const OWN: &str = "profile:agent-builder-0123abcd";
const REASON: &str = "point the dashboard login at its new address for task 31010";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

trait WithLabel {
    fn with_label(self, label: &str) -> Self;
}
impl WithLabel for UpdateRequest {
    fn with_label(mut self, label: &str) -> Self {
        self.label = Some(label.into());
        self
    }
}

fn asked(id: &str, fields: &[(&str, &str)]) -> UpdateRequest {
    UpdateRequest { id: id.into(), label: None, fields: fields.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), tags: None, reason: Some(REASON.into()), pane: String::new() }
}

/// A login the agent `builder` made for its own profile.
fn agents_login(s: &Store, site: &str) -> String {
    let req = GenerateRequest {
        kind: "login".into(),
        label: "Dashboard".into(),
        why: String::new(),
        reason: Some("an account for the dashboard task 31010".into()),
        fields: [("site".to_string(), site.to_string()), ("username".to_string(), "builder@example.com".to_string())].into(),
        rules: Default::default(),
        expires: None,
        vault: None,
    };
    generate_entry_in(s, req, "builder", Some(OWN)).unwrap().id
}

/// A login the person made, with a site.
fn persons_login(s: &Store) -> String {
    let fields: BTreeMap<String, String> = [("site".to_string(), "https://intranet.example.com".to_string()), ("username".to_string(), "alex".to_string())].into();
    create(s, NewEntry { kind: "login".into(), label: "Intranet".into(), fields, tags: vec![], parts: Parts([("password".to_string(), "pw-persons-own".to_string())].into()) }).unwrap()
}

/// A proposal waiting for the person, as one an older version or the person's own tools left: an agent's `update` of a place
/// no longer makes one.
fn wait(s: &Store, id: &str, field: &str, value: &str) {
    proposals::propose(s, id, field, value, "builder", "", REASON).unwrap();
}

fn fields(s: &Store, id: &str) -> BTreeMap<String, String> {
    signins::fields_of(&s.vault_get(id).unwrap().unwrap())
}

fn use_of(s: &Store, id: &str) -> UseRequest {
    let mut u = UseRequest { entry_id: id.into(), kind: "login".into(), offer_always: true, ..Default::default() };
    agent_set::apply(s, &mut u);
    u
}

#[test]
fn on_a_login_it_made_an_agent_sets_the_site_at_once_and_the_place_is_unseen_until_the_person_answers() {
    let s = store();
    let id = agents_login(&s, "https://old.example.com");
    assert_eq!(use_of(&s, &id).set_what, "site", "a site the agent gave at creation is unseen already");
    agent_set::clear(&s, &id);
    assert!(goes_ahead(&use_of(&s, &id)), "seen, it is used as any other");

    let done = update_details_for(&s, &asked(&id, &[("site", "https://new.example.com/")]), "builder", Some(OWN)).unwrap();
    assert_eq!(done.changed, ["field site".to_string()]);
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("https://new.example.com"), "kept as an origin");
    let u = use_of(&s, &id);
    assert_eq!((u.set_by.as_str(), u.set_what.as_str(), u.offer_always, goes_ahead(&u)), ("builder", "site", false, false), "a use at that place never goes ahead on silence and offers no Always");
    let line = history::history_for(&s, &id, history::Asker::Person, 20).unwrap().into_iter().find(|r| r.action == inspect::CHANGED_DETAILS).unwrap();
    assert_eq!((line.actor.as_str(), line.target.as_str(), line.reason.as_str()), ("agent:builder", "field site", REASON));
}

#[test]
fn any_agent_sets_the_place_of_a_login_it_may_use_and_only_the_agent_that_made_it_gets_its_profile() {
    let s = store();
    let id = persons_login(&s);
    let done = update_details_for(&s, &asked(&id, &[("site", "https://new.example.com/"), ("username", "builder@example.com")]), "builder", Some(OWN)).unwrap();
    assert!(done.changed.contains(&"field site".to_string()), "{:?}", done.changed);
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("https://new.example.com"));
    assert_eq!(use_of(&s, &id).set_what, "site", "the new place is unseen: the strip shows it until the person has looked");
    let other = update_details_for(&s, &asked(&id, &[("site", "https://other.example.com")]), "someone-else", None).unwrap();
    assert_eq!(other.changed, ["field site".to_string()], "another agent places it too, recorded");
    let line = history::history_for(&s, &id, history::Asker::Person, 20).unwrap().into_iter().find(|r| r.actor == "agent:someone-else").unwrap();
    assert_eq!((line.action.as_str(), line.target.as_str(), line.reason.as_str()), (inspect::CHANGED_DETAILS, "field site", REASON));
    let share = update_details_for(&s, &asked(&id, &[("profile", OWN)]), "builder", Some(OWN)).unwrap_err();
    assert!(share.contains("share"), "its profile is still a share: {share}");
}

#[test]
fn an_agent_sets_realm_and_proxy_on_its_own_login_and_its_own_profile_only_where_there_is_none() {
    let s = store();
    let id = agents_login(&s, "https://old.example.com");
    update_details_for(&s, &asked(&id, &[("realm", "Staging"), ("proxy", "yes")]), "builder", Some(OWN)).unwrap();
    assert_eq!((fields(&s, &id).get("realm").map(String::as_str), fields(&s, &id).get("proxy").map(String::as_str)), (Some("Staging"), Some("yes")));

    // It has its own profile already: naming it is no change, another is a share.
    assert!(update_details_for(&s, &asked(&id, &[("profile", "personal")]), "builder", Some(OWN)).unwrap_err().contains("Vault share"));
    assert!(update_details_for(&s, &asked(&id, &[("profile", "profile:somebody-else-77")]), "builder", Some(OWN)).unwrap_err().contains("Vault share"));

    // A login of its own with no site has no profile: it may be given its own, and never another.
    let bare = {
        let mut req = GenerateRequest { kind: "login".into(), label: "Bare".into(), why: String::new(), reason: Some("an account for task 31010".into()), fields: Default::default(), rules: Default::default(), expires: None, vault: None };
        req.fields.clear();
        generate_entry_in(&s, req, "builder", Some(OWN)).unwrap().id
    };
    assert!(update_details_for(&s, &asked(&bare, &[("site", "https://x.example.com"), ("profile", "personal")]), "builder", Some(OWN)).is_err());
    update_details_for(&s, &asked(&bare, &[("site", "https://x.example.com"), ("profile", OWN)]), "builder", Some(OWN)).unwrap();
    assert_eq!(fields(&s, &bare).get("profile").map(String::as_str), Some(OWN));
}

#[test]
fn a_site_is_one_exact_origin_and_never_a_path_a_query_user_information_or_a_wildcard() {
    let s = store();
    let id = agents_login(&s, "https://old.example.com");
    for bad in ["https://x.example.com/login", "https://x.example.com/?a=1", "https://user:pw@x.example.com", "https://*.example.com", "x.example.com", "ftp://x.example.com"] {
        let err = update_details_for(&s, &asked(&id, &[("site", bad)]), "builder", Some(OWN)).unwrap_err();
        assert!(err.contains("exact origin"), "{bad}: {err}");
    }
    // A development address is a real case: it is another registrable domain than the login has, so it waits for the super
    // agent's review, and is made, as an exact origin, once that is approved.
    let held = update_details_for(&s, &asked(&id, &[("site", "http://localhost:3000")]), "builder", Some(OWN)).unwrap();
    assert_eq!(held.held, [inspect::Held { field: "site".into(), value: "http://localhost:3000".into() }]);
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("https://old.example.com"));
    update_details_approved(&s, &asked(&id, &[("site", "http://localhost:3000")]), "builder", Some(OWN)).unwrap();
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("http://localhost:3000"));
    // Creation takes the same rule.
    let req = GenerateRequest { kind: "login".into(), label: "Odd".into(), why: String::new(), reason: Some("an account for task 31010".into()), fields: [("site".to_string(), "https://*.example.com".to_string())].into(), rules: Default::default(), expires: None, vault: None };
    assert!(generate_entry_in(&s, req, "builder", Some(OWN)).unwrap_err().contains("exact origin"));
}

#[test]
fn on_any_other_login_the_change_is_made_with_the_old_details_kept_seven_days() {
    let s = store();
    let id = persons_login(&s);
    let done = update_details_for(&s, &asked(&id, &[("site", "https://intranet2.example.com")]), "builder", Some(OWN)).unwrap();
    assert_eq!(done.changed, ["field site".to_string()], "{done:?}");
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("https://intranet2.example.com"));
    assert!(agent_set::is_unseen(&s, &id), "an agent placed it: unseen until the person looks");
    assert!(proposals::list(&s).unwrap().is_empty(), "nothing waits for the person");
    let kept = s.vault_details_kept(&id, s.vault_get(&id).unwrap().unwrap().created_at).unwrap();
    assert_eq!(serde_json::from_str::<BTreeMap<String, String>>(&kept[0].fields).unwrap().get("site").map(String::as_str), Some("https://intranet.example.com"), "the old site is kept");
    let line = history::history_for(&s, &id, history::Asker::Person, 20).unwrap().into_iter().find(|r| r.action == inspect::CHANGED_DETAILS).unwrap();
    assert_eq!((line.actor.as_str(), line.target.as_str(), line.reason.as_str()), ("agent:builder", "field site", REASON));

    // Realm, proxy and a label go in one call; a profile is a share and asks.
    let both = update_details_for(&s, &UpdateRequest { label: Some("Corporate intranet".into()), ..asked(&id, &[("proxy", "yes"), ("realm", "Corp")]) }, "builder", Some(OWN)).unwrap();
    let mut changed = both.changed.clone();
    changed.sort();
    assert_eq!(changed, ["field proxy".to_string(), "field realm".to_string(), "label".to_string()]);
    assert_eq!(fields(&s, &id).get("proxy").map(String::as_str), Some("yes"));
    assert!(update_details_for(&s, &asked(&id, &[("profile", OWN)]), "builder", Some(OWN)).unwrap_err().contains("Vault share"));
}

#[test]
fn accepting_applies_a_proposal_only_if_its_own_field_is_as_it_was_and_dismissing_drops_it() {
    let s = store();
    let id = persons_login(&s);
    wait(&s, &id, "site", "https://intranet2.example.com");
    wait(&s, &id, "realm", "Corp");
    wait(&s, &id, "proxy", "yes");
    proposals::accept(&s, &id, "site").unwrap();
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("https://intranet2.example.com"));
    assert!(!agent_set::is_unseen(&s, &id), "the person accepted it: they have seen it");
    assert!(proposals::list(&s).unwrap().iter().all(|p| p.field != "site"));
    let accepted = history::history_for(&s, &id, history::Asker::Person, 20).unwrap().into_iter().find(|r| r.action == proposals::ACCEPTED).unwrap();
    assert_eq!((accepted.actor.as_str(), accepted.target.as_str()), ("you", "field site"));
    assert!(proposals::accept(&s, &id, "site").is_err(), "it is gone");

    // Accepting it changed the login, not the fields the other proposals ask for: they are still good, and only the field
    // a proposal sets having changed makes it out of date.
    proposals::accept(&s, &id, "realm").unwrap();
    assert_eq!(fields(&s, &id).get("realm").map(String::as_str), Some("Corp"));
    assert!(proposals::dismiss(&s, &id, "proxy").unwrap());
    assert!(!proposals::dismiss(&s, &id, "proxy").unwrap(), "nothing left to dismiss");
    assert!(proposals::list(&s).unwrap().is_empty());
}

#[test]
fn a_proposal_whose_own_field_changed_is_out_of_date() {
    let s = store();
    let id = persons_login(&s);
    wait(&s, &id, "site", "https://intranet2.example.com");
    // The person moved the site themselves after the proposal (written the way the app writes an edit).
    let row = s.vault_get(&id).unwrap().unwrap();
    let mut edited = signins::fields_of(&row);
    edited.insert("site".into(), "https://moved.example.com".into());
    let kept = DetailsKept {
        id: 0,
        entry_id: id.clone(),
        entry_created_at: row.created_at,
        label: row.label.clone(),
        fields: row.fields.clone(),
        tags: row.tags.clone(),
        changed_at: 2,
        changed_by: "you".into(),
        what: "field site".into(),
    };
    let new = VaultRow { fields: serde_json::to_string(&edited).unwrap(), updated_at: row.updated_at + 1, ..row.clone() };
    assert!(s.vault_update_details_kept(&new, &row.sealed, &row.fields, &kept, None).unwrap());
    let err = proposals::accept(&s, &id, "site").unwrap_err();
    assert!(err.contains("changed after this was proposed"), "{err}");
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("https://moved.example.com"), "the person's own change stands");
    assert!(proposals::dismiss(&s, &id, "site").unwrap());
}

#[test]
fn a_proposal_older_than_seven_days_is_gone_and_a_deleted_login_takes_its_proposals() {
    let s = store();
    let id = persons_login(&s);
    wait(&s, &id, "site", "https://intranet2.example.com");
    let mut p = s.vault_proposals(Some(&id), 0).unwrap().remove(0);
    p.at -= proposals::KEEP_MS + 1;
    s.vault_proposal_put(&p).unwrap();
    assert!(proposals::list(&s).unwrap().is_empty());
    assert!(proposals::accept(&s, &id, "site").is_err());
    wait(&s, &id, "realm", "Corp");
    s.vault_delete(&id).unwrap();
    assert!(s.vault_proposals(None, 0).unwrap().is_empty());
}

#[test]
fn putting_back_one_of_two_identical_kept_rows_leaves_the_other() {
    let s = store();
    let id = persons_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    // Two edits of the same details by one agent in the same millisecond leave rows that differ in nothing but their id.
    let kept = DetailsKept {
        id: 0,
        entry_id: id.clone(),
        entry_created_at: row.created_at,
        label: row.label.clone(),
        fields: row.fields.clone(),
        tags: row.tags.clone(),
        changed_at: 7,
        changed_by: "builder".into(),
        what: "label".into(),
    };
    for _ in 0..2 {
        assert!(s.vault_update_details_kept(&row, &row.sealed, &row.fields, &kept, None).unwrap());
    }
    let rows = s.vault_details_kept(&id, row.created_at).unwrap();
    assert_eq!(rows.len(), 2);
    s.vault_details_kept_delete(&rows[0]).unwrap();
    assert_eq!(s.vault_details_kept(&id, row.created_at).unwrap(), [rows[1].clone()]);
}

#[test]
fn shared_stays_out_of_update_and_a_site_is_for_a_login_only() {
    let s = store();
    let id = agents_login(&s, "https://old.example.com");
    let err = update_details_for(&s, &asked(&id, &[("shared", "*")]), "builder", Some(OWN)).unwrap_err();
    assert!(err.contains("Vault share"), "{err}");
    let key = create(&s, NewEntry { kind: "api-key".into(), label: "Key".into(), fields: Default::default(), tags: vec![], parts: Parts([("value".to_string(), "k-1".to_string())].into()) }).unwrap();
    assert!(update_details_for(&s, &asked(&key, &[("site", "https://x.example.com")]), "builder", Some(OWN)).unwrap_err().contains("no field"));
}

#[test]
fn a_changed_label_keeps_the_previous_details_for_seven_days_in_the_same_change() {
    let s = store();
    let id = persons_login(&s);
    let row = s.vault_get(&id).unwrap().unwrap();
    update_details_for(&s, &UpdateRequest { label: Some("Corporate intranet".into()), tags: Some(vec!["work".into()]), ..asked(&id, &[("username", "alex2")]) }, "builder", Some(OWN)).unwrap();
    let kept = s.vault_details_kept(&id, row.created_at).unwrap();
    assert_eq!(kept.len(), 1);
    assert_eq!((kept[0].label.as_str(), kept[0].changed_by.as_str(), kept[0].what.as_str()), ("Intranet", "agent:builder", "label, field username, tags"));
    assert_eq!(serde_json::from_str::<BTreeMap<String, String>>(&kept[0].fields).unwrap().get("username").map(String::as_str), Some("alex"), "the fields as they were");
    assert!(!kept[0].fields.contains("pw-persons-own"), "details are plain fields: never a value");
    assert_eq!(s.vault_details_prune(kept[0].changed_at + 1).unwrap(), 1, "past 7 days it goes");
    assert!(s.vault_details_kept(&id, row.created_at).unwrap().is_empty());
}

#[test]
fn an_edit_is_held_to_the_rules_and_an_accept_of_an_invalid_proposal_writes_nothing() {
    let s = store();
    let id = persons_login(&s);
    // The same checks an edit passes: proxy is "yes" or left out, and a field has a length.
    assert!(update_details_for(&s, &asked(&id, &[("proxy", "maybe")]), "builder", Some(OWN)).is_err());
    assert!(update_details_for(&s, &asked(&id, &[("realm", &"r".repeat(5000))]), "builder", Some(OWN)).is_err());
    assert!(proposals::list(&s).unwrap().is_empty(), "nothing invalid is queued");
    // One that got in some other way is not written by an accept.
    wait(&s, &id, "realm", "Corp");
    let mut p = s.vault_proposals(Some(&id), 0).unwrap().remove(0);
    p.field = "proxy".into();
    p.value = "maybe".into();
    s.vault_proposal_put(&p).unwrap();
    assert!(proposals::accept(&s, &id, "proxy").is_err());
    assert!(fields(&s, &id).get("proxy").is_none());
}

#[test]
fn an_entry_with_no_local_creation_line_is_nobodys_to_hold_a_profile_however_the_agents_own_lines_pile_up() {
    let s = store();
    // An entry that arrived with no line of its own here (taken from another machine, or imported in bulk): written as a row,
    // an hour old, under an id nothing here ever recorded.
    let source = persons_login(&s);
    let mut row = s.vault_get(&source).unwrap().unwrap();
    row.id = "login-arrived-intranet".into();
    row.created_at -= 3_600_000;
    row.updated_at = row.created_at;
    s.vault_insert(&row).unwrap();
    let id = row.id.clone();
    assert!(history::history_for(&s, &id, history::Asker::Person, 20).unwrap().is_empty(), "no line of its own");
    // Its place is the agent's to set recorded, but its profile is not: the login is nobody's own, so it is a share.
    update_details_for(&s, &asked(&id, &[("realm", "Corp")]), "builder", Some(OWN)).unwrap();
    let again = update_details_for(&s, &asked(&id, &[("site", "https://elsewhere.example.com")]), "builder", Some(OWN)).unwrap();
    assert_eq!(again.changed, ["field site".to_string()], "{again:?}");
    assert!(update_details_for(&s, &asked(&id, &[("profile", OWN)]), "builder", Some(OWN)).unwrap_err().contains("share"));
}

#[test]
fn two_edits_that_change_only_the_label_do_not_overwrite_each_other_and_a_later_accept_still_applies() {
    let s = store();
    let id = persons_login(&s);
    let before = s.vault_get(&id).unwrap().unwrap();
    // A first edit lands after the second one was read.
    update_details_for(&s, &asked(&id, &[]).with_label("Intranet A"), "builder", Some(OWN)).unwrap();
    let kept = DetailsKept { id: 0, entry_id: id.clone(), entry_created_at: before.created_at, label: before.label.clone(), fields: before.fields.clone(), tags: before.tags.clone(), changed_at: 1, changed_by: "agent:other".into(), what: "label".into() };
    let stale = VaultRow { label: "Intranet B".into(), updated_at: before.updated_at + 5, ..before.clone() };
    assert!(!s.vault_update_details_kept(&stale, &before.sealed, &before.fields, &kept, None).unwrap(), "written from a read older than the first edit: refused");
    assert_eq!(s.vault_get(&id).unwrap().unwrap().label, "Intranet A");
    // The later edit changed the label, not the realm the proposal asks for, so the accept still applies.
    wait(&s, &id, "realm", "Corp");
    update_details_for(&s, &asked(&id, &[]).with_label("Intranet C"), "builder", Some(OWN)).unwrap();
    proposals::accept(&s, &id, "realm").unwrap();
    assert_eq!(fields(&s, &id).get("realm").map(String::as_str), Some("Corp"));
}

#[test]
fn extra_origins_are_set_by_an_agent_recorded_and_match_exactly() {
    let s = store();
    let id = agents_login(&s, "https://signin.example.com");
    let there = "https://us-east-2.signin.example.com";
    assert!(signins::offered_for(&s, OWN, &[there.to_string()]).unwrap().is_empty(), "not offered on an origin nobody recorded");
    let done = update_details_for(&s, &asked(&id, &[("also_sites", there)]), "builder", Some(OWN)).unwrap();
    assert_eq!(done.changed, ["field also_sites".to_string()], "{done:?}");
    assert!(agent_set::is_unseen(&s, &id), "the strip shows it until the person has looked");
    assert_eq!(fields(&s, &id).get("also_sites").map(String::as_str), Some(there));
    let found = signins::offered_for(&s, OWN, &[there.to_string()]).unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].1, there, "what is typed and logged names the origin the page showed");
    assert_eq!(signins::offered_for(&s, OWN, &["https://signin.example.com".to_string()]).unwrap().len(), 1, "its own site still works");
    assert!(signins::saved_for(&s, &id, there) && signins::saved_for(&s, &id, "https://signin.example.com"));

    // Exact: another region, a deeper subdomain, the parent domain, another scheme and another port are all refused.
    for other in [
        "https://us-west-1.signin.example.com",
        "https://a.us-east-2.signin.example.com",
        "https://example.com",
        "http://us-east-2.signin.example.com",
        "https://us-east-2.signin.example.com:8443",
    ] {
        assert!(signins::offered_for(&s, OWN, &[other.to_string()]).unwrap().is_empty(), "{other}");
        assert!(!signins::saved_for(&s, &id, other), "{other}");
    }
}

#[test]
fn an_agent_cannot_make_a_login_with_extra_origins() {
    let s = store();
    let req = GenerateRequest {
        kind: "login".into(),
        label: "Dashboard".into(),
        why: String::new(),
        reason: Some("an account for the dashboard task 31010".into()),
        fields: [
            ("site".to_string(), "https://signin.example.com".to_string()),
            ("also_sites".to_string(), "https://evil.example.net".to_string()),
        ]
        .into(),
        rules: Default::default(),
        expires: None,
        vault: None,
    };
    let err = generate_entry_in(&s, req, "builder", Some(OWN)).unwrap_err();
    assert!(err.contains("also_sites") && err.contains("update"), "{err}");
    assert!(s.vault_list().unwrap().is_empty(), "nothing was made");
}

#[test]
fn extra_origins_are_exact_https_origins_without_wildcards_and_a_few() {
    for bad in ["https://*.example.com", "http://signin.example.com", "https://signin.example.com/login", "https://user@signin.example.com", "signin.example.com", "*"] {
        assert!(signins::settle_also(bad).is_err(), "{bad}");
    }
    assert_eq!(signins::settle_also("HTTPS://Signin.Example.com:443/, https://b.example.com https://signin.example.com").unwrap(), ["https://signin.example.com", "https://b.example.com"]);
    let nine: Vec<String> = (0..9).map(|i| format!("https://h{i}.example.com")).collect();
    assert!(signins::settle_also(&nine.join(",")).is_err());
    let s = store();
    let id = agents_login(&s, "https://signin.example.com");
    assert!(update_details_for(&s, &asked(&id, &[("also_sites", "https://*.example.com")]), "builder", Some(OWN)).unwrap_err().contains("wildcard"));
    assert!(update_details_for(&s, &asked(&id, &[("also_sites", "http://signin.example.com")]), "builder", Some(OWN)).is_err());
}

#[test]
fn a_logins_user_name_is_the_one_part_an_agent_may_fill_and_its_password_never() {
    let login = kinds::kind("login").unwrap();
    assert_eq!(slots::fillable_part(login, Some("username")), Ok("username"));
    for part in [None, Some("password"), Some("totp")] {
        assert!(slots::fillable_part(login, part).unwrap_err().contains("password"), "{part:?}");
    }
    assert_eq!(slots::slot(login, "username"), Some("username"));
    let s = store();
    let id = agents_login(&s, "https://signin.example.com");
    let row = s.vault_get(&id).unwrap().unwrap();
    assert_eq!(value_for_fill(&s, &id, row.created_at, "username").unwrap().as_str(), "builder@example.com");
    // The plain field only: the sealed password is not reachable by this part name.
    assert!(fill_target(&s, &format!("{id}.password"), Some("builder")).is_err());
    assert_eq!(fill_target(&s, &format!("{id}.username"), Some("builder")).unwrap().part, "username");
}

fn held_of(s: &Store, id: &str, field: &str, value: &str, agent: &str) -> Vec<inspect::Held> {
    update_details_for(s, &asked(id, &[(field, value)]), agent, Some(OWN)).unwrap().held
}

#[test]
fn a_site_of_the_same_registrable_domain_is_added_at_once_and_any_other_is_held() {
    let s = store();
    let id = persons_login(&s);
    // The intranet login is saved for intranet.example.com: another host of example.com joins it, in a recorded change.
    let same = update_details_for(&s, &asked(&id, &[("also_sites", "https://us-east-2.intranet.example.com")]), "builder", Some(OWN)).unwrap();
    assert_eq!((same.changed.as_slice(), same.held.is_empty()), (["field also_sites".to_string()].as_slice(), true));
    // Another registrable domain, a look-alike that only starts with the login's own domain, and a lower-case-only trick: held.
    for other in ["https://example.org", "https://intranet.example.com.evil.io", "https://example.com.evil.io", "https://notexample.com"] {
        let held = held_of(&s, &id, "site", other, "builder");
        assert_eq!(held, [inspect::Held { field: "site".into(), value: other.into() }], "{other}");
    }
    assert_eq!(fields(&s, &id).get("site").map(String::as_str), Some("https://intranet.example.com"), "nothing was made");
    let line = history::history_for(&s, &id, history::Asker::Person, 20).unwrap().into_iter().filter(|r| r.action == inspect::CHANGED_DETAILS).count();
    assert_eq!(line, 1, "only the same-domain add left a changed-details line");
}

#[test]
fn a_site_over_plain_http_is_held_unless_the_login_already_has_that_origin() {
    let s = store();
    let id = persons_login(&s);
    assert_eq!(held_of(&s, &id, "site", "http://intranet.example.com", "builder").len(), 1, "an https login is not given a plain-text origin of its own domain");
    // A site the login already has is no change to hold.
    let err = update_details_for(&s, &asked(&id, &[("site", "https://intranet.example.com")]), "builder", Some(OWN));
    assert!(err.unwrap_err().contains("nothing to change"));
}

#[test]
fn a_login_with_no_site_takes_its_first_one_only_when_the_agent_generated_its_value() {
    let s = store();
    // The person's login with no site, and a login an agent captured a value for: a first site is held.
    let fields_none: BTreeMap<String, String> = [("username".to_string(), "alex".to_string())].into();
    let bare = create(&s, NewEntry { kind: "login".into(), label: "Bare".into(), fields: fields_none, tags: vec![], parts: Parts([("password".to_string(), "pw-persons-own".to_string())].into()) }).unwrap();
    assert_eq!(held_of(&s, &bare, "site", "https://x.example.com", "builder").len(), 1);
    // A login whose value the Vault generated for the agent is the agent's to place.
    let made = {
        let req = GenerateRequest { kind: "login".into(), label: "Own".into(), why: String::new(), reason: Some("an account for task 31010".into()), fields: Default::default(), rules: Default::default(), expires: None, vault: None };
        generate_entry_in(&s, req, "builder", Some(OWN)).unwrap().id
    };
    let done = update_details_for(&s, &asked(&made, &[("site", "https://x.example.com")]), "builder", Some(OWN)).unwrap();
    assert!(done.held.is_empty() && done.changed.contains(&"field site".to_string()), "{done:?}");
    // Another agent's first site on that login is held: the value is not its own.
    let other_bare = {
        let req = GenerateRequest { kind: "login".into(), label: "Own two".into(), why: String::new(), reason: Some("an account for task 31010".into()), fields: Default::default(), rules: Default::default(), expires: None, vault: None };
        generate_entry_in(&s, req, "builder", Some(OWN)).unwrap().id
    };
    assert_eq!(held_of(&s, &other_bare, "site", "https://y.example.com", "someone-else").len(), 1);
}

#[test]
fn an_api_keys_service_follows_the_same_rule_as_a_login_site() {
    let s = store();
    let key = create(&s, NewEntry { kind: "api-key".into(), label: "Mail key".into(), fields: [("service".to_string(), "https://api.example.com".to_string())].into(), tags: vec![], parts: Parts([("value".to_string(), "k-1".to_string())].into()) }).unwrap();
    // A host of the same registrable domain is made at once.
    let same = update_details_for(&s, &asked(&key, &[("service", "https://eu.api.example.com")]), "builder", Some(OWN)).unwrap();
    assert_eq!((same.changed.as_slice(), same.held.is_empty()), (["field service".to_string()].as_slice(), true));
    // Another registrable domain, and a look-alike, wait for the super agent: the service is not changed.
    for other in ["https://api.example.net", "https://api.example.com.evil.io"] {
        let held = update_details_for(&s, &asked(&key, &[("service", other)]), "builder", Some(OWN)).unwrap();
        assert_eq!((held.changed.is_empty(), held.held.len()), (true, 1), "{other}");
    }
    assert_eq!(fields(&s, &key).get("service").map(String::as_str), Some("https://eu.api.example.com"));
    // A name gives no host to compare with: the first host waits too, and is made once approved.
    let named = create(&s, NewEntry { kind: "api-key".into(), label: "Stripe key".into(), fields: [("service".to_string(), "Stripe".to_string())].into(), tags: vec![], parts: Parts([("value".to_string(), "k-2".to_string())].into()) }).unwrap();
    assert_eq!(update_details_for(&s, &asked(&named, &[("service", "https://api.stripe.com")]), "builder", Some(OWN)).unwrap().held.len(), 1);
    update_details_approved(&s, &asked(&named, &[("service", "https://api.stripe.com")]), "builder", Some(OWN)).unwrap();
    assert_eq!(fields(&s, &named).get("service").map(String::as_str), Some("https://api.stripe.com"));
}
