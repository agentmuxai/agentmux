// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Filesystem watcher for settings.json — detects saves and pushes updated
//! config to all connected WebSocket clients in real time.
//!
//! Migrated onto the shared `fs_watch::FsWatchPool`
//! (SPEC_SHARED_FS_WATCHER_FRAMEWORK_2026_08_07.md) — this module keeps only
//! its own domain-specific debounce/reload/broadcast logic; the actual
//! `notify` construction, refcounting, and recovery-on-failure now live in
//! the pool, shared with every other watcher that migrates onto it.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::broadcast;

use super::eventbus::EventBus;
use super::fs_watch::{FsWatchEvent, FsWatchEventKind, FsWatchPool};
use super::wconfig::{self, ConfigState};

/// Resolve the directory containing settings.json.
///
/// Priority:
/// 1. `AGENTMUX_SETTINGS_DIR` env var (set by the host app to its config dir)
/// 2. If [`agentmux_common::isolated_settings_enabled`] — the default for
///    every channel except `stable`, see
///    `docs/specs/SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19.md` —
///    `AGENTMUX_CONFIG_HOME` used DIRECTLY, with no parent-walk. That var
///    already carries the correctly channel-scoped `channels/<ch>/config/`
///    directory (re-exported from `AGENTMUX_CONFIG_DIR`, see
///    `data_paths.rs`'s own `channels/<ch>/config/ ← settings
///    (channel-wide)` layout comment) — this is the fix, using that value
///    as-is instead of walking past it.
/// 3. Otherwise (global — `stable` channel, or an explicit
///    `AGENTMUX_ISOLATED_SETTINGS=0` opt-out): `AGENTMUX_CONFIG_HOME`,
///    walking up two parent directories — unchanged legacy behavior. That
///    var's value is a channel-scoped `.../config` directory; walking up
///    two levels lands one level ABOVE the channel root (on
///    `~/.agentmux/channels/` itself, not inside any specific channel),
///    which is what makes this the genuinely shared, cross-channel file.
/// 4. `~/.agentmux` (legacy fallback — `AGENTMUX_CONFIG_HOME` unset)
///
/// Steps 1-3 are `agentmux_common::settings_dir_for`, the rule the host and
/// the launcher use too (`DataPaths::settings_dir`), so all three read and
/// write the same file (#1903).
pub fn resolve_settings_dir() -> PathBuf {
    let env_dir = |name: &str| std::env::var_os(name).map(PathBuf::from);
    agentmux_common::settings_dir_for(
        env_dir("AGENTMUX_SETTINGS_DIR").as_deref(),
        env_dir("AGENTMUX_CONFIG_HOME").as_deref(),
        agentmux_common::isolated_settings_enabled(),
    )
    // One resolver for the AgentMux root (A10) -- this used to compute it
    // locally, which meant it ignored AGENTMUX_DATA_HOME entirely.
    .unwrap_or_else(crate::backend::base::get_mux_data_dir)
}

/// Load settings.json from disk into the ConfigState.
/// Called once at startup so the backend has the user's saved settings.
pub fn load_settings_from_disk(config_watcher: &ConfigState) {
    let settings_dir = resolve_settings_dir();
    let settings_path = settings_dir.join(wconfig::SETTINGS_FILE);

    // Boot-time diagnostic distinguishing all four resolvable isolation
    // states — see docs/specs/SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19.md
    // Phase 1. Logged here (not inside resolve_settings_dir itself) since
    // this function is the one true "called once at startup" call site;
    // the other two call sites (spawn_settings_watcher, the save path)
    // would spam this on every watcher re-arm / every save.
    tracing::info!(
        reason = agentmux_common::isolated_settings_reason().as_str(),
        "settings.json isolation"
    );

    tracing::info!(
        path = %settings_path.display(),
        exists = settings_path.exists(),
        "loading settings.json from disk"
    );

    let read = wconfig::read_settings_file(&settings_path);

    for err in &read.errors {
        tracing::warn!(file = %err.file, error = %err.err, line = ?err.line, "settings.json problem at startup");
    }
    if !read.readable {
        // The file stays exactly as it is. Run on the last settings that read cleanly, if there are
        // any, and say so; otherwise on the defaults. The Settings view shows the errors (a client
        // reads them with the full config).
        let last_good = last_good_path(&settings_path);
        let mut shown = read.errors;
        if last_good.exists() {
            let last = wconfig::read_settings_file(&last_good);
            if last.readable && last.errors.is_empty() {
                config_watcher.update_settings(last.settings);
                for err in &mut shown {
                    err.err.push_str("; running on the last settings that worked");
                }
                tracing::warn!(path = %last_good.display(), "running on the last good settings");
            }
        }
        config_watcher.set_config_errors(shown);
        return;
    }

    // A readable file applies key by key: a key with a bad value has its default, and is reported.
    config_watcher.update_settings(read.settings);
    config_watcher.set_unrecognized(read.unrecognized);
    if read.errors.is_empty() {
        keep_last_good(&settings_path);
        tracing::info!("settings.json loaded successfully");
    } else {
        config_watcher.set_config_errors(read.errors);
    }
}

/// Where the copy of the last settings that read cleanly is kept, beside `settings.json`.
fn last_good_path(settings_path: &std::path::Path) -> PathBuf {
    settings_path.with_file_name(format!("{}.lastgood", wconfig::SETTINGS_FILE))
}

/// Keep a copy of the settings.json that just read cleanly, so a later start with a file that does
/// not parse (a half-finished edit, a bad paste) can run on it. Written only when it changed.
fn keep_last_good(settings_path: &std::path::Path) {
    let Ok(bytes) = std::fs::read(settings_path) else { return };
    // The file is read again here, so a save made since it was parsed is checked too, as startup
    // would read it: only bytes that read with no problem at all are kept.
    let loads = std::str::from_utf8(&bytes).is_ok_and(|text| {
        let read = wconfig::read_settings_text(settings_path, text);
        read.readable && read.errors.is_empty()
    });
    if !loads {
        return;
    }
    let copy = last_good_path(settings_path);
    if std::fs::read(&copy).ok().as_deref() == Some(bytes.as_slice()) {
        return;
    }
    if let Err(e) = agentmux_common::settings_file::write_atomic(&copy, &bytes) {
        tracing::warn!(error = %e, path = %copy.display(), "could not keep the last good settings");
    }
}

