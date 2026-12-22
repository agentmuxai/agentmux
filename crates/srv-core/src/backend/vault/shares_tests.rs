// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::vault::VaultRow;
use crate::backend::vault::vaults::{self, VaultAgents};
use crate::backend::vault::{create_in, seal, signins, NewEntry, Parts};

const SITE_URL: &str = "https://intranet.example.com";
/// Agent "pulp"'s own browser profile and its permanent uid.
const PULP_PROFILE: &str = "profile:agent-pulp-0123abcd";
const PULP: &str = "uid-pulp-0001";
const OTHER: &str = "uid-other-0002";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn login_in(s: &Store, vault: &str, extra: &[(&str, &str)]) -> String {
    let mut fields: BTreeMap<String, String> = [("username", "alex"), ("site", SITE_URL)].map(|(k, v)| (k.to_string(), v.to_string())).into();
    fields.extend(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())));
    let entry = NewEntry { kind: "login".into(), label: "Intranet".into(), fields, tags: vec![], parts: Parts([("password".to_string(), "pw".to_string())].into()) };
    create_in(s, entry, vault).unwrap()
}

fn login(s: &Store) -> String {
    login_in(s, "personal", &[])
}

fn fields(s: &Store, id: &str) -> BTreeMap<String, String> {
    fields_of(&s.vault_get(id).unwrap().unwrap())
}

fn offered(s: &Store, agent: &str, own: Option<&str>) -> Vec<String> {
    signins::offered_for_agent(s, PULP_PROFILE, &[SITE_URL.to_string()], agent, own).unwrap().into_iter().map(|f| f.0).collect()
}

fn always_key(uid: &str) -> String {
    format!("{}{PULP_PROFILE}|{SITE_URL}", grant_prefix(uid))
}

fn grant(s: &Store, id: &str, key: &str) {
    s.vault_grant_add(id, key, 1, s.vault_get(id).unwrap().unwrap().created_at).unwrap();
}

#[test]
fn a1_a_share_leaves_profile_site_and_vault_as_they_were() {
    let s = store();
    let id = login(&s);
    let before = s.vault_get(&id).unwrap().unwrap();
    assert!(add(&s, &id, PULP).unwrap());
    assert!(!add(&s, &id, PULP).unwrap(), "sharing twice changes nothing");
    let after = s.vault_get(&id).unwrap().unwrap();
    let (was, now) = (fields_of(&before), fields_of(&after));
    for kept in ["site", "profile", "username"] {
        assert_eq!(was.get(kept), now.get(kept), "{kept} is as it was");
    }
    assert_eq!(after.vault_id, before.vault_id, "the Vault is as it was");
    assert_eq!(after.sealed, before.sealed, "the secret is not touched");
    assert_eq!(listed(&now), [PULP]);
}

#[test]
fn a1_only_a_login_saved_for_a_site_can_be_shared_and_only_by_a_real_uid() {
    let s = store();
    let id = login(&s);
    for bad in ["", "a,b", "two words", "../x", &"u".repeat(65)] {
        assert!(add(&s, &id, bad).is_err(), "{bad:?} names no agent");
    }
    let key = create_in(&s, NewEntry { kind: "api-key".into(), label: "Key".into(), fields: BTreeMap::new(), tags: vec![], parts: Parts([("value".to_string(), "v".to_string())].into()) }, "personal").unwrap();
    assert!(add(&s, &key, PULP).unwrap_err().contains("only a login"));
    let http = login_in(&s, "personal", &[("realm", "Admin")]);
    assert!(add(&s, &http, PULP).unwrap(), "a sign-in for a site's HTTP prompt is shared too (A11)");
}

#[test]
fn a3_every_agent_names_each_agent_and_a_named_one_only_itself() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    assert!(names(&fields(&s, &id), PULP));
    assert!(!names(&fields(&s, &id), OTHER));
    add(&s, &id, EVERY_AGENT).unwrap();
    assert!(names(&fields(&s, &id), OTHER));
    assert!(!names(&fields(&s, &id), ""), "an empty uid is no agent");
}

