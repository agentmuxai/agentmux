// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::obj::Block;

/// A site of its own for each test: the one-offer-per-site limit is shared.
fn site() -> String {
    format!("https://t{}.example.com", &uuid::Uuid::new_v4().simple().to_string()[..8])
}

fn state() -> AppState {
    crate::backend::vault::seal::use_test_key();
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

fn shown(state: &AppState, block_id: &str) -> Value {
    state.mstore.get::<Block>(block_id).unwrap().unwrap().meta.get(OFFER_META_KEY).cloned().unwrap_or(Value::Null)
}

fn z(s: &str) -> Zeroizing<String> {
    Zeroizing::new(s.to_string())
}

fn sign_in(state: &AppState, block_id: &str, site: &str, user: &str, password: &str) {
    offer(state, block_id, site, z(user), Some(z(password)));
}

fn personal(origin: &str) -> Space {
    Space { profile: signins::PERSONAL.into(), origin: origin.into(), realm: String::new(), proxy: false }
}

#[tokio::test]
async fn an_offer_shows_once_the_page_moves_on_with_only_the_origin_and_a_masked_user() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex@example.com", "correct horse");
    assert_eq!(shown(&s, &p), Value::Null, "not before the sign-in went through");
    settled(&s, &p);
    let offer = shown(&s, &p);
    assert_eq!((offer["origin"].as_str(), offer["user"].as_str(), offer["update"].as_bool()), (Some(site.as_str()), Some("al***"), Some(false)));
    assert!(!offer.to_string().contains("correct horse") && !offer.to_string().contains("alex@"));
    // Nobody was asked: the sign-in is kept as the strip shows, and the strip says so.
    assert_eq!(offer["saved"], json!(true));
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex@example.com", "correct horse").unwrap(), Some(true));
    assert!(OFFERS.lock().held.get(&p).is_some_and(|h| h.password.is_empty()), "the strip no longer holds the password");
}

#[tokio::test]
async fn the_sign_in_is_kept_in_the_tabs_profile_and_ok_takes_the_strip_down() {
    let s = state();
    let site = site();
    let p = pane(&s, Some("profile:p-0123456789ab"));
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    let id = shown(&s, &p)["id"].as_str().unwrap().to_string();
    let work = Space { profile: "profile:p-0123456789ab".into(), ..personal(&site) };
    assert_eq!(signins::saved_as(&s.identity_store, &work, "alex", "correct horse").unwrap(), Some(true), "kept before anyone answered");
    answer(&s, &p, &id, Answer::NotNow).unwrap();
    assert_eq!(shown(&s, &p), Value::Null);
    assert_eq!(signins::saved_as(&s.identity_store, &work, "alex", "correct horse").unwrap(), Some(true), "OK keeps it");
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap(), None);
    assert!(answer(&s, &p, &id, Answer::NotNow).is_err(), "a strip is answered once");
}

#[tokio::test]
async fn undo_removes_what_the_save_made_and_puts_back_the_password_it_replaced() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    let id = shown(&s, &p)["id"].as_str().unwrap().to_string();
    answer(&s, &p, &id, Answer::Undo).unwrap();
    assert_eq!(shown(&s, &p), Value::Null);
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap(), None, "the entry the save made is gone");

    // A new password for a saved user: Undo brings the earlier one back.
    let other = self::site();
    signins::save(&s.identity_store, &personal(&other), "alex", "correct horse").unwrap();
    let q = pane(&s, None);
    sign_in(&s, &q, &other, "alex", "battery staple");
    settled(&s, &q);
    assert_eq!(shown(&s, &q)["update"], json!(true));
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&other), "alex", "battery staple").unwrap(), Some(true));
    let id = shown(&s, &q)["id"].as_str().unwrap().to_string();
    answer(&s, &q, &id, Answer::Undo).unwrap();
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&other), "alex", "correct horse").unwrap(), Some(true), "the earlier password is back");
}

#[tokio::test]
async fn a_late_answer_to_an_offer_that_went_leaves_the_newer_one_up() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    let id = shown(&s, &p)["id"].as_str().unwrap().to_string();
    assert!(answer(&s, &p, "an-offer-that-went", Answer::NotNow).is_err());
    assert_eq!(shown(&s, &p)["id"].as_str(), Some(id.as_str()), "the offer still up stays up");
}

