// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::google_grants::GrantLevel;

fn scope(name: &str) -> String {
    format!("https://www.googleapis.com/auth/{name}")
}

#[test]
fn a_connect_asks_for_the_services_named_and_everything_the_account_already_holds() {
    // D3: the union, every time, so a token that doesn't carry earlier grants over still holds them all.
    let held = vec![scope("calendar.events.readonly"), scope("drive.file")];
    let asked = union_scopes(&[Service::Gmail], GrantLevel::Read, &held);
    assert_eq!(asked, [scope("calendar.events.readonly"), scope("drive.file"), scope("gmail.readonly")]);
    // A scope the account holds and the service also needs is asked once.
    let again = union_scopes(&[Service::Drive, Service::Gmail], GrantLevel::Read, &held);
    assert_eq!(again.iter().filter(|s| **s == scope("drive.file")).count(), 1);
    assert!(again.contains(&scope("gmail.readonly")));
}

#[test]
fn a_write_level_adds_the_write_scopes_of_each_service() {
    let asked = union_scopes(&[Service::Gmail], GrantLevel::Write, &[]);
    assert_eq!(asked, [scope("gmail.readonly"), scope("gmail.compose"), scope("gmail.modify")]);
}

#[test]
fn the_pane_may_stay_on_googles_sites_and_the_loopback_callback_and_nowhere_else() {
    let url = "https://accounts.google.com/o/oauth2/v2/auth?response_type=code&client_id=cid\
               &redirect_uri=http%3A%2F%2F127.0.0.1%3A51234%2Fcallback&scope=x&state=s";
    let origins = pane_origins(url);
    assert_eq!(origins, ["*.google.com", "*.gstatic.com", "*.googleusercontent.com", "http://127.0.0.1:51234"]);
    // A URL without a redirect adds no origin.
    assert_eq!(pane_origins("https://accounts.google.com/o/oauth2/v2/auth").len(), 3);
}

#[test]
fn services_are_named_one_of_the_three_and_at_least_one() {
    assert!(parse_services(&[]).unwrap_err().contains("services is required"));
    assert!(parse_services(&["mail".to_string()]).unwrap_err().contains("calendar, drive or gmail"));
    let parsed = parse_services(&["Gmail".to_string(), "calendar".to_string(), "gmail".to_string()]).unwrap();
    assert_eq!(parsed, [Service::Gmail, Service::Calendar]);
}

#[test]
fn only_the_agent_that_started_a_connect_may_ask_after_it() {
    owners().insert("sess-owned".to_string(), "agent-a".to_string());
    assert!(owns("agent-a", "sess-owned").is_ok());
    assert!(owns("agent-b", "sess-owned").unwrap_err().contains("another agent"));
    assert!(owns("agent-a", "sess-none").unwrap_err().contains("no connect with that session"));
    owners().remove("sess-owned");
}

#[tokio::test]
async fn a_connect_that_waits_blocks_a_second_one_from_the_same_agent() {
    let store = std::sync::Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    let opts = StartOptions {
        target: FlowTarget::New { name: String::new() },
        byo: Some(oauth_client::ByoCredentials {
            client_id: "cid".into(),
            client_secret: Some("csec".into()),
            mode: crate::identity::oauth_tokens::ClientMode::Byo,
        }),
        saved: None,
        extra_scopes: Vec::new(),
        save_client: false,
        cloud_signed_in: false,
        replace_user: false,
        open_system_browser: false,
        login_hint: None,
        session_id: None,
    };
    let (session, _) = oauth_client::start("google", opts, store.clone(), store).unwrap();
    owners().insert(session.clone(), "agent-wait".to_string());
    assert_eq!(waiting_session_of("agent-wait"), Some(session.clone()));
    assert_eq!(waiting_session_of("agent-other"), None);
    oauth_client::manager().cancel(&session);
    assert_eq!(waiting_session_of("agent-wait"), None, "a cancelled connect no longer waits");
    owners().remove(&session);
}

#[test]
fn an_agent_has_one_start_slot_at_a_time_and_gets_it_back_when_startup_ends() {
    let first = StartSlot::take("agent-slot").unwrap();
    assert!(StartSlot::take("agent-slot").unwrap_err().contains("just starting"), "an overlapping start is refused");
    assert!(StartSlot::take("agent-slot-other").is_ok(), "another agent has its own slot");
    drop(first);
    assert!(StartSlot::take("agent-slot").is_ok(), "the slot is free again once startup ends");
}

