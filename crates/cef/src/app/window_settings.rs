// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Window-level settings plumbing: the Linux `WindowDelegate` FFI override
// that sets the Wayland app_id / X11 WM_CLASS, the selected-ozone-platform
// publication point, and the `window:transparent` settings.json reader used
// to gate transparent-compositing command-line flags before CefInitialize.
// Split out of the single-file `app` module (now `app/mod.rs`).

/// Override the `get_linux_window_properties` function pointer on a
/// `WindowDelegate` to write the AgentMux app_id directly to the C struct,
/// bypassing the buggy `CefString` → `cef_string_utf16_t` conversion in the
/// cef 146.7.0 wrapper (`Clear` variant gets dropped during writeback).
///
/// Without this, CEF emits `xdg_toplevel.set_app_id("")` and GNOME / KWin /
/// sway can't match the window to its `.desktop` file, so the AgentMux icon
/// never appears in the taskbar/dock/launcher.
///
/// Must be called once on every `WindowDelegate` we create (top-level, popup,
/// new sub-window) before passing it to `window_create_top_level`.
#[cfg(target_os = "linux")]
pub fn install_linux_window_properties_override(delegate: &cef::WindowDelegate) {
    use cef::ImplWindowDelegate;
    // Disambiguate: WindowDelegate implements get_raw on three traits
    // (ImplViewDelegate / ImplPanelDelegate / ImplWindowDelegate). We need
    // the WindowDelegate one to get the right struct type for casting.
    let raw: *mut cef::sys::_cef_window_delegate_t =
        <cef::WindowDelegate as ImplWindowDelegate>::get_raw(delegate);
    unsafe {
        (*raw).get_linux_window_properties = Some(write_linux_window_properties);
    }
}

/// Build-time default channel — same resolution `agentmux_common::DataPaths`
/// uses for `Installed`/`Portable` modes absent an `AGENTMUX_CHANNEL`
/// override. Duplicated locally rather than imported (same pattern already
/// used by `commands/platform.rs` and `crates/common/src/data_paths.rs`)
/// so this module doesn't need a cross-crate call during window creation.
#[cfg(target_os = "linux")]
const BUILD_CHANNEL_DEFAULT: &str = match option_env!("AGENTMUX_BUILD_CHANNEL_DEFAULT") {
    Some(s) => s,
    None => "stable",
};

/// The app_id / WM_CLASS this process advertises to the Wayland/X11 window
/// manager: `agentmux-<channel>-<version>`, resolved once and cached.
///
/// Must stay in lockstep with `scripts/install-linux-desktop.sh`'s
/// StartupWMClass computation (same "AGENTMUX_CHANNEL env override, else
/// compile-time default" resolution, joined with the crate version) — that
/// script installs the `.desktop` file this app_id needs to match for icon
/// lookup to succeed at all (see the module doc comment above).
///
/// Distinct per (channel, version) so two independently-running AgentMux
/// instances — e.g. two local builds, or an old release running alongside a
/// new one — register as separate applications to the desktop environment
/// instead of merging into one dock/taskbar icon. Previously this was a
/// single hardcoded `b"agentmux"` shared by every build regardless of
/// channel or version, which is exactly why that merge happened.
#[cfg(target_os = "linux")]
fn linux_app_id() -> &'static [u8] {
    static APP_ID: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
    APP_ID.get_or_init(|| {
        let is_dev = std::env::current_exe()
            .ok()
            .and_then(|exe| exe.parent().map(agentmux_common::is_dev_build_exe))
            .unwrap_or(false);
        if let Some(id) = dev_app_id(is_dev, std::env::var("AGENTMUX_DEV_APP_ID").ok()) {
            return id.into_bytes();
        }
        let channel = std::env::var("AGENTMUX_CHANNEL")
            .ok()
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| BUILD_CHANNEL_DEFAULT.to_string());
        format!("agentmux-{channel}-{}", env!("CARGO_PKG_VERSION")).into_bytes()
    })
}

/// `task dev`'s app_id: the name of the `.desktop` file it installed, passed as
/// `AGENTMUX_DEV_APP_ID`. A dev window can't use `AGENTMUX_CHANNEL`: the
/// launcher overwrites it with its own `dev-<branch>-<clone id>` channel, which
/// no `.desktop` file is named after, so the desktop showed its generic icon.
/// Honored only by a dev build (judged by where the binary is, not by the
/// environment), so a value inherited by a pane's shell can't rename a packaged
/// build's windows; and only if it is a plausible app_id.
#[cfg(target_os = "linux")]
fn dev_app_id(is_dev_build: bool, env: Option<String>) -> Option<String> {
    let id = env.filter(|_| is_dev_build)?;
    let valid = !id.is_empty() && id.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
    valid.then_some(id)
}

