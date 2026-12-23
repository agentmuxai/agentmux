// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::super::signins::PERSONAL;
use super::super::versions;
use super::*;

fn store() -> Store {
    seal::use_test_key();
    let s = Store::open_in_memory().unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn space() -> Space {
    Space { profile: PERSONAL.into(), origin: "https://shop.example.com".into(), realm: String::new(), proxy: false }
}

fn tags(s: &Store, id: &str) -> Vec<String> {
    signins::tags_of(&s.vault_get(id).unwrap().unwrap())
}

fn password(s: &Store, id: &str) -> String {
    let row = s.vault_get(id).unwrap().unwrap();
    seal::open(&seal::key(false).unwrap(), &row.id, &row.sealed).unwrap().get("password").unwrap_or("").to_string()
}

#[test]
fn a_sign_up_password_is_an_unconfirmed_entry_of_its_own_never_joined_to_a_saved_one() {
    let s = store();
    let saved = signins::save(&s, &space(), "alex", "the one that works").unwrap();
    let (made, label) = create(&s, &space(), "alex", "made-on-sign-up").unwrap();
    assert_ne!(made, saved, "a sign-up never replaces a saved sign-in, even for the same user name");
    assert_eq!(label, "shop.example.com");
    assert_eq!(password(&s, &saved), "the one that works");
    assert_eq!(password(&s, &made), "made-on-sign-up");
    assert_eq!(tags(&s, &made), [UNCONFIRMED]);
    let fields = signins::fields_of(&s.vault_get(&made).unwrap().unwrap());
    assert_eq!((fields.get("site").map(String::as_str), fields.get("profile").map(String::as_str)), (Some("https://shop.example.com"), Some(PERSONAL)));
}

#[test]
fn asking_again_replaces_the_unconfirmed_password_and_keeps_the_refused_one() {
    let s = store();
    let (made, _) = create(&s, &space(), "", "refused-by-the-site").unwrap();
    assert_eq!(replace(&s, &made, "second-try").unwrap().as_deref(), Some("shop.example.com"));
    assert_eq!(password(&s, &made), "second-try");
    assert_eq!(versions::list(&s, &made).unwrap().len(), 1, "the refused password is a previous version");
    assert_eq!(tags(&s, &made), [UNCONFIRMED], "still unconfirmed until it is sent");
}

#[test]
fn only_the_made_password_sent_confirms_the_entry_and_records_the_user_name() {
    let s = store();
    let (made, _) = create(&s, &space(), "", "made-1").unwrap();
    assert!(!confirm(&s, &made, "alex", "typed-by-hand").unwrap(), "another password sent leaves it unconfirmed");
    assert_eq!(tags(&s, &made), [UNCONFIRMED]);
    assert!(confirm(&s, &made, "alex", "made-1").unwrap());
    assert!(tags(&s, &made).is_empty());
    let fields = signins::fields_of(&s.vault_get(&made).unwrap().unwrap());
    assert_eq!(fields.get("username").map(String::as_str), Some("alex"));
    assert_eq!(password(&s, &made), "made-1");
    assert!(versions::list(&s, &made).unwrap().is_empty(), "confirming keeps the value");
    assert!(!confirm(&s, &made, "alex", "made-1").unwrap(), "once only");
    assert_eq!(replace(&s, &made, "another").unwrap(), None, "a confirmed sign-in is never replaced by a new sign-up password");
    assert_eq!(password(&s, &made), "made-1");
    assert!(!confirm(&s, "no-such-entry", "alex", "made-1").unwrap());
}

#[test]
fn a_sign_up_password_is_offered_for_filling_only_once_it_was_sent() {
    let s = store();
    let site = || vec!["https://shop.example.com".to_string()];
    let works = signins::save(&s, &space(), "alex", "the one that works").unwrap();
    let (made, _) = create(&s, &space(), "alex", "never-sent").unwrap();
    let offered = |s: &Store| signins::offered_for(s, PERSONAL, &site()).unwrap().into_iter().map(|(id, ..)| id).collect::<Vec<_>>();
    assert_eq!(offered(&s), [works.clone()], "an unconfirmed password never outranks one that works");
    assert!(signins::for_fill(&s, &made, PERSONAL, &site(), None).is_err());
    assert_eq!(signins::find(&s, &space()).unwrap().map(|(r, _)| r.id), Some(works.clone()));
    assert!(confirm(&s, &made, "alex", "never-sent").unwrap());
    let mut now = offered(&s);
    now.sort();
    let mut both = vec![made, works];
    both.sort();
    assert_eq!(now, both, "once sent it is a sign-in like any other");
}

#[test]
fn the_entry_made_with_a_sent_password_is_found_in_the_vault_and_confirmed() {
    let s = store();
    let (made, _) = create(&s, &space(), "", "made-long-ago").unwrap();
    let (other, _) = create(&s, &space(), "", "another-made").unwrap();
    let elsewhere = Space { origin: "https://other.example.com".into(), ..space() };
    assert_eq!(made_with(&s, &elsewhere, "made-long-ago").unwrap(), None, "another site's form finds nothing");
    assert_eq!(made_with(&s, &space(), "typed by hand").unwrap(), None);
    assert_eq!(made_with(&s, &space(), "made-long-ago").unwrap(), Some(made.clone()));
    assert_eq!(tags(&s, &made), [UNCONFIRMED], "finding it changes nothing");
    assert!(confirm(&s, &made, "alex", "made-long-ago").unwrap());
    assert!(tags(&s, &made).is_empty());
    assert_eq!(tags(&s, &other), [UNCONFIRMED], "only the one sent");
    assert_eq!(made_with(&s, &space(), "made-long-ago").unwrap(), None, "once only");
}

#[test]
fn a_sign_up_password_is_made_in_the_profiles_sign_in_vault() {
    use super::super::vaults::{self, VaultAgents};
    let s = store();
    let work = vaults::create(&s, "Work", VaultAgents::All).unwrap();
    let profile = "profile:p-0123456789ab";
    vaults::set_signin_vault(&s, profile, &work.id).unwrap();
    let space = Space { profile: profile.into(), ..space() };
    let (made, _) = create(&s, &space, "alex", "made-on-sign-up").unwrap();
    assert_eq!(s.vault_get(&made).unwrap().unwrap().vault_id, work.id);
    // Sent: it is offered to that profile's tabs, and saving the same user's password again joins it.
    assert!(confirm(&s, &made, "alex", "made-on-sign-up").unwrap());
    let site = [space.origin.clone()];
    assert_eq!(signins::offered_for(&s, profile, &site).unwrap().into_iter().map(|f| f.0).collect::<Vec<_>>(), [made.clone()]);
    assert!(signins::offered_for(&s, PERSONAL, &site).unwrap().is_empty());
    assert_eq!(signins::save(&s, &space, "alex", "a newer password").unwrap(), made, "no duplicate in another Vault");
}

#[test]
fn a_confirmed_sign_up_can_be_unconfirmed_while_it_still_holds_that_password() {
    let s = store();
    let (id, _) = create_tagged(&s, &space(), "alex", "made-for-the-sign-up", None).unwrap();
    assert!(!unconfirm(&s, &id, "made-for-the-sign-up").unwrap(), "unconfirmed already");
    assert!(confirm(&s, &id, "alex", "made-for-the-sign-up").unwrap());
    assert!(!unconfirm(&s, &id, "another").unwrap(), "not the password it holds");
    assert!(unconfirm(&s, &id, "made-for-the-sign-up").unwrap());
    assert!(replace(&s, &id, "the-next-one-made").unwrap().is_some(), "the next password replaces it");
}

#[test]
fn a_sent_and_unconfirmed_sign_in_is_in_the_persons_list_only() {
    let s = store();
    let (sent, _) = create_tagged(&s, &space(), "alex", "made-and-sent", None).unwrap();
    let (never, _) = create_tagged(&s, &space(), "robin", "made-and-never-sent", None).unwrap();
    assert!(mark_sent(&s, &sent, "alex", "made-and-sent").unwrap());
    assert!(!mark_sent(&s, &never, "robin", "typed-by-hand").unwrap());

    let origins = [space().origin];
    let mine = signins::offered_to_person(&s, &space().profile, &origins).unwrap();
    assert_eq!(mine.iter().map(|m| (m.entry.as_str(), m.unconfirmed)).collect::<Vec<_>>(), [(sent.as_str(), true)]);
    assert!(signins::offered_for(&s, &space().profile, &origins).unwrap().is_empty());
    assert!(signins::for_fill(&s, &sent, &space().profile, &origins, Some(("korp", None))).is_err(), "no agent");
    assert!(signins::for_fill(&s, &sent, &space().profile, &origins, None).is_ok(), "the person's own pick");
    assert!(signins::fill(&s, &space()).unwrap().is_none(), "nothing fills it on its own");

    assert_eq!(sent_as(&s, &space(), "alex", "made-and-sent").unwrap(), Some(sent.clone()));
    assert_eq!(sent_as(&s, &space(), "alex", "another").unwrap(), None);
    assert_eq!(sent_as(&s, &space(), "robin", "made-and-never-sent").unwrap(), None, "never sent");
    assert!(confirm(&s, &sent, "alex", "made-and-sent").unwrap());
    assert!(!signins::offered_to_person(&s, &space().profile, &origins).unwrap()[0].unconfirmed);
}

/// What AgentMux does by itself when a sign-up's form is sent or comes back is its own line, never the person's: the
/// form may have been sent by an agent.
#[test]
fn marking_a_sign_up_sent_or_taking_it_back_is_recorded_as_agentmux() {
    let s = store();
    let (made, _) = create(&s, &space(), "", "made-1").unwrap();
    let by = |actor: &str| s.vault_activity_all().unwrap().into_iter().filter(|l| l.entry_id == made && l.actor == actor).count();

    let persons = by("you");
    assert!(mark_sent(&s, &made, "alex", "made-1").unwrap());
    assert_eq!((by("you"), by("AgentMux")), (persons, 1), "sent");

    assert!(confirm(&s, &made, "alex", "made-1").unwrap());
    let persons = by("you");
    assert!(unconfirm(&s, &made, "made-1").unwrap());
    assert_eq!((by("you"), by("AgentMux")), (persons, 3), "taken back: the change and why");
}

#[test]
fn a_sign_up_s_lines_name_whoever_did_each_step() {
    let s = store();
    let (made, _) = create_by(&s, &space(), "", "made-1", None, "Agent1").unwrap();
    let by = |actor: &str| s.vault_activity_all().unwrap().into_iter().filter(|l| l.entry_id == made && l.actor == actor).count();
    assert_eq!((by("you"), by("agent:Agent1")), (0, 1), "made for the agent");
    assert!(replace_by(&s, &made, "made-2", "Agent1").unwrap().is_some());
    assert_eq!(by("you"), 0, "replaced for the agent");
    assert!(confirm_by(&s, &made, "alex", "made-2", "AgentMux").unwrap());
    assert_eq!(by("you"), 0, "confirmed by the app itself");
    assert!(by("AgentMux") >= 1);
}