#[tokio::test]
async fn a_bar_whose_sign_in_srv_no_longer_holds_goes_at_its_first_answer() {
    let s = state();
    let p = pane(&s, None);
    // As after an srv restart: the bar is in the pane's meta, the pair is gone.
    show(&s, &p, json!({ "id": "from-before-a-restart", "origin": site(), "user": "al***", "update": false }));
    assert!(answer(&s, &p, "from-before-a-restart", Answer::NotNow).is_err());
    assert_eq!(shown(&s, &p), Value::Null);
}

#[tokio::test]
async fn a_new_sign_in_in_the_pane_takes_the_bar_of_the_one_it_replaces_down() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    assert!(shown(&s, &p)["id"].is_string());
    sign_in(&s, &p, &site, "alex", "battery staple");
    assert_eq!(shown(&s, &p), Value::Null, "its pair is gone, so its buttons would do nothing");
}

#[tokio::test]
async fn a_right_password_right_after_a_wrong_one_the_strip_kept_puts_the_earlier_one_back() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    signins::save(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap();
    sign_in(&s, &p, &site, "alex", "a wrong password");
    settled(&s, &p);
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "a wrong password").unwrap(), Some(true), "kept as the strip showed");
    // The person signs in again with the saved password within the site's one-strip window: what the strip kept goes.
    sign_in(&s, &p, &site, "alex", "correct horse");
    assert_eq!(shown(&s, &p), Value::Null, "the strip of the wrong one is down");
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap(), Some(true), "the good password is the saved one again");
    settled(&s, &p);
    assert_eq!(shown(&s, &p), Value::Null, "nothing to offer: the Vault holds it");
}

#[tokio::test]
async fn a_wrong_first_password_is_replaced_by_the_right_one_and_its_strip_is_not_held_back() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "a wrong password");
    settled(&s, &p);
    sign_in(&s, &p, &site, "alex", "correct horse");
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "a wrong password").unwrap(), None, "the wrong one the strip made is gone");
    // Within the 15 seconds a site's strip normally waits, this one shows and keeps the right one.
    settled(&s, &p);
    assert_eq!(shown(&s, &p)["saved"], json!(true));
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap(), Some(true));
}

#[tokio::test]
async fn another_user_signing_in_does_not_undo_the_first_ones_save() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    sign_in(&s, &p, &site, "sam", "battery staple");
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap(), Some(true), "a different user is not a retry");
}

#[tokio::test]
async fn incognito_never_offers() {
    let s = state();
    let site = site();
    let p = pane(&s, Some("incognito:aaaaaaaa-1111"));
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    assert_eq!(shown(&s, &p), Value::Null);
}

#[tokio::test]
async fn never_for_this_site_stops_the_offers_there_and_nowhere_else() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    let id = shown(&s, &p)["id"].as_str().unwrap().to_string();
    answer(&s, &p, &id, Answer::Never).unwrap();
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap(), None, "and what the strip kept is put back");
    let q = pane(&s, None);
    sign_in(&s, &q, &site, "sam", "battery staple");
    settled(&s, &q);
    assert_eq!(shown(&s, &q), Value::Null);
    let other = self::site();
    offer(&s, &q, &other, z("sam"), Some(z("battery staple")));
    settled(&s, &q);
    assert_eq!(shown(&s, &q)["origin"], other.as_str());
}

#[tokio::test]
async fn a_saved_sign_in_is_not_offered_again_and_a_new_password_is_an_update() {
    let s = state();
    let site = site();
    signins::save(&s.identity_store, &personal(&site), "alex", "correct horse").unwrap();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    assert_eq!(shown(&s, &p), Value::Null);
    sign_in(&s, &p, &site, "alex", "battery staple");
    settled(&s, &p);
    assert_eq!(shown(&s, &p)["update"], true);
}

#[tokio::test]
async fn a_user_name_sent_alone_is_joined_to_the_password_step() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    offer(&s, &p, &site, z("alex@example.com"), None);
    sign_in(&s, &p, &site, "", "correct horse");
    settled(&s, &p);
    assert_eq!(shown(&s, &p)["user"], "al***");
}

#[tokio::test]
async fn the_offer_goes_with_the_next_navigation_but_not_with_the_sign_in_finishing() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    settled(&s, &p);
    assert_ne!(shown(&s, &p), Value::Null, "a redirect right after is the same sign-in");
    OFFERS.lock().held.get_mut(&p).unwrap().shown_at = Some(Instant::now() - SETTLING);
    settled(&s, &p);
    assert_eq!(shown(&s, &p), Value::Null);
}

#[tokio::test]
async fn a_site_shows_one_offer_at_a_time() {
    let s = state();
    let site = site();
    let (p, q) = (pane(&s, None), pane(&s, None));
    sign_in(&s, &p, &site, "alex", "correct horse");
    settled(&s, &p);
    sign_in(&s, &q, &site, "sam", "battery staple");
    settled(&s, &q);
    assert_eq!(shown(&s, &q), Value::Null);
}