/// Custom extern "C" shim invoked by libcef to populate
/// `_cef_linux_window_properties_t`. Writes the per-(channel,version)
/// app_id (see `linux_app_id()`) to wayland_app_id and the X11 wm_class
/// fields via cef-dll-sys utf8→utf16 setters, then returns 1 so libcef uses
/// the values.
#[cfg(target_os = "linux")]
extern "C" fn write_linux_window_properties(
    _self_: *mut cef::sys::_cef_window_delegate_t,
    _window: *mut cef::sys::_cef_window_t,
    properties: *mut cef::sys::_cef_linux_window_properties_t,
) -> std::os::raw::c_int {
    if properties.is_null() {
        return 0;
    }
    let app_id = linux_app_id();
    unsafe {
        let props = &mut *properties;
        // The C struct's strings start zeroed (libcef constructs a default
        // CefLinuxWindowProperties). cef_string_utf8_to_utf16 allocates a
        // new utf-16 buffer and assigns it to the dest cef_string_utf16_t;
        // ownership transfers to libcef which calls dtor when done.
        cef::sys::cef_string_utf8_to_utf16(
            app_id.as_ptr().cast(), app_id.len(), &mut props.wayland_app_id,
        );
        cef::sys::cef_string_utf8_to_utf16(
            app_id.as_ptr().cast(), app_id.len(), &mut props.wm_class_class,
        );
        cef::sys::cef_string_utf8_to_utf16(
            app_id.as_ptr().cast(), app_id.len(), &mut props.wm_class_name,
        );
    }
    1
}

/// The ozone platform this process appended to the command line (Linux).
/// Unset when nothing was appended (pure X11 session → Chromium's X11
/// default). Read by `ui_tasks::SetWindowAlphaTask` to decide whether
/// `window_handle()` is an X11 XID that `_NET_WM_WINDOW_OPACITY` can target.
#[cfg(target_os = "linux")]
pub static SELECTED_OZONE_PLATFORM: std::sync::OnceLock<String> = std::sync::OnceLock::new();

/// True when this browser process started with an alpha-capable
/// (transparent-background) window configuration. Read by the Views
/// delegates' `on_theme_changed`, which must re-assert the transparent view
/// background every time CEF re-themes a view.
pub static WINDOW_ALPHA_ENABLED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// Put a window the delegate has just created at `bounds` (DIP), and on Windows then at its place in pixels, if it
/// has one (`commands::window::placement`).
pub(super) fn place_new_window(window: &cef::Window, bounds: Option<(i32, i32, i32, i32)>, label: Option<&str>) {
    use cef::ImplView;
    if let Some((x, y, width, height)) = bounds.map(agentmux_common::test_offscreen::place_rect) {
        window.set_bounds(Some(&cef::Rect { x, y, width, height }));
    }
    #[cfg(target_os = "windows")]
    if let Some(label) = label {
        use cef::ImplWindow;
        let hwnd = window.window_handle().0 as *mut std::ffi::c_void;
        if !hwnd.is_null() {
            crate::commands::window::placement::place_created_window(label, hwnd);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = label;
}

/// CEF's `CefViewView::OnThemeChanged` clears a view's background and, unless
/// the delegate sets one, re-applies an opaque `kColorPrimaryBackground` fill
/// (`#303030` under a dark GTK theme). On the Window and BrowserView that fill
/// sits under the page and makes a translucent window opaque. Called from the
/// delegates' `on_theme_changed` so the fill never comes back.
pub(crate) fn keep_view_background_transparent(view: Option<&mut cef::View>, which: &str) {
    use cef::ImplView;
    if !WINDOW_ALPHA_ENABLED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(view) = view else { return };
    let before = view.background_color();
    view.set_background_color(0x0000_0000);
    tracing::debug!(
        view = which,
        before = format_args!("{before:#010x}"),
        after = format_args!("{:#010x}", view.background_color()),
        "[transparency] on_theme_changed: view background forced transparent"
    );
}

/// The window opacity can be carried by the page, as on native Wayland, on every platform (#48092): the window is
/// alpha-capable and nothing applies a whole-window alpha (Windows layered window, macOS `alphaValue`, X11
/// `_NET_WM_WINDOW_OPACITY`), so what the page paints opaque (a menu, a popover) stays opaque over the desktop at any
/// opacity. On unless `AGENTMUX_OPACITY_FADE=window`, which gives back the whole-window alpha of the OS (menus fade
/// with it); see `ui_tasks::post_page_fade`. Whether this process IS alpha-capable is `WINDOW_ALPHA_ENABLED`.
pub(crate) fn page_fade_requested() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| !std::env::var("AGENTMUX_OPACITY_FADE").is_ok_and(|v| v == "window"))
}