#[test]
fn a4_a_shared_login_is_offered_in_the_agents_own_profile_tab_only() {
    let s = store();
    let id = login(&s);
    assert!(offered(&s, "pulp", Some(PULP)).is_empty(), "an unshared Personal login is not offered, even in its own profile");
    add(&s, &id, PULP).unwrap();
    assert_eq!(offered(&s, "pulp", Some(PULP)), [id.clone()]);
    assert!(offered(&s, "pulp", None).is_empty(), "no uid is given for another profile's tab or an Incognito one");
    assert!(offered(&s, "other", Some(OTHER)).is_empty(), "another agent's own profile is not offered what is shared with pulp");
    // The key button the person presses is as before: Personal's tabs, their own logins.
    assert_eq!(signins::offered_for(&s, "personal", &[SITE_URL.to_string()]).unwrap().len(), 1);
    assert!(signins::offered_for(&s, PULP_PROFILE, &[SITE_URL.to_string()]).unwrap().is_empty(), "a share adds nothing to what a person is offered");
}

#[test]
fn a4_a_share_is_for_the_page_it_is_saved_for_and_not_a_refused_or_unconfirmed_login() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    assert!(signins::offered_for_agent(&s, PULP_PROFILE, &["https://elsewhere.example.net".to_string()], "pulp", Some(PULP)).unwrap().is_empty());
    let row = s.vault_get(&id).unwrap().unwrap();
    let refused = VaultRow { tags: serde_json::to_string(&[signins::REFUSED]).unwrap(), ..row.clone() };
    assert!(s.vault_update_kept(&refused, &row.sealed, &row.fields, None).unwrap());
    assert!(offered(&s, "pulp", Some(PULP)).is_empty(), "the site refused it");
}

#[test]
fn a5_a_login_in_a_vault_the_agent_may_not_use_is_not_offered_shared_or_not() {
    let s = store();
    let closed = vaults::create(&s, "Work", VaultAgents::Named(vec!["builder".into()])).unwrap();
    let id = login_in(&s, &closed.id, &[]);
    add(&s, &id, PULP).unwrap();
    assert!(offered(&s, "pulp", Some(PULP)).is_empty(), "the Vault is closed to pulp");
    assert_eq!(offered(&s, "builder", Some(PULP)), [id], "open to the agent it is named for");
}

#[test]
fn a7_removing_a_share_ends_the_always_under_it_and_only_that_agents() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    add(&s, &id, OTHER).unwrap();
    grant(&s, &id, &always_key(PULP));
    grant(&s, &id, &always_key(OTHER));
    assert!(remove(&s, &id, PULP).unwrap());
    assert!(!s.vault_grant_check(&id, &always_key(PULP)).unwrap(), "pulp's Always ended with its share");
    assert!(s.vault_grant_check(&id, &always_key(OTHER)).unwrap(), "another agent's stays");
    assert_eq!(listed(&fields(&s, &id)), [OTHER]);
    assert!(!remove(&s, &id, PULP).unwrap(), "removing twice is no error and changes nothing");
}

#[test]
fn a7_removing_every_agent_ends_the_always_of_those_not_named() {
    let s = store();
    let id = login(&s);
    add(&s, &id, EVERY_AGENT).unwrap();
    add(&s, &id, PULP).unwrap();
    grant(&s, &id, &always_key(PULP));
    grant(&s, &id, &always_key(OTHER));
    remove(&s, &id, EVERY_AGENT).unwrap();
    assert!(s.vault_grant_check(&id, &always_key(PULP)).unwrap(), "pulp is still named");
    assert!(!s.vault_grant_check(&id, &always_key(OTHER)).unwrap());
}

#[test]
fn a9_a_deleted_agent_loses_its_shares_and_always_and_the_entry_stays() {
    let s = store();
    let (one, two) = (login(&s), login_in(&s, "personal", &[("site", "https://other.example.com")]));
    add(&s, &one, PULP).unwrap();
    add(&s, &one, OTHER).unwrap();
    add(&s, &two, PULP).unwrap();
    grant(&s, &one, &always_key(PULP));
    grant(&s, &one, &always_key(OTHER));
    assert_eq!(forget_agent(&s, PULP).unwrap(), 2);
    assert_eq!(listed(&fields(&s, &one)), [OTHER], "the other agent's share stays");
    assert!(!fields(&s, &two).contains_key(SHARED), "the last name goes and so does the field");
    assert!(!s.vault_grant_check(&one, &always_key(PULP)).unwrap());
    assert!(s.vault_grant_check(&one, &always_key(OTHER)).unwrap());
    assert!(s.vault_get(&one).unwrap().is_some() && s.vault_get(&two).unwrap().is_some(), "the entries are not deleted");
}

