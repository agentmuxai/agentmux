// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::Mutex;

use super::super::{create, list_for_pane, seal, versions, EntryChange, NewEntry, Parts};
use super::*;
use crate::identity::browser_credential_store::BrowserCredential;

const WORK: &str = "profile:p-0123456789ab";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn space(profile: &str, realm: &str) -> Space {
    Space { profile: profile.into(), origin: "https://intranet.example.com".into(), realm: realm.into(), proxy: false }
}

fn password(s: &Store, sp: &Space) -> String {
    fill(s, sp).unwrap().map(|(_, p)| p.to_string()).unwrap_or_default()
}

fn fields(s: &Store, id: &str) -> BTreeMap<String, String> {
    fields_of(&s.vault_get(id).unwrap().unwrap())
}

#[test]
fn a_tab_keeps_sign_ins_under_its_profile_and_incognito_keeps_none() {
    assert_eq!(profile_for_tab(None).as_deref(), Some(PERSONAL));
    assert_eq!(profile_for_tab(Some(WORK)).as_deref(), Some(WORK));
    assert_eq!(profile_for_tab(Some("incognito:aaaaaaaa-1111")), None);
    assert_eq!(profile_for_tab(Some("profile:Not An Id")), None);
}

#[test]
fn a_saved_http_sign_in_is_a_login_offered_only_in_its_profile_realm_and_kind() {
    let s = store();
    let id = save(&s, &space(PERSONAL, "Admin"), "alex", "correct horse").unwrap();
    let f = fields(&s, &id);
    assert_eq!((f["site"].as_str(), f["realm"].as_str(), f["profile"].as_str(), f["username"].as_str()), ("https://intranet.example.com", "Admin", PERSONAL, "alex"));
    assert_eq!(s.vault_get(&id).unwrap().unwrap().label, "intranet.example.com (Admin)");
    assert_eq!(find(&s, &space(PERSONAL, "Admin")).unwrap().map(|(_, u)| u).as_deref(), Some("alex"));
    assert!(find(&s, &space(WORK, "Admin")).unwrap().is_none(), "another profile's tab isn't offered it");
    assert!(find(&s, &space(PERSONAL, "Other")).unwrap().is_none(), "nor another realm");
    assert!(find(&s, &Space { proxy: true, ..space(PERSONAL, "Admin") }).unwrap().is_none(), "nor the proxy's prompt");
}

#[test]
fn saving_again_replaces_the_password_and_keeps_the_old_one_as_a_version() {
    let s = store();
    let sp = space(PERSONAL, "");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    assert_eq!(save(&s, &sp, "alex", "correct horse").unwrap(), id);
    assert!(versions::list(&s, &id).unwrap().is_empty(), "the same password again changes nothing");
    assert_eq!(save(&s, &sp, "alex", "battery staple").unwrap(), id);
    assert_eq!(password(&s, &sp), "battery staple");
    assert_eq!(versions::list(&s, &id).unwrap().len(), 1);
}

#[test]
fn another_user_gets_an_entry_of_its_own_and_the_newest_is_offered() {
    let s = store();
    let sp = space(PERSONAL, "");
    let a = save(&s, &sp, "alex", "correct horse").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    let b = save(&s, &sp, "sam", "battery staple").unwrap();
    assert_ne!(a, b);
    assert_eq!(fill(&s, &sp).unwrap().map(|(u, _)| u).as_deref(), Some("sam"));
}

#[test]
fn a_refused_sign_in_is_kept_but_not_offered_until_a_new_password_is_saved() {
    let s = store();
    let sp = space(PERSONAL, "");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    refused(&s, &sp).unwrap();
    assert!(s.vault_get(&id).unwrap().is_some(), "it may be the person's only copy");
    assert!(find(&s, &sp).unwrap().is_none());
    assert_eq!(save(&s, &sp, "alex", "battery staple").unwrap(), id);
    assert_eq!(password(&s, &sp), "battery staple");
    assert!(!s.vault_get(&id).unwrap().unwrap().tags.contains(REFUSED));
}

