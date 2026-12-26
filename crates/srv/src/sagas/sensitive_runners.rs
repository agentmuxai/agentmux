// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! What runs each sensitive operation when its countdown ends unvetoed
//! (`SPEC_SUPER_AGENT_2026_10_25.md` §4, §5). Each runner calls the operation's own code path
//! unchanged: no power is added, only who may start it.

use std::sync::Arc;

use crate::backend::sensitive_requests::Request;
use crate::backend::upgrade_request::{self, Outcome};
use crate::sagas::sensitive_window as window;
use crate::server::widget_agent_handlers::{being_refused, InstallTarget};
use crate::server::AppState;

/// Say what runs each operation that has a runner. Idempotent: every connection calls it.
pub fn register_all() {
    window::register_default_runner("upgrade", Arc::new(|state, request| Box::pin(upgrade(state, request))));
    window::register_default_runner("rollback", Arc::new(|state, request| Box::pin(rollback(state, request))));
    window::register_default_runner(
        "desktop_control_grant",
        Arc::new(|state, request| Box::pin(async move { crate::server::app_api::desktop::grant_after_countdown(&state, &request.id, request.decided_by.as_deref()) })),
    );
    window::register_default_runner(
        "os_prompt_answer",
        Arc::new(|state, request| Box::pin(async move { crate::server::browser_permission::grant_after_countdown(&state, &request.id) })),
    );
    window::register_default_runner(
        "vault_place_add",
        Arc::new(|state, request| Box::pin(async move { crate::server::vault_place_hold::run_after_countdown(&state, &request.id).await })),
    );
    // A pin change an agent asked for (`Agents ask_pin_change`): made when the countdown ends unvetoed, as the agent that asked.
    for op in [crate::server::app_api::pin_review::OP_MOVE, crate::server::app_api::pin_review::OP_FORGET] {
        window::register_default_runner(op, Arc::new(|state, request| Box::pin(crate::server::app_api::pin_review::run_after_countdown(state, request))));
    }
    window::register_default_runner(
        "vault_route_bind",
        Arc::new(|state, request| Box::pin(async move { crate::server::vault_place_hold::run_after_countdown(&state, &request.id).await })),
    );
    for op in crate::server::widget_agent_handlers::INSTALL_OPS {
        window::register_default_runner(op, Arc::new(|state, request| Box::pin(widget_install(state, request))));
    }
    window::register_default_runner(
        "resume_agent_browsing",
        Arc::new(|state, request| {
            Box::pin(async move {
                // Recorded as the agent that asked, never as the person.
                crate::server::browser_pause_all::lift_asked_at(&state, &request.requester_slug, request.created_ms)
            })
        }),
    );
    window::register_default_runner("cloud_gateway_change", Arc::new(|state, request| Box::pin(crate::server::gateway_change::run_after_countdown(state, request))));
    window::register_default_runner("disk_cleanup", Arc::new(|state, request| Box::pin(disk_cleanup(state, request))));
    window::register_default_runner("agent_move_in", Arc::new(|state, request| Box::pin(crate::server::remote_ops::move_consent::run_after_countdown(state, request))));
    window::register_default_runner("drone_fire", Arc::new(|state, request| Box::pin(crate::server::drone_fire::run_after_countdown(state, request))));
}

/// Why a release can't be installed, as the requester is told.
fn why_not(outcome: &Outcome) -> String {
    match outcome {
        Outcome::UpToDate { current } => format!("AgentMux {current} is already the latest release"),
        Outcome::Unavailable { message, .. } => message.clone(),
        _ => "that release can't be installed now".to_string(),
    }
}

