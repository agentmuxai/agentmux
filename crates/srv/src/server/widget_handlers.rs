// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The widget packages' RPCs and routes
//! (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §5.2, §8):
//! listing and managing packages, serving an approved package's files, and
//! the user's approval, which only the host can carry.

use std::sync::Arc;

use axum::extract::{Path as UrlPath, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::Json;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::backend::rpc::engine::WshRpcEngine;
use crate::backend::widget::packages::{self, FileError, WidgetKind, WidgetPackageInfo};
use crate::backend::widget::requests;

use super::AppState;

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetPackagesResult {
    pub packages: Vec<WidgetPackageInfo>,
    /// Publishers pinned to a key here (SPEC_WIDGET_SHARING_2026_10_10.md §2.2).
    #[serde(default)]
    pub publishers: Vec<crate::backend::widget::signature::WidgetPublisherPin>,
}

/// The widget catalog, checked, with what is installed here
/// (SPEC_WIDGET_SHARING_2026_10_10.md §4.5).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetCatalogResult {
    pub url: String,
    pub items: Vec<crate::backend::widget::catalog::WidgetCatalogItem>,
}

/// The list, with the publishers this instance has pinned.
fn packages_result(packages: Vec<WidgetPackageInfo>) -> WidgetPackagesResult {
    WidgetPackagesResult { packages, publishers: svc().map(|s| s.publishers()).unwrap_or_default() }
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetIdReq {
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetSetEnabledReq {
    pub id: String,
    pub enabled: bool,
}

pub use crate::backend::rpc_types::WidgetInstallReq;

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetInstallResult {
    pub id: String,
    pub packages: Vec<WidgetPackageInfo>,
}

/// "Pin this section to the widget bar": the section's widget-bar entry, added to the user's
/// widgets.json when no entry opens that section yet (pane-sections.ts).
#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetSectionEntryReq {
    /// The pane's view (`warden`).
    pub view: String,
    /// The section, or `<section>/<its section>` (`vault/cards`).
    pub section: String,
    pub label: String,
    /// A Font Awesome name.
    pub icon: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetSectionEntryResult {
    /// The entry's key in widgets.json, which is also its pin id (`section@warden-lan`, or
    /// `section@warden-lan-2` when the user's file already used that key for something else).
    pub key: String,
}

/// The widgets.json key for a section's entry, or why the request can't make one. Names are
/// lowercase letters, digits and `-`, with at most one `/` in the section.
pub fn section_entry_key(req: &WidgetSectionEntryReq) -> Result<String, String> {
    let name = |s: &str| !s.is_empty() && s.len() <= 40 && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if !name(&req.view) {
        return Err(format!("not a view name: {:?}", req.view));
    }
    let parts: Vec<&str> = req.section.split('/').collect();
    if parts.len() > 2 || !parts.iter().all(|p| name(p)) {
        return Err(format!("not a section: {:?}", req.section));
    }
    let label = req.label.trim();
    if label.is_empty() || label.chars().count() > 60 {
        return Err("a section entry needs a label of at most 60 characters".to_string());
    }
    if !name(&req.icon) {
        return Err(format!("not an icon name: {:?}", req.icon));
    }
    Ok(format!("section@{}-{}", req.view, parts.join("-")))
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetReadFileReq {
    pub id: String,
    pub hash: String,
    pub path: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ts_rs::TS)]
#[ts(export, export_to = "../../../frontend/types/rpc/")]
pub struct WidgetReadFileResult {
    pub content: String,
}

fn svc() -> Result<&'static Arc<packages::WidgetPackages>, String> {
    packages::service().ok_or_else(|| "widget packages aren't available on this AgentMux".to_string())
}

pub fn register_widget_handlers(engine: &Arc<WshRpcEngine>, state: &AppState) {
    // A sandboxed widget's sessions and calls (W3), agents' install requests (W4).
    super::widget_access_handlers::register(engine, state);
    super::widget_agent_handlers::register(engine);
    // Packs of widgets (packs.*).
    super::pack_handlers::register(engine, state);
    // Job templates share the widgets' signing and approval (jobs.templates.*).
    super::job_template_handlers::register(engine);

    engine.register_typed("widgets.list", |_req: serde_json::Value, _ctx| async move { widgets_list() });

    let st = state.clone();
    engine.register_typed("widgets.rescan", move |_req: serde_json::Value, _ctx| {
        let st = st.clone();
        async move { widgets_rescan(&st).await }
    });

    let st = state.clone();
    engine.register_typed("widgets.setenabled", move |req: WidgetSetEnabledReq, _ctx| {
        let st = st.clone();
        async move { widgets_set_enabled(&st, req).await }
    });

    let st = state.clone();
    engine.register_typed("widgets.install", move |req: WidgetInstallReq, _ctx| {
        let st = st.clone();
        async move { widgets_install(&st, req).await }
    });

    engine.register_typed("widgets.catalog", |_req: serde_json::Value, _ctx| async move { widgets_catalog().await });

    let st = state.clone();
    engine.register_typed("widgets.catalog.install", move |req: WidgetIdReq, _ctx| {
        let st = st.clone();
        async move { widgets_catalog_install(&st, req).await }
    });

    let st = state.clone();
    engine.register_typed("widgets.uninstall", move |req: WidgetIdReq, _ctx| {
        let st = st.clone();
        async move { widgets_uninstall(&st, req).await }
    });

    let st = state.clone();
    engine.register_typed("widgets.sectionentry", move |req: WidgetSectionEntryReq, _ctx| {
        let st = st.clone();
        async move { widgets_section_entry(&st, req).await }
    });

    engine.register_typed("widgets.readfile", |req: WidgetReadFileReq, _ctx| async move { widgets_read_file(req) });
}

/// widgets.list: every package and its state.
pub(crate) fn widgets_list() -> Result<WidgetPackagesResult, String> {
    Ok(packages_result(svc()?.list()))
}

/// widgets.rescan.
pub(crate) async fn widgets_rescan(st: &AppState) -> Result<WidgetPackagesResult, String> {
    svc()?;
    Ok(packages_result(packages::refresh_off_thread(&st.config_watcher, &st.event_bus, &st.broker).await))
}

/// widgets.setenabled.
pub(crate) async fn widgets_set_enabled(st: &AppState, req: WidgetSetEnabledReq) -> Result<WidgetPackagesResult, String> {
    svc()?.set_enabled(&req.id, req.enabled)?;
    Ok(packages_result(packages::refresh_off_thread(&st.config_watcher, &st.event_bus, &st.broker).await))
}

/// After an install: a package that arrived at an id whose earlier package was gone from the folder (`gone`, read before
/// the install) starts as a new widget, without that one's approval or stored data, unless the same key signed both. Done
/// at install, never on a timer: a folder that is only missing for a while loses nothing. If the earlier data can't be
/// cleared, the new package is taken out again.
pub(crate) async fn start_clean(st: &AppState, s: &packages::WidgetPackages, gone: &[String], id: &str) -> Result<(), String> {
    // What a removed pack left here waits for the person's approval of what arrived (`approve_widget`). An approval
    // that outlived its removal goes: what arrives is asked about.
    if s.kept_data(id).is_some() {
        return if gone.iter().any(|g| g == id) { s.forget_approval(id) } else { Ok(()) };
    }
    if !gone.iter().any(|g| g == id) || s.same_signer(id) {
        return Ok(());
    }
    let sessions = crate::backend::widget::access::sessions();
    sessions.begin_removal(id);
    let purge = || st.mstore.widget_storage_purge(id).map_err(|e| format!("can't delete the earlier widget's data: {e}"));
    let mut cleared = purge().and_then(|()| s.forget(id));
    if cleared.is_ok() {
        packages::refresh_off_thread(&st.config_watcher, &st.event_bus, &st.broker).await;
        // As an uninstall does: a write that passed its check before the panes stopped can land after the first purge.
        cleared = purge();
    } else {
        let _ = std::fs::remove_dir_all(s.widgets_dir.join(id));
    }
    sessions.end_removal(id);
    cleared
}

/// Approves `id`. What a removed pack left saved under it is its maker's alone: the widget of another finds none of it,
/// because it is set aside under that maker's name first, and put back if the approval fails. Nothing of it moves before
/// the person's yes.
pub(crate) fn approve_widget(st: &AppState, s: &packages::WidgetPackages, id: &str, hash: &str, shown_signer: &str) -> Result<(), String> {
    let Some(kept) = s.kept_data(id) else { return s.approve(id, hash, shown_signer) };
    if kept.delete {
        // The person asked for it to go when they removed the pack, and that was cut short.
        st.mstore.widget_storage_purge(id).map_err(|e| format!("can't delete the earlier widget's data: {e}"))?;
    }
    let theirs = kept.maker.as_deref().is_some_and(|m| crate::backend::widget::signature::fingerprint(m) == shown_signer);
    let aside = (!theirs && !kept.delete).then(|| crate::backend::pack::store::aside(id, kept.maker.as_deref()));
    let move_data = |from: &str, to: &str| st.mstore.widget_storage_move(from, to).map_err(|e| format!("can't set the earlier widget's data aside: {e}"));
    if let Some(aside) = &aside {
        move_data(id, aside)?;
    }
    if let Err(e) = s.approve(id, hash, shown_signer) {
        if let Some(aside) = &aside {
            move_data(aside, id)?;
        }
        return Err(e);
    }
    s.forget_kept(id)
}

/// widgets.install: copy a package in. It doesn't run until the user
/// approves it in the UI (the host-only route below).
pub(crate) async fn widgets_install(st: &AppState, req: WidgetInstallReq) -> Result<WidgetInstallResult, String> {
    let s = svc()?;
    let (dir, gone) = (s.widgets_dir.clone(), s.gone());
    let source = std::path::PathBuf::from(req.path.trim());
    if crate::backend::pack::store::pack_folder(&source).is_some() {
        return Err("is-a-pack: this folder is a pack; install it in Toolchain → AgentMux Packs".to_string());
    }
    let id = tokio::task::spawn_blocking(move || packages::install(&dir, &source, req.replace))
        .await
        .map_err(|e| e.to_string())??;
    start_clean(st, s, &gone, &id).await?;
    if s.supersede_waiting(&id) {
        super::widget_agent_handlers::publish_requests(st);
    }
    tracing::info!(id = %id, "widget package installed (awaiting approval)");
    let packages = packages::refresh_off_thread(&st.config_watcher, &st.event_bus, &st.broker).await;
    Ok(WidgetInstallResult { id, packages })
}

/// widgets.catalog: the catalog's widgets, its signature checked against
/// the key pinned in this AgentMux, each with what is installed here.
pub(crate) async fn widgets_catalog() -> Result<WidgetCatalogResult, String> {
    let url = crate::backend::widget::catalog::DEFAULT_CATALOG_URL.to_string();
    let entries = crate::backend::widget::catalog::fetch(&url).await?;
    Ok(WidgetCatalogResult { items: crate::backend::widget::catalog::items(entries, &svc()?.list()), url })
}

/// widgets.catalog.install: download a catalog widget, check it against
/// the (freshly fetched and checked) index, and copy it in. Like any
/// install, it doesn't run until the user approves it; an update of an
/// approved widget leaves that version running until then.
pub(crate) async fn widgets_catalog_install(st: &AppState, req: WidgetIdReq) -> Result<WidgetInstallResult, String> {
    use crate::backend::widget::catalog as wc;
    let entries = wc::fetch(wc::DEFAULT_CATALOG_URL).await?;
    let entry = entries.iter().find(|e| e.id == req.id).ok_or(format!("the catalog doesn't list {}", req.id))?;
    let s = svc()?;
    let gone = s.gone();
    let keep_approved = s.list().iter().any(|p| p.id == req.id && p.state == packages::WidgetState::Approved);
    let id = wc::install(&s.widgets_dir, entry, keep_approved).await?;
    start_clean(st, s, &gone, &id).await?;
    tracing::info!(id = %id, version = %entry.version, "catalog widget installed (awaiting approval)");
    let packages = packages::refresh_off_thread(&st.config_watcher, &st.event_bus, &st.broker).await;
    let mut asks_changed = !keep_approved && s.supersede_waiting(&id);
    if let Some(ask) = catalog_ask(s.waiting(&id), keep_approved) {
        drop(requests::requests().ask(ask.updating(s.approved_version(&id))));
        asks_changed = true;
    }
    if asks_changed {
        super::widget_agent_handlers::publish_requests(st);
    }
    Ok(WidgetInstallResult { id, packages })
}

/// The question a catalog install raises: about a version now waiting beside the approved one, which the list doesn't
/// show. None when the new files took the installed one's place.
fn catalog_ask(waiting: Option<WidgetPackageInfo>, keep_approved: bool) -> Option<requests::WidgetInstallRequest> {
    use packages::WidgetState::{Approved, Invalid};
    let pkg = waiting.filter(|w| keep_approved && !matches!(w.state, Approved | Invalid))?;
    Some(requests::WidgetInstallRequest::from_source(&pkg, requests::WidgetAskSource::Catalog))
}

/// widgets.uninstall: delete the package folder and its approval. A v1
/// widget is a widgets.json entry, which stays the user's to edit.
pub(crate) async fn widgets_uninstall(st: &AppState, req: WidgetIdReq) -> Result<WidgetPackagesResult, String> {
    let s = svc()?;
    let (dir, implied) = s.package_dir(&req.id).ok_or("no such widget")?;
    if implied {
        return Err(format!("{} comes from widgets.json: remove its entry there", req.id));
    }
    if !dir.starts_with(&s.widgets_dir) {
        return Err("that widget isn't in the widgets folder".to_string());
    }
    let packs = crate::backend::pack::store::root_beside(&s.widgets_dir);
    if let Some(owner) = crate::backend::pack::store::owners(&packs).get(&req.id) {
        return Err(format!("{} came with the pack {}; remove the pack to remove it", req.id, owner.pack));
    }
    // Its open panes stop first, so none can write its data back;
    // then what it stored goes (Settings asked the user): if that
    // fails, nothing is removed, so a reinstall can't find it again.
    // What a removed pack left here is its maker's: removing another's widget leaves it.
    let shown = s.list().into_iter().find(|p| p.id == req.id).and_then(|p| p.signature.fingerprint);
    let keep_data = s.kept_data(&req.id).filter(|k| !k.delete).is_some_and(|k| {
        !k.maker.as_deref().is_some_and(|m| Some(crate::backend::widget::signature::fingerprint(m)) == shown)
    });
    let purge = || if keep_data { Ok(()) } else { st.mstore.widget_storage_purge(&req.id).map_err(|e| format!("can't delete its data: {e}")) };
    let sessions = crate::backend::widget::access::sessions();
    sessions.begin_removal(&req.id);
    let removed = async {
        purge()?;
        tokio::task::spawn_blocking(move || std::fs::remove_dir_all(&dir))
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| format!("can't remove it: {e}"))?;
        if keep_data { s.forget_approval(&req.id)? } else { s.forget(&req.id)? }
        // A write that passed its check just before the panes stopped
        // can land after the first purge; the package is gone now, so
        // nothing can write again.
        purge()
    }
    .await;
    if let Err(e) = removed {
        sessions.end_removal(&req.id);
        return Err(e);
    }
    tracing::info!(id = %req.id, "widget package uninstalled");
    // Sessions stay refused until the list no longer has it.
    let packages = packages::refresh_off_thread(&st.config_watcher, &st.event_bus, &st.broker).await;
    sessions.end_removal(&req.id);
    // An agent waiting to have it installed hears it won't be, and
    // its prompt closes.
    if requests::requests().decline_all(&req.id) {
        super::widget_agent_handlers::publish_requests(st);
    }
    Ok(packages_result(packages))
}