#[test]
fn an_approved_sign_in_stays_until_deny_a_new_password_or_a_refusal() {
    let s = store();
    let sp = space(PERSONAL, "Admin");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    let row = || s.vault_get(&id).unwrap().unwrap();
    assert!(!approved_use(&row()));
    approve_use(&s, &sp).unwrap();
    assert!(approved_use(&row()));
    assert!(!row().tags.contains("correct horse"));
    assert_eq!(save(&s, &sp, "alex", "correct horse").unwrap(), id);
    assert!(approved_use(&row()), "the same password keeps the yes");
    forget_use(&s, &sp).unwrap();
    assert!(!approved_use(&row()));
    approve_use(&s, &sp).unwrap();
    save(&s, &sp, "alex", "battery staple").unwrap();
    assert!(!approved_use(&row()), "a new password drops the yes");
    approve_use(&s, &sp).unwrap();
    refused(&s, &sp).unwrap();
    assert!(!row().tags.contains(APPROVED_USE));
    assert!(row().tags.contains(REFUSED));
}

#[test]
fn replacing_the_password_from_the_vault_drops_a_remembered_yes() {
    let s = store();
    let sp = space(PERSONAL, "Admin");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    approve_use(&s, &sp).unwrap();
    let row = s.vault_get(&id).unwrap().unwrap();
    super::super::update(
        &s,
        EntryChange {
            id: id.clone(),
            label: row.label.clone(),
            fields: fields_of(&row),
            tags: tags_of(&row),
            parts: Parts([("password".to_string(), "battery staple".to_string())].into()),
            clear: Vec::new(),
        },
    )
    .unwrap();
    assert_eq!(password(&s, &sp), "battery staple");
    assert!(!approved_use(&s.vault_get(&id).unwrap().unwrap()));
    approve_use(&s, &sp).unwrap();
    let row = s.vault_get(&id).unwrap().unwrap();
    super::super::update(
        &s,
        EntryChange {
            id: id.clone(),
            label: "Renamed".into(),
            fields: fields_of(&row),
            tags: tags_of(&row),
            parts: Parts::default(),
            clear: Vec::new(),
        },
    )
    .unwrap();
    let kept = s.vault_get(&id).unwrap().unwrap();
    assert_eq!(kept.label, "Renamed");
    assert!(approved_use(&kept), "a label edit keeps the yes");
}

#[test]
fn a_sign_in_is_logged_and_noted_as_a_use_without_the_password() {
    let s = store();
    let sp = space(PERSONAL, "");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    assert_eq!(password(&s, &sp), "correct horse");
    let log = super::super::activity(&s, 10).unwrap();
    assert_eq!((log[0].action.as_str(), log[0].target.as_str()), (SIGNED_IN, "https://intranet.example.com"));
    assert!(!serde_json::to_string(&log).unwrap().contains("correct horse"));
    assert!(s.vault_get(&id).unwrap().unwrap().last_used_at > 0);
}

fn login(site: Option<&str>, profile: Option<&str>) -> NewEntry {
    let mut fields = BTreeMap::from([("username".to_string(), "alex".to_string())]);
    if let Some(site) = site {
        fields.insert("site".into(), site.into());
    }
    if let Some(p) = profile {
        fields.insert("profile".into(), p.into());
    }
    NewEntry { kind: "login".into(), label: "Intranet".into(), fields, tags: vec![], parts: Parts([("password".to_string(), "correct horse".to_string())].into()) }
}

