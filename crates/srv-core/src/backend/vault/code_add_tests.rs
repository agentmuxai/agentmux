// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::vault::history::Asker;
use crate::backend::vault::{create, NewEntry};

const SEED_A: &str = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
const SEED_B: &str = "MFRGGZDFMZTWQ2LKNNWG23TPOA";
const SEED_C: &str = "JBSWY3DPEHPK3PXPJBSWY3DPEHPK3PXP";
const OWN: &str = "profile:agent-builder-0123abcd";
const REASON: &str = "add the staging account's authenticator key for task 50330";

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn login(s: &Store, label: &str, tags: &[&str], site: &str, user: &str) -> String {
    create(
        s,
        NewEntry {
            kind: "login".into(),
            label: label.into(),
            fields: [("site", site), ("username", user)].into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(),
            tags: tags.iter().map(|t| t.to_string()).collect(),
            parts: Parts([("password".to_string(), "correct horse battery".to_string())].into()),
        },
    )
    .unwrap()
}

fn account(issuer: &str, name: &str, seed: &str) -> Parsed {
    Parsed::from_link(issuer, name, Zeroizing::new(format!("otpauth://totp/{issuer}:{name}?secret={seed}&issuer={issuer}")))
}

fn run_free(s: &Store, found: Option<Vec<Parsed>>, ask: &Ask) -> Result<Outcome, String> {
    run(s, found, ask, &mut |_| Ok(()))
}

fn ask() -> Ask {
    Ask { agent: "builder".into(), reason: REASON.into(), own_profile: Some(OWN.into()), ..Ask::default() }
}

fn lines(s: &Store, id: &str) -> Vec<crate::backend::vault::VaultActivity> {
    history::history_for(s, id, Asker::Person, 50).unwrap()
}

fn code_of(s: &Store, id: &str) -> String {
    let row = s.vault_get(id).unwrap().unwrap();
    let part = crate::backend::vault::value_for_fill(s, id, row.created_at, "totp").unwrap();
    totp::Totp::parse(&part).unwrap().code_at(59).unwrap().to_string()
}

fn text_of(out: &Outcome) -> String {
    serde_json::to_string(&out.items).unwrap()
}

#[test]
fn an_account_that_clearly_fits_a_login_is_added_as_the_agent_with_its_reason_and_the_answer_has_no_key() {
    let s = store();
    let github = login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    let out = run_free(&s, Some(vec![account("GitHub", "alex@example.com", SEED_A)]), &ask()).unwrap();
    assert_eq!((out.items[0].outcome, out.items[0].entry.as_str()), ("added", github.as_str()));
    assert!(out.token.is_none() && out.file_is_spent() && out.changed());
    let line = lines(&s, &github).into_iter().find(|l| l.action == code_import::ADDED).expect("a history line");
    assert!(line.actor.contains("builder") && line.actor_kind == "agent", "{} {}", line.actor, line.actor_kind);
    assert!(!code_of(&s, &github).is_empty());
    let text = text_of(&out);
    assert!(!text.contains(SEED_A) && !text.contains("otpauth"), "{text}");
}

#[test]
fn the_same_key_again_changes_nothing_and_a_different_key_replaces_it() {
    let s = store();
    let id = login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    run_free(&s, Some(vec![account("GitHub", "alex@example.com", SEED_A)]), &ask()).unwrap();
    let before = lines(&s, &id).len();
    let again = run_free(&s, Some(vec![account("GitHub", "alex@example.com", SEED_A)]), &ask()).unwrap();
    assert_eq!(again.items[0].outcome, "already there");
    assert_eq!(lines(&s, &id).len(), before, "no history line for a change that was not made");
    let first = code_of(&s, &id);
    let replaced = run_free(&s, Some(vec![account("GitHub", "alex@example.com", SEED_B)]), &ask()).unwrap();
    assert_eq!(replaced.items[0].outcome, "replaced");
    assert_ne!(code_of(&s, &id), first);
    assert!(lines(&s, &id).iter().any(|l| l.action == REPLACED && l.actor_kind == "agent"));
}

#[test]
fn the_same_key_on_another_login_is_a_duplicate_unless_the_agent_says_to_add_it() {
    let s = store();
    let a = login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    let b = login(&s, "GitHub second", &[], "https://github.com", "second@example.com");
    run_free(&s, Some(vec![account("GitHub", "alex@example.com", SEED_A)]), &ask()).unwrap();
    let mut second = ask();
    second.entry = Some(b.clone());
    let out = run_free(&s, Some(vec![account("GitHub", "second@example.com", SEED_A)]), &second).unwrap();
    assert_eq!((out.items[0].outcome, out.items[0].entry.as_str()), ("duplicate", a.as_str()));
    assert!(!s.vault_get(&b).unwrap().map(|r| code_import::has_code(&r)).unwrap_or(false), "nothing was added");
    second.duplicate = true;
    let out = run_free(&s, Some(vec![account("GitHub", "second@example.com", SEED_A)]), &second).unwrap();
    assert_eq!(out.items[0].outcome, "added");
}

