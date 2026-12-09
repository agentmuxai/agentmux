// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Thread-safe in-memory configuration holder.

use std::sync::{Arc, RwLock};

use super::types::{ConfigError, FullConfigType, SettingsType};

/// Whether an error is about the user's `widgets.json`.
fn is_widgets_error(e: &ConfigError) -> bool {
    std::path::Path::new(&e.file).file_name().is_some_and(|n| n == "widgets.json")
}

/// Thread-safe in-memory holder for the live configuration.
///
/// **This does not watch anything.** It was called `ConfigWatcher` until
/// 2026-09-06, on the strength of a comment promising that "the actual file
/// system watching will be integrated with the event loop in a later phase" —
/// which never happened. Watching was instead built separately in
/// `backend::config_watcher_fs`, on top of the shared `fs_watch::pool`, and the
/// two have coexisted since: similar names, one module doing the thing the
/// other is named for. That cost real time while tracing the settings-reload
/// path; see
/// `docs/reports/REPORT_NETWORK_ARCHITECTURE_DRYNESS_AND_ROBUST_LAN_2026_09_06.md` §7.
///
/// Readers get a cheap `Arc` clone of the current snapshot; writers swap the
/// whole `Arc` under the lock, so no reader ever observes a half-applied
/// config.
pub struct ConfigState {
    config: RwLock<Arc<FullConfigType>>,
}

impl ConfigState {
    /// Create a new config watcher with default config.
    pub fn new() -> Self {
        Self {
            config: RwLock::new(Arc::new(FullConfigType::default())),
        }
    }

    /// Create a new config watcher with initial config.
    pub fn with_config(config: FullConfigType) -> Self {
        Self {
            config: RwLock::new(Arc::new(config)),
        }
    }

    /// Get a snapshot of the current config.
    pub fn get_full_config(&self) -> Arc<FullConfigType> {
        self.config.read().unwrap().clone()
    }

    /// Get just the settings.
    pub fn get_settings(&self) -> SettingsType {
        self.config.read().unwrap().settings.clone()
    }

    /// One boolean from the settings' extra keys, read under the lock without
    /// cloning the settings: for a setting looked at on a hot path.
    pub fn extra_bool(&self, key: &str) -> Option<bool> {
        self.config.read().unwrap().settings.extra.get(key).and_then(serde_json::Value::as_bool)
    }

    /// A text setting, or `None` when unset or not text.
    pub fn extra_str(&self, key: &str) -> Option<String> {
        self.config.read().unwrap().settings.extra.get(key).and_then(serde_json::Value::as_str).map(str::to_string)
    }

    /// A whole, non-negative number setting, or `None` when unset or not one.
    pub fn extra_u64(&self, key: &str) -> Option<u64> {
        self.config.read().unwrap().settings.extra.get(key).and_then(serde_json::Value::as_u64)
    }

    /// Update just the settings portion, and the per-connection settings that
    /// live inside it (`settings.json` → `connections`): every
    /// per-connection reader looks at `FullConfigType::connections`.
    pub fn update_settings(&self, settings: SettingsType) {
        let mut current = self.config.write().unwrap();
        let mut new_config = (**current).clone();
        new_config.connections = settings.connections.clone();
        crate::backend::blockcontroller::shell::term_cap::apply_setting(settings.extra.get(crate::backend::blockcontroller::shell::term_cap::SETTING));
        new_config.settings = settings;
        *current = Arc::new(new_config);
    }

    /// Say which of `settings.json`'s files do not parse (`configerrors`, which the Settings view's banner
    /// shows), or clear them with an empty list. The values already loaded are left as they are: a file with
    /// a mistake in it keeps the last good settings. What `widgets.json` reported stays
    /// (`set_widgets_config_errors`). Returns whether anything changed, so a caller broadcasts only then.
    pub fn set_config_errors(&self, errors: Vec<ConfigError>) -> bool {
        self.replace_config_errors(|e| !is_widgets_error(e), errors)
    }

    /// Say which keys of `settings.json` are not settings. Returns whether anything changed.
    pub fn set_unrecognized(&self, unrecognized: Vec<super::unrecognized::UnrecognizedSetting>) -> bool {
        let mut current = self.config.write().unwrap();
        if current.unrecognized == unrecognized {
            return false;
        }
        let mut new_config = (**current).clone();
        new_config.unrecognized = unrecognized;
        *current = Arc::new(new_config);
        true
    }

    /// The same for `widgets.json`: its errors replace its own, and the settings' stay.
    pub fn set_widgets_config_errors(&self, errors: Vec<ConfigError>) -> bool {
        self.replace_config_errors(is_widgets_error, errors)
    }

    /// Replace the errors `mine` picks with `errors`, keeping every other file's.
    fn replace_config_errors(&self, mine: impl Fn(&ConfigError) -> bool, errors: Vec<ConfigError>) -> bool {
        let mut current = self.config.write().unwrap();
        let mut next: Vec<ConfigError> = current.config_errors.iter().filter(|e| !mine(e)).cloned().collect();
        next.extend(errors);
        if current.config_errors == next {
            return false;
        }
        let mut new_config = (**current).clone();
        new_config.config_errors = next;
        *current = Arc::new(new_config);
        true
    }

