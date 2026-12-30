// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `app.version` and `app.health`: the first operations, both reads
//! (spec §4.3). Nothing here returns a credential, a path or an address.

use serde_json::{json, Value};

use super::{AppState, RemoteCaller, RemoteResult};
use crate::server::messaging_health::MessagingHealth;

/// What the last release check found, field by field: the status struct also holds the release
/// asset's URL and the download's folder, installer path and error text, none of which leaves
/// this machine (a read needs only the first-seen pin, and discovery is unauthenticated).
fn update_summary() -> Value {
    let u = crate::backend::update::check::current_status();
    let mut out = json!({
        "state": u.state,
        "current": u.current,
        "latest": u.latest,
        "install": u.install,
        "install_first": u.install_first,
        "can_download": u.can_download,
        "published_at": u.published_at,
        "checked_ms": u.checked_ms,
    });
    if let (Some(d), Value::Object(map)) = (u.download, &mut out) {
        map.insert("download".into(), download_summary(&d));
    }
    out
}

/// A download as it leaves this machine: the release and its state; while a restart waits, what kind of thing it waits
/// for (words only, no names); and, after a restart that was asked for and not confirmed, when and why (a time and a
/// word, no text).
pub(crate) fn download_summary(d: &crate::backend::update::check::DownloadStatus) -> Value {
    let mut out = json!({ "version": d.version, "state": d.state });
    if let (false, Value::Object(map)) = (d.waiting_on.is_empty(), &mut out) {
        map.insert("waiting_on".into(), d.waiting_on.iter().map(|w| json!({ "why": w.why })).collect());
    }
    if let (Some(at), Some(why), Value::Object(map)) = (d.not_confirmed_at, d.not_confirmed.as_deref(), &mut out) {
        map.insert("not_confirmed_at".into(), json!(at));
        map.insert("not_confirmed".into(), json!(why));
    }
    out
}

/// MuxBus delivery, without the signed-in account's email or the error text.
fn muxbus_summary(unreadable: Option<(i64, String)>) -> Value {
    use crate::muxbus::delivery_status::{status, with_sign_in};
    let m = with_sign_in(status(), unreadable);
    let mut out = json!({
        "state": serde_json::to_value(m.state).unwrap_or(Value::Null),
        "since_ms": m.since_ms,
        "last_ok_ms": m.last_ok_ms,
        "sign_in_unreachable": m.sign_in_unreachable,
    });
    if let (Some(since), Value::Object(map)) = (m.sign_in_unreadable_since_ms, &mut out) {
        map.insert("sign_in_unreadable_since_ms".into(), json!(since));
    }
    out
}

/// Which AgentMux this is: the facts the `AGENTMUX_VERSION`, `AGENTMUX_BUILD` and
/// `AGENTMUX_INSTANCE_CHANNEL` variables carry, plus what the last release check found.
fn identity(state: &AppState) -> Value {
    let build = std::env::var("AGENTMUX_BUILD").ok().filter(|b| !b.is_empty()).unwrap_or_else(|| state.version.clone());
    json!({
        "machine": state.hostname,
        "os": std::env::consts::OS,
        "version": state.version,
        "build": build,
        // What the binary is (`release`, `local`, `dev`), never read off the channel: a release that a
        // local build upgraded to keeps that build's channel, which only says where its data is.
        "build_kind": agentmux_common::build_kind::build_kind().label(),
        "channel": crate::backend::reactive::registry::local_channel_id(),
        "update": update_summary(),
    })
}

pub(super) async fn version(state: &AppState, _caller: &RemoteCaller, _params: Value) -> RemoteResult {
    Ok(identity(state))
}

/// Whether a window of this AgentMux is focused: where the person is, for a notice meant for them.
pub(super) async fn activity(state: &AppState, _caller: &RemoteCaller, _params: Value) -> RemoteResult {
    Ok(json!({ "window_focused": crate::server::signin_notice::window_focused(state) }))
}

pub(super) async fn health(state: &AppState, _caller: &RemoteCaller, _params: Value) -> RemoteResult {
    let messaging = MessagingHealth::probe(state.reactive_handler).await;
    Ok(health_report(state, &messaging))
}

