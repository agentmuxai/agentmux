// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Disable the splash" preference, resolved by the launcher *before* it spawns
//! the splash (and before the host/srv exist), per
//! `SPEC_SPLASH_USERINFO_AND_DISABLE_2026_06_21.md` §6.
//!
//! Precedence: env override wins; otherwise `settings.json` `"splash:disabled"`.
//! **Fail-safe:** any error reading/parsing settings resolves to *enabled* — a
//! broken read must never silently suppress the splash.

use std::path::Path;

/// True when the splash should be suppressed entirely (no window created).
pub fn splash_disabled() -> bool {
    // A test build (AGENTMUX_TEST_OFFSCREEN) shows nothing on a real display, the splash included.
    if agentmux_common::test_offscreen::active() {
        return true;
    }
    if let Some(forced) = env_override() {
        return forced; // env is authoritative (Some(true)=disable, Some(false)=force-on)
    }
    // A login start is quiet: no window, so no splash either
    // (SPEC_START_WITH_OS_2026_09_25.md §3.3). On macOS this also routes the
    // start through the headless AppKit pump the menu-bar item needs.
    if crate::autostart::login_start() {
        return true;
    }
    // Hyprland: on some setups the X11 splash makes its Xwayland exit (the compositor sends it a protocol error on a
    // wl_surface.attach), and Hyprland does not start Xwayland again, so X11 is gone for the rest of the session and for
    // every program in it. The Wayland splash would be tiled like a window, not centered. So no splash
    // there; AGENTMUX_SPLASH=on (above) still forces it.
    #[cfg(target_os = "linux")]
    if hyprland_session(
        std::env::var("WAYLAND_DISPLAY").ok().as_deref(),
        std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok().as_deref(),
        std::env::var("XDG_CURRENT_DESKTOP").ok().as_deref(),
    ) {
        return true;
    }
    // Best-effort settings.json read. Wrapped so a resolver panic/IO error can
    // never take down launcher startup — on any failure we keep the splash.
    std::panic::catch_unwind(|| {
        crate::data_dir::settings_file()
            .map(|f| settings_splash_disabled(&f))
            .unwrap_or(false)
    })
    .unwrap_or(false)
}

/// Whether this is a native-Wayland session of the Hyprland compositor: a Wayland display, and Hyprland's own instance
/// variable or its name in `XDG_CURRENT_DESKTOP` (a list, like `Hyprland:GNOME`; compared without case).
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
fn hyprland_session(wayland_display: Option<&str>, instance_signature: Option<&str>, current_desktop: Option<&str>) -> bool {
    let wayland = wayland_display.is_some_and(|v| !v.is_empty());
    let hyprland = instance_signature.is_some_and(|v| !v.is_empty())
        || current_desktop.is_some_and(|d| d.split(':').any(|n| n.trim().eq_ignore_ascii_case("hyprland")));
    wayland && hyprland
}

/// `Some(true)` = disable, `Some(false)` = force-enable, `None` = no opinion.
fn env_override() -> Option<bool> {
    if let Ok(v) = std::env::var("AGENTMUX_NO_SPLASH") {
        if truthy(&v) {
            return Some(true);
        }
    }
    if let Ok(v) = std::env::var("AGENTMUX_SPLASH") {
        return match v.trim().to_ascii_lowercase().as_str() {
            "0" | "false" | "off" | "no" => Some(true),
            "1" | "true" | "on" | "yes" => Some(false),
            _ => None,
        };
    }
    None
}

fn truthy(v: &str) -> bool {
    matches!(
        v.trim().to_ascii_lowercase().as_str(),
        "1" | "true" | "on" | "yes"
    )
}

/// Read `"splash:disabled"` (flat `namespace:key`) from a settings.json file.
/// Missing file / parse error / missing key → `false` (enabled).
pub fn settings_splash_disabled(settings_path: &Path) -> bool {
    let Ok(text) = std::fs::read_to_string(settings_path) else {
        return false;
    };
    let Some(json) = agentmux_common::settings_jsonc::parse_jsonc(&text) else {
        return false;
    };
    json.get("splash:disabled")
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn write_tmp(tag: &str, content: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!("agentmux-splashcfg-{tag}-{}.json", std::process::id()));
        std::fs::write(&p, content).unwrap();
        p
    }

    #[test]
    fn hyprland_wayland_session_has_no_splash() {
        assert!(hyprland_session(Some("wayland-1"), Some("abc123"), None));
        assert!(hyprland_session(Some("wayland-1"), None, Some("Hyprland")));
        assert!(hyprland_session(Some("wayland-1"), None, Some("hyprland:GNOME")));
        assert!(hyprland_session(Some("wayland-1"), Some("abc"), Some("Hyprland")));
    }

    #[test]
    fn other_sessions_keep_the_splash() {
        // GNOME, KDE, sway on Wayland, and plain X11 (a Hyprland variable left in the environment of an X11 login).
        assert!(!hyprland_session(Some("wayland-0"), None, Some("ubuntu:GNOME")));
        assert!(!hyprland_session(Some("wayland-0"), None, Some("KDE")));
        assert!(!hyprland_session(Some("wayland-1"), None, Some("sway")));
        assert!(!hyprland_session(None, Some("abc123"), Some("Hyprland")));
        assert!(!hyprland_session(Some(""), Some("abc123"), None));
        assert!(!hyprland_session(Some("wayland-0"), Some(""), Some("")));
        assert!(!hyprland_session(Some("wayland-0"), None, Some("NotHyprland")));
    }

    #[test]
    fn settings_disabled_true() {
        let p = write_tmp("on", r#"{"splash:disabled": true}"#);
        assert!(settings_splash_disabled(&p));
        let _ = std::fs::remove_file(&p);
    }

    /// The seeded settings.json has comments and trailing commas (#1903).
    #[test]
    fn settings_disabled_read_from_a_commented_file() {
        let p = write_tmp("jsonc", "{
  // Splash
  \"splash:disabled\": true,
}
");
        assert!(settings_splash_disabled(&p));
    }

    #[test]
    fn settings_disabled_false_when_key_false() {
        let p = write_tmp("off", r#"{"splash:disabled": false}"#);
        assert!(!settings_splash_disabled(&p));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn settings_default_enabled_when_key_absent() {
        let p = write_tmp("absent", r#"{"term:fontsize": 14}"#);
        assert!(!settings_splash_disabled(&p));
        let _ = std::fs::remove_file(&p);
    }

    #[test]
    fn settings_fail_safe_enabled_on_missing_or_bad() {
        // Missing file and malformed JSON both resolve to enabled (false).
        assert!(!settings_splash_disabled(Path::new("/no/such/agentmux-settings.json")));
        let p = write_tmp("bad", "this is not json {");
        assert!(!settings_splash_disabled(&p));
        let _ = std::fs::remove_file(&p);
    }
}
