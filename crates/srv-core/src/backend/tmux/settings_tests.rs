// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The `tmux:path` setting: per connection over global, blank is unset (§3.1).

use crate::backend::wconfig::{ConnKeywords, FullConfigType};

use super::settings::{control_enabled, path_override};

fn test_config(global: &str, connection: Option<(&str, &str)>) -> FullConfigType {
    let mut config = FullConfigType::default();
    config.settings.tmux_path = global.to_string();
    if let Some((name, path)) = connection {
        config.connections.insert(
            name.to_string(),
            ConnKeywords {
                tmux_path: path.to_string(),
                ..Default::default()
            },
        );
    }
    config
}

#[test]
fn nothing_set_means_the_probe_searches() {
    assert_eq!(path_override(None, "local"), None);
    assert_eq!(path_override(Some(&test_config("", None)), "local"), None);
    assert_eq!(
        path_override(Some(&test_config("   ", None)), "local"),
        None
    );
}

#[test]
fn a_global_value_applies_to_every_connection() {
    let config = test_config("/opt/homebrew/bin/tmux", None);
    for connection in ["local", "wsl://Ubuntu", "me@host"] {
        assert_eq!(
            path_override(Some(&config), connection),
            Some("/opt/homebrew/bin/tmux".to_string()),
            "{connection}"
        );
    }
}

#[test]
fn a_connections_own_value_wins_and_blank_falls_back_to_the_global() {
    let config = test_config("tmux", Some(("me@host", "/usr/local/bin/tmux")));
    assert_eq!(
        path_override(Some(&config), "me@host"),
        Some("/usr/local/bin/tmux".to_string())
    );
    assert_eq!(
        path_override(Some(&config), "other"),
        Some("tmux".to_string())
    );

    let blank = test_config("tmux", Some(("me@host", "  ")));
    assert_eq!(
        path_override(Some(&blank), "me@host"),
        Some("tmux".to_string()),
        "a blank connection value is unset, not an override to nothing"
    );
}

#[test]
fn a_wsl_connection_matches_without_case_as_the_rest_of_the_code_does() {
    let config = test_config("", Some(("wsl://Ubuntu", "/usr/bin/tmux")));
    assert_eq!(
        path_override(Some(&config), "wsl://ubuntu"),
        Some("/usr/bin/tmux".to_string())
    );
}

#[test]
fn mirroring_is_off_unless_the_setting_says_true() {
    assert!(!control_enabled(None));
    let mut config = FullConfigType::default();
    assert!(!control_enabled(Some(&config)), "unset is off");
    config.settings.tmux_control = Some(false);
    assert!(!control_enabled(Some(&config)));
    config.settings.tmux_control = Some(true);
    assert!(control_enabled(Some(&config)));
}
