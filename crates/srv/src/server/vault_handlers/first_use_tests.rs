// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The first-use fallback for a site's HTTP sign-in prompt, through the calls the browser's own process makes
//! (`credential.Lookup`, `Fill`, `Delete`, `Rechallenged`): the login that names no realm answers once, only after the
//! person's yes, its realm is written only when the site did not ask again, and every refusal stays a refusal.

use std::time::Duration;

use super::identity_tests::{agent, setup};
use super::share_ask_tests::{broker, host, HOST_SECRET};
use super::*;
use crate::backend::vault::signins::Space;
use crate::server::prompt_realm;

const REALM: &str = "Staging realm";
const WAIT: Duration = Duration::from_millis(300);

async fn login_at(app: &axum::Router, site: &str, user: &str, extra: Value) -> String {
    let mut fields = json!({ "site": site, "username": user });
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        fields[k] = v;
    }
    let (s, made) = host(app, json!({ "op": "create", "kind": "login", "label": format!("{user} at {site}"), "fields": fields, "parts": { "password": "pw-first-use-value" } })).await;
    assert_eq!(s, StatusCode::OK, "{made}");
    made["data"]["id"].as_str().unwrap().to_string()
}

fn space(slug: &str, site: &str, realm: &str) -> Space {
    let profile = format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(&format!("uid-{slug}")));
    Space { profile, origin: site.into(), realm: realm.into(), proxy: false }
}

fn fields_of(state: &crate::server::AppState, id: &str) -> std::collections::BTreeMap<String, String> {
    vault::signins::fields_of(&state.identity_store.vault_get(id).unwrap().unwrap())
}

fn actions(state: &crate::server::AppState, id: &str) -> Vec<(String, String)> {
    let mut rows = vault::history::history_for(&state.identity_store, id, vault::history::Asker::Person, 50).unwrap();
    rows.reverse();
    rows.into_iter().map(|l| (l.action, l.actor)).collect()
}

async fn lookup(state: &crate::server::AppState, sp: &Space) -> Value {
    let out = broker(state, "Lookup", sp, Some(HOST_SECRET)).await;
    assert!(out.success, "{out:?}");
    out.data.unwrap_or_default()
}

fn share(state: &crate::server::AppState, id: &str, slug: &str) {
    assert!(vault::shares::add(&state.identity_store, id, &format!("uid-{slug}")).unwrap());
}

#[tokio::test]
async fn the_one_login_for_the_site_that_names_no_realm_answers_the_first_prompt_only_after_a_yes() {
    prompt_realm::set_commit_after_for_tests(WAIT);
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-a");
    let site = "https://staging.example.com";
    let id = login_at(&app, site, "alice", json!({})).await;
    let sp = space("vid-fu-a", site, REALM);
    assert_eq!(lookup(&state, &sp).await["found"], false, "not shared with the agent: nothing answers, nothing is said of the login");
    share(&state, &id, "vid-fu-a");
    let data = lookup(&state, &sp).await;
    assert_eq!((data["found"].as_bool(), data["first_use"].as_bool(), data["approval"].as_str(), data["shared"].as_bool(), data["username"].as_str()), (Some(true), Some(true), Some("ask"), Some(true), Some("al***")), "{data}");
    assert!(!data.to_string().contains("pw-first-use-value") && !data.to_string().contains("alice"), "{data}");

    // The password goes out only through Fill, which only the paired host may call.
    for secret in [None, Some("not-the-secret")] {
        let refused = broker(&state, "Fill", &sp, secret).await;
        assert!(!refused.success && refused.data.is_none(), "{refused:?}");
    }
    assert!(fields_of(&state, &id).get("realm").is_none());
    let filled = broker(&state, "Fill", &sp, Some(HOST_SECRET)).await;
    assert!(filled.success, "{filled:?}");
    assert_eq!((filled.data.as_ref().unwrap()["username"].as_str(), filled.data.as_ref().unwrap()["password"].as_str()), (Some("alice"), Some("pw-first-use-value")));
    assert!(fields_of(&state, &id).get("realm").is_none(), "not written at the answer: the site has not accepted it yet");
    let used = actions(&state, &id);
    assert!(used.iter().any(|(a, who)| a == "signed in at a prompt" && who.contains("vid-fu-a")), "{used:?}");
    assert!(!used.iter().any(|(a, _)| a == "signed in"), "a use at a prompt is not logged as a web form's sign-in: {used:?}");
}