/// Refreshes the last-good copy from settings.json as it is now, at once. A key that moved out of the file
/// (into the Vault) is gone from the copy too, not only after the watcher next reloads the file.
pub fn refresh_last_good() {
    keep_last_good(&resolve_settings_dir().join(wconfig::SETTINGS_FILE));
}

/// Whether a raw fs_watch event refers to a `settings.json` save specifically
/// — the pool's broadcast stream carries events for every currently-watched
/// path in the process, not just this module's. Matches the pre-migration
/// code's filter exactly: filename must be `settings.json` (was
/// `event.paths.iter().any(|p| p.ends_with("settings.json"))`) AND the event
/// must be a `Create`/`Modify` (was `EventKind::Modify(_) | EventKind::Create(_)`).
/// A `Removed` event (external delete, or an editor's unlink+recreate save) is
/// deliberately excluded — `read_config_file` treats a missing file as success
/// (defaults, no errors), so reacting to `Remove` would reset the live config
/// and broadcast it to every client.
fn is_settings_file_event(event: &FsWatchEvent) -> bool {
    let is_settings_file = event
        .path
        .file_name()
        .map(|n| n == wconfig::SETTINGS_FILE)
        .unwrap_or(false);
    is_settings_file
        && matches!(event.kind, FsWatchEventKind::Created | FsWatchEventKind::Modified)
}

/// How long a settings.json that does not parse is given to finish being written before it is reported.
const SETTLE_BEFORE_ERROR_MS: u64 = 500;

/// Subscribe to `settings.json` via the shared `FsWatchPool` and broadcast
/// config updates to all WebSocket clients on change.
///
/// Fire-and-forget — the returned subscription never needs to be
/// unsubscribed (settings.json is watched for the app's entire lifetime),
/// so unlike the pre-migration version there's no watcher handle for the
/// caller to keep alive: the pool itself owns that now.
pub fn spawn_settings_watcher(
    pool: Arc<FsWatchPool>,
    config_watcher: Arc<ConfigState>,
    event_bus: Arc<EventBus>,
) {
    let settings_dir = resolve_settings_dir();
    let settings_path = settings_dir.join(wconfig::SETTINGS_FILE);

    if !settings_dir.exists() {
        tracing::warn!(
            dir = %settings_dir.display(),
            "settings directory does not exist, file watcher not started"
        );
        return;
    }

    // events() MUST be called before subscribe_file() — a broadcast::Receiver
    // only sees messages sent after it subscribes, so a change event delivered
    // in the gap between starting the watch and creating this receiver would
    // otherwise be silently missed (reagent P2 on PR #2456; see
    // fs_watch::pool::tests::a_change_event_is_observable_on_the_broadcast_stream
    // for the same ordering requirement enforced on the pool's own test).
    let mut events = pool.events();

    // Deliberately dropped immediately — `Subscription` has no `Drop`
    // side effect (unsubscribe is always an explicit call), so this settles
    // into a permanent watch for the process's lifetime with nothing to
    // hold onto, matching the pre-migration version's own "this is a
    // once-at-startup, forever" contract.
    let _ = pool.subscribe_file(&settings_path);

    tracing::info!(
        path = %settings_path.display(),
        dir = %settings_dir.display(),
        "fs_watch subscription active for settings.json"
    );

    let watched_path = settings_path.clone();
    tokio::spawn(async move {
        loop {
            match events.recv().await {
                Ok(ev) if is_settings_file_event(&ev) => {}
                Ok(_) => continue, // some other watched path — not ours
                Err(broadcast::error::RecvError::Closed) => {
                    tracing::info!("settings watcher event stream closed, stopping");
                    break;
                }
                Err(broadcast::error::RecvError::Lagged(skipped)) => {
                    // We fell behind the pool's broadcast buffer. A lagged
                    // receiver has definitely missed *some* event, so treat
                    // it the same as "something changed" rather than
                    // silently resubscribing to a fresh position and
                    // potentially missing a real settings.json save.
                    tracing::warn!(skipped, "settings watcher lagged; reloading defensively");
                }
            }
            // Debounce: drain whatever else is already queued within 300ms,
            // same collapse-a-burst intent as before — this receiver is
            // this task's own private clone of the broadcast stream, so
            // draining it can't affect any other subscriber.
            tokio::time::sleep(Duration::from_millis(300)).await;
            while events.try_recv().is_ok() {}

            // A save in progress can be read half written: look again before calling it a mistake in
            // the file, so a good save never flashes the error banner.
            if !wconfig::read_settings_file(&watched_path).readable {
                tokio::time::sleep(Duration::from_millis(SETTLE_BEFORE_ERROR_MS)).await;
                while events.try_recv().is_ok() {}
            }

            reload_and_broadcast(&watched_path, &config_watcher, &event_bus);
        }
    });
}

/// Merge new keys into the current in-memory SettingsType and return the result.
/// Used by the setconfig handler to update in-memory state before the fs watcher fires.
pub fn merge_settings_into_current(
    config_watcher: &wconfig::ConfigState,
    new_keys: serde_json::Map<String, serde_json::Value>,
) -> wconfig::SettingsType {
    let mut current = config_watcher.get_settings();
    // Merge via JSON round-trip so the extra HashMap catches all dynamic keys
    if let Ok(mut current_val) = serde_json::to_value(&current) {
        if let serde_json::Value::Object(ref mut map) = current_val {
            // A null value deletes the key, as `merge_settings_to_disk` does on disk. Skipping
            // it instead would keep the old value in memory and broadcast it, until the file
            // watcher reloaded settings.json about 300 ms later (a "Reset" would flicker back).
            for (key, value) in new_keys {
                if value.is_null() {
                    map.remove(&key);
                } else {
                    map.insert(key, value);
                }
            }
        }
        if let Ok(merged) = serde_json::from_value(current_val) {
            current = merged;
        }
    }
    current
}