#[test]
fn an_answer_is_save_never_not_now_or_undo() {
    assert_eq!(Answer::parse("undo"), Some(Answer::Undo));
    assert_eq!(Answer::parse("save"), Some(Answer::Save));
    assert_eq!(Answer::parse("never"), Some(Answer::Never));
    assert_eq!(Answer::parse("not_now"), Some(Answer::NotNow));
    assert_eq!(Answer::parse("yes"), None);
}

#[tokio::test(start_paused = true)]
async fn a_held_sign_in_and_a_lone_user_name_go_after_two_minutes_shown_or_not() {
    let s = state();
    let site = site();
    let (p, q) = (pane(&s, None), pane(&s, None));
    // A failed sign-in leaves the password field up: nothing settles, no offer shows.
    sign_in(&s, &p, &site, "alex", "correct horse");
    offer(&s, &q, &site, z("sam"), None);
    assert!(OFFERS.lock().held.contains_key(&p) && OFFERS.lock().identifiers.contains_key(&q));
    tokio::time::sleep(HOLD + Duration::from_secs(1)).await;
    assert!(!OFFERS.lock().held.contains_key(&p), "the password isn't kept past two minutes");
    assert!(!OFFERS.lock().identifiers.contains_key(&q));
}

#[tokio::test]
async fn a_failed_answer_keeps_the_sign_in_only_within_its_two_minutes() {
    let s = state();
    let site = site();
    let p = pane(&s, None);
    sign_in(&s, &p, &site, "alex", "correct horse");
    // As `answer` does: the pair is out of the map while the answer is tried.
    let held = OFFERS.lock().held.remove(&p).unwrap();
    keep_after_failure(&p, held);
    assert!(OFFERS.lock().held.contains_key(&p), "a failed save keeps it, to try again");

    let mut held = OFFERS.lock().held.remove(&p).unwrap();
    held.at = Instant::now() - HOLD - Duration::from_secs(1);
    keep_after_failure(&p, held);
    assert!(!OFFERS.lock().held.contains_key(&p), "its expiry has run: nothing would drop it again");
}

#[tokio::test]
async fn a_bar_saved_with_a_pane_srv_holds_no_sign_in_for_is_cleared_when_the_host_registers() {
    let s = state();
    let (live, stale) = (pane(&s, None), pane(&s, None));
    // Two sites: a site shows one offer at a time.
    for p in [&live, &stale] {
        sign_in(&s, p, &site(), "alex", "correct horse");
        settled(&s, p);
    }
    // As after srv restarts: the bar is saved with the pane, the sign-in is gone.
    OFFERS.lock().held.remove(&stale);
    assert!(!shown(&s, &stale).is_null() && !shown(&s, &live).is_null());
    reset_bars(&s);
    assert!(shown(&s, &stale).is_null(), "a bar offering a sign-in srv no longer holds goes");
    assert!(!shown(&s, &live).is_null());
}

fn asks(state: &AppState, block_id: &str, site: &str, user: &str, password: &str) {
    ask_change(state, block_id, site, z(user), z(password), false);
}