#[tokio::test]
async fn the_realm_is_written_once_nothing_asked_again_and_the_login_then_answers_by_its_realm() {
    prompt_realm::set_commit_after_for_tests(WAIT);
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-b");
    let site = "https://staging.example.com";
    let id = login_at(&app, site, "alice", json!({})).await;
    share(&state, &id, "vid-fu-b");
    let sp = space("vid-fu-b", site, REALM);
    lookup(&state, &sp).await;
    assert!(broker(&state, "Fill", &sp, Some(HOST_SECRET)).await.success);
    tokio::time::sleep(WAIT * 3).await;
    assert_eq!(fields_of(&state, &id).get("realm").map(String::as_str), Some(REALM));
    let lines = actions(&state, &id);
    assert!(lines.iter().any(|(a, who)| a == "realm recorded at first use" && who.contains("vid-fu-b")), "who: {lines:?}");
    // From then on an ordinary login for that realm: no first use, and another realm gets nothing.
    let data = lookup(&state, &sp).await;
    assert_eq!((data["found"].as_bool(), data.get("first_use"), data["approval"].as_str()), (Some(true), None, Some("ask")), "{data}");
    assert_eq!(lookup(&state, &space("vid-fu-b", site, "Another realm")).await["found"], false, "never to another realm");
}

#[tokio::test]
async fn a_site_that_asks_again_records_no_realm_and_marks_the_login_refused_so_it_is_not_asked_about_again() {
    prompt_realm::set_commit_after_for_tests(WAIT);
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-c");
    // Each way the host reports a repeated prompt, on a site of its own: a refusal marks the login the site was just given.
    for (n, repeat) in ["Rechallenged", "Delete"].into_iter().enumerate() {
        let site = format!("https://staging{n}.example.com");
        let id = login_at(&app, &site, "alice", json!({})).await;
        share(&state, &id, "vid-fu-c");
        let sp = space("vid-fu-c", &site, REALM);
        assert_eq!(lookup(&state, &sp).await["first_use"], true, "{repeat}: asked once");
        assert!(broker(&state, "Fill", &sp, Some(HOST_SECRET)).await.success);
        assert!(broker(&state, repeat, &sp, Some(HOST_SECRET)).await.success, "{repeat}");
        tokio::time::sleep(Duration::from_millis(900)).await;
        assert!(fields_of(&state, &id).get("realm").is_none(), "{repeat}: a repeated prompt records nothing");
        let tags = state.identity_store.vault_get(&id).unwrap().unwrap().tags;
        assert!(tags.contains("refused"), "{repeat}: a site's second 401 marks the login the site refused: {tags}");
        assert_eq!(lookup(&state, &sp).await["found"], false, "{repeat}: the question does not come back");
    }
    // A new question alone (the site was not heard from) records nothing and marks nothing.
    let site = "https://staging.example.com";
    let id = login_at(&app, site, "alice", json!({})).await;
    share(&state, &id, "vid-fu-c");
    let sp = space("vid-fu-c", site, REALM);
    lookup(&state, &sp).await;
    assert!(broker(&state, "Fill", &sp, Some(HOST_SECRET)).await.success);
    lookup(&state, &sp).await;
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert!(fields_of(&state, &id).get("realm").is_none());
    assert!(!state.identity_store.vault_get(&id).unwrap().unwrap().tags.contains("refused"));
    // A caller without the host's secret ends nothing.
    lookup(&state, &sp).await;
    assert!(broker(&state, "Fill", &sp, Some(HOST_SECRET)).await.success);
    let no = broker(&state, "Rechallenged", &sp, None).await;
    assert!(!no.success, "{no:?}");
    tokio::time::sleep(Duration::from_millis(900)).await;
    assert_eq!(fields_of(&state, &id).get("realm").map(String::as_str), Some(REALM), "the wait ran out: it is the host's word only");
}