#[test]
fn a_login_with_a_site_belongs_to_personal_unless_it_names_a_profile_and_one_without_a_site_to_none() {
    let s = store();
    let a = create(&s, login(Some("https://intranet.example.com"), None)).unwrap();
    assert_eq!(fields(&s, &a)["profile"], PERSONAL);
    let b = create(&s, login(Some("https://intranet.example.com"), Some(WORK))).unwrap();
    assert_eq!(fields(&s, &b)["profile"], WORK);
    let c = create(&s, login(None, Some(WORK))).unwrap();
    assert!(!fields(&s, &c).contains_key("profile"));
    assert!(create(&s, login(Some("https://intranet.example.com"), Some("incognito:aaaaaaaa-1111"))).unwrap_err().contains("isn't a browser profile"));
    let mut proxy = login(Some("https://intranet.example.com"), None);
    proxy.fields.insert("proxy".into(), "no".into());
    assert!(create(&s, proxy).is_err());
}

#[test]
fn a_deleted_profiles_sign_ins_move_to_personal_tagged_or_go_with_it() {
    let s = store();
    let moved = save(&s, &space(WORK, ""), "alex", "correct horse").unwrap();
    save(&s, &space(PERSONAL, ""), "sam", "battery staple").unwrap();
    assert_eq!(counts(&s).unwrap(), BTreeMap::from([("p-0123456789ab".to_string(), 1)]));

    assert_eq!(profile_deleted(&s, "p-0123456789ab", "Work", true, None).unwrap(), 1);
    assert_eq!(fields(&s, &moved)["profile"], PERSONAL);
    assert!(s.vault_get(&moved).unwrap().unwrap().tags.contains("from deleted profile Work"));
    assert!(counts(&s).unwrap().is_empty());
    assert_eq!(super::super::activity(&s, 1).unwrap()[0].action, "moved to Personal");

    let gone = save(&s, &space("profile:p-ffff", ""), "alex", "correct horse").unwrap();
    assert_eq!(profile_deleted(&s, "p-ffff", "Old", false, None).unwrap(), 1);
    assert!(s.vault_get(&gone).unwrap().is_none());
    assert_eq!(list_for_pane(&s).unwrap().0.len(), 2, "the others stay");
}

static DELETED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn old_load(identity: &str, origin: &str, _realm: &str, _proxy: bool) -> Result<Option<BrowserCredential>, String> {
    match origin {
        "https://moves.example.com" => Ok(Some(BrowserCredential { username: format!("{identity}-user"), password: "correct horse".into() })),
        "https://locked.example.com" => Err("the keychain is locked".into()),
        _ => Ok(None),
    }
}

fn old_delete(identity: &str, origin: &str, _realm: &str, _proxy: bool) -> Result<(), String> {
    DELETED.lock().unwrap().push(format!("{identity} {origin}"));
    Ok(())
}

#[test]
fn the_keychain_sign_ins_move_in_once_under_personal_tagged_to_check() {
    let s = store();
    for origin in ["https://moves.example.com", "https://locked.example.com", "https://gone.example.com"] {
        s.browser_signin_note("agent-account", origin, "Admin", false, "ag***", 10).unwrap();
    }
    assert_eq!(move_from(&s, old_load, old_delete), 1);
    let sp = Space { profile: PERSONAL.into(), origin: "https://moves.example.com".into(), realm: "Admin".into(), proxy: false };
    let (row, user) = find(&s, &sp).unwrap().unwrap();
    assert_eq!(user, "agent-account-user");
    assert!(row.tags.contains(FROM_KEYCHAIN));
    let deleted: Vec<String> = DELETED.lock().unwrap().iter().filter(|d| d.starts_with("agent-account ")).cloned().collect();
    assert_eq!(deleted, ["agent-account https://moves.example.com"], "only the one that moved leaves the keychain");
    let left: Vec<String> = s.browser_signins_saved().unwrap().into_iter().map(|r| r.1).collect();
    assert_eq!(left, ["https://locked.example.com"], "one the keychain couldn't read waits for the next start");
    assert_eq!(move_from(&s, old_load, old_delete), 0, "nothing moves twice");
}