/// Puts `new_keys` into the settings map: a key set to null is removed (unset), any other value is written as it was sent. A
/// key that is not in `new_keys` is left exactly as it is, a null the person or a newer AgentMux wrote included: only what this
/// call names is changed.
pub(crate) fn apply_new_keys(current: &mut serde_json::Map<String, serde_json::Value>, new_keys: &serde_json::Map<String, serde_json::Value>) {
    for (key, value) in new_keys {
        if value.is_null() {
            current.remove(key);
        } else {
            current.insert(key.clone(), value.clone());
        }
    }
}

/// Merge a flat map of settings keys into `settings.json` on disk.
/// Existing keys not present in `new_keys` are preserved.
/// The fs watcher will detect the write (~300ms) and broadcast the updated config.
pub fn merge_settings_to_disk(new_keys: serde_json::Map<String, serde_json::Value>) -> Result<(), String> {
    if new_keys.is_empty() {
        return Ok(());
    }
    let settings_dir = resolve_settings_dir();
    let settings_path = settings_dir.join(wconfig::SETTINGS_FILE);

    // A file that cannot be read is left as it is: replacing it with the template plus these keys
    // would throw away everything else the person had set.
    agentmux_common::settings_file::update(&settings_path, wconfig::SETTINGS_TEMPLATE, |current| apply_new_keys(current, &new_keys))
    .map_err(|e| format!("settings.json was not changed: {e}"))?;

    tracing::info!(path = %settings_path.display(), "settings.json updated via setconfig");
    Ok(())
}

fn reload_and_broadcast(
    settings_path: &PathBuf,
    config_watcher: &Arc<ConfigState>,
    event_bus: &Arc<EventBus>,
) {
    tracing::info!(path = %settings_path.display(), "settings.json changed, reloading");

    let read = wconfig::read_settings_file(settings_path);

    if !read.readable {
        for err in &read.errors {
            tracing::warn!(file = %err.file, error = %err.err, line = ?err.line, "settings reload parse error (keeping previous config)");
        }
        // The last good values stay; the Settings view shows what is wrong with the file, live.
        if config_watcher.set_config_errors(read.errors) {
            broadcast_full_config(config_watcher, event_bus);
        }
        return;
    }

    // A key with a bad value has its default and is reported; every other key applies.
    for err in &read.errors {
        tracing::warn!(file = %err.file, error = %err.err, line = ?err.line, "settings.json key not applied");
    }
    config_watcher.update_settings(read.settings);
    config_watcher.set_unrecognized(read.unrecognized);
    config_watcher.set_config_errors(read.errors.clone());
    if read.errors.is_empty() {
        keep_last_good(settings_path);
    }
    tracing::info!("settings.json reloaded, broadcasting to clients");
    broadcast_full_config(config_watcher, event_bus);
}

/// Change one connection's settings (`settings.json` → `connections.<name>`,
/// SPEC_REMOTES_PANE_2026_10_05.md §4.3): a `null` value removes a key. Edits
/// the raw `connections` object read from disk, so keys AgentMux doesn't know
/// survive, then writes, updates the live config and broadcasts it, as
/// `setconfig` does. An edit that leaves the entry unreadable is refused
/// before anything is written. Serialized, so two quick edits can't drop
/// each other's.
pub fn set_connection_values(
    config_watcher: &Arc<ConfigState>,
    event_bus: &Arc<EventBus>,
    connection: &str,
    values: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), String> {
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let settings_path = resolve_settings_dir().join(wconfig::SETTINGS_FILE);
    // A file that cannot be read stops the edit: building `connections` from nothing would
    // replace every saved connection with this one.
    let raw = agentmux_common::settings_file::read(&settings_path)
        .map_err(|e| format!("settings.json was not changed: {e}"))?
        .map(|loaded| loaded.values)
        .unwrap_or_default();
    let mut connections = match raw.get("connections") {
        Some(serde_json::Value::Object(map)) => map.clone(),
        _ => serde_json::Map::new(),
    };
    crate::backend::remote::remotes::apply_connection_values(&mut connections, connection, values);
    crate::backend::remote::remotes::check_connection_entry(&connections, connection)?;
    let mut keys = serde_json::Map::new();
    keys.insert("connections".to_string(), serde_json::Value::Object(connections));
    merge_settings_to_disk(keys.clone())?;
    let merged = merge_settings_into_current(config_watcher, keys);
    config_watcher.update_settings(merged);
    broadcast_full_config(config_watcher, event_bus);
    Ok(())
}