    /// Replace the widget set (the built-ins merged with the user's own
    /// `widgets.json` — `backend::user_widgets`).
    pub fn update_widgets(&self, mut widgets: std::collections::HashMap<String, super::WidgetConfigType>) {
        widgets.values_mut().for_each(super::WidgetConfigType::resolve_section);
        let mut current = self.config.write().unwrap();
        let mut new_config = (**current).clone();
        new_config.widgets = widgets;
        *current = Arc::new(new_config);
    }

    /// Update just the browser start page. Mirrors `update_settings` exactly
    /// — see `backend::browser_start_page` for the load/watch wiring that
    /// calls this.
    pub fn update_browser_start_page(&self, url: Option<String>) {
        let mut current = self.config.write().unwrap();
        let mut new_config = (**current).clone();
        new_config.browser_start_page = url;
        *current = Arc::new(new_config);
    }
}

impl Default for ConfigState {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_errors_are_set_cleared_and_only_a_change_is_reported() {
        let state = ConfigState::new();
        let bad = vec![ConfigError { file: "settings.json".into(), err: "JSON parse error: line 3".into(), ..Default::default() }];
        assert!(state.set_config_errors(bad.clone()), "a new error is a change");
        assert!(!state.set_config_errors(bad.clone()), "the same error again is not");
        assert_eq!(state.get_full_config().config_errors, bad);
        // other updates keep the error until the file is right
        state.update_settings(SettingsType::default());
        assert_eq!(state.get_full_config().config_errors, bad);
        assert!(state.set_config_errors(Vec::new()));
        assert!(state.get_full_config().config_errors.is_empty());
    }

    #[test]
    fn unrecognized_keys_are_set_cleared_kept_across_a_settings_update_and_only_a_change_is_reported() {
        use super::super::unrecognized::UnrecognizedSetting;
        let state = ConfigState::new();
        let typo = vec![UnrecognizedSetting { key: "term:fontsise".into(), suggestion: Some("term:fontsize".into()), line: Some(2) }];
        assert!(state.set_unrecognized(typo.clone()));
        assert!(!state.set_unrecognized(typo.clone()), "the same list again is not a change");
        state.update_settings(SettingsType::default());
        assert_eq!(state.get_full_config().unrecognized, typo);
        assert!(state.set_unrecognized(Vec::new()));
        assert!(state.get_full_config().unrecognized.is_empty());
        // An empty list is not sent at all.
        assert!(serde_json::to_value(&*state.get_full_config()).unwrap().get("unrecognized").is_none());
    }

    /// `settings.json` → `connections.<name>` reaches `FullConfigType::connections`,
    /// which the per-connection readers use (durable default, theme, …). It used to
    /// fall into `SettingsType::extra`, so no connection setting ever took effect.
    #[test]
    fn connection_settings_in_settings_json_reach_the_full_config() {
        let settings: SettingsType = serde_json::from_value(serde_json::json!({
            "term:theme": "default-dark",
            "connections": {
                "db1": { "term:durable": false, "display:name": "prod-db", "display:color": "#e5484d" }
            }
        }))
        .unwrap();
        assert!(!settings.extra.contains_key("connections"), "typed, not a catch-all key");

        let state = ConfigState::new();
        state.update_settings(settings);
        let config = state.get_full_config();
        let db1 = config.connections.get("db1").expect("db1's settings are loaded");
        assert_eq!(db1.term_durable, Some(false));
        assert_eq!(db1.display_name, "prod-db");
        assert_eq!(db1.display_color, "#e5484d");
    }

    #[test]
    fn removing_a_connection_from_settings_removes_its_settings() {
        let state = ConfigState::new();
        state.update_settings(
            serde_json::from_value(serde_json::json!({ "connections": { "db1": { "display:pinned": true } } })).unwrap(),
        );
        state.update_settings(SettingsType::default());
        assert!(state.get_full_config().connections.is_empty());
    }

    /// One wrong-typed value in one connection's entry costs only that entry,
    /// not the whole settings file.
    #[test]
    fn a_bad_connection_entry_does_not_fail_the_settings() {
        let settings: SettingsType = serde_json::from_value(serde_json::json!({
            "term:theme": "default-dark",
            "connections": {
                "bad": { "term:durable": "yes" },
                "good": { "display:pinned": true }
            }
        }))
        .expect("the file still parses");
        assert_eq!(settings.term_theme, "default-dark");
        assert!(!settings.connections.contains_key("bad"));
        assert_eq!(settings.connections["good"].display_pinned, Some(true));

        let not_an_object: SettingsType =
            serde_json::from_value(serde_json::json!({ "term:theme": "x", "connections": "nope" })).unwrap();
        assert_eq!(not_an_object.term_theme, "x");
        assert!(not_an_object.connections.is_empty());
    }
}

#[cfg(test)]
mod extra_bool_tests {
    use super::*;

    #[test]
    fn a_boolean_extra_key_is_read_without_cloning_the_settings() {
        let state = ConfigState::new();
        assert_eq!(state.extra_bool("history:sessionfilesweep"), None);
        let mut settings = state.get_settings();
        settings.extra.insert("history:sessionfilesweep".to_string(), serde_json::json!(true));
        settings.extra.insert("agent:other".to_string(), serde_json::json!("text"));
        state.update_settings(settings);
        assert_eq!(state.extra_bool("history:sessionfilesweep"), Some(true));
        assert_eq!(state.extra_bool("agent:other"), None, "not a boolean");
        assert_eq!(state.extra_bool("agent:absent"), None);
    }
}