#[test]
fn a_keychain_copy_never_replaces_what_the_vault_holds_for_that_user() {
    let s = store();
    let sp = Space { profile: PERSONAL.into(), origin: "https://moves.example.com".into(), realm: "Admin".into(), proxy: false };
    let id = save(&s, &sp, "later-user", "battery staple").unwrap();
    s.browser_signin_note("later", "https://moves.example.com", "Admin", false, "la***", 10).unwrap();
    assert_eq!(move_from(&s, old_load, old_delete), 1);
    assert!(DELETED.lock().unwrap().iter().any(|d| d == "later https://moves.example.com"), "its keychain copy still goes");
    assert_eq!(password(&s, &sp), "battery staple");
    assert!(versions::list(&s, &id).unwrap().is_empty());
    assert!(s.browser_signins_saved().unwrap().is_empty());
}

fn found(s: &Store, saved_site: &str, page: &str) -> bool {
    let id = create(s, login(Some(saved_site), None)).unwrap();
    // Written as the entry was before sites were stored in one form: no migration is needed for it to match.
    let row = s.vault_get(&id).unwrap().unwrap();
    let mut f = fields_of(&row);
    f.insert("site".into(), saved_site.into());
    s.vault_set_fields_if(&row.id, row.created_at, &row.sealed, &row.fields, &serde_json::to_string(&f).unwrap(), 1).unwrap();
    let origins = [page.to_string()];
    let offered = offered_for(s, PERSONAL, &origins).unwrap();
    let matched = find(s, &Space { profile: PERSONAL.into(), origin: page.into(), realm: String::new(), proxy: false }).unwrap().is_some();
    assert_eq!(offered.len() == 1, matched, "the form fill and the prompt fill agree for {saved_site} on {page}");
    if let Some((_, origin, _)) = offered.first() {
        assert_eq!(origin, page, "what is typed and logged names the page's origin");
    }
    matched
}

#[test]
fn a_login_matches_its_page_by_origin_whether_or_not_the_site_was_written_with_a_slash() {
    // With and without the slash, both ways round.
    assert!(found(&store(), "http://host.example:8080", "http://host.example:8080/"));
    assert!(found(&store(), "http://host.example:8080/", "http://host.example:8080"));
    // Upper-case scheme and host.
    assert!(found(&store(), "HTTPS://Intranet.Example.com", "https://intranet.example.com"));
    // A default port is no port; an explicit other port is another origin.
    assert!(found(&store(), "https://intranet.example.com:443", "https://intranet.example.com"));
    assert!(!found(&store(), "https://intranet.example.com:8443", "https://intranet.example.com"));
    // Another scheme is another origin.
    assert!(!found(&store(), "http://intranet.example.com", "https://intranet.example.com"));
    // A look-alike host is never matched.
    assert!(!found(&store(), "https://intranet.example.com.evil.test", "https://intranet.example.com"));
    assert!(!found(&store(), "https://intranet.example.com@evil.test", "https://intranet.example.com"));
    // A site with a path names its origin: matched, and no other host or port is.
    assert!(found(&store(), "https://intranet.example.com/login", "https://intranet.example.com"));
    assert!(!found(&store(), "https://intranet.example.com/login", "https://intranet.example.com:8443"));
}

#[test]
fn a_site_is_saved_in_one_form_when_it_is_only_an_origin_and_a_login_page_is_kept_as_typed() {
    let s = store();
    for (typed, kept) in [
        ("HTTPS://Intranet.Example.com:443/", "https://intranet.example.com"),
        ("http://host.example:8080/", "http://host.example:8080"),
        ("https://intranet.example.com", "https://intranet.example.com"),
        ("https://intranet.example.com/login", "https://intranet.example.com/login"),
    ] {
        let id = create(&s, login(Some(typed), None)).unwrap();
        assert_eq!(fields(&s, &id)["site"], kept, "{typed}");
    }
    // An edit goes through the same step.
    let id = create(&s, login(Some("https://intranet.example.com"), None)).unwrap();
    let row = s.vault_get(&id).unwrap().unwrap();
    let mut f = fields_of(&row);
    f.insert("site".into(), "https://Other.Example.com/".into());
    super::super::update(&s, super::super::EntryChange { id: id.clone(), label: row.label.clone(), fields: f, tags: vec![], parts: Parts::default(), clear: vec![] }).unwrap();
    assert_eq!(fields(&s, &id)["site"], "https://other.example.com");
}