#[test]
fn a9_deleting_the_entry_takes_its_shares_with_it() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    crate::backend::vault::delete(&s, &id).unwrap();
    assert!(s.vault_get(&id).unwrap().is_none());
    assert!(signins::offered_for_agent(&s, PULP_PROFILE, &[SITE_URL.to_string()], "pulp", Some(PULP)).unwrap().is_empty());
}

#[test]
fn a10_a_share_names_the_uid_so_a_new_agent_with_the_old_name_gets_none() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    // pulp renamed: the uid is the same, the share holds.
    assert_eq!(offered(&s, "pulp-renamed", Some(PULP)), [id.clone()]);
    // pulp deleted and another agent made with the name "pulp": a different uid.
    forget_agent(&s, PULP).unwrap();
    assert!(offered(&s, "pulp", Some("uid-pulp-9999")).is_empty());
}

#[test]
fn a_share_is_shown_to_the_agent_as_shared_with_you_and_never_with_whom() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    add(&s, &id, OTHER).unwrap();
    let mine = crate::backend::vault::list_for_agent_as(&s, Some("pulp"), Some(PULP)).unwrap();
    assert!(mine[0].shared_with_you);
    assert!(!crate::backend::vault::list_for_agent_as(&s, Some("nobody"), Some("uid-nobody")).unwrap()[0].shared_with_you);
    assert!(!crate::backend::vault::list_for_agent(&s, Some("pulp")).unwrap()[0].shared_with_you, "without a uid nothing is said");
    let key = seal::key(false);
    let shown = crate::backend::vault::inspect::show_as(&s, &id, (Some("pulp"), Some(PULP)), &key, chrono::NaiveDate::from_ymd_opt(2026, 11, 16).unwrap()).unwrap();
    assert!(shown.shared_with_you);
    let said = format!("{shown:?}{}", serde_json::to_string(&mine).unwrap());
    assert!(!said.contains(OTHER) && !said.contains(PULP), "who it is shared with is never in what an agent reads: {said}");
}

#[test]
fn a8_the_history_names_no_agent_to_an_agent_that_reads_it() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    add(&s, &id, OTHER).unwrap();
    remove(&s, &id, OTHER).unwrap();
    for asker in [crate::backend::vault::history::Asker::Agent(Some("pulp")), crate::backend::vault::history::Asker::Agent(None), crate::backend::vault::history::Asker::Person] {
        let said = format!("{:?}", crate::backend::vault::history::history_for(&s, &id, asker, 50).unwrap());
        assert!(said.contains("shared") && !said.contains(PULP) && !said.contains(OTHER), "{asker:?}: {said}");
    }
}

#[test]
fn a1_an_edit_of_the_entry_leaves_who_it_is_shared_with_as_it_is_and_a_new_entry_cannot_name_one() {
    use crate::backend::vault::EntryChange;
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    let row = s.vault_get(&id).unwrap().unwrap();
    // The pane sends the whole field map back; a person's edit that drops or changes `shared` does not change it.
    for shared in [None, Some("*"), Some(OTHER)] {
        let mut f = fields_of(&row);
        f.remove(SHARED);
        if let Some(v) = shared {
            f.insert(SHARED.to_string(), v.to_string());
        }
        f.insert("username".into(), "sam".into());
        crate::backend::vault::update(&s, EntryChange { id: id.clone(), label: row.label.clone(), fields: f, tags: vec![], parts: Parts::default(), clear: vec![] }).unwrap();
        assert_eq!(listed(&fields(&s, &id)), [PULP], "{shared:?}");
    }
    assert_eq!(fields(&s, &id)["username"], "sam", "the rest of the edit applied");
    // An entry that has none can't be given one by an edit either.
    let plain = login_in(&s, "personal", &[("site", "https://plain.example.com")]);
    let mut f = fields(&s, &plain);
    f.insert(SHARED.to_string(), "*".into());
    crate::backend::vault::update(&s, EntryChange { id: plain.clone(), label: "Intranet".into(), fields: f, tags: vec![], parts: Parts::default(), clear: vec![] }).unwrap();
    assert!(!fields(&s, &plain).contains_key(SHARED));
    let made = NewEntry { kind: "login".into(), label: "New".into(), fields: [("site", SITE_URL), ("shared", "*")].map(|(k, v)| (k.to_string(), v.to_string())).into(), tags: vec![], parts: Parts([("password".to_string(), "pw".to_string())].into()) };
    assert!(create_in(&s, made, "personal").unwrap_err().contains("after it is saved"));
}