/// The page carries the opacity in this process: the page fade is wanted and the process started alpha-capable.
/// Alpha-capable is a process-wide start-up choice (it turns off sub-pixel text smoothing), so a window that starts
/// opaque is faded by the OS for that session instead.
pub(crate) fn page_carries_fade() -> bool {
    page_fade_requested() && WINDOW_ALPHA_ENABLED.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether this start is alpha-capable, which costs sub-pixel text smoothing: only when asked for, by the
/// transparency setting or because a window was below 100% opacity last time so the page can carry it (#48092).
pub(crate) fn starts_alpha_capable() -> bool {
    read_window_transparent_setting() || (page_fade_requested() && opacity_marker_present())
}

const OPACITY_MARKER: &str = "window-opacity-fade.marker";

fn opacity_marker_path() -> Option<std::path::PathBuf> {
    Some(crate::sidecar::settings_file()?.parent()?.join(OPACITY_MARKER))
}

/// True when some window's opacity was below 100% when the app last ran, so this start is alpha-capable and the page
/// can carry the opacity (menus solid). At 100% everywhere it is absent and the windows keep sub-pixel text smoothing.
pub(crate) fn opacity_marker_present() -> bool {
    opacity_marker_path().is_some_and(|p| p.exists())
}

/// Keep the marker in step with the windows: present while any window is below 100% opacity. Called after each
/// opacity change; touches the disk only when the answer changes (a slider drag calls it on every tick).
pub(crate) fn sync_opacity_marker(any_window_below_full: bool) {
    use std::sync::atomic::{AtomicU8, Ordering};
    static LAST: AtomicU8 = AtomicU8::new(2); // 2 = not written yet this run
    if LAST.swap(any_window_below_full as u8, Ordering::Relaxed) == any_window_below_full as u8 {
        return;
    }
    let Some(path) = opacity_marker_path() else { return };
    if let Err(e) = write_marker(&path, any_window_below_full) {
        tracing::warn!(error = %e, "[opacity] could not update the window-opacity marker");
    }
}

fn write_marker(path: &std::path::Path, present: bool) -> std::io::Result<()> {
    if present {
        return std::fs::write(path, b"");
    }
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod opacity_marker_tests {
    use super::write_marker;

    #[test]
    fn the_marker_is_present_while_a_window_is_below_full_and_gone_after() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("window-opacity-fade.marker");
        write_marker(&path, false).unwrap(); // nothing to remove is not an error
        assert!(!path.exists());
        write_marker(&path, true).unwrap();
        assert!(path.exists());
        write_marker(&path, true).unwrap(); // again is fine
        assert!(path.exists());
        write_marker(&path, false).unwrap();
        assert!(!path.exists());
    }
}

/// Read `window:transparent` from the user's settings.json before CefInitialize.
/// Gates the transparent-compositing command-line flags so non-transparent
/// windows don't pay the LCD-text and opacity-flash penalties. Returns false
/// if the file is absent or the key is missing (default = opaque).
pub(crate) fn read_window_transparent_setting() -> bool {
    read_window_bool_setting("window:transparent", false)
}

/// A boolean `window:` key from the live settings.json, or `default` when the
/// file or the key is absent.
pub(crate) fn read_window_bool_setting(key: &str, default: bool) -> bool {
    // One file: the settings.json srv loads and the settings UI edits
    // (`sidecar::settings_file`). No fallback to other locations: under
    // AGENTMUX_HOME_OVERRIDE a scan of `~/.agentmux/...` read the real
    // home's settings, and on an isolated channel a shared file's value
    // would defeat the isolation (#1903,
    // docs/specs/SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19.md).
    match crate::sidecar::settings_file() {
        Some(path) => bool_setting_in(&path, key, default),
        None => default,
    }
}

/// A boolean key from one settings.json, or `default` when the file, the key
/// or a boolean value is absent.
fn bool_setting_in(path: &std::path::Path, key: &str, default: bool) -> bool {
    // settings.json is JSONC (comments + trailing commas) — a strict
    // serde_json parse fails on the shipped template. Use the same
    // lenient reader the settings command path uses.
    let map = crate::commands::platform::read_settings_jsonc(path);
    match map.get(key).and_then(|v| v.as_bool()) {
        Some(v) => {
            tracing::info!("{}={} (from {})", key, v, path.display());
            v
        }
        None => default,
    }
}

#[cfg(test)]
mod bool_setting_tests {
    use super::bool_setting_in;

    #[test]
    fn reads_a_jsonc_boolean_and_defaults_otherwise() {
        let dir = tempfile::TempDir::new().unwrap();
        let path = dir.path().join("settings.json");
        assert!(bool_setting_in(&path, "window:transparent", true));
        std::fs::write(&path, "{\n  // comment\n  \"window:transparent\": true,\n}\n").unwrap();
        assert!(bool_setting_in(&path, "window:transparent", false));
        assert!(!bool_setting_in(&path, "window:autorecycle", false));
    }
}

#[cfg(all(test, target_os = "linux"))]
mod dev_app_id_tests {
    use super::dev_app_id;

    #[test]
    fn a_dev_build_uses_the_name_task_dev_installed() {
        let id = "agentmux-dev-main-0.59.20".to_string();
        assert_eq!(dev_app_id(true, Some(id.clone())), Some(id));
    }

    #[test]
    fn a_packaged_build_ignores_an_inherited_value() {
        assert_eq!(dev_app_id(false, Some("agentmux-dev-main-0.59.20".into())), None);
    }

    #[test]
    fn an_unset_empty_or_odd_value_is_ignored() {
        assert_eq!(dev_app_id(true, None), None);
        assert_eq!(dev_app_id(true, Some(String::new())), None);
        assert_eq!(dev_app_id(true, Some("agentmux dev/main".into())), None);
    }
}