/// widgets.sectionentry: "Pin this section to the widget bar". Adds the section's entry to
/// the user's widgets.json and applies it before answering, so the bar can pin it at once.
pub(crate) async fn widgets_section_entry(st: &AppState, req: WidgetSectionEntryReq) -> Result<WidgetSectionEntryResult, String> {
    let key = section_entry_key(&req)?;
    let entry = serde_json::json!({
        "label": req.label.trim(),
        "icon": req.icon,
        "section": req.section,
        "blockdef": { "meta": { "view": req.view } },
    });
    let (config, bus) = (st.config_watcher.clone(), st.event_bus.clone());
    let key = tokio::task::spawn_blocking(move || crate::backend::user_widgets::add_section_entry(&config, &bus, &key, entry))
        .await
        .map_err(|e| e.to_string())??;
    Ok(WidgetSectionEntryResult { key })
}

/// widgets.readfile: a trusted widget's module, for the loader. Only the
/// approved version's bytes, checked like the files route.
pub(crate) fn widgets_read_file(req: WidgetReadFileReq) -> Result<WidgetReadFileResult, String> {
    let s = svc()?;
    let pkg = s.list().into_iter().find(|p| p.id == req.id).ok_or("no such widget")?;
    if pkg.kind != WidgetKind::Trusted {
        return Err("only a trusted widget's module is read this way".to_string());
    }
    let key = pkg
        .files_url
        .as_deref()
        .and_then(|u| u.trim_end_matches('/').rsplit('/').next())
        .ok_or("that widget isn't approved and enabled")?
        .to_string();
    let bytes = s.read_file(&req.id, &req.hash, &key, &req.path).map_err(|e| match e {
        FileError::NotFound => "no such file in the approved widget".to_string(),
        FileError::Changed => "the widget changed since it was approved".to_string(),
    })?;
    Ok(WidgetReadFileResult { content: String::from_utf8_lossy(&bytes).into_owned() })
}

