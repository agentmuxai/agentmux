// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Signing out on a channel that belongs to another gateway: `muxbus_clear_bound` removes the recorded gateway's
//! sign-in (keychain entries, SQL row, per-agent credentials) and leaves the gateway in use untouched, so switching
//! back to the recorded gateway does not reconnect to the account that was just signed out of.
//!
//! Each test changes the channel and the gateway for the whole process, so each runs in a program of its own.

use super::*;
use crate::test_support::{ran_in_own_process, ISOLATED_AUTH_ENV_LOCK};

fn file_store() {
    static DIR: std::sync::OnceLock<tempfile::TempDir> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| tempfile::tempdir().unwrap());
    let _ = secret_store::use_file_store(dir.path().join("secrets"));
    assert_eq!(secret_store::backend_name(), "file", "these tests never touch the OS keychain");
}

fn creds(access_token: &str) -> MuxBusCredentials {
    MuxBusCredentials {
        cognito_domain: "login.example".into(),
        client_id: "made-up-client".into(),
        access_token: access_token.into(),
        refresh_token: "made-up-refresh".into(),
        id_token: "made-up-id-token".into(),
        expires_at: 4_000_000_000,
        user_email: "person@example.com".into(),
        user_sub: "user-1".into(),
    }
}

fn cred_rows(store: &Store, id_suffix: &str) -> i64 {
    let conn = store.conn.lock().unwrap();
    conn.query_row("SELECT COUNT(*) FROM db_muxbus_credentials WHERE id LIKE ?1", params![id_suffix], |r| r.get::<_, i64>(0)).unwrap()
}

fn agent_rows(store: &Store, prefix: &str) -> i64 {
    let conn = store.conn.lock().unwrap();
    conn.query_row("SELECT COUNT(*) FROM db_agent_credentials WHERE substr(agent_id, 1, length(?1)) = ?1", params![prefix], |r| r.get::<_, i64>(0)).unwrap()
}

/// This test's state root in `dir`, no home/shared overrides, optionally a named channel; returns the env to restore.
fn set_env(dir: &std::path::Path, channel: Option<&str>) -> Vec<(&'static str, Option<std::ffi::OsString>)> {
    let keys = ["AGENTMUX_STATE_DIR", "AGENTMUX_HOME_OVERRIDE", "AGENTMUX_SHARED_DIR", "AGENTMUX_CHANNEL", crate::muxbus::gateway::ENV_VAR];
    let saved: Vec<(&str, Option<std::ffi::OsString>)> = keys.iter().map(|k| (*k, std::env::var_os(k))).collect();
    std::env::set_var("AGENTMUX_STATE_DIR", dir);
    for k in ["AGENTMUX_HOME_OVERRIDE", "AGENTMUX_SHARED_DIR", crate::muxbus::gateway::ENV_VAR] {
        std::env::remove_var(k);
    }
    match channel {
        Some(channel) => std::env::set_var("AGENTMUX_CHANNEL", channel),
        None => std::env::remove_var("AGENTMUX_CHANNEL"),
    }
    saved
}