#[test]
fn a7_a_share_made_again_asks_again() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    grant(&s, &id, &always_key(PULP));
    remove(&s, &id, PULP).unwrap();
    // An "Always" answered while the share was being removed lands after the removal ended the others.
    grant(&s, &id, &always_key(PULP));
    add(&s, &id, PULP).unwrap();
    assert!(!s.vault_grant_check(&id, &always_key(PULP)).unwrap(), "the new share starts by asking");
    // The same for every agent.
    grant(&s, &id, &always_key(OTHER));
    add(&s, &id, EVERY_AGENT).unwrap();
    assert!(!s.vault_grant_check(&id, &always_key(OTHER)).unwrap());
}

#[test]
fn a2_generate_cannot_make_a_login_that_is_already_shared() {
    use crate::backend::vault::{generate_entry, GenerateRequest};
    let s = store();
    for shared in ["uid-pulp-0001", "*"] {
        let req = GenerateRequest {
            kind: "login".into(),
            label: "Made by an agent".into(),
            why: "an account for the staging site".into(),
            reason: None,
            fields: [("site", SITE_URL), ("shared", shared)].map(|(k, v)| (k.to_string(), v.to_string())).into(),
            rules: Default::default(),
            expires: None,
            vault: None,
        };
        let why = generate_entry(&s, req, "pulp").unwrap_err();
        assert!(why.contains("the person sets it in the Vault pane"), "{why}");
    }
    assert!(s.vault_list().unwrap().is_empty(), "nothing was made");
}

const FILE_PASS: &str = "correct horse battery staple example";

fn vault_file(dir: &tempfile::TempDir, json: &str) -> std::path::PathBuf {
    let path = dir.path().join("in.vault");
    let mut out = Vec::new();
    let mut w = age::Encryptor::with_user_passphrase(age::secrecy::SecretString::from(FILE_PASS.to_string())).wrap_output(&mut out).unwrap();
    std::io::Write::write_all(&mut w, json.as_bytes()).unwrap();
    w.finish().unwrap();
    std::fs::write(&path, out).unwrap();
    path
}

