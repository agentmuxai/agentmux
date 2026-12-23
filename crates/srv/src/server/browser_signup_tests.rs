// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::obj::Block;
use crate::backend::vault::{seal, versions};

fn state() -> AppState {
    seal::use_test_key();
    crate::server::tests::test_state()
}

fn pane(state: &AppState, identity: Option<&str>) -> String {
    let mut block = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
    block.meta.insert("view".into(), json!("browser"));
    if let Some(i) = identity {
        block.meta.insert(crate::server::browser_identity::IDENTITY_META_KEY.into(), json!(i));
    }
    state.mstore.insert(&mut block).unwrap();
    block.oid
}

fn offered(state: &AppState, block_id: &str) -> Value {
    state.mstore.get::<Block>(block_id).unwrap().unwrap().meta.get(SIGNUP_META_KEY).cloned().unwrap_or(Value::Null)
}

/// A site no other test uses: the Vault is shared by the tests running beside this one.
fn site() -> String {
    format!("https://s{}.example.com", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

fn field(origin: &str) -> Field {
    Field { origin: origin.to_string(), field: "f-1".into(), ..Default::default() }
}

/// The entries kept for `origin`: (id, user name, tags, password).
fn kept(state: &AppState, origin: &str) -> Vec<(String, String, Vec<String>, String)> {
    let store = &state.identity_store;
    store
        .vault_list()
        .unwrap()
        .into_iter()
        .filter_map(|r| {
            let fields: std::collections::BTreeMap<String, String> = serde_json::from_str(&r.fields).unwrap_or_default();
            (fields.get("site").map(String::as_str) == Some(origin)).then(|| {
                let tags: Vec<String> = serde_json::from_str(&r.tags).unwrap_or_default();
                let password = seal::open(&seal::key(false).unwrap(), &r.id, &r.sealed).unwrap().get("password").unwrap_or("").to_string();
                (r.id.clone(), fields.get("username").cloned().unwrap_or_default(), tags, password)
            })
        })
        .collect()
}

#[tokio::test]
async fn focusing_a_new_password_field_offers_a_password_until_the_page_moves_on() {
    let s = state();
    let (p, origin) = (pane(&s, None), site());
    focused(&s, &p, field(&origin));
    assert_eq!(offered(&s, &p), json!({ "origin": origin }));
    navigated(&s, &p);
    assert_eq!(offered(&s, &p), Value::Null);
}

#[tokio::test]
async fn nothing_is_offered_in_incognito_or_on_a_page_over_plain_http() {
    let s = state();
    let p = pane(&s, None);
    focused(&s, &p, field("http://shop.example.com"));
    assert_eq!(offered(&s, &p), Value::Null);
    for bad in ["", "f 1", "\"]", &"x".repeat(65)] {
        focused(&s, &p, Field { field: bad.to_string(), ..field(&site()) });
        assert_eq!(offered(&s, &p), Value::Null, "a field token the listener doesn't make: {bad:?}");
    }
    let q = pane(&s, Some("incognito:aaaaaaaa-1111"));
    focused(&s, &q, field(&site()));
    assert_eq!(offered(&s, &q), Value::Null);
    assert!(make(&s, &q).await.is_err());
}

#[test]
fn the_password_keeps_to_the_fields_limits() {
    let at_most = Field { maxlength: Some(16), ..field("https://a.example.com") };
    assert_eq!(new_password(&at_most).unwrap().chars().count(), 16);
    let at_least = Field { minlength: Some(40), ..field("https://a.example.com") };
    assert!(new_password(&at_least).unwrap().chars().count() >= 40);
    let digit = Field { passwordrules: Some("required: digit; allowed: lower, upper;".into()), ..field("https://a.example.com") };
    assert!(new_password(&digit).unwrap().chars().any(|c| c.is_ascii_digit()));
    let unreadable = Field { passwordrules: Some("required: [".into()), maxlength: Some(16), ..field("https://a.example.com") };
    assert_eq!(new_password(&unreadable).unwrap().chars().count(), 16, "rules it can't read are dropped, the length kept");
    let too_short = Field { maxlength: Some(8), ..field("https://a.example.com") };
    assert!(new_password(&too_short).is_err(), "never a weak password because a field is short");
    let digits_only = Field { passwordrules: Some("allowed: digit; maxlength: 20;".into()), ..field("https://a.example.com") };
    assert!(new_password(&digits_only).is_err(), "rules it can read are the site's: never a password with letters the site refuses");
    let contradictory = Field { passwordrules: Some("minlength: 30; maxlength: 20;".into()), ..field("https://a.example.com") };
    assert!(new_password(&contradictory).is_err());
    let floor_over_ceiling = Field { minlength: Some(40), maxlength: Some(30), ..field("https://a.example.com") };
    assert!(new_password(&floor_over_ceiling).is_err(), "minlength is a floor, never clipped to maxlength");
    let longer_than_made = Field { minlength: Some(generate::MAX_LENGTH + 1), ..field("https://a.example.com") };
    assert!(new_password(&longer_than_made).is_err(), "nor clipped to the longest password made");
    let exactly = Field { minlength: Some(30), maxlength: Some(30), ..field("https://a.example.com") };
    assert_eq!(new_password(&exactly).unwrap().chars().count(), 30);
}

#[tokio::test]
async fn the_password_is_in_the_vault_before_the_page_is_given_it_and_asking_again_replaces_it() {
    let s = state();
    let (p, origin) = (pane(&s, None), site());
    focused(&s, &p, Field { username: "alex".into(), ..field(&origin) });
    // No host in a test: the fill fails, after the password is kept.
    let e = make(&s, &p).await.unwrap_err();
    assert!(e.contains("saved in the Vault"), "{e}");
    let first = kept(&s, &origin);
    assert_eq!(first.len(), 1);
    let (id, user, tags, password) = first[0].clone();
    assert_eq!((user.as_str(), tags.as_slice()), ("alex", [signups::UNCONFIRMED.to_string()].as_slice()));
    assert!(password.chars().count() >= generate::DEFAULT_LENGTH);
    assert!(!offered(&s, &p).to_string().contains(&password), "the pane's meta never holds the password");
    let _ = make(&s, &p).await;
    let again = kept(&s, &origin);
    assert_eq!(again.len(), 1, "the site refused it: the same entry gets the new one");
    assert_eq!(again[0].0, id);
    assert_ne!(again[0].3, password);
    assert_eq!(versions::list(&s.identity_store, &id).unwrap().len(), 1, "the refused password is kept as a version");
}

#[tokio::test]
async fn a_password_typed_over_the_made_one_and_saved_is_never_replaced_by_the_next_strong_password() {
    let s = state();
    let (p, origin) = (pane(&s, None), site());
    focused(&s, &p, Field { username: "alex".into(), ..field(&origin) });
    let _ = make(&s, &p).await;
    let (id, ..) = kept(&s, &origin)[0].clone();
    // The person typed their own password over it, sent the form and chose Save.
    sent(&s, &p, &origin, Zeroizing::new("alex".into()), Zeroizing::new("the persons own".into()));
    let space = Space { profile: crate::backend::vault::signins::PERSONAL.into(), origin: origin.clone(), realm: String::new(), proxy: false };
    assert_eq!(crate::backend::vault::signins::save(&s.identity_store, &space, "alex", "the persons own").unwrap(), id);
    let saved = kept(&s, &origin);
    assert_eq!((saved[0].2.len(), saved[0].3.as_str()), (0, "the persons own"), "saved by the person: no longer unconfirmed");
    let _ = make(&s, &p).await;
    let after = kept(&s, &origin);
    assert_eq!(after.len(), 2, "the next strong password is an entry of its own");
    let mine = after.iter().find(|e| e.0 == id).unwrap();
    assert_eq!(mine.3, "the persons own", "the password the person sent is untouched");
}

#[tokio::test]
async fn the_made_password_sent_confirms_its_entry_and_one_typed_by_hand_does_not() {
    let s = state();
    let (p, origin) = (pane(&s, None), site());
    focused(&s, &p, field(&origin));
    let _ = make(&s, &p).await;
    let (id, _, _, password) = kept(&s, &origin)[0].clone();
    sent(&s, &p, &origin, Zeroizing::new("alex".into()), Zeroizing::new("typed by hand".into()));
    assert_eq!(kept(&s, &origin)[0].2, [signups::UNCONFIRMED.to_string()]);
    sent(&s, &p, "https://other.example.com", Zeroizing::new("alex".into()), Zeroizing::new(password.clone()));
    assert_eq!(kept(&s, &origin)[0].2, [signups::UNCONFIRMED.to_string()], "a form of another site confirms nothing");
    sent(&s, &p, &origin, Zeroizing::new("alex".into()), Zeroizing::new(password.clone()));
    assert_eq!(kept(&s, &origin)[0].2, [signups::SENT.to_string()], "sending alone confirms nothing");
    form_gone(&s, &p);
    let (now_id, user, tags, now_password) = kept(&s, &origin)[0].clone();
    assert_eq!((now_id, user.as_str(), tags.len(), now_password), (id, "alex", 0, password));
}

#[tokio::test]
async fn a_form_sent_after_the_pane_forgot_the_password_still_confirms_it() {
    let s = state();
    let (p, origin) = (pane(&s, None), site());
    focused(&s, &p, field(&origin));
    let _ = make(&s, &p).await;
    let (id, _, _, password) = kept(&s, &origin)[0].clone();
    // srv restarted, or the 30 minutes passed: nothing in memory names the entry.
    MADE.lock().remove(&p);
    sent(&s, &p, &origin, Zeroizing::new("alex".into()), Zeroizing::new(password));
    posted(&p);
    landed(&s, &p, false, true);
    let (now_id, user, tags, _) = kept(&s, &origin)[0].clone();
    assert_eq!((now_id, user.as_str(), tags.len()), (id, "alex", 0));
}

#[tokio::test]
async fn a_sign_up_the_site_refuses_on_the_same_page_stays_one_unconfirmed_entry() {
    let s = state();
    let (p, origin) = (pane(&s, None), site());
    // The user name is not typed yet when the password is made.
    focused(&s, &p, field(&origin));
    let _ = make(&s, &p).await;
    let (id, _, _, refused) = kept(&s, &origin)[0].clone();
    sent(&s, &p, &origin, Zeroizing::new("alex".into()), Zeroizing::new(refused.clone()));
    // The page shows an error and keeps the form: another password is asked for.
    focused(&s, &p, Field { username: "alex".into(), ..field(&origin) });
    let _ = make(&s, &p).await;
    let again = kept(&s, &origin);
    assert_eq!(again.len(), 1, "the same account: one entry");
    assert_eq!(again[0].0, id);
    assert_ne!(again[0].3, refused);
    // A form leaving now says nothing about the password just made, which was never sent.
    form_gone(&s, &p);
    assert_eq!(kept(&s, &origin)[0].2, [signups::UNCONFIRMED.to_string()]);
}

#[tokio::test]
async fn an_answer_that_comes_after_the_person_was_asked_confirms_nothing() {
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    give_up(&s, &p);
    posted(&p);
    landed(&s, &p, false, true);
    assert_eq!(kept(&s, &origin)[0].2, [signups::SENT.to_string()]);
}

/// A sign-up sent with the password made for it, in a pane of its own.
async fn sent_sign_up(s: &AppState) -> (String, String) {
    let (p, origin) = (pane(s, None), site());
    focused(s, &p, field(&origin));
    let _ = make(s, &p).await;
    let (_, _, _, password) = kept(s, &origin)[0].clone();
    sent(s, &p, &origin, Zeroizing::new("alex".into()), Zeroizing::new(password));
    (p, origin)
}

#[tokio::test]
async fn a_sign_up_the_site_answers_with_its_form_or_an_error_stays_unconfirmed() {
    let s = state();
    for (is_posted, form, ok) in [(true, true, true), (true, false, false), (false, false, true)] {
        let (p, origin) = sent_sign_up(&s).await;
        if is_posted {
            posted(&p);
        }
        landed(&s, &p, form, ok);
        assert_eq!(kept(&s, &origin)[0].2, [signups::SENT.to_string()], "posted {is_posted}, form {form}, ok {ok}");
        let asked = question(&s, &p);
        assert_eq!((asked["unconfirmed"].as_bool(), asked["update"].as_bool()), (Some(true), Some(false)), "{asked}");
    }
}

/// The question the pane shows about a sign-in.
fn question(state: &AppState, block_id: &str) -> Value {
    state.mstore.get::<Block>(block_id).unwrap().unwrap().meta.get("browser:signin_offer").cloned().unwrap_or(Value::Null)
}

#[tokio::test]
async fn a_yes_to_the_question_confirms_the_entry_that_was_made() {
    use crate::server::browser_signin_offer::{answer, Answer};
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    let made = kept(&s, &origin)[0].0.clone();
    give_up(&s, &p);
    let id = question(&s, &p)["id"].as_str().unwrap().to_string();
    answer(&s, &p, &id, Answer::Save).unwrap();
    let after = kept(&s, &origin);
    assert_eq!(after.len(), 1, "no second entry");
    assert_eq!((after[0].0.as_str(), after[0].1.as_str(), after[0].2.len()), (made.as_str(), "alex", 0));
}

#[tokio::test]
async fn another_password_made_for_the_form_takes_the_question_down() {
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    give_up(&s, &p);
    assert!(!question(&s, &p).is_null());
    focused(&s, &p, Field { username: "alex".into(), ..field(&origin) });
    let _ = make(&s, &p).await;
    assert!(question(&s, &p).is_null());
}

#[tokio::test]
async fn a_posted_sign_up_hidden_while_it_waits_is_not_confirmed_by_that() {
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    posted(&p);
    form_gone(&s, &p);
    assert_eq!(kept(&s, &origin)[0].2, [signups::SENT.to_string()]);
}

#[tokio::test]
async fn a_sign_up_form_that_returns_after_it_was_taken_for_gone_is_unconfirmed_again() {
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    form_gone(&s, &p);
    assert!(kept(&s, &origin)[0].2.is_empty());
    form_back(&s, &p);
    assert_eq!(kept(&s, &origin)[0].2, [signups::SENT.to_string()]);
    assert_eq!(question(&s, &p)["unconfirmed"].as_bool(), Some(true));
    // The next strong password for the same name replaces it, rather than standing beside it.
    focused(&s, &p, Field { username: "alex".into(), ..field(&origin) });
    let _ = make(&s, &p).await;
    assert_eq!(kept(&s, &origin).len(), 1);
}

/// A sign-up an agent makes in pane `p`, as `browser_account` does for an Incognito tab. No host in a test: the fill
/// fails, after the password is kept.
async fn agent_signs_up(s: &AppState, p: &str, field: Field) {
    let personal = crate::backend::vault::signins::PERSONAL.to_string();
    let _ = make_for(s, p, field, personal, "Agent1", "make an account on the test shop", Some(signups::FROM_INCOGNITO), false).await;
}

#[tokio::test]
async fn two_sign_ups_in_one_incognito_tab_make_two_entries() {
    let s = state();
    let (p, origin) = (pane(&s, Some("incognito:aaaaaaaa-1111")), site());
    agent_signs_up(&s, &p, field(&origin)).await;
    let (first, _, _, password) = kept(&s, &origin)[0].clone();
    sent(&s, &p, &origin, Zeroizing::new("alex".into()), Zeroizing::new(password.clone()));
    agent_signs_up(&s, &p, field(&origin)).await;
    let after = kept(&s, &origin);
    assert_eq!(after.len(), 2, "the second account has its own entry");
    assert_eq!(after.iter().find(|e| e.0 == first).unwrap().3, password, "the first account's password is untouched");
}

#[tokio::test]
async fn a_sign_up_for_another_user_name_never_replaces_the_password_made_before() {
    let s = state();
    let (p, origin) = (pane(&s, None), site());
    let as_user = |name: &str| Field { username: name.into(), ..field(&origin) };
    agent_signs_up(&s, &p, as_user("alex")).await;
    let (first, _, _, password) = kept(&s, &origin)[0].clone();
    // No form is reported sent (a button the listener doesn't know).
    agent_signs_up(&s, &p, as_user("sam")).await;
    let after = kept(&s, &origin);
    assert_eq!(after.len(), 2);
    assert_eq!(after.iter().find(|e| e.0 == first).unwrap().3, password);
}

#[tokio::test]
async fn a_missed_question_leaves_the_sign_in_listed_and_signing_in_with_it_confirms_it() {
    use crate::backend::vault::signins;
    use crate::server::browser_signin_offer::{answer, offer, profile_of, settled, Answer};
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    let (made, _, _, password) = kept(&s, &origin)[0].clone();
    give_up(&s, &p);
    let id = question(&s, &p)["id"].as_str().unwrap().to_string();
    answer(&s, &p, &id, Answer::NotNow).unwrap();

    let profile = profile_of(&s, &p).unwrap();
    let origins = [origin.clone()];
    let listed = signins::offered_to_person(&s.identity_store, &profile, &origins).unwrap();
    assert_eq!(listed.iter().map(|l| (l.entry.clone(), l.unconfirmed)).collect::<Vec<_>>(), [(made.clone(), true)]);
    assert!(signins::for_fill(&s.identity_store, &made, &profile, &origins, Some(("korp", None))).is_err(), "no agent is given it");
    // The pane's own list of the sign-ins its form can take.
    let in_the_pane = |state: &AppState| state.mstore.get::<Block>(&p).unwrap().unwrap().meta.get("browser:signins").cloned().unwrap_or(Value::Null);
    crate::server::browser_signin_fill::form(&s, &p, &origin);
    assert_eq!((in_the_pane(&s)[0]["entry"].as_str(), in_the_pane(&s)[0]["unconfirmed"].as_bool()), (Some(made.as_str()), Some(true)));

    // The person picks it and sends the form; while the page stays, nothing says the site took it.
    offer(&s, &p, &origin, Zeroizing::new("alex".into()), Some(Zeroizing::new(password)));
    assert_eq!(kept(&s, &origin)[0].2, [signups::SENT.to_string()]);
    settled(&s, &p);
    assert!(kept(&s, &origin)[0].2.is_empty());
    assert!(question(&s, &p).is_null(), "nothing to ask");
    assert_eq!((in_the_pane(&s)[0]["entry"].as_str(), in_the_pane(&s)[0]["unconfirmed"].as_bool()), (Some(made.as_str()), None));
}

/// A sent, unconfirmed entry signed in with from the person's list, and the page that follows: what the pane does on
/// a navigation, in its order (`credential.Navigated`, then what the new page reports).
async fn signed_in_with_it(s: &AppState) -> (String, String, String) {
    use crate::server::browser_signin_offer::{navigated, offer, settled};
    let (p, origin) = sent_sign_up(s).await;
    let (made, _, _, password) = kept(s, &origin)[0].clone();
    give_up(s, &p);
    offer(s, &p, &origin, Zeroizing::new("alex".into()), Some(Zeroizing::new(password)));
    settled(s, &p);
    navigated(&p);
    crate::server::browser_signin_fill::navigated(s, &p);
    (p, origin, made)
}

#[tokio::test]
async fn a_posted_sign_in_the_site_refuses_leaves_the_entry_sent_and_listed() {
    use crate::backend::vault::signins;
    let s = state();
    let (p, origin, made) = signed_in_with_it(&s).await;
    crate::server::browser_signin_fill::form(&s, &p, &origin);
    assert_eq!(kept(&s, &origin)[0].2, [signups::SENT.to_string()]);
    let profile = crate::server::browser_signin_offer::profile_of(&s, &p).unwrap();
    let listed = signins::offered_to_person(&s.identity_store, &profile, &[origin.clone()]).unwrap();
    assert_eq!(listed.iter().map(|l| (l.entry.clone(), l.unconfirmed)).collect::<Vec<_>>(), [(made, true)]);
    assert!(question(&s, &p).is_null(), "nothing is asked");
}

#[tokio::test]
async fn a_posted_sign_in_the_site_takes_stays_confirmed_when_a_later_page_has_a_form() {
    let s = state();
    let (p, origin, _) = signed_in_with_it(&s).await;
    assert!(kept(&s, &origin)[0].2.is_empty(), "the next page has no sign-in form");
    // Signing out later brings the form back: that says nothing about the sign-in.
    crate::server::browser_signin_offer::navigated(&p);
    crate::server::browser_signin_fill::form(&s, &p, &origin);
    assert!(kept(&s, &origin)[0].2.is_empty());
}

#[tokio::test]
async fn a_form_that_returns_after_the_watch_has_ended_takes_nothing_back() {
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    form_gone(&s, &p);
    let long_ago = Instant::now().checked_sub(WATCHED_FOR + Duration::from_secs(1)).expect("the machine has been up that long");
    LEFT.lock().get_mut(&p).expect("held while the form can come back").at = long_ago;
    form_back(&s, &p);
    assert!(kept(&s, &origin)[0].2.is_empty(), "the entry stays confirmed");
    assert!(question(&s, &p).is_null(), "nothing is asked");
}

#[tokio::test]
async fn a_confirmed_sign_up_s_password_is_dropped_when_the_watch_ends() {
    let s = state();
    let (p, _) = sent_sign_up(&s).await;
    form_gone(&s, &p);
    assert!(LEFT.lock().contains_key(&p));
    tokio::time::pause();
    tokio::time::sleep(WATCHED_FOR + Duration::from_secs(1)).await;
    assert!(!LEFT.lock().contains_key(&p), "with nothing else happening in any pane");
}

#[tokio::test]
async fn a_sign_in_that_confirmed_a_sign_up_is_dropped_when_it_can_no_longer_be_taken_back() {
    use crate::server::browser_signin_offer::holds_confirmed;
    let s = state();
    let (p, _, _) = signed_in_with_it(&s).await;
    assert!(holds_confirmed(&p));
    tokio::time::pause();
    tokio::time::sleep(Duration::from_secs(61)).await;
    assert!(!holds_confirmed(&p), "with nothing else happening in any pane");
}

/// Who History says marked `entry` as taken, newest last.
fn confirmed_by(s: &AppState, entry: &str) -> Vec<String> {
    let lines = s.identity_store.vault_activity_all().unwrap();
    lines.into_iter().filter(|l| l.entry_id == entry && l.action == "sent on sign-up").map(|l| l.actor).collect()
}

#[tokio::test]
async fn a_sign_up_the_app_sees_taken_is_recorded_as_agentmux_and_one_the_person_saves_as_theirs() {
    use crate::server::browser_signin_offer::{answer, Answer};
    let s = state();
    let (p, origin) = sent_sign_up(&s).await;
    form_gone(&s, &p);
    assert_eq!(confirmed_by(&s, &kept(&s, &origin)[0].0), ["AgentMux"]);

    let (p, origin) = sent_sign_up(&s).await;
    give_up(&s, &p);
    let id = question(&s, &p)["id"].as_str().unwrap().to_string();
    answer(&s, &p, &id, Answer::Save).unwrap();
    assert_eq!(confirmed_by(&s, &kept(&s, &origin)[0].0), ["you"]);
}