/// Start the upgrade the request named, if it is still the release to install. The agents that
/// asked hear if it stops short, as they do when the person's own turn starts one.
async fn upgrade(state: AppState, request: Request) -> Result<(), String> {
    let wanted = request.facts.get("version").cloned().unwrap_or_default();
    let status = crate::backend::update::check::check_now().await.unwrap_or_else(|_| crate::backend::update::check::current_status());
    let version = upgrade_request::installable(&status, Some(&wanted)).map_err(|o| why_not(&o))?;
    let handler = crate::backend::reactive::get_global_handler();
    let mut askers = upgrade_request::resolve_started(&state.broker, &state.mstore, &version);
    askers.extend(request.askers().into_iter().filter_map(|uid| handler.block_for_uid(uid)));
    tracing::info!(version = %version, requester = %request.requester_slug, "upgrade: approved and not vetoed; starting");
    upgrade_request::start_upgrade(version, askers);
    Ok(())
}

/// Go back to the version the request named, if it is still the one this install would go back to. The agents that are in a turn
/// are waited for, as for an upgrade.
async fn rollback(_state: AppState, request: Request) -> Result<(), String> {
    let wanted = request.facts.get("version").cloned().unwrap_or_default();
    let have = crate::backend::update::rollback::available()?;
    if have != wanted {
        return Err(format!("this install would now go back to {have}, not {wanted}; ask again"));
    }
    tracing::info!(version = %have, requester = %request.requester_slug, "rollback: approved and not vetoed; starting");
    crate::backend::update::rollback::start(false).map(|_| ())
}

/// Run the build-folder cleanup the request asked for: the pass a low disk runs, on this computer's
/// agents' folder. What it removes is logged (`build-cache-cleanup.log`) and rebuilt on demand.
async fn disk_cleanup(state: AppState, request: Request) -> Result<(), String> {
    let config = state.config_watcher.clone();
    let done = tokio::task::spawn_blocking(move || crate::backend::build_cache_service::clean_when_asked(&config)).await.map_err(|e| e.to_string())??;
    tracing::info!(requester = %request.requester_slug, approver = ?request.decided_by, "disk cleanup: asked, approved and not vetoed: {done}");
    Ok(())
}