#[test]
fn a_person_only_or_master_login_takes_no_key_from_an_agent() {
    let s = store();
    for tag in ["person-only", "master"] {
        let id = login(&s, &format!("Bank {tag}"), &[tag], "https://bank.example.com", "me");
        let mut a = ask();
        a.entry = Some(id.clone());
        let out = run_free(&s, Some(vec![account("Bank", "me", SEED_A)]), &a).unwrap();
        assert_eq!(out.items[0].outcome, "refused", "{tag}");
        assert!(!out.file_is_spent(), "a refused account needs the file");
        assert!(!code_import::has_code(&s.vault_get(&id).unwrap().unwrap()));
    }
}

#[test]
fn an_account_that_fits_no_login_waits_under_a_token_for_the_agent_that_added_it_and_is_placed_once() {
    let s = store();
    let target = login(&s, "Work VPN", &[], "https://vpn.example.net", "me");
    let out = run_free(&s, Some(vec![account("Acme", "me", SEED_A), account("Old", "x", SEED_B).also_skipped()]), &ask()).unwrap();
    let token = out.token.clone().expect("a token");
    assert_eq!(out.items.iter().map(|i| i.outcome).collect::<Vec<_>>(), ["skipped", "not placed"]);
    assert!(!out.file_is_spent(), "a token is memory only: the file stays until every account is in");
    let mut other = ask();
    other.agent = "someone-else".into();
    other.token = Some(token.clone());
    assert!(run_free(&s, None, &other).unwrap_err().contains("forgotten"), "another agent can't place them");
    let mut place = ask();
    place.token = Some(token.clone());
    place.place = vec![Place { id: "a0".into(), entry: Some(target.clone()), ..Place::default() }];
    let placed = run_free(&s, None, &place).unwrap();
    assert_eq!((placed.items[0].outcome, placed.items[0].entry.as_str()), ("added", target.as_str()));
    assert!(placed.token.is_none());
    assert!(run_free(&s, None, &place).unwrap_err().contains("forgotten"), "placed once");
}

#[test]
fn a_code_only_login_for_a_site_a_usable_login_has_is_made_with_the_site_and_for_any_other_site_the_site_is_held() {
    let s = store();
    login(&s, "Example", &[], "https://example.com", "me");
    let mut known = ask();
    known.site = Some("https://example.com".into());
    known.username = Some("other-user".into());
    let out = run_free(&s, Some(vec![account("Example", "other-user", SEED_A)]), &known).unwrap();
    assert!(out.held.is_empty());
    let made = s.vault_get(&out.items[0].entry).unwrap().unwrap();
    let fields = fields_of(&made);
    assert_eq!((fields["site"].as_str(), fields["username"].as_str()), ("https://example.com", "other-user"));
    assert!(code_import::has_code(&made) && !code_of(&s, &made.id).is_empty());
    assert!(lines(&s, &made.id).iter().any(|l| l.action == code_import::ADDED && l.actor_kind == "agent"), "the creation line is the agent's");

    let mut unknown = ask();
    unknown.site = Some("https://elsewhere.example.org".into());
    let out = run_free(&s, Some(vec![account("Elsewhere", "me", SEED_B)]), &unknown).unwrap();
    assert_eq!(out.items[0].outcome, "added");
    assert_eq!(out.held.len(), 1, "the site goes to the super agent");
    assert_eq!(out.held[0].held[0].value, "https://elsewhere.example.org");
    let made = s.vault_get(&out.items[0].entry).unwrap().unwrap();
    assert!(!fields_of(&made).contains_key("site"), "no site is set on the agent's word");
}

#[test]
fn a_site_that_is_not_an_exact_https_origin_and_a_missing_reason_are_refused() {
    let s = store();
    let mut http = ask();
    http.site = Some("http://example.com".into());
    assert_eq!(run_free(&s, Some(vec![account("X", "me", SEED_A)]), &http).unwrap().items[0].outcome, "refused");
    let mut path = ask();
    path.site = Some("https://example.com/login".into());
    assert_eq!(run_free(&s, Some(vec![account("X", "me", SEED_A)]), &path).unwrap().items[0].outcome, "refused");
    let mut none = ask();
    none.reason = "short".into();
    assert!(run_free(&s, Some(vec![account("X", "me", SEED_A)]), &none).unwrap_err().contains("reason"));
    assert!(run_free(&s, None, &ask()).is_err(), "neither a file nor a token");
}