/// `GET /agentmux/widget-files/<id>/<hash>/<key>/<path>`: an approved,
/// enabled package's file, as approved (spec §5.2). No auth key: an iframe
/// loads these, and the key segment is what keeps other web pages out.
pub(crate) async fn handle_widget_file(UrlPath((id, hash, key, path)): UrlPath<(String, String, String, String)>) -> Response {
    let Ok(s) = svc() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let s = s.clone();
    let path_for_read = path.clone();
    let read = tokio::task::spawn_blocking(move || s.read_file(&id, &hash, &key, &path_for_read)).await;
    let bytes = match read {
        Ok(Ok(b)) => b,
        Ok(Err(FileError::Changed)) => {
            return (StatusCode::CONFLICT, "this widget changed since it was approved").into_response();
        }
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let mut resp = bytes.into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(packages::content_type(&path)));
    h.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(packages::WIDGET_CSP));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(header::REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    // A sandboxed widget's document has an opaque origin, so its module
    // scripts load with `Origin: null` in CORS mode. The files aren't
    // secret and no credentials ride along: any origin may read them.
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp
}

/// The widget SDK and its stylesheet (spec §7), served next to the widgets.
const SDK_V1_JS: &str = include_str!("../../../../sdk/widget-sdk/v1.js");
const SDK_V1_CSS: &str = include_str!("../../../../sdk/widget-sdk/am-widget.css");
const SDK_V1_TYPES: &str = include_str!("../../../../sdk/widget-sdk/v1.d.ts");
const SDK_README: &str = include_str!("../../../../sdk/widget-sdk/README.md");

