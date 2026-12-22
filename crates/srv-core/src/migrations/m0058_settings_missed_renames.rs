// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Redoes the settings.json and widgets.json parts of 0037, 0044, 0053 and 0055. In an upgrade the
//! launcher runs the migrations in a process of its own (`migrate --prepare`), which looked for
//! the settings in the wrong folder: those four moved their panes, found no settings file, and were
//! recorded as done. Pins, hidden widgets, pane colours and key bindings under the old names stayed.
//!
//! Each part changes only names that no longer exist, so a file that was already moved is left as it
//! is. 0039 had a widgets.json part too, which moved an entry that opens the Vault to Warden's Vault
//! section. It is gone: the Vault is a pane again, and a `warden` entry opens the Drone pane.

use std::path::Path;

#[cfg(not(any(test, feature = "test-support")))]
use crate::backend::config_watcher_fs::resolve_settings_dir;
use crate::backend::user_widgets::USER_WIDGETS_FILE;
use crate::backend::wconfig;

use super::{
    m0037_retire_old_pane_names, m0044_warden_split, m0053_history_into_audit, m0055_warden_into_drone, Migration, MigrationContext,
    MigrationError, MigrationScope, VerifyOutcome,
};

pub struct M0058SettingsMissedRenames;

impl Migration for M0058SettingsMissedRenames {
    fn id(&self) -> &'static str {
        "0058_settings_missed_renames"
    }
    fn scope(&self) -> MigrationScope {
        MigrationScope::Channel
    }
    fn description(&self) -> &'static str {
        "Move the settings an upgrade left under old pane names"
    }

    fn up(&self, _ctx: &MigrationContext) -> Result<(), MigrationError> {
        if let Some(dir) = settings_dir() {
            redo(&dir);
        }
        Ok(())
    }

    fn verify(&self, _ctx: &MigrationContext) -> VerifyOutcome {
        VerifyOutcome::Ok("settings are best effort: a file that can't be read is left as it is".into())
    }
}

/// Where settings.json lives. Not under test: the runner tests apply every migration, and the
/// real resolver would point them at the developer's own settings.
#[cfg(not(any(test, feature = "test-support")))]
fn settings_dir() -> Option<std::path::PathBuf> {
    Some(resolve_settings_dir())
}
#[cfg(any(test, feature = "test-support"))]
fn settings_dir() -> Option<std::path::PathBuf> {
    None
}

/// The four, in the order they first ran.
fn redo(dir: &Path) {
    let settings = dir.join(wconfig::SETTINGS_FILE);
    m0037_retire_old_pane_names::migrate_settings_file(&settings);
    m0037_retire_old_pane_names::migrate_widgets_file(&dir.join(USER_WIDGETS_FILE));
    m0044_warden_split::migrate_settings_file(&settings);
    m0053_history_into_audit::migrate_settings_file(&settings);
    m0055_warden_into_drone::migrate_settings_file(&settings);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    fn after_redo(settings: Value, widgets: Value) -> (Value, Value) {
        let dir = tempfile::tempdir().unwrap();
        let (s, w) = (dir.path().join(wconfig::SETTINGS_FILE), dir.path().join(USER_WIDGETS_FILE));
        std::fs::write(&s, settings.to_string()).unwrap();
        std::fs::write(&w, widgets.to_string()).unwrap();
        redo(dir.path());
        redo(dir.path()); // a second channel on the same settings
        let settings = Value::Object(agentmux_common::settings_file::read(&s).unwrap().unwrap().values);
        (settings, serde_json::from_str(&std::fs::read_to_string(&w).unwrap()).unwrap())
    }

    #[test]
    fn settings_left_under_old_names_are_moved() {
        let (settings, widgets) = after_redo(
            json!({
                "widget:pinned": ["agent", "armory", "warden", "jobs"],
                "widget:hidden": ["defwidget@knowledge"],
                "pane:colors": { "remotes": "#112233" },
                "term:fontsize": 13,
            }),
            json!({ "defwidget@knowledge": { "label": "Notes", "blockdef": { "meta": { "view": "knowledge" } } } }),
        );
        assert_eq!(settings["widget:pinned"], json!(["agent", "connectors", "memory", "vault", "audit", "drone"]));
        assert_eq!(settings["widget:hidden"], json!(["defwidget@memory"]));
        assert_eq!(settings["pane:colors"], json!({ "connectors": "#112233" }));
        assert_eq!(settings["term:fontsize"], json!(13), "every other setting stays");
        assert_eq!(widgets, json!({ "defwidget@memory": { "label": "Notes", "blockdef": { "meta": { "view": "memory" } } } }));
    }

    #[test]
    fn settings_under_todays_names_are_left_alone() {
        let settings = json!({
            "widget:pinned": ["vault", "audit", "drone", "connectors", "memory", "browser"],
            "widget:hidden": ["defwidget@vault"],
            "pane:colors": { "vault": "#445566" },
        });
        let widgets = json!({ "mine": { "section": "cards", "blockdef": { "meta": { "view": "vault" } } } });
        assert_eq!(after_redo(settings.clone(), widgets.clone()), (settings, widgets));
    }

    /// 0039 runs before these on an upgrade from an older version.
    #[test]
    fn a_widget_that_opens_the_vault_still_does() {
        let (_, widgets) = after_redo(
            json!({}),
            json!({
                "plain": { "blockdef": { "meta": { "view": "vault" } } },
                "cards": { "section": "cards", "blockdef": { "meta": { "view": "vault" } } },
            }),
        );
        let mut loaded = crate::backend::user_widgets::parse_user_widgets(&widgets.to_string(), USER_WIDGETS_FILE).unwrap();
        let mut opens = |key: &str| {
            let w = loaded.get_mut(key).unwrap();
            w.resolve_section();
            serde_json::to_value(&w.block_def.meta).unwrap()
        };
        assert_eq!(opens("plain"), json!({ "view": "vault" }));
        assert_eq!(opens("cards"), json!({ "view": "vault", "vault:section": "cards" }));
    }

    #[test]
    fn no_settings_file_is_made_where_there_is_none() {
        let dir = tempfile::tempdir().unwrap();
        redo(dir.path());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