fn restore_env(saved: Vec<(&'static str, Option<std::ffi::OsString>)>) {
    for (key, value) in saved {
        match value {
            Some(v) => std::env::set_var(key, v),
            None => std::env::remove_var(key),
        }
    }
}

#[test]
fn signing_out_on_another_gateway_clears_the_recorded_gateways_sign_in() {
    if ran_in_own_process() {
        return;
    }
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    let dir = tempfile::tempdir().unwrap();
    let saved = set_env(dir.path(), None);

    let store = Store::open_in_memory().unwrap();

    // Another test in this process may have left the channel bound: forget that first, so loading the
    // sign-in below records this test's gateway.
    crate::muxbus::gateway::clear_binding();

    // This channel's sign-in lives on staging, with a per-agent credential under it.
    crate::muxbus::gateway::init(Some("staging"));
    store.muxbus_save(&creds("made-up-access-staging")).unwrap();
    store.agent_credential_save("agentx", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();
    // Loading it records staging as this channel's gateway.
    assert!(store.muxbus_load().unwrap().is_some());
    // While staging is the gateway in use there is no mismatch: the bound clear leaves it alone.
    store.muxbus_clear_bound().unwrap();
    assert_eq!(cred_rows(&store, "%@gateway:staging"), 1);

    // The channel now starts on another gateway, which gets a sign-in of its own here.
    crate::muxbus::gateway::init(Some("https://gateway.example.org"));
    assert!(crate::muxbus::gateway::signed_out_by_binding());
    store.muxbus_save(&creds("made-up-access-custom")).unwrap();
    store.agent_credential_save("agenty", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();

    store.muxbus_clear_bound().unwrap();

    // The recorded gateway's sign-in is gone from every store.
    let staging_ns = crate::muxbus::gateway::scoped_in(GLOBAL_KEYCHAIN_NS.to_string(), Some("staging"));
    assert!(secret_store::get_optional(&blob_key(&staging_ns)).unwrap().is_none(), "no keychain blob");
    assert!(read_split_tokens(&staging_ns).unwrap().is_none(), "no split tokens");
    assert_eq!(cred_rows(&store, "%@gateway:staging"), 0, "no credentials row");
    assert_eq!(agent_rows(&store, "gateway:staging/"), 0, "no per-agent credentials");

    // The gateway in use keeps its own sign-in.
    let custom_ns = crate::muxbus::gateway::scoped_in(GLOBAL_KEYCHAIN_NS.to_string(), Some("gateway.example.org"));
    let custom_kept = secret_store::get_optional(&blob_key(&custom_ns)).unwrap().is_some() || read_split_tokens(&custom_ns).unwrap().is_some();
    assert!(custom_kept, "the gateway in use keeps its keychain entries");
    assert_eq!(cred_rows(&store, "%@gateway:gateway.example.org"), 1, "and its credentials row");
    assert_eq!(agent_rows(&store, "gateway:gateway.example.org/"), 1, "and its per-agent credentials");

    // Back to the process defaults for the tests sharing this process.
    crate::muxbus::gateway::init(Some("production"));
    crate::muxbus::gateway::clear_binding();
    restore_env(saved);
}

#[test]
fn a_production_bound_clear_on_a_shared_channel_keeps_the_active_gateways_agent_credentials() {
    if ran_in_own_process() {
        return;
    }
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    let dir = tempfile::tempdir().unwrap();
    let channel = format!("clearbound-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let saved = set_env(dir.path(), Some(&channel));

    let store = Store::open_in_memory().unwrap();
    crate::muxbus::gateway::clear_binding();

    // This channel's sign-in lives on production, with a per-agent credential under it.
    crate::muxbus::gateway::init(Some("production"));
    store.muxbus_save(&creds("made-up-access-production")).unwrap();
    store.agent_credential_save("agentx", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();
    assert!(store.muxbus_load().unwrap().is_some());

    // The channel now starts on staging, which gets a per-agent credential of its own here.
    crate::muxbus::gateway::init(Some("staging"));
    assert!(crate::muxbus::gateway::signed_out_by_binding());
    store.muxbus_save(&creds("made-up-access-staging")).unwrap();
    store.agent_credential_save("agenty", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();

    store.muxbus_clear_bound().unwrap();

    // Production's sign-in is gone; staging's per-agent credential survives production's bare
    // `<channel>/` prefix.
    let prod_row = row_id_for(Some(&channel), store_is_channel_local());
    assert_eq!(cred_rows(&store, &prod_row), 0, "production row gone");
    let prod_ns = crate::muxbus::gateway::scoped_in(namespace_for(Some(&channel)), None);
    assert!(secret_store::get_optional(&blob_key(&prod_ns)).unwrap().is_none(), "no keychain blob");
    assert!(read_split_tokens(&prod_ns).unwrap().is_none(), "no split tokens");
    assert_eq!(agent_rows(&store, &format!("{channel}/")), 1, "only staging's agent credential remains");
    assert_eq!(agent_rows(&store, &format!("{channel}/gateway:staging/")), 1);
    assert_eq!(cred_rows(&store, "%@gateway:staging"), 1, "staging's own row untouched");

    crate::muxbus::gateway::init(Some("production"));
    crate::muxbus::gateway::clear_binding();
    restore_env(saved);
}

/// What a sign-out on `channel` would do with its token when the host-wide set holds `host_token`.
fn kept(channel: Option<&str>, host_token: &str) -> Vec<Option<String>> {
    let dir = tempfile::tempdir().unwrap();
    let saved = set_env(dir.path(), channel);
    let store = Store::open_in_memory().unwrap();
    crate::muxbus::gateway::clear_binding();
    crate::muxbus::gateway::init(Some("production"));
    delete_split_tokens(GLOBAL_KEYCHAIN_NS);
    store.muxbus_save(&creds("made-up-access")).unwrap();
    // On the installed release the save above is the host-wide set itself; a channel gets one beside its own.
    if channel.is_some() {
        let host = MuxBusTokens { access_token: "host-access".into(), refresh_token: host_token.into(), id_token: "host-id".into() };
        write_single_blob(GLOBAL_KEYCHAIN_NS, &host).unwrap();
    }
    let found = store.muxbus_sign_ins_to_end(std::time::Duration::from_secs(1));
    for one in &found {
        let creds = one.creds.as_ref().expect("readable");
        assert_eq!((creds.cognito_domain.as_str(), creds.client_id.as_str(), creds.refresh_token.as_str()), ("login.example", "made-up-client", "made-up-refresh"));
    }
    delete_split_tokens(GLOBAL_KEYCHAIN_NS);
    let _ = secret_store::delete(&blob_key(GLOBAL_KEYCHAIN_NS));
    crate::muxbus::gateway::clear_binding();
    restore_env(saved);
    found.into_iter().map(|one| one.keep).collect()
}

#[test]
fn a_channel_holding_the_installed_releases_token_does_not_revoke_it() {
    if ran_in_own_process() {
        return;
    }
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    let channel = format!("shared-{}", std::process::id());
    let same = kept(Some(&channel), "made-up-refresh");
    assert!(matches!(same.as_slice(), [Some(why)] if why.contains("installed release")), "{same:?}");
    // Its own token, when the installed release holds another: revoked as usual.
    assert_eq!(kept(Some(&channel), "another-refresh"), [None]);
}

#[test]
fn the_installed_release_revokes_its_own_token() {
    if ran_in_own_process() {
        return;
    }
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    assert_eq!(kept(None, "made-up-refresh"), [None]);
}

#[test]
fn a_channel_signed_out_by_the_binding_still_has_both_gateways_sign_ins_to_end() {
    if ran_in_own_process() {
        return;
    }
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    let dir = tempfile::tempdir().unwrap();
    let saved = set_env(dir.path(), None);
    let store = Store::open_in_memory().unwrap();
    crate::muxbus::gateway::clear_binding();

    crate::muxbus::gateway::init(Some("staging"));
    store.muxbus_save(&MuxBusCredentials { cognito_domain: "login.staging.example".into(), ..creds("made-up-access-staging") }).unwrap();
    assert!(store.muxbus_load().unwrap().is_some());

    crate::muxbus::gateway::init(Some("https://gateway.example.org"));
    assert!(crate::muxbus::gateway::signed_out_by_binding());
    store.muxbus_save(&creds("made-up-access-custom")).unwrap();

    let found = store.muxbus_sign_ins_to_end(std::time::Duration::from_secs(1));
    let ends: Vec<(Option<&str>, &str)> = found.iter().map(|one| (one.other_gateway.as_deref(), one.creds.as_ref().unwrap().cognito_domain.as_str())).collect();
    assert_eq!(ends, [(None, "login.example"), (Some("staging"), "login.staging.example")]);

    store.muxbus_clear().unwrap();
    store.muxbus_clear_bound().unwrap();
    crate::muxbus::gateway::clear_binding();
    crate::muxbus::gateway::init(Some("production"));
    crate::muxbus::gateway::clear_binding();
    restore_env(saved);
}

/// The whole sign-out, in the order `muxbus_disconnect` runs it: clear the gateway in use, clear the recorded
/// gateway, then forget the record. The handler itself reaches the network and the presence publisher, so the
/// sequence is run here at the storage layer it delegates to.
fn run_disconnect_sequence(store: &Store) {
    store.muxbus_clear().unwrap();
    store.muxbus_clear_bound().unwrap();
    crate::muxbus::gateway::clear_binding();
}

#[test]
fn the_whole_disconnect_sequence_on_another_gateway_leaves_nothing_of_either_gateway_behind() {
    if ran_in_own_process() {
        return;
    }
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    let dir = tempfile::tempdir().unwrap();
    let saved = set_env(dir.path(), None);

    let store = Store::open_in_memory().unwrap();
    crate::muxbus::gateway::clear_binding();

    // This channel's sign-in lives on a custom gateway, with a per-agent credential under it.
    crate::muxbus::gateway::init(Some("https://gateway.example.org"));
    store.muxbus_save(&creds("made-up-access-custom")).unwrap();
    store.agent_credential_save("agentx", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();
    assert!(store.muxbus_load().unwrap().is_some());

    // The channel now starts on staging, signed out by the binding; it gets a sign-in of its own here, and
    // production (a third gateway, neither recorded nor in use) holds one too.
    crate::muxbus::gateway::init(Some("staging"));
    assert!(crate::muxbus::gateway::signed_out_by_binding());
    store.muxbus_save(&creds("made-up-access-staging")).unwrap();
    store.agent_credential_save("agenty", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();
    crate::muxbus::gateway::init(Some("production"));
    store.muxbus_save(&creds("made-up-access-production")).unwrap();
    crate::muxbus::gateway::init(Some("staging"));

    run_disconnect_sequence(&store);

    // Neither gateway's sign-in is left in any store, and the record is forgotten.
    for scope in ["gateway.example.org", "staging"] {
        let ns = crate::muxbus::gateway::scoped_in(GLOBAL_KEYCHAIN_NS.to_string(), Some(scope));
        assert!(secret_store::get_optional(&blob_key(&ns)).unwrap().is_none(), "no keychain blob for {scope}");
        assert!(read_split_tokens(&ns).unwrap().is_none(), "no split tokens for {scope}");
        assert_eq!(cred_rows(&store, &format!("%@gateway:{scope}")), 0, "no credentials row for {scope}");
        assert_eq!(agent_rows(&store, &format!("gateway:{scope}/")), 0, "no per-agent credentials for {scope}");
    }
    assert!(!crate::muxbus::gateway::signed_out_by_binding(), "the record is forgotten");
    assert_eq!(crate::muxbus::gateway::bound_mismatch(), None);

    // A gateway the sequence did not name keeps its sign-in…
    crate::muxbus::gateway::init(Some("production"));
    assert!(store.muxbus_load().unwrap().is_some(), "production's sign-in survives");

    // …and starting again on the recorded gateway reconnects to nothing.
    crate::muxbus::gateway::clear_binding();
    crate::muxbus::gateway::init(Some("https://gateway.example.org"));
    assert!(store.muxbus_load().unwrap().is_none(), "nothing of the recorded gateway is left to reconnect with");

    crate::muxbus::gateway::init(Some("production"));
    crate::muxbus::gateway::clear_binding();
    restore_env(saved);
}

#[test]
fn the_whole_disconnect_sequence_with_production_recorded_on_a_named_channel_leaves_nothing_behind() {
    if ran_in_own_process() {
        return;
    }
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    let dir = tempfile::tempdir().unwrap();
    let channel = format!("wholedisc-{}-{}", std::process::id(), NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let saved = set_env(dir.path(), Some(&channel));

    let store = Store::open_in_memory().unwrap();
    crate::muxbus::gateway::clear_binding();

    // This named channel's sign-in lives on production, with a per-agent credential under it.
    crate::muxbus::gateway::init(Some("production"));
    store.muxbus_save(&creds("made-up-access-production")).unwrap();
    store.agent_credential_save("agentx", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();
    assert!(store.muxbus_load().unwrap().is_some());

    // The channel now starts on staging, which gets a sign-in of its own here.
    crate::muxbus::gateway::init(Some("staging"));
    assert!(crate::muxbus::gateway::signed_out_by_binding());
    store.muxbus_save(&creds("made-up-access-staging")).unwrap();
    store.agent_credential_save("agenty", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();

    run_disconnect_sequence(&store);

    // Production's ordinary names and staging's scoped names are both gone, and the record is forgotten.
    let prod_row = row_id_for(Some(&channel), store_is_channel_local());
    assert_eq!(cred_rows(&store, &prod_row), 0, "production row gone");
    let prod_ns = crate::muxbus::gateway::scoped_in(namespace_for(Some(&channel)), None);
    assert!(secret_store::get_optional(&blob_key(&prod_ns)).unwrap().is_none(), "no production keychain blob");
    assert!(read_split_tokens(&prod_ns).unwrap().is_none(), "no production split tokens");
    assert_eq!(cred_rows(&store, "%@gateway:staging"), 0, "staging row gone");
    assert_eq!(agent_rows(&store, &format!("{channel}/")), 0, "no per-agent credentials left under either gateway");
    assert!(!crate::muxbus::gateway::signed_out_by_binding(), "the record is forgotten");

    // Starting again on production reconnects to nothing.
    crate::muxbus::gateway::init(Some("production"));
    assert!(store.muxbus_load().unwrap().is_none(), "nothing of the recorded gateway is left to reconnect with");

    crate::muxbus::gateway::clear_binding();
    restore_env(saved);
}

/// A store with its own state directory and the file secret store, for one test; runs `check` and restores the environment.
fn with_store(check: impl FnOnce(&Store)) {
    let _lock = ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    file_store();
    let dir = tempfile::tempdir().unwrap();
    let saved = set_env(dir.path(), None);
    let store = Store::open_in_memory().unwrap();
    crate::muxbus::gateway::clear_binding();
    crate::muxbus::gateway::init(None);
    let _ = store.muxbus_clear();
    check(&store);
    let _ = store.muxbus_clear();
    restore_env(saved);
}

fn access_token_of(store: &Store) -> Option<String> {
    store.muxbus_load().unwrap().map(|c| c.access_token)
}

#[test]
fn a_refresh_of_the_sign_in_still_stored_is_saved() {
    if ran_in_own_process() {
        return;
    }
    with_store(|store| {
        let began_with = creds("made-up-access-1");
        store.muxbus_save(&began_with).unwrap();
        assert!(store.muxbus_save_refreshed(&began_with, &creds("made-up-access-2")).unwrap());
        assert_eq!(access_token_of(store).as_deref(), Some("made-up-access-2"));
    });
}

#[test]
fn signing_out_is_refused_while_the_keyring_is_locked_and_the_sign_in_stays() {
    use crate::identity::linux_keyring::fake;
    if ran_in_own_process() {
        return;
    }
    with_store(|store| {
        store.muxbus_save(&creds("made-up-access-1")).unwrap();
        fake::set_locked(true);
        let said = store.muxbus_clear().unwrap_err().to_string();
        assert!(said.contains("unlock the keyring first, then sign out"), "{said}");
        assert_eq!(cred_rows(store, "%"), 1, "nothing of it is removed");
        fake::set_locked(false);
        assert_eq!(access_token_of(store).as_deref(), Some("made-up-access-1"));
        store.muxbus_clear().unwrap();
        assert_eq!(cred_rows(store, "%"), 0);
    });
}

#[test]
fn a_refresh_that_ends_after_a_sign_out_stores_nothing() {
    if ran_in_own_process() {
        return;
    }
    with_store(|store| {
        let began_with = creds("made-up-access-1");
        store.muxbus_save(&began_with).unwrap();
        store.muxbus_clear().unwrap();
        assert!(!store.muxbus_save_refreshed(&began_with, &creds("made-up-access-2")).unwrap());
        assert_eq!(access_token_of(store), None);
    });
}

#[test]
fn a_refresh_leaves_a_sign_in_made_meanwhile_and_its_agents_credentials() {
    if ran_in_own_process() {
        return;
    }
    with_store(|store| {
        let began_with = creds("made-up-access-1");
        store.muxbus_save(&began_with).unwrap();
        let mut other = creds("made-up-access-other");
        other.user_sub = "user-2".into();
        other.refresh_token = "made-up-refresh-other".into();
        store.muxbus_save(&other).unwrap();
        store.agent_credential_save("agentx", "made-up-client", "made-up-secret", "made-up-endpoint").unwrap();
        assert!(!store.muxbus_save_refreshed(&began_with, &creds("made-up-access-2")).unwrap());
        assert_eq!(access_token_of(store).as_deref(), Some("made-up-access-other"));
        assert_eq!(agent_rows(store, "agentx"), 1);
    });
}

#[test]
fn a_sign_in_saved_after_a_sign_out_is_not_kept() {
    if ran_in_own_process() {
        return;
    }
    with_store(|store| {
        let mark = store.muxbus_sign_out_mark();
        store.muxbus_clear().unwrap();
        assert!(!store.muxbus_save_unless_signed_out(&creds("made-up-access-late"), mark).unwrap());
        assert_eq!(access_token_of(store), None);
        assert!(store.muxbus_save_unless_signed_out(&creds("made-up-access-new"), store.muxbus_sign_out_mark()).unwrap());
        assert_eq!(access_token_of(store).as_deref(), Some("made-up-access-new"));
    });
}

#[test]
fn a_refresh_is_saved_although_a_stale_second_layout_lies_beside_the_live_one() {
    if ran_in_own_process() {
        return;
    }
    with_store(|store| {
        let ns = keychain_namespace();
        let stale = MuxBusTokens { access_token: "made-up-old-access".into(), refresh_token: "made-up-old-refresh".into(), id_token: "made-up-old-id".into() };
        // The leftover is the layout this platform doesn't prefer: split entries from before the blob, or (Windows) the blob.
        if !cfg!(target_os = "windows") {
            write_split_tokens(&ns, &stale).unwrap();
        }
        let began_with = creds("made-up-access-1");
        store.muxbus_save(&began_with).unwrap();
        if cfg!(target_os = "windows") {
            secret_store::put(&blob_key(&ns), &serde_json::to_string(&stale).unwrap()).unwrap();
        }
        assert!(store.muxbus_save_refreshed(&began_with, &creds("made-up-access-2")).unwrap());
        assert_eq!(access_token_of(store).as_deref(), Some("made-up-access-2"));
    });
}

/// A token service on loopback that answers each refresh with the next of `rotated-1`, `rotated-2`, and records what it was sent.
async fn rotating_token_service() -> (String, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let sent: std::sync::Arc<std::sync::Mutex<Vec<String>>> = Default::default();
    let app = axum::Router::new().fallback({
        let sent = sent.clone();
        move |body: String| {
            let sent = sent.clone();
            async move {
                let mut sent = sent.lock().unwrap();
                sent.push(body);
                axum::Json(serde_json::json!({ "access_token": format!("made-up-access-{}", sent.len() + 1), "refresh_token": format!("rotated-{}", sent.len()), "expires_in": 3600 }))
            }
        }
    });
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (base, sent)
}

#[test]
fn a_second_refresh_begins_with_the_token_the_first_one_got_and_is_stored() {
    if ran_in_own_process() {
        return;
    }
    with_store(|_| {
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let (base, sent) = rotating_token_service().await;
            let store = std::sync::Arc::new(Store::open_in_memory().unwrap());
            let mut first = creds("made-up-access-1");
            first.cognito_domain = base;
            // A made-up id token that names `user-1`, as the save's account check reads it.
            first.id_token = "h.eyJzdWIiOiJ1c2VyLTEifQ.s".into();
            store.muxbus_save(&first).unwrap();
            let http = reqwest::Client::new();
            for _ in 0..2 {
                let current = store.muxbus_load().unwrap().unwrap();
                crate::muxbus::cloud_subscriber::sign_in::refresh_and_save(&store, current, None, &http).await.unwrap();
            }
            let sent = sent.lock().unwrap();
            assert!(sent[0].contains("refresh_token=made-up-refresh"), "{sent:?}");
            assert!(sent[1].contains("refresh_token=rotated-1"), "{sent:?}");
            let held = store.muxbus_load().unwrap().unwrap();
            assert_eq!((held.access_token.as_str(), held.refresh_token.as_str()), ("made-up-access-3", "rotated-2"));
            store.muxbus_clear().unwrap();
        });
    });
}