/// `GET /agentmux/widget-sdk/<file>`: `v1.js` and `am-widget.css`, which a
/// widget's iframe imports like its own files, and `v1.d.ts` and
/// `README.md`, the reference an agent writing a widget reads. No auth.
pub(crate) async fn handle_widget_sdk(UrlPath(file): UrlPath<String>) -> Response {
    let (body, ty) = match file.as_str() {
        "v1.js" => (SDK_V1_JS, "text/javascript; charset=utf-8"),
        "am-widget.css" => (SDK_V1_CSS, "text/css; charset=utf-8"),
        "v1.d.ts" => (SDK_V1_TYPES, "text/plain; charset=utf-8"),
        "README.md" => (SDK_README, "text/markdown; charset=utf-8"),
        _ => return StatusCode::NOT_FOUND.into_response(),
    };
    let mut resp = body.into_response();
    let h = resp.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ty));
    h.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    h.insert(header::ACCESS_CONTROL_ALLOW_ORIGIN, HeaderValue::from_static("*"));
    resp
}

/// An approval says what kind and permissions its prompt showed; anything else than what that version asks for is refused.
fn check_shown(service: &packages::WidgetPackages, body: &serde_json::Value, id: &str, hash: &str) -> Result<(), String> {
    const MISSING: &str = "the approval doesn't say what was shown; review the widget again";
    let field = |k: &str| body.get(k).cloned().unwrap_or_default();
    let kind: WidgetKind = serde_json::from_value(field("kind")).map_err(|_| MISSING)?;
    let permissions: Vec<String> = serde_json::from_value(field("permissions")).map_err(|_| MISSING)?;
    service.check_shown(id, hash, kind, &permissions)
}