/// The strip of `block_id` once it is another than `not`, and how long that took.
async fn next(state: &AppState, block_id: &str, not: &Value) -> (Value, Duration) {
    let from = Instant::now();
    for _ in 0..300 {
        let strip = shown(state, block_id);
        if !strip.is_null() && strip["id"] != not["id"] {
            return (strip, from.elapsed());
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    panic!("nothing else came up: {}", shown(state, block_id));
}

#[tokio::test]
async fn what_waits_comes_up_oldest_first_and_only_after_a_pause() {
    let s = state();
    let p = pane(&s, None);
    let sites = [site(), site(), site()];
    sites.iter().for_each(|site| asks(&s, &p, site, "alex", "new"));
    let first = shown(&s, &p);
    assert_eq!(first["origin"], sites[0].as_str());
    answer(&s, &p, first["id"].as_str().unwrap(), Answer::NotNow).unwrap();
    assert_eq!(shown(&s, &p), Value::Null);
    // A question asked in the pause waits behind those that are there.
    let fourth = site();
    asks(&s, &p, &fourth, "alex", "new");
    assert_eq!(shown(&s, &p), Value::Null);
    let (second, after) = next(&s, &p, &first).await;
    assert!(after >= turns::PAUSE, "{after:?}");
    assert_eq!(second["origin"], sites[1].as_str());
    answer(&s, &p, second["id"].as_str().unwrap(), Answer::NotNow).unwrap();
    let (third, _) = next(&s, &p, &second).await;
    assert_eq!(third["origin"], sites[2].as_str());
    answer(&s, &p, third["id"].as_str().unwrap(), Answer::NotNow).unwrap();
    assert_eq!(next(&s, &p, &third).await.0["origin"], fourth.as_str());
}

#[tokio::test]
async fn a_newer_question_about_the_same_account_takes_the_place_of_the_one_up_or_waiting() {
    let s = state();
    let (p, site, other) = (pane(&s, None), site(), site());
    asks(&s, &p, &site, "alex", "first");
    let first = shown(&s, &p);
    asks(&s, &p, &other, "alex", "waits");
    asks(&s, &p, &other, "alex", "waits too");
    asks(&s, &p, &site, "alex", "second");
    let second = shown(&s, &p);
    assert_eq!(second["origin"], site.as_str());
    assert_ne!(second["id"], first["id"]);
    answer(&s, &p, second["id"].as_str().unwrap(), Answer::Save).unwrap();
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&site), "alex", "second").unwrap(), Some(true));
    let (third, _) = next(&s, &p, &second).await;
    answer(&s, &p, third["id"].as_str().unwrap(), Answer::Save).unwrap();
    assert_eq!(signins::saved_as(&s.identity_store, &personal(&other), "alex", "waits too").unwrap(), Some(true));
    tokio::time::sleep(turns::PAUSE * 4).await;
    assert_eq!(shown(&s, &p), Value::Null, "nothing else waited");
}

#[tokio::test]
async fn a_newer_sign_in_takes_the_place_of_its_accounts_question_while_another_waits() {
    let s = state();
    let (p, site, other) = (pane(&s, None), site(), site());
    asks(&s, &p, &site, "alex", "unclear");
    asks(&s, &p, &other, "sam", "waits");
    sign_in(&s, &p, &site, "alex", "signed in with");
    assert_eq!(shown(&s, &p), Value::Null);
    settled(&s, &p);
    let strip = shown(&s, &p);
    assert_eq!((strip["origin"].as_str(), strip["saved"].as_bool()), (Some(site.as_str()), Some(true)), "{strip}");
    answer(&s, &p, strip["id"].as_str().unwrap(), Answer::NotNow).unwrap();
    assert_eq!(next(&s, &p, &strip).await.0["origin"], other.as_str());
}

#[tokio::test]
async fn a_question_about_a_sign_up_is_not_replaced_by_one_about_a_changed_password() {
    let s = state();
    let (p, site) = (pane(&s, None), site());
    let made = signups::create_by(&s.identity_store, &personal(&site), "alex", "made", None, "person").unwrap().0;
    ask_sign_up(&s, &p, &site, z("alex"), z("made"), made);
    let first = shown(&s, &p);
    asks(&s, &p, &self::site(), "sam", "new");
    assert_eq!(shown(&s, &p), first);
    drop_sign_up_question(&s, &p);
    assert_eq!(next(&s, &p, &first).await.0["user"], "sa***");
}

#[tokio::test]
async fn never_for_a_site_ends_what_waits_there_and_not_what_waits_for_another() {
    let s = state();
    let (p, site, other) = (pane(&s, None), site(), site());
    let never = |site: &str| s.identity_store.browser_signin_never_add(signins::PERSONAL, site, 1).unwrap();
    asks(&s, &p, &self::site(), "alex", "new");
    let first = shown(&s, &p);
    asks(&s, &p, &site, "alex", "new");
    asks(&s, &p, &other, "alex", "new");
    never(&site);
    answer(&s, &p, first["id"].as_str().unwrap(), Answer::NotNow).unwrap();
    assert_eq!(next(&s, &p, &first).await.0["origin"], other.as_str());
}

#[tokio::test]
async fn while_an_answer_is_carried_out_nothing_takes_the_strip_and_one_that_fails_keeps_it() {
    let s = state();
    let (p, site) = (pane(&s, None), site());
    asks(&s, &p, &site, "alex", "new");
    let first = shown(&s, &p);
    let (held, answering) = turns::Answering::of(&p, first["id"].as_str().unwrap()).unwrap();
    assert!(answer(&s, &p, first["id"].as_str().unwrap(), Answer::Save).is_err(), "it is being answered");
    asks(&s, &p, &self::site(), "sam", "new");
    sign_in(&s, &p, &self::site(), "kim", "new");
    assert!(!OFFERS.lock().held.contains_key(&p));
    keep_after_failure(&p, held);
    drop(answering);
    turns::refresh(&s, &p);
    assert_eq!(shown(&s, &p), first);

    // Unless a newer one of the account came meanwhile.
    let (held, answering) = turns::Answering::of(&p, first["id"].as_str().unwrap()).unwrap();
    asks(&s, &p, &site, "alex", "newer");
    keep_after_failure(&p, held);
    drop(answering);
    assert!(!OFFERS.lock().held.contains_key(&p));
}