#[tokio::test]
async fn a_fill_gives_a_first_use_login_only_after_the_question_about_it_and_only_once() {
    prompt_realm::set_commit_after_for_tests(WAIT);
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-h");
    let site = "https://staging.example.com";
    let id = login_at(&app, site, "alice", json!({})).await;
    share(&state, &id, "vid-fu-h");
    let sp = space("vid-fu-h", site, REALM);
    // The password is never given to a Fill that follows no Lookup, with or without the host's secret.
    for secret in [None, Some("not-the-secret"), Some(HOST_SECRET)] {
        let asked = broker(&state, "Fill", &sp, secret).await;
        assert!(!asked.success && asked.data.is_none(), "{secret:?}: {asked:?}");
    }
    lookup(&state, &sp).await;
    // A caller without the secret can't use the question the host asked.
    assert!(broker(&state, "Fill", &sp, None).await.data.is_none());
    assert!(broker(&state, "Fill", &sp, Some(HOST_SECRET)).await.success, "the host's answer to its own question");
    let again = broker(&state, "Fill", &sp, Some(HOST_SECRET)).await;
    assert!(!again.success && again.data.is_none(), "one answer per question: {again:?}");
    // The same origin written as a page's address on it is the same prompt.
    let paged = Space { origin: "https://staging.example.com:443/login?next=1".into(), ..sp.clone() };
    lookup(&state, &paged).await;
    assert!(broker(&state, "Fill", &sp, Some(HOST_SECRET)).await.success);
    tokio::time::sleep(WAIT * 3).await;
    // Another login than the one offered is never what a Fill gives: a second login now makes it a choice.
    let other = login_at(&app, "https://staging2.example.com", "bob", json!({})).await;
    share(&state, &other, "vid-fu-h");
    assert_eq!(lookup(&state, &space("vid-fu-h", "https://staging2.example.com", REALM)).await["first_use"], true);
    assert!(!broker(&state, "Fill", &space("vid-fu-h", "https://staging3.example.com", REALM), Some(HOST_SECRET)).await.success);
}

#[tokio::test]
async fn a_subresource_challenge_from_another_origin_is_that_origins_and_not_the_pages() {
    // The host reports the origin that answered 401 (the challenger), whatever page asked for the resource: a page on A
    // whose subresource from B raises the 401 is a prompt of B. A's login is not offered for it, and B's has none.
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-i");
    let a = login_at(&app, "https://site-a.example.com", "alice", json!({})).await;
    share(&state, &a, "vid-fu-i");
    assert_eq!(lookup(&state, &space("vid-fu-i", "https://site-a.example.com", REALM)).await["first_use"], true, "A's own prompt");
    for challenger in ["https://site-b.example.com", "https://site-b.example.com:8443", "https://site-a.example.com.site-b.example.com"] {
        let data = lookup(&state, &space("vid-fu-i", challenger, REALM)).await;
        assert_eq!(data["found"], false, "{challenger}: {data}");
        assert!(!broker(&state, "Fill", &space("vid-fu-i", challenger, REALM), Some(HOST_SECRET)).await.success, "{challenger}");
    }
}

#[tokio::test]
async fn every_refusal_leaves_the_login_unused() {
    prompt_realm::set_commit_after_for_tests(WAIT);
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-d");
    let sp_of = |site: &str| space("vid-fu-d", site, REALM);

    // Never across origins: a login for another site, port or scheme answers nothing.
    let id = login_at(&app, "https://other.example.com", "alice", json!({})).await;
    share(&state, &id, "vid-fu-d");
    for site in ["https://staging.example.com", "https://other.example.com:8443", "http://other.example.com"] {
        assert_eq!(lookup(&state, &sp_of(site)).await["found"], false, "{site}");
        assert!(!broker(&state, "Fill", &sp_of(site), Some(HOST_SECRET)).await.success, "{site}");
    }

    // Never on plain http (loopback excepted): not even its own origin.
    let plain = login_at(&app, "http://intranet.example.com", "alice", json!({})).await;
    share(&state, &plain, "vid-fu-d");
    assert_eq!(lookup(&state, &sp_of("http://intranet.example.com")).await["found"], false);
    assert!(!broker(&state, "Fill", &sp_of("http://intranet.example.com"), Some(HOST_SECRET)).await.success);
    let local = login_at(&app, "http://127.0.0.1:8080", "alice", json!({})).await;
    share(&state, &local, "vid-fu-d");
    assert_eq!(lookup(&state, &sp_of("http://127.0.0.1:8080")).await["first_use"], true, "loopback, for development");

    // Never a login saved for another realm.
    let other = login_at(&app, "https://realms.example.com", "alice", json!({ "realm": "Admin area" })).await;
    share(&state, &other, "vid-fu-d");
    assert_eq!(lookup(&state, &sp_of("https://realms.example.com")).await["found"], false);
    assert!(fields_of(&state, &other).get("realm").map(String::as_str) == Some("Admin area"));

    // Never when two logins for the site name no realm.
    let site = "https://two.example.com";
    let a = login_at(&app, site, "alice", json!({})).await;
    let b = login_at(&app, site, "bob", json!({})).await;
    share(&state, &a, "vid-fu-d");
    share(&state, &b, "vid-fu-d");
    assert_eq!(lookup(&state, &sp_of(site)).await["found"], false);
    assert!(!broker(&state, "Fill", &sp_of(site), Some(HOST_SECRET)).await.success);

    // Never a login a web form has used.
    let used = login_at(&app, "https://forms.example.com", "alice", json!({})).await;
    share(&state, &used, "vid-fu-d");
    assert_eq!(lookup(&state, &sp_of("https://forms.example.com")).await["first_use"], true);
    vault::record(&state.identity_store, &used, "Forms", vault::PERSON, "filled a web form", "https://forms.example.com", "done");
    assert_eq!(lookup(&state, &sp_of("https://forms.example.com")).await["found"], false);
    assert!(!broker(&state, "Fill", &sp_of("https://forms.example.com"), Some(HOST_SECRET)).await.success);

    // A proxy's prompt is never answered by guess, nor another agent's profile.
    let proxy = Space { proxy: true, ..sp_of("https://staging.example.com") };
    assert_eq!(lookup(&state, &proxy).await["found"], false);
    let _other = agent(&state, "vid-fu-e");
    assert_eq!(lookup(&state, &space("vid-fu-e", "http://127.0.0.1:8080", REALM)).await["found"], false, "not shared with that agent");
    // None of those wrote a realm or a use line.
    for id in [&id, &plain, &other, &a, &b] {
        assert!(!actions(&state, id).iter().any(|(a, _)| a == "signed in at a prompt" || a == "realm recorded at first use"));
    }
}