#[test]
fn a_page_origin_with_a_slash_finds_a_site_saved_without_one() {
    let s = store();
    let id = create(&s, login(Some("https://intranet.example.com/"), None)).unwrap();
    // The site was saved without the slash (normalised) and the page shows it with one.
    assert!(offered_for(&s, PERSONAL, &["https://intranet.example.com/".to_string()]).unwrap().iter().any(|f| f.0 == id));
    assert!(same_site("https://intranet.example.com", "https://INTRANET.example.com/"));
}

#[test]
fn a_remembered_yes_is_listed_masked_until_it_is_forgotten() {
    let s = store();
    let sp = space(PERSONAL, "Admin");
    save(&s, &sp, "alex", "correct horse").unwrap();
    assert!(remembered(&s).unwrap().is_empty(), "a saved sign-in is not remembered until it is approved");
    approve_use(&s, &sp).unwrap();
    let proxy = Space { proxy: true, ..space(PERSONAL, "Admin") };
    save(&s, &proxy, "alex", "proxy secret").unwrap();
    approve_use(&s, &proxy).unwrap();
    let listed = remembered(&s).unwrap();
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].masked_username, "al***");
    assert_eq!(listed[0].profile, PERSONAL);
    assert_eq!(listed[0].realm, "Admin");
    assert!(!listed[0].proxy);
    assert!(listed[1].proxy);
    assert!(!format!("{listed:?}").contains("correct horse"));
    assert!(!format!("{listed:?}").contains("proxy secret"));
    assert!(!format!("{listed:?}").contains("alex"));
    assert_eq!(password(&s, &sp), "correct horse");
    forget_use(&s, &sp).unwrap();
    let left = remembered(&s).unwrap();
    assert_eq!(left.len(), 1);
    assert!(left[0].proxy);
}

#[test]
fn a_remembered_list_shows_the_sign_in_a_later_challenge_fills() {
    let s = store();
    let sp = space(PERSONAL, "Admin");
    let older = save(&s, &sp, "alex", "correct horse").unwrap();
    approve_use(&s, &sp).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    save(&s, &sp, "sam", "battery staple").unwrap();
    assert!(remembered(&s).unwrap().is_empty(), "the newer sign-in was not approved, so the next challenge asks");
    let other_box = Space { realm: "Other".into(), ..space(PERSONAL, "Admin") };
    let kept = save(&s, &other_box, "alex", "other secret").unwrap();
    approve_use(&s, &other_box).unwrap();
    assert_eq!(remembered(&s).unwrap().len(), 1);
    let spare = super::super::vaults::create(&s, "Spare", super::super::vaults::VaultAgents::None).unwrap();
    super::super::vaults::move_entry(&s, &kept, &spare.id).unwrap();
    assert!(remembered(&s).unwrap().is_empty(), "a yes in a Vault the profile does not use is not filled");
    forget_use(&s, &sp).unwrap();
    forget_use(&s, &other_box).unwrap();
    assert!(!approved_use(&s.vault_get(&older).unwrap().unwrap()));
    assert!(!approved_use(&s.vault_get(&kept).unwrap().unwrap()));
}