#[test]
fn an_agent_cannot_name_a_login_it_may_not_use_and_a_key_in_no_answer() {
    let s = store();
    let mut a = ask();
    a.entry = Some("login-nothing-here".into());
    let out = run_free(&s, Some(vec![account("X", "me", SEED_C)]), &a).unwrap();
    assert_eq!(out.items[0].outcome, "refused");
    assert!(!text_of(&out).contains(SEED_C));
}

trait AlsoSkipped {
    fn also_skipped(self) -> Parsed;
}

impl AlsoSkipped for Parsed {
    /// The account as an authenticator export lists a counter-based one: named, with no key.
    fn also_skipped(self) -> Parsed {
        Parsed::skipped(&self.issuer, &self.account, "counter-based codes (HOTP) are not supported")
    }
}

#[test]
fn each_login_made_or_changed_is_one_write_for_the_pace_and_a_refusal_stops_that_account_only() {
    let s = store();
    login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    let mut acts: Vec<Act> = Vec::new();
    let both = vec![account("GitHub", "alex@example.com", SEED_A), account("Example", "me", SEED_B)];
    let mut a = ask();
    a.place = vec![Place { id: "a1".into(), site: Some("https://example.com".into()), username: Some("me".into()), ..Place::default() }];
    let out = run(&s, Some(both), &a, &mut |act| {
        acts.push(act);
        Ok(())
    })
    .unwrap();
    assert_eq!(out.items.iter().map(|i| i.outcome).collect::<Vec<_>>(), ["added", "added"]);
    assert_eq!(acts, [Act::Edit, Act::New], "an attached key is an edit and a new login is a new entry");
    let mut refuse_all = |_: Act| Err::<(), String>("this agent has added 20 entries in the last hour".to_string());
    let again = run(&s, Some(vec![account("GitHub", "alex@example.com", SEED_C)]), &ask(), &mut refuse_all).unwrap();
    assert_eq!(again.items[0].outcome, "refused");
    assert!(again.items[0].why.contains("last hour"));
}

#[test]
fn naming_one_login_with_a_file_of_several_accounts_is_refused_and_says_so() {
    let s = store();
    let mut a = ask();
    a.entry = Some("login-anything".into());
    let err = run_free(&s, Some(vec![account("A", "x", SEED_A), account("B", "y", SEED_B)]), &a).unwrap_err();
    assert!(err.contains("one account"), "{err}");
}

#[test]
fn a_token_call_that_is_refused_as_a_whole_leaves_the_waiting_accounts_where_they_were() {
    let s = store();
    let target = login(&s, "Work VPN", &[], "https://vpn.example.net", "me");
    let out = run_free(&s, Some(vec![account("Acme", "me", SEED_A), account("Beta", "me", SEED_B)]), &ask()).unwrap();
    let token = out.token.expect("both wait");
    let mut wrong = ask();
    wrong.token = Some(token.clone());
    wrong.entry = Some(target.clone());
    assert!(run_free(&s, None, &wrong).unwrap_err().contains("one account"));
    let mut right = ask();
    right.token = Some(token);
    right.place = vec![Place { id: "a0".into(), entry: Some(target), ..Place::default() }];
    let placed = run_free(&s, None, &right).unwrap();
    assert_eq!(placed.items.iter().map(|i| i.outcome).collect::<Vec<_>>(), ["added", "not placed"]);
    assert!(placed.token.is_some(), "the account still waiting keeps its token");
}

#[test]
fn a_code_only_login_is_not_a_problem_for_verify_and_a_replaced_key_is_kept_as_the_agents_change() {
    let s = store();
    login(&s, "Example", &[], "https://example.com", "me");
    let mut a = ask();
    a.site = Some("https://example.com".into());
    a.username = Some("code-user".into());
    let made = run_free(&s, Some(vec![account("Example", "code-user", SEED_A)]), &a).unwrap().items.remove(0).entry;
    let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 16).unwrap();
    let verified = inspect::verify(&s, Some(&made), Some("builder"), &Ok(seal::test_key()), today).unwrap();
    assert!(verified.problems.is_empty(), "{:?}", verified.problems);
    let mut b = ask();
    b.entry = Some(made.clone());
    run_free(&s, Some(vec![account("Example", "code-user", SEED_B)]), &b).unwrap();
    let created = s.vault_get(&made).unwrap().unwrap().created_at;
    let kept = s.vault_versions(&made, created).unwrap();
    assert!(kept.iter().any(|v| v.replaced_by.contains("builder")), "{:?}", kept.iter().map(|v| &v.replaced_by).collect::<Vec<_>>());
}