#[tokio::test]
async fn a_login_with_the_prompts_own_realm_is_the_match_and_keeps_its_asking_rules() {
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-f");
    let site = "https://staging.example.com";
    let bare = login_at(&app, site, "alice", json!({})).await;
    let exact = login_at(&app, site, "bob", json!({ "realm": REALM })).await;
    share(&state, &bare, "vid-fu-f");
    share(&state, &exact, "vid-fu-f");
    let data = lookup(&state, &space("vid-fu-f", site, REALM)).await;
    assert_eq!((data["username"].as_str(), data.get("first_use")), (Some("bo***"), None), "{data}");
}

#[tokio::test]
async fn the_reason_nothing_answered_is_the_actual_one_and_never_a_value() {
    let (_app, state) = setup().await;
    let said = crate::server::vault_prompt_share::why_not(&state, "no-such-pane", "https://staging.example.com", REALM, false).expect("a pane with no profile says why");
    assert!(said.contains("keeps no saved sign-ins") && !said.contains("pw-first-use-value"), "{said}");
}

#[tokio::test]
async fn a_listed_site_is_asked_about_and_names_the_saved_site_whatever_yes_the_saved_site_has() {
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-j");
    let (site, other) = ("https://home.example.com", "https://sso.example.com");
    let id = login_at(&app, site, "alice", json!({ "realm": REALM, "also_sites": other })).await;
    let own = space("vid-fu-j", site, REALM);
    let Ok(vault::shares::Asked::Ask(ask)) = vault::shares::plan_ask(&state.identity_store, &id, "vid-fu-j", "uid-vid-fu-j", Some("to sign in")) else { panic!("the person is asked to share it") };
    vault::shares::grant_asked_always(&state.identity_store, &ask, "uid-vid-fu-j", &own.profile, vault::PERSON).unwrap();
    let data = lookup(&state, &own).await;
    assert_eq!((data["approval"].as_str(), data.get("first_use")), (Some("granted"), None), "{data}");

    // At the listed site: the shared login, and the person's own in their own pane.
    let personal = Space { profile: "personal".into(), ..space("vid-fu-j", other, REALM) };
    for sp in [space("vid-fu-j", other, REALM), personal] {
        let data = lookup(&state, &sp).await;
        assert_eq!((data["approval"].as_str(), data["first_use"].as_bool(), data["extra_site"].as_bool(), data["saved_site"].as_str()), (Some("ask"), Some(true), Some(true), Some(site)), "{data}");
    }
}

#[tokio::test]
async fn a_listed_site_that_asks_again_is_not_given_the_login_again_and_its_own_site_still_is() {
    prompt_realm::set_commit_after_for_tests(WAIT);
    let (app, state) = setup().await;
    let _t = agent(&state, "vid-fu-k");
    let (site, other) = ("https://home2.example.com", "https://sso2.example.com");
    let id = login_at(&app, site, "alice", json!({ "realm": REALM, "also_sites": other })).await;
    share(&state, &id, "vid-fu-k");
    let there = space("vid-fu-k", other, REALM);
    assert_eq!(lookup(&state, &there).await["first_use"], true);
    assert!(broker(&state, "Fill", &there, Some(HOST_SECRET)).await.success);
    assert!(broker(&state, "Rechallenged", &there, Some(HOST_SECRET)).await.success);
    assert_eq!(lookup(&state, &there).await["found"], false, "the question does not come back there");
    assert_eq!(lookup(&state, &space("vid-fu-k", site, REALM)).await["found"], true, "its own site is not marked");
}