#[test]
fn a2_an_import_never_carries_a_share_in_and_a_replaced_login_keeps_its_own() {
    use crate::backend::vault::transfer::{commit, inspect, Duplicates};
    let s = store();
    let dir = tempfile::tempdir().unwrap();
    // A file from another computer: its logins name that computer's agents.
    let file = |site: &str, shared: &str| {
        format!(r#"{{"format":"agentmux-vault","version":1,"exported_at":0,"entries":[{{"kind":"login","label":"Imported","fields":{{"site":"{site}","username":"alex","shared":"{shared}"}},"parts":{{"password":"pw-from-the-file"}}}}]}}"#)
    };
    // A new login: it comes in unshared.
    let preview = inspect(&s, &vault_file(&dir, &file("https://new.example.com", "*")), Some(FILE_PASS)).unwrap();
    assert_eq!(commit(&s, &preview.token, Duplicates::Skip, "personal").unwrap().added, 1);
    let new = s.vault_list().unwrap().into_iter().find(|r| fields_of(r).get("site").map(String::as_str) == Some("https://new.example.com")).unwrap();
    assert!(!fields_of(&new).contains_key(SHARED), "the file's share did not land");
    // A duplicate replaced by the file: the person's own share stays as it was.
    let mine = login(&s);
    add(&s, &mine, PULP).unwrap();
    let preview = inspect(&s, &vault_file(&dir, &file(SITE_URL, "uid-from-another-computer")), Some(FILE_PASS)).unwrap();
    assert_eq!(commit(&s, &preview.token, Duplicates::Replace, "personal").unwrap().replaced, 1);
    assert_eq!(listed(&fields(&s, &mine)), [PULP], "kept its own, and took none of the file's");
    // A duplicate of a login that was never shared stays unshared.
    let plain = login_in(&s, "personal", &[("site", "https://plain.example.com")]);
    let preview = inspect(&s, &vault_file(&dir, &file("https://plain.example.com", "*")), Some(FILE_PASS)).unwrap();
    commit(&s, &preview.token, Duplicates::Replace, "personal").unwrap();
    assert!(!fields(&s, &plain).contains_key(SHARED));
}

#[test]
fn a2_restoring_an_earlier_value_leaves_who_it_is_shared_with_as_it_is() {
    use crate::backend::vault::{update, versions, EntryChange};
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    let row = s.vault_get(&id).unwrap().unwrap();
    update(&s, EntryChange { id: id.clone(), label: row.label.clone(), fields: fields_of(&row), tags: vec![], parts: Parts([("password".to_string(), "pw-two".to_string())].into()), clear: vec![] }).unwrap();
    let earlier = versions::list(&s, &id).unwrap().into_iter().find(|v| v.state == "previous").expect("the old value is kept").seq;
    versions::restore(&s, &id, earlier).unwrap();
    assert_eq!(listed(&fields(&s, &id)), [PULP]);
}

/// Takes entry `id`'s site away, as the person's edit of it can: it is then no login a share can be made of.
fn without_site(s: &Store, id: &str) {
    let row = s.vault_get(id).unwrap().unwrap();
    let mut f = fields_of(&row);
    f.remove("site");
    let changed = VaultRow { fields: serde_json::to_string(&f).unwrap(), ..row.clone() };
    assert!(s.vault_update_kept(&changed, &row.sealed, &row.fields, None).unwrap());
}

#[test]
fn a7_a_share_can_be_removed_whatever_the_login_has_become() {
    let s = store();
    let (one, two) = (login(&s), login_in(&s, "personal", &[("site", "https://second.example.com")]));
    add(&s, &one, PULP).unwrap();
    add(&s, &two, PULP).unwrap();
    grant(&s, &one, &always_key(PULP));
    grant(&s, &two, &always_key(PULP));
    without_site(&s, &one);
    assert!(add(&s, &one, OTHER).is_err(), "no new share of it");
    // The share it has is still removed, and its Always goes with it.
    assert!(remove(&s, &one, PULP).unwrap());
    assert!(!s.vault_grant_check(&one, &always_key(PULP)).unwrap());
    // A deleted agent: the entry that can't be shared any more does not stop the others.
    add(&s, &two, OTHER).unwrap();
    without_site(&s, &two);
    let (three, four) = (login_in(&s, "personal", &[("site", "https://third.example.com")]), login_in(&s, "personal", &[("site", "https://fourth.example.com")]));
    add(&s, &three, PULP).unwrap();
    add(&s, &four, PULP).unwrap();
    grant(&s, &four, &always_key(PULP));
    assert_eq!(forget_agent(&s, PULP).unwrap(), 3);
    for id in [&two, &three, &four] {
        assert!(!listed(&fields(&s, id)).contains(&PULP.to_string()), "{id}");
    }
    assert_eq!(listed(&fields(&s, &two)), [OTHER], "another agent's share stays");
    assert!(!s.vault_grant_check(&four, &always_key(PULP)).unwrap());
}

#[test]
fn a7_a_stale_share_write_is_refused_so_a_removed_share_stays_removed() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    // One change reads the entry; before it writes, another removes PULP and a third adds OTHER.
    let stale = s.vault_get(&id).unwrap().unwrap();
    assert!(remove(&s, &id, PULP).unwrap());
    assert!(add(&s, &id, OTHER).unwrap());
    let mut f = fields_of(&stale);
    f.insert(SHARED.into(), format!("{PULP},{OTHER}"));
    let wrote = s.vault_set_fields_if(&stale.id, stale.created_at, &stale.sealed, &stale.fields, &serde_json::to_string(&f).unwrap(), now_ms()).unwrap();
    assert!(!wrote, "the write that read the old fields does not land");
    assert_eq!(listed(&fields(&s, &id)), [OTHER], "the removed share did not come back");
    // It writes only the fields: the label and the tags stay as another edit left them.
    let now = s.vault_get(&id).unwrap().unwrap();
    assert!(s.vault_set_fields_if(&now.id, now.created_at, &now.sealed, &now.fields, &now.fields, now_ms()).unwrap());
    assert_eq!(s.vault_get(&id).unwrap().unwrap().label, now.label);
}