/// Approve the package the request was filed for, as the person's approval of it would, if it is
/// still exactly that version and signer. The person's countdown was the check.
async fn widget_install(state: AppState, request: Request) -> Result<(), String> {
    let target = InstallTarget::of(&request).ok_or("this request doesn't say which package it is for; ask with Widget install")?;
    if being_refused(&target) {
        return Err("the person said no to this version of the widget".to_string());
    }
    let service = crate::backend::widget::packages::service().ok_or("widget packages aren't available on this AgentMux")?;
    // The person may have answered meanwhile, in Settings: turned it off (a later approval must not turn it back on)
    // or approved it themselves (nothing left to do).
    if service.turned_off(&target.id) {
        return Err("the person turned this widget off in the meantime; it stays off".to_string());
    }
    let approved = crate::backend::widget::packages::WidgetState::Approved;
    let waits = service.waiting(&target.id).is_some_and(|w| w.hash == target.hash);
    if !waits && service.list().iter().any(|p| p.id == target.id && p.hash == target.hash && p.state == approved) {
        return Ok(());
    }
    let svc = service.clone();
    let t = target.clone();
    let st = state.clone();
    tokio::task::spawn_blocking(move || crate::server::widget_handlers::approve_widget(&st, &svc, &t.id, &t.hash, &t.signer))
        .await
        .map_err(|e| e.to_string())??;
    tracing::info!(id = %target.id, requester = %request.requester_slug, approver = ?request.decided_by, "widget package approved through a sensitive request");
    crate::backend::widget::packages::refresh_off_thread(&state.config_watcher, &state.event_bus, &state.broker).await;
    if crate::backend::widget::requests::requests().answer(&target.id, &target.hash, crate::backend::widget::requests::Answer::Approved) {
        crate::server::widget_agent_handlers::publish_requests(&state);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    use serde_json::json;

    /// What runs an approved upgrade or rollback is registered by the start-up call alone, with no connection made: a Headless
    /// host with no browser open never makes one, and approving there was refused with "can't be run from here yet".
    #[test]
    fn the_runners_come_from_start_up_not_from_a_connection() {
        register_all();
        for op in ["upgrade", "rollback", "disk_cleanup", "widget_install", "widget_update"] {
            assert!(window::has_runner(op), "{op} has no runner after register_all");
        }
        // Registering again (every connection does) leaves the first registration in place.
        register_all();
        assert!(window::has_runner("upgrade"));
    }

    /// A package copied in and listed, as `WidgetInstall` leaves it.
    async fn installed(state: &AppState, id: &str, kind: &str, permissions: serde_json::Value) -> crate::backend::widget::packages::WidgetPackageInfo {
        crate::backend::widget::packages::WidgetPackages::for_tests();
        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join(id);
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(
            src.join("widget.json"),
            json!({ "manifestVersion": 1, "id": id, "name": "Made by an agent", "version": "1.0.0", "kind": kind, "entry": "index.html",
                    "permissions": permissions, "contributes": { "panes": [{ "name": "main" }] } })
            .to_string(),
        )
        .unwrap();
        std::fs::write(src.join("index.html"), "<p>hi</p>").unwrap();
        let svc = crate::backend::widget::packages::service().unwrap();
        crate::backend::widget::packages::install(&svc.widgets_dir, &src, true).unwrap();
        crate::backend::widget::packages::refresh_off_thread(&state.config_watcher, &state.event_bus, &state.broker)
            .await
            .into_iter()
            .find(|p| p.id == id)
            .unwrap()
    }

    fn filed(pkg: &crate::backend::widget::packages::WidgetPackageInfo) -> Request {
        filed_for(pkg, &pkg.hash)
    }

    /// A request to install `pkg` as it was when its content's hash was `hash`.
    fn filed_for(pkg: &crate::backend::widget::packages::WidgetPackageInfo, hash: &str) -> Request {
        filed_as("widget_install", pkg, hash)
    }

    fn filed_as(op: &str, pkg: &crate::backend::widget::packages::WidgetPackageInfo, hash: &str) -> Request {
        let reg = crate::backend::sensitive_requests::registry();
        let mut facts = crate::server::widget_agent_handlers::install_facts(pkg, None);
        facts.insert("widget".into(), format!("{} {}", facts["widget"], uuid::Uuid::new_v4().simple()));
        let target = InstallTarget { hash: hash.into(), ..InstallTarget::for_package(pkg) }.to_map();
        let id = reg.request_for(&format!("u-{}", uuid::Uuid::new_v4().simple()), "asker", op, &facts, &target, "", agentmux_common::time::now_ms()).unwrap().id;
        reg.get(&id).unwrap()
    }

    #[tokio::test]
    async fn the_countdown_ending_approves_exactly_the_package_that_was_asked_for() {
        let state = crate::server::tests::test_state();
        let pkg = installed(&state, "acme.runner-ok", "sandboxed", json!(["storage"])).await;
        assert_eq!(pkg.state, crate::backend::widget::packages::WidgetState::NeedsApproval);
        widget_install(state.clone(), filed(&pkg)).await.unwrap();
        let after = crate::backend::widget::packages::service().unwrap().list().into_iter().find(|p| p.id == pkg.id).unwrap();
        assert_eq!(after.state, crate::backend::widget::packages::WidgetState::Approved);
    }

    /// The package is part of the request: it goes with it when it ends, and other content is another request.
    #[tokio::test]
    async fn a_request_names_its_package_until_it_ends_and_is_never_joined_for_another() {
        let state = crate::server::tests::test_state();
        let pkg = installed(&state, "acme.runner-forget", "sandboxed", json!([])).await;
        let reg = crate::backend::sensitive_requests::registry();
        let request = filed(&pkg);
        assert_eq!(InstallTarget::of(&request), Some(InstallTarget { id: pkg.id.clone(), hash: pkg.hash.clone(), signer: String::new() }));
        // The same words on the card, for content that differs past the part of its hash the card shows.
        let other = InstallTarget { hash: format!("{}x", pkg.hash), ..InstallTarget::for_package(&pkg) }.to_map();
        let ask = |target| reg.request_for("u-joins", "joins", "widget_install", &request.facts, target, "", agentmux_common::time::now_ms()).unwrap();
        assert!(!ask(&other).joined);
        assert!(ask(&request.target).joined, "the very same package joins");
        reg.deny(&request.id, "boss", "no", agentmux_common::time::now_ms()).unwrap();
        let ended = reg.get(&request.id).unwrap();
        assert_eq!(InstallTarget::of(&ended), None);
        assert!(widget_install(state, ended).await.unwrap_err().contains("doesn't say which package"));
    }

    #[tokio::test]
    async fn a_widget_the_person_turned_off_or_approved_meanwhile_is_left_as_they_left_it() {
        let state = crate::server::tests::test_state();
        let off = installed(&state, "acme.runner-off", "sandboxed", json!([])).await;
        let service = crate::backend::widget::packages::service().unwrap();
        // The person approves it in Settings, then turns it off.
        service.approve(&off.id, &off.hash, "").unwrap();
        service.set_enabled(&off.id, false).unwrap();
        crate::backend::widget::packages::refresh_off_thread(&state.config_watcher, &state.event_bus, &state.broker).await;
        let request = filed(&off);
        let err = widget_install(state.clone(), request).await.unwrap_err();
        assert!(err.contains("turned this widget off"), "{err}");
        let after = service.list().into_iter().find(|p| p.id == off.id).unwrap();
        assert_eq!(after.state, crate::backend::widget::packages::WidgetState::Disabled, "still off");
        // One the person approved themselves needs nothing more.
        let done = installed(&state, "acme.runner-done", "sandboxed", json!([])).await;
        service.approve(&done.id, &done.hash, "").unwrap();
        crate::backend::widget::packages::refresh_off_thread(&state.config_watcher, &state.event_bus, &state.broker).await;
        let request = filed(&done);
        widget_install(state, request).await.unwrap();
    }

    #[tokio::test]
    async fn the_persons_cancel_ends_the_request_to_install_that_version() {
        use axum::http::{Request as HttpRequest, StatusCode};
        use tower::ServiceExt;
        let state = crate::server::tests::test_state();
        let pkg = installed(&state, "acme.runner-cancel", "sandboxed", json!([])).await;
        let refused = filed(&pkg);
        let other_version = filed_for(&pkg, "another-version");
        let update = filed_as("widget_update", &pkg, &pkg.hash);

        *state.host_ipc.lock().await = Some(crate::server::HostIpc { port: 1, token: "host-ipc-token".into() });
        let cancel = HttpRequest::builder()
            .uri("/api/v1/host/widget_approval")
            .method("POST")
            .header("X-AuthKey", "test-secret-key")
            .header("X-Host-Token", "host-ipc-token")
            .header("Content-Type", "application/json")
            .body(axum::body::Body::from(json!({ "id": pkg.id, "hash": pkg.hash, "decision": "cancel" }).to_string()))
            .unwrap();
        let answered = crate::server::build_router(state.clone()).oneshot(cancel).await.unwrap();
        assert_eq!(answered.status(), StatusCode::OK);

        let reg = crate::backend::sensitive_requests::registry();
        assert_eq!(reg.get(&refused.id).unwrap().status, crate::backend::sensitive_requests::Status::Vetoed);
        assert!(reg.get(&other_version.id).unwrap().status.is_open(), "another version's request is left open");
        assert_eq!(reg.get(&update.id).unwrap().status, crate::backend::sensitive_requests::Status::Vetoed, "an update too");
        assert!(widget_install(state, reg.get(&refused.id).unwrap()).await.is_err());
        let after = crate::backend::widget::packages::service().unwrap().list().into_iter().find(|p| p.id == pkg.id).unwrap();
        assert_ne!(after.state, crate::backend::widget::packages::WidgetState::Approved);
    }

    /// The person's no holds from the moment it is given, also while the requests it ends can't be read.
    #[tokio::test]
    async fn a_version_the_person_is_saying_no_to_is_not_installed() {
        let state = crate::server::tests::test_state();
        let pkg = installed(&state, "acme.runner-no", "sandboxed", json!([])).await;
        let request = filed(&pkg);
        let refusing = crate::server::widget_agent_handlers::saying_no_to(&pkg.id, &pkg.hash);
        assert!(widget_install(state.clone(), request.clone()).await.unwrap_err().contains("said no"));
        drop(refusing);
        widget_install(state.clone(), request).await.unwrap();
        // Once every request has ended, the same version may be asked for again.
        crate::server::widget_agent_handlers::refuse_installs(&state, &pkg.id, &pkg.hash);
        assert!(!being_refused(&InstallTarget::for_package(&pkg)));
    }

    #[tokio::test]
    async fn a_package_changed_after_the_request_is_not_approved() {
        let state = crate::server::tests::test_state();
        let pkg = installed(&state, "acme.runner-changed", "sandboxed", json!([])).await;
        let err = widget_install(state, filed_for(&pkg, "not-the-hash")).await.unwrap_err();
        assert!(err.contains("changed since"), "{err}");
        let after = crate::backend::widget::packages::service().unwrap().list().into_iter().find(|p| p.id == pkg.id).unwrap();
        assert_ne!(after.state, crate::backend::widget::packages::WidgetState::Approved);
    }

    #[tokio::test]
    async fn what_the_person_is_shown_names_every_permission_and_says_when_it_is_trusted() {
        let state = crate::server::tests::test_state();
        let plain = installed(&state, "acme.facts-plain", "sandboxed", json!(["storage", "net:https://a.example"])).await;
        let facts = crate::server::widget_agent_handlers::install_facts(&plain, None);
        assert_eq!(facts["permissions"], "storage, net:https://a.example");
        assert!(facts["widget"].contains("acme.facts-plain 1.0.0, content ") && facts["publisher"].contains("unsigned"), "{facts:?}");
        assert!(facts["widget"].contains(&plain.hash[..12]), "different files are a different request: {facts:?}");
        assert!(crate::backend::sensitive_ops::spec("widget_install").unwrap().check_facts(&facts).is_ok(), "the table takes them as they are");
        let none = installed(&state, "acme.facts-none", "sandboxed", json!([])).await;
        assert_eq!(crate::server::widget_agent_handlers::install_facts(&none, None)["permissions"], "none");
        let trusted = installed(&state, "acme.facts-trusted", "trusted", json!([])).await;
        assert_eq!(crate::server::widget_agent_handlers::install_facts(&trusted, None)["permissions"], "TRUSTED: full access to AgentMux");
    }

    #[tokio::test]
    async fn an_update_says_both_versions_or_that_the_files_are_new() {
        let state = crate::server::tests::test_state();
        let pkg = installed(&state, "acme.facts-update", "sandboxed", json!([])).await;
        let newer = crate::server::widget_agent_handlers::install_facts(&pkg, Some("0.9.0"));
        assert!(newer["widget"].contains("acme.facts-update update from 0.9.0 to 1.0.0, content "), "{newer:?}");
        let same = crate::server::widget_agent_handlers::install_facts(&pkg, Some("1.0.0"));
        assert!(same["widget"].contains("acme.facts-update update of 1.0.0, new files, content "), "{same:?}");
    }

    #[test]
    fn upgrade_has_a_runner_and_a_refusal_says_why() {
        register_all();
        assert!(window::has_runner("upgrade"));
        assert!(window::has_runner("rollback"));
        assert!(window::has_runner("disk_cleanup"));
        assert_eq!(why_not(&Outcome::UpToDate { current: "1.2.3".into() }), "AgentMux 1.2.3 is already the latest release");
        assert_eq!(why_not(&Outcome::Unavailable { message: "a development build".into(), url: None }), "a development build");
    }
}