/// `POST /api/v1/host/widget_approval`: the user's answer to an install
/// prompt (spec §8.3), relayed by the CEF host with its own token. The
/// instance auth key, which every agent has, isn't enough.
pub(crate) async fn handle_host_widget_approval(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<serde_json::Value>,
) -> Response {
    if !super::ui_handlers::from_host(&state, &headers).await {
        return (StatusCode::FORBIDDEN, Json(json!({ "ok": false, "error": "only the AgentMux host can approve a widget" })))
            .into_response();
    }
    let s = |k: &str| body.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
    let (id, hash, decision, signer) = (s("id"), s("hash"), s("decision"), s("signer"));
    let Ok(service) = svc() else {
        return (StatusCode::NOT_FOUND, Json(json!({ "ok": false, "error": "widget packages aren't available" }))).into_response();
    };
    let result = match decision.as_str() {
        "approve" => check_shown(service, &body, &id, &hash).and_then(|()| approve_widget(&state, service, &id, &hash, &signer)),
        // A no ends any agent's request to install that version. A no to a new version of an installed widget also removes
        // that copy; the installed one is untouched.
        "cancel" => {
            let (st, widget, version) = (state.clone(), id.clone(), hash.clone());
            // Off the async workers: ending a request can wait for another program that holds the database.
            match tokio::task::spawn_blocking(move || super::widget_agent_handlers::refuse_installs(&st, &widget, &version)).await {
                Ok(()) => {
                    service.decline_waiting(&id, &hash);
                    Ok(())
                }
                Err(e) => Err(format!("the refusal stopped unexpectedly: {e}")),
            }
        }
        // Settings → Widgets → Forget key: `id` names the publisher
        // (SPEC_WIDGET_SHARING_2026_10_10.md §2.3). Only the user can, like
        // an approval: forgetting a key lets another key pin that publisher.
        "forget_key" => service.forget_publisher(&id),
        _ => Err(format!("unknown decision {decision:?}")),
    };
    match result {
        Ok(()) => {
            if decision == "approve" {
                tracing::info!(id = %id, "widget package approved by the user");
            }
            let packages = packages::refresh_off_thread(&state.config_watcher, &state.event_bus, &state.broker).await;
            if decision == "forget_key" {
                tracing::info!(publisher = %id, "widget publisher key forgotten by the user");
                return (StatusCode::OK, Json(json!({ "ok": true, "packages": packages }))).into_response();
            }
            // An agent waiting on this install hears the answer, once the
            // package list says so too: its next step is often OpenWidget.
            // "Installed" only if the list, rescanned just now, still has that
            // version approved: a reinstall in the meantime replaced it.
            let approved_now = packages.iter().any(|p| p.id == id && p.hash == hash && p.state == packages::WidgetState::Approved);
            let answer = if decision == "approve" && approved_now {
                requests::Answer::Approved
            } else {
                requests::Answer::Declined
            };
            if requests::requests().answer(&id, &hash, answer) {
                super::widget_agent_handlers::publish_requests(&state);
            }
            (StatusCode::OK, Json(json!({ "ok": true, "packages": packages }))).into_response()
        }
        Err(e) => (StatusCode::CONFLICT, Json(json!({ "ok": false, "error": e }))).into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;

    #[test]
    fn a_section_entry_is_keyed_by_its_pane_and_section_and_checked() {
        let req = |view: &str, section: &str, label: &str, icon: &str| WidgetSectionEntryReq {
            view: view.into(),
            section: section.into(),
            label: label.into(),
            icon: icon.into(),
        };
        assert_eq!(section_entry_key(&req("drone", "jobs", "Jobs", "calendar-check")).unwrap(), "section@drone-jobs");
        assert_eq!(section_entry_key(&req("drone", "drones", "Drones", "diagram-project")).unwrap(), "section@drone-drones");
        assert_eq!(section_entry_key(&req("vault", "cards", "Cards", "credit-card")).unwrap(), "section@vault-cards");
        for bad in [
            req("Drone", "jobs", "Jobs", "x"),
            req("drone", "a/b/c", "Jobs", "x"),
            req("drone", "../jobs", "Jobs", "x"),
            req("drone", "jobs", " ", "x"),
            req("drone", "jobs", &"L".repeat(61), "x"),
            req("drone", "jobs", "Jobs", "x\" onclick=\""),
        ] {
            assert!(section_entry_key(&bad).is_err(), "{bad:?}");
        }
    }
    use axum::http::Request;
    use tower::ServiceExt;

    async fn send(app: &axum::Router, req: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
        let resp = app.clone().oneshot(req).await.unwrap();
        let (status, headers) = (resp.status(), resp.headers().clone());
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap().to_vec();
        (status, headers, body)
    }

    fn approval(headers: &[(&str, &str)], id: &str, hash: &str) -> Request<Body> {
        let mut b = Request::builder()
            .uri("/api/v1/host/widget_approval")
            .method("POST")
            .header("X-AuthKey", "test-secret-key")
            .header("Content-Type", "application/json");
        for (k, v) in headers {
            b = b.header(*k, *v);
        }
        b.body(Body::from(json!({ "id": id, "hash": hash, "decision": "approve", "kind": "sandboxed", "permissions": [] }).to_string())).unwrap()
    }

    fn get(uri: &str) -> Request<Body> {
        Request::builder().uri(uri).body(Body::empty()).unwrap()
    }

    // SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §5.2, §8.3: nothing is
    // served before the user approves; the instance auth key, which every
    // agent has, can't approve; only the host's token can; and an edit after
    // approval is never served.
    #[tokio::test]
    async fn only_the_host_can_approve_and_only_approved_bytes_are_served() {
        let svc = packages::WidgetPackages::for_tests();
        let pkg = svc.widgets_dir.join("acme.test");
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(
            pkg.join("widget.json"),
            json!({ "manifestVersion": 1, "id": "acme.test", "name": "Test", "version": "1.0.0", "contributes": { "panes": [{ "name": "main" }] } })
                .to_string(),
        )
        .unwrap();
        std::fs::write(pkg.join("index.html"), "<p>approved</p>").unwrap();
        let hash = svc.rescan(&Default::default()).into_iter().find(|p| p.id == "acme.test").unwrap().hash;
        let key = packages::files_key("test-secret-key", "acme.test", &hash);
        let file_uri = format!("/agentmux/widget-files/acme.test/{hash}/{key}/index.html");

        let state = crate::server::tests::test_state();
        *state.host_ipc.lock().await = Some(crate::server::state::HostIpc { port: 1, token: "host-ipc-token".into() });
        let app = crate::server::build_router(state);

        let (s, _, _) = send(&app, get(&file_uri)).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "not served before approval");

        let (s, _, _) = send(&app, approval(&[], "acme.test", &hash)).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "the auth key alone can't approve");
        let (s, _, _) = send(&app, approval(&[("X-Host-Token", "guess")], "acme.test", &hash)).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
        let (s, _, _) = send(&app, approval(&[("X-Host-Token", "host-ipc-token")], "acme.test", "stale")).await;
        assert_eq!(s, StatusCode::CONFLICT, "an approval of another version is refused");
        for shown in [json!({ "kind": "sandboxed", "permissions": ["storage"] }), json!({ "kind": "trusted", "permissions": [] }), json!({})] {
            let mut other = json!({ "id": "acme.test", "hash": hash, "decision": "approve" });
            other.as_object_mut().unwrap().extend(shown.as_object().unwrap().clone());
            let mut req = approval(&[("X-Host-Token", "host-ipc-token")], "acme.test", &hash);
            *req.body_mut() = Body::from(other.to_string());
            let (s, _, _) = send(&app, req).await;
            assert_eq!(s, StatusCode::CONFLICT, "not what this version asks for: {shown}");
        }
        let (s, _, body) = send(&app, approval(&[("X-Host-Token", "host-ipc-token")], "acme.test", &hash)).await;
        assert_eq!(s, StatusCode::OK, "{}", String::from_utf8_lossy(&body));

        let (s, headers, body) = send(&app, get(&file_uri)).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(body, b"<p>approved</p>");
        assert!(headers[header::CONTENT_SECURITY_POLICY].to_str().unwrap().contains("connect-src 'none'"));
        assert_eq!(headers[header::CONTENT_TYPE], "text/html; charset=utf-8");
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*", "an opaque-origin iframe loads it");

        let (s, headers, body) = send(&app, get("/agentmux/widget-sdk/v1.js")).await;
        assert_eq!(s, StatusCode::OK);
        assert!(String::from_utf8_lossy(&body).contains("export async function connect"));
        assert_eq!(headers[header::ACCESS_CONTROL_ALLOW_ORIGIN], "*");
        let (s, _, body) = send(&app, get("/agentmux/widget-sdk/v1.d.ts")).await;
        assert_eq!(s, StatusCode::OK);
        assert!(String::from_utf8_lossy(&body).contains("export declare function connect"), "the types an agent reads");
        let (s, _, _) = send(&app, get("/agentmux/widget-sdk/../widget-approvals.json")).await;
        assert_eq!(s, StatusCode::NOT_FOUND);

        let (s, _, _) = send(&app, get(&format!("/agentmux/widget-files/acme.test/{hash}/wrongkey/index.html"))).await;
        assert_eq!(s, StatusCode::NOT_FOUND, "the key segment is required");

        std::fs::write(pkg.join("index.html"), "<p>edited</p>").unwrap();
        let (s, _, body) = send(&app, get(&file_uri)).await;
        assert_eq!(s, StatusCode::CONFLICT, "an edit after approval isn't served");
        assert!(!String::from_utf8_lossy(&body).contains("edited"));
    }

    /// A package for `id` in a folder of its own, outside the widgets folder; `seed` signs it.
    fn source(root: &std::path::Path, id: &str, body: &str, seed: Option<u8>) -> String {
        use crate::backend::widget::signature as sig;
        let dir = root.join(format!("{body}-{}", seed.unwrap_or(0))).join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let manifest = json!({ "manifestVersion": 1, "id": id, "name": "T", "version": "1.0.0", "permissions": ["storage"], "contributes": { "panes": [{ "name": "main" }] } });
        std::fs::write(dir.join("widget.json"), manifest.to_string()).unwrap();
        std::fs::write(dir.join("index.html"), body).unwrap();
        if let Some(seed) = seed {
            let hash = packages::package_hash(&packages::hash_files(&dir).unwrap());
            std::fs::write(dir.join(sig::SIG_FILE), sig::test_keys::sig_file(seed, id, "1.0.0", &hash)).unwrap();
        }
        dir.to_string_lossy().into_owned()
    }

    async fn install(st: &AppState, path: String) -> packages::WidgetPackageInfo {
        let done = widgets_install(st, WidgetInstallReq { path, replace: false }).await.unwrap();
        done.packages.into_iter().find(|p| p.id == done.id).unwrap()
    }

    /// Install `id`, approve it, store something, delete its folder by hand, then install `again`: what is listed then,
    /// and what is left of the stored value.
    async fn replaced_after_its_folder_went(id: &str, first: Option<u8>, again: Option<u8>) -> (packages::WidgetPackageInfo, Option<String>) {
        let svc = packages::WidgetPackages::for_tests();
        let st = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let old = install(&st, source(tmp.path(), id, "old", first)).await;
        svc.approve(id, &old.hash, old.signature.fingerprint.as_deref().unwrap_or_default()).unwrap();
        st.mstore.widget_storage_set(id, "note", "1", 1000).unwrap();
        std::fs::remove_dir_all(svc.widgets_dir.join(id)).unwrap();
        widgets_rescan(&st).await.unwrap();
        let new = install(&st, source(tmp.path(), id, "new", again)).await;
        (new, st.mstore.widget_storage_get(id, "note").unwrap())
    }

    /// `id` installed and approved, with a second version waiting beside it and the person asked about that one.
    async fn with_an_update_waiting(st: &AppState, root: &std::path::Path, id: &str) -> std::sync::Arc<packages::WidgetPackages> {
        let svc = packages::WidgetPackages::for_tests().clone();
        let old = install(st, source(root, id, "old", None)).await;
        svc.approve(id, &old.hash, "").unwrap();
        widgets_rescan(st).await.unwrap();
        let next = std::path::PathBuf::from(source(root, id, "next", None));
        packages::pending::offer(&svc.widgets_dir, true, |into| packages::install(into, &next, true)).unwrap();
        let pkg = svc.waiting(id).unwrap();
        drop(requests::requests().ask(requests::WidgetInstallRequest::from_source(&pkg, requests::WidgetAskSource::Waiting)));
        svc
    }

    #[tokio::test]
    async fn a_catalog_install_asks_only_about_a_version_waiting_beside_an_approved_one() {
        let st = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let svc = with_an_update_waiting(&st, tmp.path(), "asks-catalog.a").await;
        let ask = catalog_ask(svc.waiting("asks-catalog.a"), true).unwrap();
        assert_eq!((ask.id.as_str(), ask.source), ("asks-catalog.a", Some(requests::WidgetAskSource::Catalog)));
        // Nothing approved was kept: whatever waits there isn't what the catalog just brought.
        assert!(catalog_ask(svc.waiting("asks-catalog.a"), false).is_none());
        assert!(catalog_ask(None, true).is_none());
    }

    #[tokio::test]
    async fn installing_a_folder_over_a_widget_drops_the_update_that_was_waiting() {
        let st = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let id = "picked-folder.a";
        let svc = with_an_update_waiting(&st, tmp.path(), id).await;
        widgets_install(&st, WidgetInstallReq { path: source(tmp.path(), id, "picked", None), replace: true }).await.unwrap();
        assert!(svc.waiting(id).is_none());
        assert!(requests::requests().list().iter().all(|r| r.id != id));
    }

    #[tokio::test]
    async fn a_package_that_follows_a_deleted_one_starts_as_a_new_widget() {
        for (id, first, again) in [("gone-plain.a", None, None), ("gone-keys.a", Some(41), Some(42)), ("gone-bare.a", Some(43), None), ("gone-late.a", None, Some(44))] {
            let (new, stored) = replaced_after_its_folder_went(id, first, again).await;
            assert_eq!(new.state, packages::WidgetState::NeedsApproval, "{id}: a first install, not an update");
            assert_eq!(stored, None, "{id}: the earlier widget's data doesn't carry over");
        }
    }

    #[tokio::test]
    async fn the_same_signing_key_keeps_the_data_of_the_deleted_one() {
        let (new, stored) = replaced_after_its_folder_went("gone-same.a", Some(45), Some(45)).await;
        assert_eq!(new.state, packages::WidgetState::Changed);
        assert_eq!(stored.as_deref(), Some("1"));
    }

    #[tokio::test]
    async fn a_folder_that_was_only_missing_keeps_its_approval_and_data() {
        let svc = packages::WidgetPackages::for_tests();
        let st = crate::server::tests::test_state();
        let tmp = tempfile::tempdir().unwrap();
        let id = "gone-back.a";
        let old = install(&st, source(tmp.path(), id, "old", None)).await;
        svc.approve(id, &old.hash, "").unwrap();
        st.mstore.widget_storage_set(id, "note", "1", 1000).unwrap();
        std::fs::rename(svc.widgets_dir.join(id), tmp.path().join("away")).unwrap();
        widgets_rescan(&st).await.unwrap();
        // Another widget installed meanwhile changes nothing for the one that is away.
        install(&st, source(tmp.path(), "gone-other.a", "other", None)).await;
        std::fs::rename(tmp.path().join("away"), svc.widgets_dir.join(id)).unwrap();
        let back = widgets_rescan(&st).await.unwrap().packages.into_iter().find(|p| p.id == id).unwrap();
        assert_eq!(back.state, packages::WidgetState::Approved);
        assert_eq!(st.mstore.widget_storage_get(id, "note").unwrap().as_deref(), Some("1"));
    }

    fn write_widget(svc: &packages::WidgetPackages, id: &str, kind: &str) {
        let pkg = svc.widgets_dir.join(id);
        std::fs::create_dir_all(&pkg).unwrap();
        std::fs::write(
            pkg.join("widget.json"),
            json!({ "manifestVersion": 1, "id": id, "name": "T", "version": "1.0.0", "kind": kind, "entry": "index.html", "contributes": { "panes": [{ "name": "main" }] } }).to_string(),
        )
        .unwrap();
        std::fs::write(pkg.join("index.html"), "<p>x</p>").unwrap();
    }

    #[tokio::test]
    async fn the_list_has_a_package_that_was_put_in_the_widgets_folder() {
        let svc = packages::WidgetPackages::for_tests();
        write_widget(svc, "acme.listed", "sandboxed");
        svc.rescan(&Default::default());
        let listed = widgets_list().unwrap();
        assert!(listed.packages.iter().any(|p| p.id == "acme.listed"));
    }

    #[tokio::test]
    async fn only_a_trusted_widgets_module_is_read_through_the_loader_route() {
        let svc = packages::WidgetPackages::for_tests();
        write_widget(svc, "acme.sandboxed", "sandboxed");
        svc.rescan(&Default::default());
        let req = |id: &str| WidgetReadFileReq { id: id.into(), hash: "h".into(), path: "index.html".into() };
        assert_eq!(widgets_read_file(req("acme.sandboxed")).err().unwrap(), "only a trusted widget's module is read this way");
        assert_eq!(widgets_read_file(req("acme.nope")).err().unwrap(), "no such widget");
    }

    #[tokio::test]
    async fn uninstalling_a_widget_that_is_not_there_says_so() {
        packages::WidgetPackages::for_tests();
        let state = crate::server::tests::test_state();
        let err = widgets_uninstall(&state, WidgetIdReq { id: "acme.never-installed".into() }).await.err().unwrap();
        assert_eq!(err, "no such widget");
    }

    #[tokio::test]
    async fn enabling_a_widget_the_user_never_approved_is_refused() {
        packages::WidgetPackages::for_tests();
        let state = crate::server::tests::test_state();
        let err = widgets_set_enabled(&state, WidgetSetEnabledReq { id: "acme.unapproved".into(), enabled: true }).await.err().unwrap();
        assert_eq!(err, "that widget isn't approved");
    }

    #[tokio::test]
    async fn installing_from_a_folder_that_is_not_there_is_an_error() {
        packages::WidgetPackages::for_tests();
        let state = crate::server::tests::test_state();
        let req = WidgetInstallReq { path: "/nonexistent/agentmux-widget-folder".into(), replace: false };
        assert!(widgets_install(&state, req).await.is_err());
    }

    #[tokio::test]
    async fn a_section_entry_with_a_bad_key_is_refused_before_anything_is_written() {
        let state = crate::server::tests::test_state();
        let req = WidgetSectionEntryReq { view: "Warden".into(), section: "lan".into(), label: "LAN".into(), icon: "x".into() };
        assert!(widgets_section_entry(&state, req).await.is_err());
    }
}