#[test]
fn a7_overlapping_share_changes_all_land() {
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    for round in 0..20 {
        let other = format!("uid-extra-{round:04}");
        std::thread::scope(|t| {
            let (a, b) = (t.spawn(|| remove(&s, &id, PULP)), t.spawn(|| add(&s, &id, &other)));
            a.join().unwrap().unwrap();
            b.join().unwrap().unwrap();
        });
        let list = listed(&fields(&s, &id));
        assert!(!list.contains(&PULP.to_string()), "round {round}: the removed share stayed removed: {list:?}");
        assert!(list.contains(&other), "round {round}: the added share is there: {list:?}");
        add(&s, &id, PULP).unwrap();
        remove(&s, &id, &other).unwrap();
    }
}

#[test]
fn a9_deleting_the_agents_own_browser_profile_removes_its_shares_and_always() {
    let s = store();
    let (one, two) = (login(&s), login_in(&s, "personal", &[("site", "https://second.example.com")]));
    add(&s, &one, PULP).unwrap();
    add(&s, &one, OTHER).unwrap();
    add(&s, &two, PULP).unwrap();
    grant(&s, &one, &always_key(PULP));
    grant(&s, &two, &always_key(PULP));
    // The person's own profile going leaves every share as it is.
    signins::profile_deleted(&s, "p-0123456789ab", "Work", true, None).unwrap();
    assert_eq!(listed(&fields(&s, &one)), [PULP, OTHER]);
    assert!(s.vault_grant_check(&one, &always_key(PULP)).unwrap());
    // The agent's own profile going takes its shares and its Always, and nobody else's.
    signins::profile_deleted(&s, "agent-pulp-0123abcd", "pulp", true, Some(PULP)).unwrap();
    assert_eq!(listed(&fields(&s, &one)), [OTHER], "another agent's share stays");
    assert!(listed(&fields(&s, &two)).is_empty());
    assert!(!s.vault_grant_check(&one, &always_key(PULP)).unwrap());
    assert!(!s.vault_grant_check(&two, &always_key(PULP)).unwrap());
    // The profile made for it next starts with nothing shared.
    assert!(offered(&s, PULP, Some(PULP)).is_empty());
}

/// Runs `writer` (something else that writes a login) and the removal of PULP's share of it at the same time, over
/// 40 fresh logins: whichever lands first, the share and its Always stay gone. `in_profile` makes each login one of
/// a browser profile's own, as the sign-ins of a deleted profile are.
fn a_removed_share_stays_removed_beside(in_profile: bool, writer: impl Fn(&Store, &str, usize) + Sync) {
    let s = store();
    for round in 0..40 {
        let site = format!("https://race{round}.example.com");
        let profile = format!("profile:p-{round:012x}");
        let mut extra = vec![("site", site.as_str())];
        if in_profile {
            extra.push(("profile", profile.as_str()));
        }
        let id = login_in(&s, "personal", &extra);
        add(&s, &id, PULP).unwrap();
        grant(&s, &id, &always_key(PULP));
        std::thread::scope(|t| {
            let w = t.spawn(|| writer(&s, &id, round));
            let r = t.spawn(|| remove(&s, &id, PULP));
            w.join().unwrap();
            assert!(r.join().unwrap().unwrap(), "round {round}: the share was there to remove");
        });
        let list = listed(&fields(&s, &id));
        assert!(!list.contains(&PULP.to_string()), "round {round}: the removed share came back: {list:?}");
        assert!(!s.vault_grant_check(&id, &always_key(PULP)).unwrap(), "round {round}: its Always is gone");
    }
}

#[test]
fn a7_an_edit_beside_a_removal_leaves_the_share_removed() {
    use crate::backend::vault::{update, EntryChange};
    a_removed_share_stays_removed_beside(false, |s, id, round| {
        let row = s.vault_get(id).unwrap().unwrap();
        let parts = Parts([("password".to_string(), format!("pw-{round}"))].into());
        // Refused with "changed while you were editing it" or saved: never a save that brings the share back.
        let _ = update(s, EntryChange { id: id.to_string(), label: "Renamed".into(), fields: fields_of(&row), tags: vec![], parts, clear: vec![] });
    });
}

#[test]
fn a7_the_site_refusing_a_sign_in_beside_a_removal_leaves_the_share_removed() {
    a_removed_share_stays_removed_beside(false, |s, id, round| {
        let space = signins::Space { profile: signins::PERSONAL.to_string(), origin: format!("https://race{round}.example.com"), realm: String::new(), proxy: false };
        assert!(signins::find(s, &space).unwrap().is_some_and(|(r, _)| r.id == id), "the sign-in is the one found");
        signins::refused(s, &space).unwrap();
    });
}