#[tokio::test(start_paused = true)]
async fn what_waits_goes_when_its_time_is_over() {
    let s = state();
    let p = pane(&s, None);
    asks(&s, &p, &site(), "alex", "new");
    tokio::time::sleep(ASK_HOLD - HOLD - Duration::from_secs(60)).await;
    let first = shown(&s, &p);
    sign_in(&s, &p, &site(), "sam", "a sign-in");
    settled(&s, &p);
    assert_eq!(OFFERS.lock().waiting[&p].len(), 1);
    tokio::time::sleep(HOLD + Duration::from_secs(1)).await;
    assert!(OFFERS.lock().waiting.get(&p).is_none_or(Vec::is_empty), "a sign-in's password isn't kept past two minutes");
    assert_eq!(shown(&s, &p), first, "the question's own time isn't over");
}

/// How often Activity says that a password change of `site` was not asked about.
fn unasked(state: &AppState, site: &str) -> usize {
    let lines = serde_json::to_value(crate::backend::vault::activity(&state.identity_store, 50).unwrap()).unwrap();
    let of_site = |l: &&Value| l.to_string().contains(site) && l.to_string().contains("a password change was not asked about");
    lines.as_array().unwrap().iter().filter(of_site).count()
}

/// Pane `block_id` holds a sign-in that stands for a question about a change, and its two minutes are over. Its own
/// timer has not run yet.
fn stands_and_is_over(state: &AppState, block_id: &str, site: &str) {
    signins::save(&state.identity_store, &personal(site), "alex", "old").unwrap();
    sign_in(state, block_id, site, "alex", "new");
    let mut offers = OFFERS.lock();
    let held = offers.held.get_mut(block_id).unwrap();
    held.for_change = true;
    held.at = Instant::now() - HOLD - Duration::from_secs(1);
}

#[tokio::test]
async fn a_sign_in_that_stood_for_a_change_and_is_over_is_said_whoever_takes_it_away() {
    let s = state();
    // The next sign-in, in any tab.
    let (p, first) = (pane(&s, None), site());
    stands_and_is_over(&s, &p, &first);
    offer(&s, &pane(&s, None), &site(), z("sam"), None);
    assert!(!OFFERS.lock().held.contains_key(&p));
    assert_eq!(unasked(&s, &first), 1);
    // Its page moving on.
    let (p, second) = (pane(&s, None), site());
    stands_and_is_over(&s, &p, &second);
    settled(&s, &p);
    assert!(!OFFERS.lock().held.contains_key(&p) && shown(&s, &p).is_null());
    assert_eq!(unasked(&s, &second), 1);
}

#[tokio::test(start_paused = true)]
async fn a_sign_in_that_waited_and_cannot_be_saved_keeps_its_first_two_minutes() {
    let (s, site, elsewhere) = (state(), site(), site());
    let p = pane(&s, None);
    let entry = signins::save(&s.identity_store, &personal(&site), "alex", "old").unwrap();
    asks(&s, &p, &elsewhere, "sam", "sam's new one");
    let question = shown(&s, &p);
    sign_in(&s, &p, &site, "alex", "new");
    settled(&s, &p);
    // Ninety seconds later the question is answered, and the Vault can't open what it has.
    OFFERS.lock().waiting.get_mut(&p).unwrap()[0].at = Instant::now() - Duration::from_secs(90);
    let mut row = s.identity_store.vault_get(&entry).unwrap().unwrap();
    row.sealed = vec![1; 48];
    assert!(s.identity_store.vault_update(&row).unwrap());
    answer(&s, &p, question["id"].as_str().unwrap(), Answer::NotNow).unwrap();
    let (strip, _) = next(&s, &p, &question).await;
    assert_eq!(strip["saved"].as_bool(), Some(false), "{strip}");
    let left = |s: &AppState| OFFERS.lock().held.contains_key(&p) || !shown(s, &p).is_null();
    tokio::time::sleep(Duration::from_secs(20)).await;
    assert!(left(&s), "its time isn't over");
    tokio::time::sleep(Duration::from_secs(12)).await;
    assert!(!left(&s), "an unsaved password isn't kept past its two minutes");
}