#[test]
fn a_save_from_a_page_can_be_undone_whether_it_made_the_entry_or_replaced_a_password() {
    let s = store();
    let sp = space(PERSONAL, "");
    // A new sign-in: Undo takes the entry away.
    let made = save_undoable(&s, &sp, "alex", "correct horse").unwrap();
    assert!(made.created && made.replaced_seq.is_none());
    assert_eq!(saved_as(&s, &sp, "alex", "correct horse").unwrap(), Some(true));
    undo_saved(&s, &made).unwrap();
    assert_eq!(saved_as(&s, &sp, "alex", "correct horse").unwrap(), None);
    undo_saved(&s, &made).unwrap();

    // A new password for the same user: Undo puts the earlier one back.
    save(&s, &sp, "alex", "correct horse").unwrap();
    let replaced = save_undoable(&s, &sp, "alex", "battery staple").unwrap();
    assert!(!replaced.created && replaced.replaced_seq.is_some());
    assert_eq!(saved_as(&s, &sp, "alex", "battery staple").unwrap(), Some(true));
    undo_saved(&s, &replaced).unwrap();
    assert_eq!(saved_as(&s, &sp, "alex", "correct horse").unwrap(), Some(true));

    // The same password again changes nothing, and so has nothing to undo.
    let same = save_undoable(&s, &sp, "alex", "correct horse").unwrap();
    assert!(!same.created && same.replaced_seq.is_none());
    undo_saved(&s, &same).unwrap();
    assert_eq!(saved_as(&s, &sp, "alex", "correct horse").unwrap(), Some(true));
}

#[test]
fn a_refused_login_is_offered_again_once_the_form_replaces_its_password() {
    let s = store();
    let sp = space(PERSONAL, "");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    refused(&s, &sp).unwrap();
    let row = s.vault_get(&id).unwrap().unwrap();
    // The form sends back the tags it loaded, the mark among them.
    let change = |parts: Parts| EntryChange { id: id.clone(), label: row.label.clone(), fields: fields_of(&row), tags: tags_of(&row), parts, clear: Vec::new() };
    super::super::update(&s, change(Parts::default())).unwrap();
    assert!(find(&s, &sp).unwrap().is_none(), "an edit that leaves the password keeps the mark");
    super::super::update(&s, change(Parts([("password".to_string(), "battery staple".to_string())].into()))).unwrap();
    assert_eq!(password(&s, &sp), "battery staple");
}

#[test]
fn a_refused_login_is_offered_again_once_a_rotation_or_a_restore_replaces_its_password() {
    let s = store();
    let sp = space(PERSONAL, "");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    refused(&s, &sp).unwrap();
    let r = versions::start_rotation(&s, &id, "battery staple", "Agent2-6").unwrap();
    versions::finish_rotation(&s, &id, &r, Ok(()), "Agent2-6").unwrap();
    assert_eq!(password(&s, &sp), "battery staple");

    refused(&s, &sp).unwrap();
    let earlier = versions::list(&s, &id).unwrap()[0].seq;
    versions::restore(&s, &id, earlier).unwrap();
    assert_eq!(password(&s, &sp), "correct horse");
}

#[test]
fn a_restore_that_leaves_the_password_as_it_was_keeps_the_refusal() {
    let s = store();
    let sp = space(PERSONAL, "");
    let id = save(&s, &sp, "alex", "correct horse").unwrap();
    for key in ["JBSWY3DPEHPK3PXP", "KRSXG5CTMVRXEZLU"] {
        let row = s.vault_get(&id).unwrap().unwrap();
        let parts = Parts([("totp".to_string(), key.to_string())].into());
        super::super::update(&s, EntryChange { id: id.clone(), label: row.label.clone(), fields: fields_of(&row), tags: tags_of(&row), parts, clear: Vec::new() }).unwrap();
    }
    refused(&s, &sp).unwrap();
    // The value kept when the one-time code key changed holds the same password.
    let earlier = versions::list(&s, &id).unwrap()[0].seq;
    versions::restore(&s, &id, earlier).unwrap();
    assert!(find(&s, &sp).unwrap().is_none());
}