#[test]
fn a_connect_waits_for_the_real_consent_url_not_the_placeholder() {
    assert!(!url_ready(&OAuthStatus::Pending));
    assert!(!url_ready(&OAuthStatus::UrlAvailable { auth_url: String::new() }), "start's empty placeholder is not a URL");
    assert!(url_ready(&OAuthStatus::UrlAvailable { auth_url: "https://accounts.google.com/o/oauth2/v2/auth?x=1".into() }));
    assert!(url_ready(&OAuthStatus::Failed { error: "bind failed".into() }), "an ended flow stops the wait");
}

fn google_account(id: &str, email: &str, client_id: &str) -> crate::backend::storage::store::IdentityAccount {
    crate::backend::storage::store::IdentityAccount {
        id: id.into(),
        name: format!("google-{id}"),
        provider: "google".into(),
        kind: "oauth".into(),
        display_name: String::new(),
        secret_ref: crate::backend::storage::identities::SecretRef::Env { env_var: "X".into() },
        context: json!({ "email": email, "oauth": true, "oauth_client": { "mode": "builtin", "client_id": client_id } }),
        status: "valid".into(),
        created_at: 0,
        updated_at: 0,
    }
}

#[test]
fn one_email_with_two_connections_is_picked_by_the_service_asked_for() {
    let drive = google_account("drive", "me@example.com", "main.apps.googleusercontent.com");
    let gmail = google_account("gmail", "Me@Example.com", crate::identity::gmail_early::CLIENT_ID);
    // Drive's account comes first, as the list is sorted by email only: Gmail still finds its own.
    let both = vec![drive.clone(), gmail.clone()];
    assert_eq!(pick_account(both.clone(), "me@example.com", true).map(|a| a.id), Some("gmail".to_string()));
    assert_eq!(pick_account(both.clone(), "me@example.com", false).map(|a| a.id), Some("drive".to_string()));
    let reversed = vec![gmail, drive];
    assert_eq!(pick_account(reversed.clone(), "me@example.com", true).map(|a| a.id), Some("gmail".to_string()));
    assert_eq!(pick_account(reversed, "me@example.com", false).map(|a| a.id), Some("drive".to_string()));
}

#[test]
fn with_no_account_of_the_right_kind_the_first_of_that_email_is_kept_so_the_usual_refusal_applies() {
    let drive = google_account("drive", "me@example.com", "main.apps.googleusercontent.com");
    let other = google_account("other", "you@example.com", crate::identity::gmail_early::CLIENT_ID);
    assert_eq!(pick_account(vec![drive.clone(), other.clone()], "me@example.com", true).map(|a| a.id), Some("drive".to_string()));
    assert_eq!(pick_account(vec![other], "me@example.com", true).map(|a| a.id), None);
    assert_eq!(pick_account(vec![drive], "ME@example.com", false).map(|a| a.id), Some("drive".to_string()));
}

#[test]
fn gmail_alone_on_a_sign_in_that_cant_take_it_is_a_new_connection_for_the_same_address() {
    let old = google_account("old", "me@example.com", "main.apps.googleusercontent.com");
    let again = |services: &[Service], saved: bool, needs_own: bool| new_gmail_connection(&old, services, saved, needs_own);
    assert_eq!(again(&[Service::Gmail], false, true).as_deref(), Some("me@example.com"));
    assert_eq!(again(&[Service::Gmail], false, false), None, "a sign-in that can take Gmail keeps it");
    assert_eq!(again(&[Service::Gmail], true, true), None, "a client the person saved takes Gmail where it is");
    assert_eq!(again(&[Service::Gmail, Service::Drive], false, true), None, "mixed services get the usual answer");
    assert_eq!(again(&[Service::Drive], false, true), None);
}

#[test]
fn drive_on_a_sign_in_that_cant_take_gmail_asks_without_the_gmail_it_holds() {
    let held: Vec<String> = Service::Gmail.scopes(GrantLevel::Read).into_iter().chain(Service::Drive.scopes(GrantLevel::Read)).collect();
    let gmail = |scopes: &[String]| scopes.iter().any(|s| crate::identity::gmail_early::is_gmail_scope(s));
    let apart = union_scopes(&[Service::Drive], GrantLevel::Read, &held_for(held.clone(), &[Service::Drive], true));
    assert!(!gmail(&apart), "{apart:?}");
    assert!(Service::Drive.scopes(GrantLevel::Read).iter().all(|s| apart.contains(s)));
    // Gmail asked for by name stays in, so srv says why it can't be; a sign-in that takes Gmail keeps it.
    assert!(gmail(&held_for(held.clone(), &[Service::Drive, Service::Gmail], true)));
    assert_eq!(held_for(held.clone(), &[Service::Drive], false), held);
}