#[test]
fn a7_moving_a_sign_in_to_personal_beside_a_removal_leaves_the_share_removed() {
    a_removed_share_stays_removed_beside(true, |s, id, round| {
        signins::profile_deleted(s, &format!("p-{round:012x}"), "Work", true, None).unwrap();
        assert_eq!(fields(s, id).get("profile").map(String::as_str), Some(signins::PERSONAL), "the sign-in moved");
    });
}

#[test]
fn a7_an_agents_edit_of_the_details_beside_a_removal_leaves_the_share_removed() {
    use crate::backend::vault::inspect::{update_details, UpdateRequest};
    let ask = |id: &str, label: String| UpdateRequest { id: id.to_string(), label: Some(label), fields: BTreeMap::new(), tags: None, reason: Some("rename it".into()), pane: String::new() };
    // On its own the agent's edit goes through, so the race below is a real one.
    let s = store();
    assert!(update_details(&s, &ask(&login(&s), "Intranet again".into()), "builder").is_ok());
    a_removed_share_stays_removed_beside(false, |s, id, round| {
        let _ = update_details(s, &ask(id, format!("Intranet {round}")), "builder");
    });
}

/// Every write of an entry's fields from an older read is refused once the fields changed, so none of the writers
/// above (and a capture or an import's replacement, which write through these) can bring a removed share back.
#[test]
fn a7_each_write_path_refuses_what_was_read_before_the_share_was_removed() {
    use crate::backend::storage::vault_versions::CaptureWrite;
    let s = store();
    let id = login(&s);
    add(&s, &id, PULP).unwrap();
    let stale = s.vault_get(&id).unwrap().unwrap();
    assert!(remove(&s, &id, PULP).unwrap());
    let edited = VaultRow { label: "Edited".into(), updated_at: stale.updated_at + 1, ..stale.clone() };
    assert!(!s.vault_update_kept(&edited, &stale.sealed, &stale.fields, None).unwrap(), "an edit");
    let replaced = CaptureWrite::Replace { row: VaultRow { updated_at: stale.updated_at + 1, ..stale.clone() }, was: stale.sealed.clone(), was_fields: stale.fields.clone(), kept: None };
    assert!(!s.vault_capture_commit(&[replaced]).unwrap(), "a capture's replacement");
    assert!(listed(&fields(&s, &id)).is_empty(), "the removed share stayed removed");
    // Written from the fields as they are now, the same writes land.
    let now = s.vault_get(&id).unwrap().unwrap();
    assert!(s.vault_update_kept(&VaultRow { label: "Edited".into(), updated_at: now.updated_at + 1, ..now.clone() }, &now.sealed, &now.fields, None).unwrap());
}

#[test]
fn a_refused_sign_in_names_the_part_that_failed() {
    let s = store();
    let id = login(&s);
    let why = |tab: &str, origins: &[&str], own: Option<&str>, uid: Option<&str>| {
        let origins: Vec<String> = origins.iter().map(|o| o.to_string()).collect();
        signins::why_not_offered(&s, &id, tab, &origins, "pulp", own, uid)
    };
    assert!(why("personal", &[], None, None).unwrap().contains("has not shown AgentMux a sign-in form"), "no form seen: a stale or loading tab");
    assert!(why("personal", &["https://elsewhere.example.net"], None, None).unwrap().contains("site does not match"), "the page is of another site");
    assert!(why("personal", &[SITE_URL], None, Some(PULP)).is_none(), "the tab is the profile the login is saved for: nothing to name");
    assert!(why("profile:another-0001", &[SITE_URL], None, Some(PULP)).unwrap().contains("saved for another browser profile"), "not shared, another profile's tab");
    add(&s, &id, PULP).unwrap();
    assert!(why("profile:another-0001", &[SITE_URL], None, Some(PULP)).unwrap().contains("not your own browser profile"), "shared, but the tab is not the agent's own profile");
    assert!(why(PULP_PROFILE, &[SITE_URL], Some(PULP), Some(PULP)).is_none(), "shared and in its own profile: it is offered, so nothing to name");
    assert!(signins::why_not_offered(&s, "no-such-entry", PULP_PROFILE, &[SITE_URL.to_string()], "pulp", Some(PULP), Some(PULP)).is_none());
}