/// Push the current `FullConfigType` snapshot to every connected client, in
/// the same wire shape the initial `getfullconfig` RPC response uses.
///
/// Factored out of what used to be this file's own `reload_and_broadcast`
/// tail — the `setconfig` handler (`server/websocket.rs`) duplicated the
/// same broadcast-construction block verbatim as its own step 4, and
/// `browser_start_page.rs`'s watcher needs the identical broadcast a third
/// time. One shared function instead of a third copy.
pub fn broadcast_full_config(config_watcher: &Arc<ConfigState>, event_bus: &Arc<EventBus>) {
    // Every settings change passes here: the presence publisher reads
    // "Publish this computer to my devices" again.
    crate::muxbus::wan_presence::settings_changed();
    // Turning "Allow AgentMux Away" off ends every live view of a paired browser at once.
    crate::backend::viewer::away::away_setting_changed(config_watcher.extra_bool(crate::backend::viewer::away::SETTING_ALLOW_AWAY).unwrap_or(false));
    // The AgentMux Cloud gateway named in the file: noted, and applied when srv starts again.
    crate::muxbus::gateway::settings_changed(config_watcher.extra_str(crate::muxbus::gateway::SETTING_KEY).as_deref());
    // The person's local model servers are routes the moment the setting names them.
    crate::backend::model_gateway::local_server::settings_changed(&config_watcher.get_settings().extra);
    let config = config_watcher.get_full_config();
    let client_count = event_bus.connection_count();
    if let Ok(mut config_val) = serde_json::to_value(config.as_ref()) {
        crate::backend::wconfig::redact_full_config_for_renderer(&mut config_val);
        event_bus.broadcast_typed::<crate::backend::mps_events::Config>(&crate::backend::mps_events::ConfigEvent { fullconfig: config_val });
        tracing::info!(clients = client_count, "config event broadcast complete");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// A setting changed through `setconfig` leaves every other line of the file as it was: a key an older or newer AgentMux
    /// wrote, a null that is the person's own, a known key holding a value of the wrong type. Only the keys the call names change.
    #[test]
    fn a_setconfig_keeps_every_key_it_does_not_name_even_a_null_or_a_wrong_typed_one() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join(wconfig::SETTINGS_FILE);
        std::fs::write(
            &path,
            r#"{ "future:key": null, "future:nested": { "a": [1, { "b": 2 }] }, "widget:pinned": "not a list", "term:fontsize": 12, "gone": 1 }"#,
        )
        .unwrap();
        let sent: serde_json::Map<String, serde_json::Value> = serde_json::from_value(serde_json::json!({ "term:fontsize": 14, "gone": null, "added": true })).unwrap();
        agentmux_common::settings_file::update(&path, wconfig::SETTINGS_TEMPLATE, |current| apply_new_keys(current, &sent)).unwrap();
        let after: serde_json::Value = agentmux_common::settings_file::parse(&std::fs::read(&path).unwrap()).map(|l| serde_json::Value::Object(l.values)).unwrap();
        assert_eq!(after["term:fontsize"], serde_json::json!(14), "the key it names changes");
        assert_eq!(after["added"], serde_json::json!(true));
        assert!(after.get("gone").is_none(), "a key it sets to null is unset");
        assert_eq!(after.get("future:key"), Some(&serde_json::Value::Null), "a null it did not name is kept");
        assert_eq!(after["future:nested"], serde_json::json!({ "a": [1, { "b": 2 }] }), "an unknown key is kept as it was");
        assert_eq!(after["widget:pinned"], serde_json::json!("not a list"), "a wrong-typed value of a known key is kept, not reset");
    }


    /// End-to-end regression for the migration onto `FsWatchPool`: a real
    /// on-disk settings.json change is detected via the shared pool,
    /// debounced, reloaded, and lands in `ConfigState`. This is new
    /// coverage — `spawn_settings_watcher` had no test before this module
    /// existed to migrate onto.
    #[tokio::test]
    async fn settings_change_via_pool_reloads_config_watcher() {
        // codex P2 on PR #2664: this test mutates the process-global
        // AGENTMUX_SETTINGS_DIR — must hold the crate-wide env lock, the
        // same one resolve_settings_dir's isolation tests below use, or
        // the two can interleave and redirect each other's settings dir
        // mid-test.
        let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("AGENTMUX_SETTINGS_DIR");
        std::env::set_var("AGENTMUX_SETTINGS_DIR", tmp.path());

        let settings_path = tmp.path().join(wconfig::SETTINGS_FILE);
        std::fs::write(&settings_path, wconfig::SETTINGS_TEMPLATE).unwrap();

        let pool = FsWatchPool::new();
        let config_watcher = Arc::new(ConfigState::new());
        let event_bus = Arc::new(EventBus::new());
        spawn_settings_watcher(pool.clone(), config_watcher.clone(), event_bus.clone());

        // Give the watch a moment to actually register before writing —
        // otherwise this is a "wrote before the watch was live" race, not a
        // real assertion about the reload path.
        tokio::time::sleep(Duration::from_millis(200)).await;

        let mut new_keys = serde_json::Map::new();
        new_keys.insert("app:defaultnewblock".to_string(), serde_json::json!("fs-watch-test-marker"));
        let merged = wconfig::merge_into_template(wconfig::SETTINGS_TEMPLATE, &new_keys);
        std::fs::write(&settings_path, &merged).unwrap();

        let saw_it = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                if config_watcher.get_settings().app_default_new_block == "fs-watch-test-marker" {
                    return true;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        })
        .await
        .unwrap_or(false);

        match prev {
            Some(v) => std::env::set_var("AGENTMUX_SETTINGS_DIR", v),
            None => std::env::remove_var("AGENTMUX_SETTINGS_DIR"),
        }

        assert!(saw_it, "expected config_watcher to reload the updated setting after a settings.json change detected via FsWatchPool");
    }

    /// Saving a settings.json with a mistake in it keeps the last good values and tells the clients what is
    /// wrong (the Settings banner reads `configerrors`); saving it right again clears that, with the new value.
    #[tokio::test]
    async fn a_bad_save_is_reported_and_a_good_one_clears_it() {
        let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("AGENTMUX_SETTINGS_DIR");
        std::env::set_var("AGENTMUX_SETTINGS_DIR", tmp.path());
        let settings_path = tmp.path().join(wconfig::SETTINGS_FILE);
        std::fs::write(&settings_path, r#"{ "app:defaultnewblock": "first" }"#).unwrap();

        let config_watcher = Arc::new(ConfigState::new());
        load_settings_from_disk(&config_watcher);
        let event_bus = Arc::new(EventBus::new());
        spawn_settings_watcher(FsWatchPool::new(), config_watcher.clone(), event_bus.clone());
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(config_watcher.get_settings().app_default_new_block, "first");

        let wait = |cond: Box<dyn Fn() -> bool>| async move {
            tokio::time::timeout(Duration::from_secs(8), async {
                while !cond() {
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
            })
            .await
            .is_ok()
        };

        // a missing comma: the error is reported and the old value stays
        std::fs::write(&settings_path, r#"{ "app:defaultnewblock": "second" "window:zoom": 1.2 }"#).unwrap();
        let cw = config_watcher.clone();
        let reported = wait(Box::new(move || !cw.get_full_config().config_errors.is_empty())).await;
        let kept = config_watcher.get_settings().app_default_new_block == "first";

        // saved right again: the error goes and the new value is in
        std::fs::write(&settings_path, r#"{ "app:defaultnewblock": "third" }"#).unwrap();
        let cw = config_watcher.clone();
        let cleared = wait(Box::new(move || {
            cw.get_full_config().config_errors.is_empty() && cw.get_settings().app_default_new_block == "third"
        }))
        .await;

        match prev {
            Some(v) => std::env::set_var("AGENTMUX_SETTINGS_DIR", v),
            None => std::env::remove_var("AGENTMUX_SETTINGS_DIR"),
        }
        assert!(reported, "a settings.json that does not parse is reported in configerrors");
        assert!(kept, "the last good values stay while the file is wrong");
        assert!(cleared, "a good save clears the error and applies its values");
    }

    /// A settings.json with a mistake in it (here a missing comma, as a half-finished paste leaves)
    /// was replaced by the bare template plus the one changed key, losing everything else in it.
    #[test]
    fn a_setting_change_never_replaces_a_file_with_a_mistake_in_it() {
        let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("AGENTMUX_SETTINGS_DIR");
        std::env::set_var("AGENTMUX_SETTINGS_DIR", tmp.path());

        let path = tmp.path().join(wconfig::SETTINGS_FILE);
        let broken = "{
  \"term:fontsize\": 20
  \"term:scrollback\": 500
}
";
        std::fs::write(&path, broken).unwrap();
        let mut keys = serde_json::Map::new();
        keys.insert("window:zoom".to_string(), serde_json::json!(1.5));
        let result = merge_settings_to_disk(keys);

        match prev {
            Some(v) => std::env::set_var("AGENTMUX_SETTINGS_DIR", v),
            None => std::env::remove_var("AGENTMUX_SETTINGS_DIR"),
        }
        let err = result.expect_err("a file that does not parse is not written");
        assert!(err.contains("line 3") || err.contains("line 4"), "says where the mistake is: {err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), broken, "the file is left exactly as it was");
    }

    /// A settings.json saved with a byte-order mark: a connection added to it must keep the
    /// connections already in it (the lenient reader returned nothing for it).
    #[test]
    fn adding_a_connection_to_a_file_with_a_byte_order_mark_keeps_the_others() {
        let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("AGENTMUX_SETTINGS_DIR");
        std::env::set_var("AGENTMUX_SETTINGS_DIR", tmp.path());

        let path = tmp.path().join(wconfig::SETTINGS_FILE);
        let mut bytes = vec![0xEF, 0xBB, 0xBF];
        bytes.extend_from_slice(br#"{"connections": {"alpha": {"ssh:hostname": "a.example"}}}"#);
        std::fs::write(&path, &bytes).unwrap();
        let config_watcher = Arc::new(ConfigState::new());
        let event_bus = Arc::new(EventBus::new());
        let mut values = serde_json::Map::new();
        values.insert("ssh:hostname".to_string(), serde_json::json!("b.example"));
        let result = set_connection_values(&config_watcher, &event_bus, "beta", &values);

        match prev {
            Some(v) => std::env::set_var("AGENTMUX_SETTINGS_DIR", v),
            None => std::env::remove_var("AGENTMUX_SETTINGS_DIR"),
        }
        result.unwrap();
        let saved = agentmux_common::settings_file::read(&path).unwrap().unwrap().values;
        let connections = saved["connections"].as_object().unwrap();
        assert!(connections.contains_key("alpha") && connections.contains_key("beta"), "{connections:?}");
    }

    /// Points the settings dir at a fresh folder for one test, and puts it back.
    fn with_settings_dir(test: impl FnOnce(&std::path::Path)) {
        let _lock = crate::test_support::ISOLATED_AUTH_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        let tmp = tempfile::tempdir().unwrap();
        let prev = std::env::var_os("AGENTMUX_SETTINGS_DIR");
        std::env::set_var("AGENTMUX_SETTINGS_DIR", tmp.path());
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| test(tmp.path())));
        match prev {
            Some(v) => std::env::set_var("AGENTMUX_SETTINGS_DIR", v),
            None => std::env::remove_var("AGENTMUX_SETTINGS_DIR"),
        }
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
    }

    const BROKEN: &str = "{\n  \"app:defaultnewblock\": \"x\"\n  \"term:fontsize\": 20\n}\n";

    #[test]
    fn a_file_that_does_not_parse_at_startup_runs_on_the_last_good_settings_and_is_left_alone() {
        with_settings_dir(|dir| {
            let path = dir.join(wconfig::SETTINGS_FILE);
            let good = r#"{"app:defaultnewblock": "from-last-good"}"#;
            std::fs::write(&path, good).unwrap();
            load_settings_from_disk(&ConfigState::new());
            assert_eq!(std::fs::read_to_string(dir.join("settings.json.lastgood")).unwrap(), good);

            std::fs::write(&path, BROKEN).unwrap();
            let config = ConfigState::new();
            load_settings_from_disk(&config);
            assert_eq!(config.get_settings().app_default_new_block, "from-last-good");
            let errors = config.get_full_config().config_errors.clone();
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert!(errors[0].err.contains("line 3") && errors[0].err.contains("running on the last settings that worked"), "{:?}", errors[0]);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), BROKEN, "the file is left exactly as it was");
            assert_eq!(std::fs::read_to_string(dir.join("settings.json.lastgood")).unwrap(), good, "and so is the copy");
        });
    }

    #[test]
    fn a_file_that_does_not_parse_at_startup_with_no_copy_runs_on_the_defaults_and_says_why() {
        with_settings_dir(|dir| {
            let path = dir.join(wconfig::SETTINGS_FILE);
            std::fs::write(&path, BROKEN).unwrap();
            let config = ConfigState::new();
            load_settings_from_disk(&config);
            assert_eq!(config.get_settings().app_default_new_block, "");
            assert_eq!(config.get_full_config().config_errors.len(), 1);
            assert_eq!(std::fs::read_to_string(&path).unwrap(), BROKEN);
            assert!(!dir.join("settings.json.lastgood").exists());
        });
    }

    #[test]
    fn the_copy_follows_a_clean_reload_and_a_file_that_did_not_read_never_becomes_it() {
        with_settings_dir(|dir| {
            let path = dir.join(wconfig::SETTINGS_FILE);
            let copy = dir.join("settings.json.lastgood");
            let config = Arc::new(ConfigState::new());
            let bus = Arc::new(EventBus::new());
            std::fs::write(&path, r#"{"app:defaultnewblock": "one"}"#).unwrap();
            reload_and_broadcast(&path, &config, &bus);
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), r#"{"app:defaultnewblock": "one"}"#);

            std::fs::write(&path, BROKEN).unwrap();
            reload_and_broadcast(&path, &config, &bus);
            assert_eq!(config.get_settings().app_default_new_block, "one", "the running settings are kept");
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), r#"{"app:defaultnewblock": "one"}"#);

            std::fs::write(&path, r#"{"app:defaultnewblock": "two"}"#).unwrap();
            reload_and_broadcast(&path, &config, &bus);
            assert_eq!(config.get_settings().app_default_new_block, "two");
            assert!(std::fs::read_to_string(&copy).unwrap().contains("two"));
        });
    }

    const ONE_BAD_KEY: &str = "{\n  \"app:defaultnewblock\": \"kept\",\n  \"term:fontsize\": \"big\",\n  \"term:theme\": \"nord\"\n}\n";

    #[test]
    fn one_bad_value_at_startup_uses_that_default_and_applies_every_other_key() {
        with_settings_dir(|dir| {
            let path = dir.join(wconfig::SETTINGS_FILE);
            std::fs::write(&path, ONE_BAD_KEY).unwrap();
            let config = ConfigState::new();
            load_settings_from_disk(&config);
            let settings = config.get_settings();
            assert_eq!(settings.app_default_new_block, "kept");
            assert_eq!(settings.term_theme, "nord");
            assert_eq!(settings.term_font_size, 0.0, "the bad key has its default");
            let errors = config.get_full_config().config_errors.clone();
            assert_eq!(errors.len(), 1, "{errors:?}");
            assert!(errors[0].err.starts_with("term:fontsize:"), "{:?}", errors[0]);
            assert_eq!(errors[0].line, Some(3));
            assert_eq!(std::fs::read_to_string(&path).unwrap(), ONE_BAD_KEY, "the file is left exactly as it was");
            assert!(!dir.join("settings.json.lastgood").exists(), "a file with a bad value is not the last good one");
        });
    }

    #[test]
    fn one_bad_value_on_reload_applies_the_rest_and_fixing_it_clears_the_report() {
        with_settings_dir(|dir| {
            let path = dir.join(wconfig::SETTINGS_FILE);
            let config = Arc::new(ConfigState::new());
            let bus = Arc::new(EventBus::new());
            std::fs::write(&path, ONE_BAD_KEY).unwrap();
            reload_and_broadcast(&path, &config, &bus);
            assert_eq!(config.get_settings().term_theme, "nord", "the other keys apply");
            assert_eq!(config.get_settings().app_default_new_block, "kept");
            assert_eq!(config.get_full_config().config_errors.len(), 1);

            std::fs::write(&path, ONE_BAD_KEY.replace("\"big\"", "18")).unwrap();
            reload_and_broadcast(&path, &config, &bus);
            assert_eq!(config.get_settings().term_font_size, 18.0);
            assert!(config.get_full_config().config_errors.is_empty());
            assert!(dir.join("settings.json.lastgood").exists(), "a clean file becomes the last good one");
        });
    }

    #[test]
    fn keys_that_are_not_settings_reach_the_full_config_at_startup_and_on_reload_and_removing_one_clears_it_and_a_broken_file_keeps_the_list() {
        with_settings_dir(|dir| {
            let path = dir.join(wconfig::SETTINGS_FILE);
            let text = "{\n  \"term:fontsise\": 18,\n  \"term:theme\": \"nord\"\n}\n";
            std::fs::write(&path, text).unwrap();
            let config = Arc::new(ConfigState::new());
            load_settings_from_disk(&config);
            let listed = config.get_full_config().unrecognized.clone();
            assert_eq!(listed.len(), 1, "{listed:?}");
            assert_eq!((listed[0].key.as_str(), listed[0].suggestion.as_deref(), listed[0].line), ("term:fontsise", Some("term:fontsize"), Some(2)));
            assert!(config.get_full_config().config_errors.is_empty(), "an unknown key is not an error");
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text, "the file is left as it was");

            // A file that does not parse changes nothing about the list: the last good one stays.
            let bus = Arc::new(EventBus::new());
            std::fs::write(&path, "{ not json").unwrap();
            reload_and_broadcast(&path, &config, &bus);
            assert_eq!(config.get_full_config().unrecognized, listed);

            // The person removes the key (or fixes it): the next read has none.
            std::fs::write(&path, "{\n  \"term:theme\": \"nord\"\n}\n").unwrap();
            reload_and_broadcast(&path, &config, &bus);
            assert!(config.get_full_config().unrecognized.is_empty());
        });
    }

    #[test]
    fn a_file_saved_broken_just_after_it_read_is_not_kept_as_the_copy() {
        with_settings_dir(|dir| {
            let path = dir.join(wconfig::SETTINGS_FILE);
            let copy = dir.join("settings.json.lastgood");
            std::fs::write(&path, r#"{"app:defaultnewblock": "one"}"#).unwrap();
            keep_last_good(&path);
            std::fs::write(&path, BROKEN).unwrap();
            keep_last_good(&path);
            assert_eq!(std::fs::read_to_string(&copy).unwrap(), r#"{"app:defaultnewblock": "one"}"#);
            // Valid JSON that startup would still refuse (a wrong type, an empty file) is not kept either.
            for refused in [
                r#"{"term:fontsize": "oops"}"#,
                "",
                // Loads as settings, but a value is outside what the schema allows.
                r#"{"term:scrollsensitivity": 11}"#,
                r#"{"animation:preset": "wobbly"}"#,
            ] {
                std::fs::write(&path, refused).unwrap();
                keep_last_good(&path);
                assert_eq!(std::fs::read_to_string(&copy).unwrap(), r#"{"app:defaultnewblock": "one"}"#, "{refused:?}");
            }
        });
    }

    fn evt(path: &str, kind: FsWatchEventKind) -> FsWatchEvent {
        FsWatchEvent { path: PathBuf::from(path), kind }
    }

    #[test]
    fn is_settings_file_event_matches_only_the_settings_filename() {
        assert!(is_settings_file_event(&evt("/some/dir/settings.json", FsWatchEventKind::Modified)));
        assert!(is_settings_file_event(&evt("/some/dir/settings.json", FsWatchEventKind::Created)));
        assert!(!is_settings_file_event(&evt("/some/dir/other.json", FsWatchEventKind::Modified)));
        assert!(!is_settings_file_event(&evt("/some/dir", FsWatchEventKind::Modified)));
    }

    #[test]
    fn is_settings_file_event_ignores_removed_events() {
        // A Remove event for settings.json (external delete, or an editor's
        // unlink+recreate save) must NOT trigger a reload — read_config_file
        // treats a missing file as success-with-defaults, so reacting here
        // would reset the live config and broadcast defaults to every client.
        assert!(!is_settings_file_event(&evt("/some/dir/settings.json", FsWatchEventKind::Removed)));
        assert!(!is_settings_file_event(&evt("/some/dir/settings.json", FsWatchEventKind::Other)));
    }

    /// A key moved out of settings.json leaves no copy of itself beside the file: the write goes through a
    /// temp file that is renamed over it (no backup is kept), and the last-good copy is refreshed from the
    /// new file. The folder holds `settings.json` and its `.lastgood` and nothing else.
    #[test]
    fn a_key_moved_out_of_settings_leaves_no_copy_of_itself_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(wconfig::SETTINGS_FILE);
        let plain = "gsk_plain_key_0123456789";
        std::fs::write(&path, format!("{{
  // the voice key
  \"voice:groqApiKey\": \"{plain}\",
  \"term:fontsize\": 14
}}
")).unwrap();
        keep_last_good(&path);
        assert!(std::fs::read_to_string(last_good_path(&path)).unwrap().contains(plain), "the copy held it before the move");

        let mut keys = serde_json::Map::new();
        keys.insert("voice:groqApiKey".into(), serde_json::json!("vault:entry-1"));
        agentmux_common::settings_file::update(&path, wconfig::SETTINGS_TEMPLATE, |current| current.extend(keys.clone())).unwrap();
        keep_last_good(&path);

        let mut names: Vec<String> = std::fs::read_dir(dir.path()).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        names.sort();
        assert_eq!(names, [wconfig::SETTINGS_FILE.to_string(), format!("{}.lastgood", wconfig::SETTINGS_FILE)], "no .bak, no temp file");
        for name in &names {
            let text = std::fs::read_to_string(dir.path().join(name)).unwrap();
            assert!(!text.contains(plain), "{name} still holds the plain key");
            assert!(text.contains("vault:entry-1") && text.contains("\"term:fontsize\": 14"), "{name}: {text}");
        }
    }

    /// `setconfig {"widget:pinned": null}` (Settings → Widgets → Reset) must drop the key from
    /// memory at once, as it does on disk, or the broadcast that follows carries the old pins.
    #[test]
    fn merge_into_current_removes_a_key_set_to_null() {
        let config = ConfigState::new();
        let mut keys = serde_json::Map::new();
        keys.insert("widget:pinned".into(), serde_json::json!(["agent", "terminal"]));
        keys.insert("widget:hidden".into(), serde_json::json!(["defwidget@drone"]));
        keys.insert("some:dynamic".into(), serde_json::json!(1));
        config.update_settings(merge_settings_into_current(&config, keys));
        assert_eq!(config.get_settings().widget_pinned, Some(vec!["agent".to_string(), "terminal".to_string()]));
        assert!(config.get_settings().extra.contains_key("some:dynamic"));

        let mut reset = serde_json::Map::new();
        reset.insert("widget:pinned".into(), serde_json::Value::Null);
        reset.insert("some:dynamic".into(), serde_json::Value::Null);
        config.update_settings(merge_settings_into_current(&config, reset));
        let settings = config.get_settings();
        assert_eq!(settings.widget_pinned, None);
        assert!(!settings.extra.contains_key("some:dynamic"));
        // A key not named in the update is kept.
        assert_eq!(settings.widget_hidden, Some(vec!["defwidget@drone".to_string()]));
    }

    /// A malformed widget list doesn't fail the whole settings file.
    #[test]
    fn a_malformed_widget_list_is_ignored_not_fatal() {
        let settings: wconfig::SettingsType =
            serde_json::from_str(r#"{ "widget:pinned": "agent", "widget:hidden": ["defwidget@drone", 3], "widget:icononly": true }"#)
                .unwrap();
        assert_eq!(settings.widget_pinned, None);
        assert_eq!(settings.widget_hidden, Some(vec!["defwidget@drone".to_string()]));
        assert_eq!(settings.widget_icon_only, Some(true));
    }

    /// The Shortcuts pane's last-used list is a plain string list: it is stored by `setconfig`,
    /// and a malformed one is ignored rather than failing the file.
    #[test]
    fn launcher_recent_is_a_string_list_and_a_bad_one_is_ignored() {
        let config = ConfigState::new();
        let mut keys = serde_json::Map::new();
        keys.insert("launcher:recent".into(), serde_json::json!(["defwidget@terminal", "ext@acme.board/main"]));
        config.update_settings(merge_settings_into_current(&config, keys));
        assert_eq!(
            config.get_settings().launcher_recent,
            Some(vec!["defwidget@terminal".to_string(), "ext@acme.board/main".to_string()])
        );
        assert!(!config.get_settings().extra.contains_key("launcher:recent"));

        let bad: wconfig::SettingsType = serde_json::from_str(r#"{ "launcher:recent": "defwidget@terminal" }"#).unwrap();
        assert_eq!(bad.launcher_recent, None);
    }

    // ── resolve_settings_dir isolation (SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19.md) ──

    /// codex P2 on PR #2664: a module-local `Mutex<()>` here would only
    /// serialize these tests against EACH OTHER — not against
    /// `settings_change_via_pool_reloads_config_watcher` above (same file,
    /// mutates `AGENTMUX_SETTINGS_DIR`) or `registry::paths`' tests
    /// (mutate `AGENTMUX_CHANNEL` behind their own, different lock).
    /// Cargo's default parallel test runner means those could still
    /// interleave with these and redirect each other's resolved dir /
    /// isolation state mid-test. Use the crate-wide lock instead — see
    /// `test_support.rs`'s own doc comment, which documents exactly this
    /// failure mode (reagent/codex on PR #2318) for the auth-isolation
    /// tests this lock was introduced for; it's the crate's general
    /// process-env-mutation lock, not auth-specific despite the name.
    use crate::test_support::ISOLATED_AUTH_ENV_LOCK as SETTINGS_DIR_ENV_LOCK;

    fn lock_settings_dir_env() -> std::sync::MutexGuard<'static, ()> {
        SETTINGS_DIR_ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Clears every env var `resolve_settings_dir` / `isolated_settings_*`
    /// read, so each test starts from a known state regardless of
    /// leakage from a prior test or from process env inherited from the
    /// test runner itself.
    fn clear_settings_dir_env() {
        std::env::remove_var("AGENTMUX_SETTINGS_DIR");
        std::env::remove_var("AGENTMUX_CONFIG_HOME");
        std::env::remove_var("AGENTMUX_CHANNEL");
        std::env::remove_var("AGENTMUX_ISOLATED_SETTINGS");
    }

    #[test]
    fn resolve_settings_dir_stays_global_on_stable_channel() {
        let _lock = lock_settings_dir_env();
        clear_settings_dir_env();
        std::env::set_var("AGENTMUX_CONFIG_HOME", "/home/user/.agentmux/channels/stable/config");
        std::env::set_var("AGENTMUX_CHANNEL", "stable");

        let dir = resolve_settings_dir();

        assert_eq!(dir, PathBuf::from("/home/user/.agentmux/channels"));
        clear_settings_dir_env();
    }

    #[test]
    fn resolve_settings_dir_is_isolated_by_default_on_non_stable_channel() {
        // The behavior change this spec introduces: no AGENTMUX_ISOLATED_SETTINGS
        // set at all — a task-dev branch or task-package build's channel is
        // enough on its own to get an isolated settings dir.
        let _lock = lock_settings_dir_env();
        clear_settings_dir_env();
        let config_home = "/home/user/.agentmux/channels/local-main-abc123-1/config";
        std::env::set_var("AGENTMUX_CONFIG_HOME", config_home);
        std::env::set_var("AGENTMUX_CHANNEL", "local-main-abc123-1");

        let dir = resolve_settings_dir();

        assert_eq!(
            dir,
            PathBuf::from(config_home),
            "isolated-by-default settings dir must be the channel-scoped config dir itself, not its shared parent"
        );
        clear_settings_dir_env();
    }

    #[test]
    fn resolve_settings_dir_explicit_opt_out_restores_global_on_non_stable_channel() {
        let _lock = lock_settings_dir_env();
        clear_settings_dir_env();
        std::env::set_var("AGENTMUX_CONFIG_HOME", "/home/user/.agentmux/channels/dev-some-branch/config");
        std::env::set_var("AGENTMUX_CHANNEL", "dev-some-branch");
        std::env::set_var("AGENTMUX_ISOLATED_SETTINGS", "0");

        let dir = resolve_settings_dir();

        assert_eq!(dir, PathBuf::from("/home/user/.agentmux/channels"));
        clear_settings_dir_env();
    }

    #[test]
    fn resolve_settings_dir_explicit_opt_in_isolates_even_the_stable_channel() {
        let _lock = lock_settings_dir_env();
        clear_settings_dir_env();
        std::env::set_var("AGENTMUX_CONFIG_HOME", "/home/user/.agentmux/channels/stable/config");
        std::env::set_var("AGENTMUX_CHANNEL", "stable");
        std::env::set_var("AGENTMUX_ISOLATED_SETTINGS", "1");

        let dir = resolve_settings_dir();

        assert_eq!(dir, PathBuf::from("/home/user/.agentmux/channels/stable/config"));
        clear_settings_dir_env();
    }

    #[test]
    fn resolve_settings_dir_stays_global_when_channel_unset() {
        // Conservative fallback: no AGENTMUX_CHANNEL in the process env at
        // all — stay global rather than guess, same as the channel's own state
        // equivalent case.
        let _lock = lock_settings_dir_env();
        clear_settings_dir_env();
        std::env::set_var("AGENTMUX_CONFIG_HOME", "/home/user/.agentmux/channels/dev-some-branch/config");
        // AGENTMUX_CHANNEL deliberately left unset.

        let dir = resolve_settings_dir();

        assert_eq!(dir, PathBuf::from("/home/user/.agentmux/channels"));
        clear_settings_dir_env();
    }

    #[test]
    fn resolve_settings_dir_settings_dir_override_wins_regardless_of_isolation() {
        let _lock = lock_settings_dir_env();
        clear_settings_dir_env();
        std::env::set_var("AGENTMUX_SETTINGS_DIR", "/explicit/override");
        std::env::set_var("AGENTMUX_CONFIG_HOME", "/home/user/.agentmux/channels/local-main-abc123-1/config");
        std::env::set_var("AGENTMUX_CHANNEL", "local-main-abc123-1");

        let dir = resolve_settings_dir();

        assert_eq!(dir, PathBuf::from("/explicit/override"));
        clear_settings_dir_env();
    }
}