/// The upgrade spec's health report, on demand: the identity above, and what a steward checks
/// after an upgrade (MuxBus, LAN peers, free disk, disk encryption, how many agents are in which
/// state). Also what `GET /api/v1/app/health` gives this machine's own agents. `status` is `ok` or
/// `degraded` (the messaging path stuck, or srv panicking in bulk), with the detail under `messaging`.
pub(crate) fn health_report(state: &AppState, messaging: &MessagingHealth) -> Value {
    let mut report = identity(state);
    let paths = agentmux_common::data_paths::DataPaths::from_env();
    let disk = paths
        .as_ref()
        .and_then(|paths| agentmux_common::disk_space::volume_free_total_bytes(&paths.data_dir))
        .map(|(free, total)| json!({ "free_bytes": free, "total_bytes": total }));
    // Whether the disk holding the provider sign-ins is encrypted at rest. A read, no elevation, no
    // prompt; `unknown` is reported as such, never guessed.
    let disk_encryption = paths
        .as_ref()
        .map(|paths| crate::backend::disk_encryption::for_paths(&credential_locations(paths)))
        .unwrap_or(crate::backend::disk_encryption::DiskEncryption::Unknown);
    let agents = agents_by_state(&state.fleet_feed.snapshot().agent_status);
    if let Value::Object(map) = &mut report {
        map.insert("status".into(), json!(messaging.status()));
        map.insert("messaging".into(), messaging.to_json());
        map.insert("lan_peers".into(), json!(state.lan_discovery.get_instances().len()));
        // Why there may be none on Windows, with the step that fixes it: a server with no window has no status bar.
        if let Some(entry) = crate::backend::lan::firewall_gate::health_entry() {
            map.insert("lan_firewall".into(), entry);
        }
        map.insert("muxbus".into(), muxbus_summary(state.id_store.muxbus_unreadable()));
        // Linux with the OS keyring locked: saved sign-ins are not read until the person unlocks it.
        if crate::identity::linux_keyring::refuse_while_locked().is_err() {
            map.insert("keyring".into(), json!("locked"));
        }
        map.insert("disk".into(), disk.unwrap_or(Value::Null));
        map.insert("disk_encryption".into(), json!(disk_encryption.as_str()));
        map.insert("agents".into(), agents);
        map.insert("remote_ops".into(), json!(if super::enabled(state) { "on" } else { "off" }));
        // Incoming LAN requests refused, still unanswered after a few seconds, or timed out since this srv started.
        map.insert("lan_refusals".into(), crate::server::lan_watch::counts());
        // Delivered messages that could not be written to the record that keeps a second copy from being delivered.
        map.insert("delivered_record".into(), json!({ "failed_writes": crate::backend::delivered_record::failed_writes() }));
    }
    report
}

/// How many agents are in each lifecycle state (`working`, `idle`, `limited`, `signed_out`...), the
/// same state `Agents list` shows: the fleet feed's, from `agent_state::decide`.
fn agents_by_state(status: &std::collections::BTreeMap<String, crate::backend::agent_state::AgentStatus>) -> Value {
    let mut counts = serde_json::Map::new();
    for s in status.values() {
        let count = counts.get(s.state.as_str()).and_then(Value::as_u64).unwrap_or(0);
        counts.insert(s.state.as_str().to_string(), json!(count + 1));
    }
    Value::Object(counts)
}

/// `GET /api/v1/app/health`: `App` with action `health`, for this machine.
pub(crate) async fn handle_health(axum::extract::State(state): axum::extract::State<AppState>) -> axum::Json<Value> {
    let messaging = MessagingHealth::probe(state.reactive_handler).await;
    axum::Json(health_report(&state, &messaging))
}

/// Whether the volumes holding this machine's provider sign-ins are encrypted at rest, with no
/// elevation and no prompt. Read by `app.health`, and on its own by the notices a person sees
/// (`GET /api/v1/app/disk-encryption`), so neither has to build the whole health report.
pub(crate) fn disk_encryption_state() -> crate::backend::disk_encryption::DiskEncryption {
    agentmux_common::data_paths::DataPaths::from_env()
        .map(|paths| crate::backend::disk_encryption::for_paths_cached(&credential_locations(&paths)))
        .unwrap_or(crate::backend::disk_encryption::DiskEncryption::Unknown)
}

/// Where the sign-ins are kept: the providers' own folders and the identities' folder. They are normally on
/// the same volume as the data directory, but an isolated home override or a profile on another volume can
/// put them elsewhere, so they are asked about themselves.
fn credential_locations(paths: &agentmux_common::data_paths::DataPaths) -> Vec<std::path::PathBuf> {
    vec![paths.providers_dir(), paths.identities_dir()]
}

/// `GET /api/v1/app/disk-encryption`: `{ "state": "on" | "off" | "unknown", "platform": the server's OS }`.
/// The platform travels with the answer so a page opened from another computer names the server's own
/// tool (BitLocker/FileVault/LUKS), not the browser's.
pub(crate) async fn handle_disk_encryption() -> axum::Json<Value> {
    let state = tokio::task::spawn_blocking(disk_encryption_state)
        .await
        .unwrap_or(crate::backend::disk_encryption::DiskEncryption::Unknown);
    axum::Json(json!({ "state": state.as_str(), "platform": std::env::consts::OS }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::agent_state::{AgentState, AgentStatus};

    /// The report once counted every agent under `unknown`: an `AgentStatus` serializes as an object
    /// (`{ state, since_ms }`), not a string, so the label was never read.
    #[test]
    fn the_agents_are_counted_by_their_lifecycle_state() {
        let status = |state| AgentStatus { state, since_ms: 1 };
        let fleet = std::collections::BTreeMap::from([
            ("a".to_string(), status(AgentState::Working)),
            ("b".to_string(), status(AgentState::Idle)),
            ("c".to_string(), status(AgentState::Idle)),
            ("d".to_string(), status(AgentState::Limited)),
            ("e".to_string(), status(AgentState::SignedOut)),
        ]);
        assert_eq!(agents_by_state(&fleet), json!({ "working": 1, "idle": 2, "limited": 1, "signed_out": 1 }));
        assert_eq!(agents_by_state(&Default::default()), json!({}));
    }

    /// The notice's one read: always one of the three words, plus the answering server's OS, never an
    /// error the page has to catch.
    #[tokio::test]
    async fn disk_encryption_answers_one_of_three_words() {
        let axum::Json(body) = handle_disk_encryption().await;
        let state = body["state"].as_str().expect("a state word");
        assert!(["on", "off", "unknown"].contains(&state), "{state}");
        assert!(body["platform"].is_string(), "the server's OS travels with the answer: {body}");
    }
}