#[test]
fn a_key_read_off_a_page_goes_only_to_a_login_saved_for_that_very_site() {
    let s = store();
    let github = login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    let other = login(&s, "Other", &[], "https://other.example.org", "alex@example.com");
    let mut a = ask();
    a.entry = Some(other.clone());
    a.page = Some("https://github.com".into());
    let out = run_free(&s, Some(vec![one_account(SEED_A).unwrap()]), &a).unwrap();
    assert_eq!(out.items[0].outcome, "refused");
    assert!(out.items[0].why.contains("not saved for https://github.com"), "{}", out.items[0].why);
    assert!(!code_import::has_code(&s.vault_get(&other).unwrap().unwrap()), "nothing was added to the wrong login");
    a.entry = Some(github.clone());
    let out = run_free(&s, Some(vec![one_account(SEED_A).unwrap()]), &a).unwrap();
    assert_eq!((out.items[0].outcome, out.items[0].entry.as_str()), ("added", github.as_str()));
    let line = lines(&s, &github).into_iter().find(|l| l.action == code_import::ADDED).expect("a history line");
    assert!(line.actor.contains("builder") && line.actor_kind == "agent");
    assert!(!text_of(&out).contains(SEED_A));
    a.page = Some("https://github.com.evil.example".into());
    let out = run_free(&s, Some(vec![one_account(SEED_B).unwrap()]), &a).unwrap();
    assert_eq!(out.items[0].outcome, "refused", "a look-alike site is another site");
}

#[test]
fn one_account_takes_a_bare_key_or_one_link_and_never_says_what_it_read() {
    assert!(one_account(SEED_A).is_ok());
    assert!(one_account("otpauth://totp/Example:me?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&issuer=Example").is_ok());
    let two = one_account(&format!("otpauth://totp/A:a?secret={SEED_A} otpauth://totp/B:b?secret={SEED_B}")).unwrap_err();
    assert!(two.contains("more than one") && !two.contains(SEED_A), "{two}");
    let bad = one_account("hello, world!").unwrap_err();
    assert!(!bad.contains("hello"), "{bad}");
    assert!(one_account("otpauth://hotp/A:a?secret=GEZDGNBVGY3TQOJQ&counter=1").is_err(), "a counter-based code is not added");
}

fn outcomes(out: &Outcome) -> Vec<&str> {
    out.items.iter().map(|i| i.outcome).collect()
}

#[test]
fn a_file_with_a_skipped_code_is_kept_and_the_code_is_named() {
    let s = store();
    login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    let found = vec![account("GitHub", "alex@example.com", SEED_A), account("Old", "x", SEED_B).also_skipped()];
    let out = run_free(&s, Some(found), &ask()).unwrap();
    assert_eq!(outcomes(&out), ["skipped", "added"]);
    assert!(out.token.is_none() && !out.file_is_spent(), "the skipped code is only in the file");
    let named = out.not_saved();
    assert!(named.len() == 1 && named[0].starts_with("Old: x (") && named[0].contains("HOTP"), "{named:?}");
}

#[test]
fn a_second_code_of_one_file_for_the_same_login_does_not_replace_the_first() {
    let s = store();
    let first = login(&s, "GitHub", &[], "https://github.com", "alex@example.com");
    let both = || vec![account("GitHub", "alex@example.com", SEED_A), account("GitHub", "alex@example.com", SEED_B)];
    let out = run_free(&s, Some(both()), &ask()).unwrap();
    assert_eq!(outcomes(&out), ["added", "not placed"]);
    assert!(!out.file_is_spent() && out.items[1].why.contains("one key"), "{}", out.items[1].why);
    let kept = code_of(&s, &first);

    // The token remembers which logins the file has used.
    let token = out.token.expect("the second waits");
    let mut again = ask();
    again.token = Some(token.clone());
    assert_eq!(outcomes(&run_free(&s, None, &again).unwrap()), ["not placed"]);
    assert_eq!(code_of(&s, &first), kept, "the first code is still there");

    let second = login(&s, "GitHub spare", &[], "https://github.com", "spare@example.com");
    again.place = vec![Place { id: "a1".into(), entry: Some(second), ..Place::default() }];
    assert_eq!(outcomes(&run_free(&s, None, &again).unwrap()), ["added"]);

    // The file added again: its first code is there already, and still counts as the login's one.
    assert_eq!(outcomes(&run_free(&s, Some(both()), &ask()).unwrap()), ["already there", "not placed"]);
    assert_eq!(code_of(&s, &first), kept);
}
