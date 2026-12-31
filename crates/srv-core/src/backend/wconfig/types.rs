// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Configuration type definitions: settings, themes, widgets, connections, bookmarks.

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backend::obj::MetaMapType;

// ---- Serde helpers (used by skip_serializing_if attributes) ----

pub(crate) fn is_false(v: &bool) -> bool {
    !v
}

pub(crate) fn is_zero_f64(v: &f64) -> bool {
    *v == 0.0
}

pub(crate) fn is_zero_f32(v: &f32) -> bool {
    *v == 0.0
}

/// A list of strings such as `widget:pinned`, read leniently: a value that isn't a list
/// is ignored with a warning and non-string items are dropped. Failing it would fail the
/// whole `SettingsType`, as the note on [`deserialize_connections`] explains.
fn deserialize_string_list<'de, D>(d: D) -> Result<Option<Vec<String>>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Ok(match Value::deserialize(d)? {
        Value::Null => None,
        Value::Array(items) => Some(
            items
                .into_iter()
                .filter_map(|item| match item {
                    Value::String(s) => Some(s),
                    _ => None,
                })
                .collect(),
        ),
        _ => {
            tracing::warn!("settings.json: a widget list setting is not a list of names; ignoring it");
            None
        }
    })
}

/// `settings.json` → `connections`, entry by entry. An entry that doesn't
/// parse (say `"term:durable": "yes"`) is skipped with a warning; failing it
/// would fail the whole `SettingsType`, which resets every setting at startup
/// and drops every later edit on reload. The entry stays on disk untouched.
fn deserialize_connections<'de, D>(d: D) -> Result<HashMap<String, ConnKeywords>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let raw = Value::deserialize(d)?;
    let Value::Object(entries) = raw else {
        if !raw.is_null() {
            tracing::warn!("settings.json: `connections` is not an object; ignoring it");
        }
        return Ok(HashMap::new());
    };
    Ok(entries
        .into_iter()
        .filter_map(|(name, entry)| match serde_json::from_value::<ConnKeywords>(entry) {
            Ok(keywords) => Some((name, keywords)),
            Err(e) => {
                tracing::warn!(connection = %name, error = %e, "settings.json: ignoring this connection's settings");
                None
            }
        })
        .collect())
}

// ---- SettingsType ----

/// Application settings. Matches Go's `wconfig.SettingsType` JSON tags.
/// Fields use pointer-like `Option` for nullable booleans/numbers
/// to distinguish "not set" from "false/0".
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SettingsType {
    // -- App settings --
    #[serde(rename = "app:*", default, skip_serializing_if = "is_false")]
    pub app_clear: bool,

    #[serde(rename = "app:defaultnewblock", default, skip_serializing_if = "String::is_empty")]
    pub app_default_new_block: String,

    #[serde(rename = "app:showoverlayblocknums", default, skip_serializing_if = "Option::is_none")]
    pub app_show_overlay_block_nums: Option<bool>,

    /// Check for a newer release in the background, every few hours (absent =
    /// on). Off: AgentMux asks GitHub only when the user or an agent does
    /// (`update::auto`).
    #[serde(rename = "update:auto", default, skip_serializing_if = "Option::is_none")]
    pub update_auto: Option<bool>,

    /// Download and stage a newer release by itself once one is found (absent
    /// = on); nothing is installed without a restart (`update::auto`).
    #[serde(rename = "update:autodownload", default, skip_serializing_if = "Option::is_none")]
    pub update_auto_download: Option<bool>,

    /// Apply a staged release automatically on Headless installs (absent =
    /// on for Headless and off for desktop).
    #[serde(rename = "update:autoapply", default, skip_serializing_if = "Option::is_none")]
    pub update_auto_apply: Option<bool>,

    // -- Terminal settings --
    #[serde(rename = "term:*", default, skip_serializing_if = "is_false")]
    pub term_clear: bool,

    #[serde(rename = "term:fontsize", default, skip_serializing_if = "is_zero_f64")]
    pub term_font_size: f64,

    #[serde(rename = "term:fontfamily", default, skip_serializing_if = "String::is_empty")]
    pub term_font_family: String,

    #[serde(rename = "term:theme", default, skip_serializing_if = "String::is_empty")]
    pub term_theme: String,

    #[serde(rename = "term:disablewebgl", default, skip_serializing_if = "is_false")]
    pub term_disable_web_gl: bool,

    #[serde(rename = "term:localshellpath", default, skip_serializing_if = "String::is_empty")]
    pub term_local_shell_path: String,

    #[serde(rename = "term:localshellopts", default, skip_serializing_if = "Vec::is_empty")]
    pub term_local_shell_opts: Vec<String>,

    #[serde(rename = "term:scrollback", default, skip_serializing_if = "Option::is_none")]
    pub term_scrollback: Option<i64>,

    /// Where tmux is, when a connection's login shell does not find it (the tmux support spec,
    /// docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md §3.1). Unset: search the login shell's PATH,
    /// then the usual Homebrew and system directories. A connection's own `tmux:path` wins.
    #[serde(rename = "tmux:path", default, skip_serializing_if = "String::is_empty")]
    pub tmux_path: String,

    /// SSH terminal panes durable (their shell kept on the host by AgentMux's
    /// helper) or not, unless a pane or its connection says otherwise. Unset:
    /// durable, asking before the helper is installed on a host without it,
    /// and plain there if it isn't (`durable_mode::mode`).
    #[serde(rename = "term:durable", default, skip_serializing_if = "Option::is_none")]
    pub term_durable: Option<bool>,

    /// Use tmux as the fallback for an SSH terminal when AgentMux's helper cannot be used on the
    /// host (the tmux support spec, docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md §4.5). On unless
    /// false. A connection's own `term:tmuxfallback` wins, and Connectors > Remotes sets it per
    /// host; without tmux nothing changes.
    #[serde(rename = "term:tmuxfallback", default, skip_serializing_if = "Option::is_none")]
    pub term_tmux_fallback: Option<bool>,
    /// Mirror an attached tmux session as AgentMux tabs, one per tmux window, with a terminal for
    /// each pane (the tmux support spec, docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md §5). Off unless
    /// true while the feature is new.
    #[serde(rename = "tmux:control", default, skip_serializing_if = "Option::is_none")]
    pub tmux_control: Option<bool>,

    #[serde(rename = "term:copyonselect", default, skip_serializing_if = "Option::is_none")]
    pub term_copy_on_select: Option<bool>,

    #[serde(rename = "term:transparency", default, skip_serializing_if = "Option::is_none")]
    pub term_transparency: Option<f64>,

    #[serde(rename = "term:scrollsensitivity", default, skip_serializing_if = "Option::is_none")]
    pub term_scroll_sensitivity: Option<f64>,

    #[serde(rename = "term:allowbracketedpaste", default, skip_serializing_if = "Option::is_none")]
    pub term_allow_bracketed_paste: Option<bool>,

    #[serde(rename = "term:shiftenternewline", default, skip_serializing_if = "Option::is_none")]
    pub term_shift_enter_newline: Option<bool>,

    #[serde(rename = "term:macoptionismeta", default, skip_serializing_if = "Option::is_none")]
    pub term_mac_option_is_meta: Option<bool>,

    /// A browser pane's address bar also asks the default search engine for
    /// suggestions while you type (each edit is sent to it before you submit),
    /// as Chrome does. Unset: on. Off: suggestions come only from this
    /// computer (history, typed URLs). Incognito tabs never ask, as in Chrome.
    #[serde(rename = "browser:searchsuggestions", default, skip_serializing_if = "Option::is_none")]
    pub browser_search_suggestions: Option<bool>,
    /// A download in a browser pane opens the system Save As dialog so you choose where it goes
    /// (docs/specs/SPEC_BROWSER_PANE_DOWNLOADS_2026_10_14.md §10 Q1). On unless false. Off: a download
    /// saves into your Downloads folder, under a name that doesn't replace a file.
    #[serde(rename = "browser:askdownloadlocation", default, skip_serializing_if = "Option::is_none")]
    pub browser_ask_download_location: Option<bool>,
    /// A browser pane out of sight for a while hibernates: its page closes to
    /// free its memory and loads again when the pane is about to be seen
    /// (docs/specs/SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md). On unless false.
    #[serde(rename = "browser:hibernate", default, skip_serializing_if = "Option::is_none")]
    pub browser_hibernate: Option<bool>,
    /// Minutes a browser pane is hidden before it hibernates (default 30).
    #[serde(rename = "browser:hibernateafter", default, skip_serializing_if = "Option::is_none")]
    pub browser_hibernate_after: Option<f64>,
    /// Sites whose browser panes never hibernate, by origin or host.
    #[serde(rename = "browser:keepawakesites", default, skip_serializing_if = "Option::is_none")]
    pub browser_keep_awake_sites: Option<Vec<String>>,
    /// The most one job run may spend, in US dollars (default 5;
    /// docs/specs/SPEC_JOBS_AND_TEMPLATES_2026_10_24.md §5.3).
    #[serde(rename = "jobs:cap:runusd", default, skip_serializing_if = "Option::is_none")]
    pub jobs_cap_run_usd: Option<f64>,
    /// The most one job may spend in a local calendar day (default 20).
    #[serde(rename = "jobs:cap:jobdayusd", default, skip_serializing_if = "Option::is_none")]
    pub jobs_cap_job_day_usd: Option<f64>,
    /// The most all job runs on one account may spend in a local day (default 50).
    #[serde(rename = "jobs:cap:accountdayusd", default, skip_serializing_if = "Option::is_none")]
    pub jobs_cap_account_day_usd: Option<f64>,
    /// The most messages one job may send a day to an agent other than its
    /// owner (default 24).
    #[serde(rename = "jobs:cap:messagesday", default, skip_serializing_if = "Option::is_none")]
    pub jobs_cap_messages_day: Option<u32>,

    /// Maximum runtime in hours before the watchdog kills an agent pane.
    /// 0 (default) disables the limit.
    #[serde(rename = "term:agentmaxruntimehours", default, skip_serializing_if = "is_zero_f64")]
    pub term_agent_max_runtime_hours: f64,

    /// Minutes of PTY silence before the watchdog kills an idle agent pane.
    /// 0 (default) disables the limit.
    #[serde(rename = "term:agentidletimeoutmins", default, skip_serializing_if = "is_zero_f64")]
    pub term_agent_idle_timeout_mins: f64,

    // -- Command settings --
    #[serde(rename = "cmd:env", default, skip_serializing_if = "HashMap::is_empty")]
    pub cmd_env: HashMap<String, String>,

    // -- Block header settings --
    #[serde(rename = "blockheader:*", default, skip_serializing_if = "is_false")]
    pub block_header_clear: bool,

    #[serde(rename = "blockheader:showblockids", default, skip_serializing_if = "is_false")]
    pub block_header_show_block_ids: bool,

    // -- Widget settings --
    #[serde(rename = "widget:*", default, skip_serializing_if = "is_false")]
    pub widget_clear: bool,

    #[serde(rename = "widget:icononly", default, skip_serializing_if = "Option::is_none")]
    pub widget_icon_only: Option<bool>,

    /// The widget bar's pinned icons, in order: a built-in's short name (`agent` for
    /// `defwidget@agent`), or an installed package widget's full key (`ext@<id>/<pane>`). Absent means the fresh-install default: the entries with
    /// `display:pinned`. Written whole by the bar, its drag reorder and Settings → Widgets.
    #[serde(
        rename = "widget:pinned",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_string_list"
    )]
    pub widget_pinned: Option<Vec<String>>,

    /// Widget-bar entries the user hid, as full keys (`defwidget@drone`,
    /// `ext@acme.board/main`): on neither the bar nor More, nor in the pane "+" picker.
    /// Absent means nothing is hidden. SPEC_WIDGET_BAR_VISIBILITY_SETTINGS_2026_10_12.md.
    #[serde(
        rename = "widget:hidden",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_string_list"
    )]
    pub widget_hidden: Option<Vec<String>>,

    /// The widget keys (`defwidget@terminal`, `ext@acme.board/main`) the person opened last, newest
    /// first, at most 12: the Shortcuts pane lists these tiles first. Written by the window
    /// when the person opens a pane. SPEC_SHORTCUTS_PANE_FOR_SPLITS_2026_10_28.md.
    #[serde(
        rename = "launcher:recent",
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_string_list"
    )]
    pub launcher_recent: Option<Vec<String>>,

    // -- Status bar settings --
    /// Whether the status bar shows MuxBus Cloud: the dot after the host name and
    /// the sign-in block in the host popover. Absent means shown; only an explicit
    /// `false` hides it. LAN is unaffected. SPEC_STATUSBAR_HIDE_MUXBUS_SETTING_2026_10_08.md.
    #[serde(rename = "statusbar:showmuxbuscloud", default, skip_serializing_if = "Option::is_none")]
    pub statusbar_show_muxbus_cloud: Option<bool>,

    // -- Window settings --
    #[serde(rename = "window:*", default, skip_serializing_if = "is_false")]
    pub window_clear: bool,

    #[serde(rename = "window:transparent", default, skip_serializing_if = "is_false")]
    pub window_transparent: bool,

    #[serde(rename = "window:blur", default, skip_serializing_if = "is_false")]
    pub window_blur: bool,

    #[serde(rename = "window:opacity", default, skip_serializing_if = "Option::is_none")]
    pub window_opacity: Option<f64>,

    #[serde(rename = "window:bgcolor", default, skip_serializing_if = "String::is_empty")]
    pub window_bg_color: String,

    /// Reload an idle window's page when its renderer is over budget, to give
    /// back the memory a long session builds up (absent = on). The CEF host
    /// reads it from settings.json itself (`commands/recycle_governor.rs`).
    #[serde(rename = "window:autorecycle", default, skip_serializing_if = "Option::is_none")]
    pub window_autorecycle: Option<bool>,

    /// Live reflow while a pane is dragged: the other panes glide to where the drop leaves them, instead of a
    /// landing rectangle (SPEC_LIVE_REFLOW_PANE_DRAG_2026_11_06). The frontend reads it. Absent is on.
    #[serde(rename = "layout:livereflow", default, skip_serializing_if = "Option::is_none")]
    pub layout_live_reflow: Option<bool>,

    /// Animations: which choice the Settings page shows (system, off, quick, smooth, slow or custom).
    /// Absent is smooth. The frontend reads it (SPEC_ANIMATIONS_SETTINGS_PAGE_2026_11_01).
    #[serde(rename = "animation:preset", default, skip_serializing_if = "Option::is_none")]
    pub animation_preset: Option<String>,

    /// Animations: duration as a percent of the designed timing, with the custom choice (0, or 25 to 300).
    #[serde(rename = "animation:speed", default, skip_serializing_if = "Option::is_none")]
    pub animation_speed: Option<i64>,

    /// Animations: hover and fade polish as a percent, with the custom choice (0, or 25 to 300).
    #[serde(rename = "animation:polish", default, skip_serializing_if = "Option::is_none")]
    pub animation_polish: Option<i64>,

    /// Animations: replace slides, zooms and bounces with fades, with the custom choice.
    #[serde(rename = "animation:reducemovement", default, skip_serializing_if = "Option::is_none")]
    pub animation_reduce_movement: Option<bool>,

    #[serde(rename = "window:tilegapsize", default, skip_serializing_if = "Option::is_none")]
    pub window_tile_gap_size: Option<i64>,

    /// Draw the status bar (absent = on). The frontend reads it.
    #[serde(rename = "window:showstatusbar", default, skip_serializing_if = "Option::is_none")]
    pub window_show_status_bar: Option<bool>,

    /// The start screen on empty tabs (absent = on). The frontend reads it.
    #[serde(rename = "window:emptytabstart", default, skip_serializing_if = "Option::is_none")]
    pub window_empty_tab_start: Option<bool>,

    #[serde(rename = "window:magnifiedblockopacity", default, skip_serializing_if = "Option::is_none")]
    pub window_magnified_block_opacity: Option<f64>,

    #[serde(rename = "window:magnifiedblocksize", default, skip_serializing_if = "Option::is_none")]
    pub window_magnified_block_size: Option<f64>,

    #[serde(rename = "window:magnifiedblockblurprimarypx", default, skip_serializing_if = "Option::is_none")]
    pub window_magnified_block_blur_primary_px: Option<i64>,

    #[serde(rename = "window:magnifiedblockblursecondarypx", default, skip_serializing_if = "Option::is_none")]
    pub window_magnified_block_blur_secondary_px: Option<i64>,

    /// Keep inactive window tabs laid out (`visibility: hidden`) instead of
    /// skipping their layout (`content-visibility: hidden`), so switching
    /// back has nothing to catch up on. On unless `false` (the frontend
    /// treats unset as on); see
    /// ANALYSIS_WINDOW_TAB_SWITCH_SMOOTHNESS_2026_09_24 §7.
    #[serde(rename = "window:keepinactivetabslaidout", default, skip_serializing_if = "Option::is_none")]
    pub window_keep_inactive_tabs_laid_out: Option<bool>,

    /// Draw the agent transcripts of window tabs that were never shown while
    /// the window is idle, one pane at a time, so the first visit shows the
    /// whole tab at once. Off unless `true`; see
    /// ANALYSIS_WINDOW_TAB_PREWARM_2026_10_25.
    #[serde(rename = "window:prewarmagenttabs", default, skip_serializing_if = "Option::is_none")]
    pub window_prewarm_agent_tabs: Option<bool>,

    /// Show a window tab with less work in the click's own task: an agent pane's layout reads wait until
    /// the shown frame is drawn, and the rows of its live tail skip drawing while off screen. On unless `false`.
    #[serde(rename = "window:lighttabshow", default, skip_serializing_if = "Option::is_none")]
    pub window_light_tab_show: Option<bool>,

    /// While the pointer rests on a window tab, draw the agent transcripts in it
    /// that changed since the person last saw it, one pane at a time, so the tab
    /// shows every pane at once at the click. On unless `false`; see
    /// docs/specs/SPEC_WINDOW_TAB_SWITCH_DRAW_ON_INTENT_2026_11_12.md.
    #[serde(rename = "window:drawtabonhover", default, skip_serializing_if = "Option::is_none")]
    pub window_draw_tab_on_hover: Option<bool>,

    #[serde(rename = "window:zoom", default, skip_serializing_if = "Option::is_none")]
    pub window_zoom: Option<f64>,

    // -- Telemetry settings --
    #[serde(rename = "telemetry:*", default, skip_serializing_if = "is_false")]
    pub telemetry_clear: bool,

    #[serde(rename = "telemetry:interval", default, skip_serializing_if = "is_zero_f64")]
    pub telemetry_interval: f64,

    #[serde(rename = "telemetry:numpoints", default, skip_serializing_if = "Option::is_none")]
    pub telemetry_numpoints: Option<i64>,

    // -- Connection settings --
    #[serde(rename = "conn:*", default, skip_serializing_if = "is_false")]
    pub conn_clear: bool,

    /// Installing AgentMux's helper on a host whose own `conn:helper` is
    /// unset: `ask` (unset), `always` or `never` (SPEC_REMOTES_PANE_2026_10_05.md §4.9).
    #[serde(rename = "conn:helper", default, skip_serializing_if = "String::is_empty")]
    pub conn_helper: String,

    // -- Network settings --
    #[serde(rename = "network:lan_discovery", default, skip_serializing_if = "is_false")]
    pub network_lan_discovery: bool,

    /// Whether this machine carries out typed requests from agents on other proven machines.
    /// Absent means on; only an explicit `false` refuses every one
    /// (SPEC_AGENTS_OPERATE_OTHER_MACHINES_2026_10_30.md §4.2).
    #[serde(rename = "network:remote_ops", default, skip_serializing_if = "Option::is_none")]
    pub network_remote_ops: Option<bool>,

    /// Whether this machine shares Vaults with the person's other machines on the LAN
    /// (SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md). Absent or `false` means off: no Vault gets a collection or a key,
    /// none is offered or taken, and the Vault pane has no sharing switch.
    #[serde(rename = "network:vault_sync", default, skip_serializing_if = "is_false")]
    pub network_vault_sync: bool,

    // -- Jekt settings --
    /// Whether a program on this computer may send a message to an agent here without a token (`agentmux jekt send`
    /// with no `--token-file` or `--token-fd`): on by default (SPEC_TMUX_SUPPORT_2026_12_05.md §7.2), because that
    /// program's tool is why the endpoint exists. Such a message is labelled unproven and never sensitive; off refuses
    /// those sends and leaves a send carrying an agent's own token alone. Absent means on.
    #[serde(rename = "jekt:tokenless_sends", default, skip_serializing_if = "Option::is_none")]
    pub jekt_tokenless_sends: Option<bool>,
    /// Whether a Jekt v2 message that would cross the cloud relay with no key to seal it to is refused at the sender instead of
    /// sent unsealed (Jekt v2 part 5, section 3): on by default. The sending agent is told in a sentence and nothing is sent; off
    /// sends it as an envelope with its words in it. Absent means on.
    #[serde(rename = "jekt:require_sealed", default, skip_serializing_if = "Option::is_none")]
    pub jekt_require_sealed: Option<bool>,

    // -- Voice settings --
    //
    // `voice:enabled` globally controls whether the per-pane microphone
    // button is rendered. The default at the UX layer is "enabled" — the
    // frontend treats `undefined`/absent as enabled, so we only need to
    // model the explicit-disable case here. Users set this to `false` in
    // `settings.json` to fully hide the buttons across all panes.
    //
    // Spec: docs/specs/SPEC_VOICE_INPUT_PER_PANE_2026_05_19.md §7 Phase 3.
    #[serde(rename = "voice:enabled", default, skip_serializing_if = "Option::is_none")]
    pub voice_enabled: Option<bool>,

    // Speech-to-text engine: "whisper" (capture audio → server STT, the default
    // and only engine that works in CEF) or "webspeech" (browser API — dev /
    // real-Chromium only). Absent ⇒ whisper.
    // Spec: docs/specs/SPEC_VOICE_STT_ENGINE_2026_06_20.md.
    #[serde(rename = "voice:engine", default, skip_serializing_if = "Option::is_none")]
    pub voice_engine: Option<String>,

    // Groq API key for the hosted Whisper backend. Read server-side only; never
    // sent to the renderer. The AGENTMUX_GROQ_API_KEY env var takes precedence.
    #[serde(rename = "voice:groqApiKey", default, skip_serializing_if = "Option::is_none")]
    pub voice_groq_api_key: Option<String>,
    // Set once when a plain Groq key was moved into the Vault, so Settings can tell the person.
    #[serde(rename = "voice:groqApiKeyMoved", default, skip_serializing_if = "Option::is_none")]
    pub voice_groq_api_key_moved: Option<bool>,

    // Local whisper.cpp backend (voice:engine = "whisper-local"). Both are
    // user-provided paths in v1 (auto-download is a follow-up). Env overrides:
    // AGENTMUX_WHISPER_CLI / AGENTMUX_WHISPER_MODEL.
    #[serde(rename = "voice:whisperCliPath", default, skip_serializing_if = "Option::is_none")]
    pub voice_whisper_cli_path: Option<String>,
    // GGML model name to auto-download on first use (default "base.en"). The
    // explicit-path override below skips the download.
    #[serde(rename = "voice:whisperModel", default, skip_serializing_if = "Option::is_none")]
    pub voice_whisper_model: Option<String>,
    #[serde(rename = "voice:whisperModelPath", default, skip_serializing_if = "Option::is_none")]
    pub voice_whisper_model_path: Option<String>,

    // -- Notification sounds --
    //
    // Spec: docs/specs/SPEC_SOUND_NOTIFICATIONS_2026_06_05.md §5.1.
    //
    // Master enable. Default at the UX layer is "on" — the frontend treats
    // `undefined`/absent as enabled, so absence means sounds play. Users
    // set this to `false` to fully silence the app.
    #[serde(rename = "notify:sounds:enabled", default, skip_serializing_if = "Option::is_none")]
    pub notify_sounds_enabled: Option<bool>,

    // 0.0 to 1.0; default 0.6 if unset.
    #[serde(rename = "notify:sounds:volume", default, skip_serializing_if = "Option::is_none")]
    pub notify_sounds_volume: Option<f32>,

    // Suppress a pane's sound when that pane is focused AND the window
    // is in foreground. Default: true.
    #[serde(rename = "notify:sounds:suppresswhenfocused", default, skip_serializing_if = "Option::is_none")]
    pub notify_sounds_suppress_when_focused: Option<bool>,

    // Per-event opt-out. Absence = on (default behavior).
    #[serde(rename = "notify:sound:agent.turn.complete", default, skip_serializing_if = "Option::is_none")]
    pub notify_sound_agent_turn_complete: Option<bool>,

    #[serde(rename = "notify:sound:agent.turn.error", default, skip_serializing_if = "Option::is_none")]
    pub notify_sound_agent_turn_error: Option<bool>,

    #[serde(rename = "notify:sound:agent.turn.interrupted", default, skip_serializing_if = "Option::is_none")]
    pub notify_sound_agent_turn_interrupted: Option<bool>,

    #[serde(rename = "notify:sound:agent.message.accepted", default, skip_serializing_if = "Option::is_none")]
    pub notify_sound_agent_message_accepted: Option<bool>,

    #[serde(rename = "notify:sound:agent.message.rejected", default, skip_serializing_if = "Option::is_none")]
    pub notify_sound_agent_message_rejected: Option<bool>,

    // -- Tool-call tones (subliminal per-tool "voice") --
    //
    // Spec: docs/specs/SPEC_AGENT_TOOL_CALL_TONES_2026_06_05.md.
    //
    // Master enable. Default at the UX layer is "on" — absence is on
    // by design (see spec §7).
    #[serde(rename = "notify:tooltones:enabled", default, skip_serializing_if = "Option::is_none")]
    pub notify_tooltones_enabled: Option<bool>,

    // Independent gain (0.0–1.0; default 0.25). Layered below the
    // shared master gain so master kill-switches both subsystems.
    #[serde(rename = "notify:tooltones:volume", default, skip_serializing_if = "Option::is_none")]
    pub notify_tooltones_volume: Option<f32>,

    // Scope: "all" (default) plays for every pane in every window;
    // "focused" plays only for the focused pane in the focused window.
    // The intermediate "window" mode is reserved for v1.5.
    #[serde(rename = "notify:tooltones:scope", default, skip_serializing_if = "Option::is_none")]
    pub notify_tooltones_scope: Option<String>,

    // Visual twin of each sound from a pane — tool-call tones and the
    // turn/message event sounds alike, despite the key's name: a flash on
    // the source's pane-header pill (a brightened version of the pane's
    // color) and a subtler one on its window tab, one pulse per strike.
    // Fires exactly when a sound passes its own gates. Absence = on.
    // SPEC_AGENT_ACTIVITY_TAB_FLASH_2026_09_23.md,
    // SPEC_AGENT_ACTIVITY_FLASH_SOUND_SYNC_2026_09_24.md.
    #[serde(rename = "notify:tooltones:flash", default, skip_serializing_if = "Option::is_none")]
    pub notify_tooltones_flash: Option<bool>,
    // Whether browser hand-offs and approvals join the waiting tone, the tab
    // flash and the notification. Absence = on.
    // REPORT_AGENT_ATTENTION_CTA_CONTRAST_AND_TONE_2026_10_10.md §2.
    #[serde(rename = "notify:waiting:browser", default, skip_serializing_if = "Option::is_none")]
    pub notify_waiting_browser: Option<bool>,
    // Whether a toast names the agent that waits on you and links to it.
    // Absence = on. Independent of the waiting tone.
    // SPEC_ATTENTION_TOAST_WITH_LINK_TO_AGENT_2026_11_02.md §3.9.
    #[serde(rename = "notify:waiting:toast", default, skip_serializing_if = "Option::is_none")]
    pub notify_waiting_toast: Option<bool>,
    // Whether each toast is kept in the notifications history, and whether the checks that raise notices run and whether
    // they say so with one toast at start. Absence = on. The window reads all three.
    // SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §8.
    #[serde(rename = "notify:history", default, skip_serializing_if = "Option::is_none")]
    pub notify_history: Option<bool>,
    #[serde(rename = "notify:notices", default, skip_serializing_if = "Option::is_none")]
    pub notify_notices: Option<bool>,
    #[serde(rename = "notify:notices:toast", default, skip_serializing_if = "Option::is_none")]
    pub notify_notices_toast: Option<bool>,

    // -- Messaging bridge settings --

    /// Master enable for the Discord messaging bridge.
    /// When true, the bridge connects to the Discord Gateway at startup.
    #[serde(rename = "messaging:discord:enabled", default, skip_serializing_if = "is_false")]
    pub messaging_discord_enabled: bool,

    /// Discord bot token. Treat as a secret — do not log. Obtain from
    /// discord.com/developers/applications → Bot → Token.
    #[serde(rename = "messaging:discord:token", default, skip_serializing_if = "Option::is_none")]
    pub messaging_discord_token: Option<String>,

    /// Channel ID to filter inbound messages and use as the default send target.
    #[serde(rename = "messaging:discord:channel", default, skip_serializing_if = "String::is_empty")]
    pub messaging_discord_channel: String,

    /// Agent ID that receives inbound Discord messages via the reactive bus.
    /// Absent → messages are logged but not forwarded to any agent.
    #[serde(rename = "messaging:discord:target", default, skip_serializing_if = "Option::is_none")]
    pub messaging_discord_target: Option<String>,

    /// Guild ID for guild-scoped slash command registration (Phase 2).
    #[serde(rename = "messaging:discord:guild", default, skip_serializing_if = "Option::is_none")]
    pub messaging_discord_guild: Option<String>,

    // -- Messaging bridge settings (Telegram) --

    /// Master enable for the Telegram messaging bridge.
    /// When true, the bridge starts long-polling getUpdates at startup.
    #[serde(rename = "messaging:telegram:enabled", default, skip_serializing_if = "is_false")]
    pub messaging_telegram_enabled: bool,

    /// Telegram bot token from @BotFather. Treat as a secret — do not log.
    #[serde(rename = "messaging:telegram:token", default, skip_serializing_if = "Option::is_none")]
    pub messaging_telegram_token: Option<String>,

    /// Comma-separated allowlist of chat IDs permitted to reach the bridge.
    /// Inbound updates from any other chat are silently dropped.
    /// Stored as a string (not Vec<i64>) to keep the flat-key/settings.json
    /// convention simple — parsed to Vec<i64> at startup wiring time.
    #[serde(rename = "messaging:telegram:allowed_chats", default, skip_serializing_if = "String::is_empty")]
    pub messaging_telegram_allowed_chats: String,

    /// Default chat ID for outbound sends when a request doesn't override one.
    #[serde(rename = "messaging:telegram:default_chat", default, skip_serializing_if = "Option::is_none")]
    pub messaging_telegram_default_chat: Option<String>,

    /// Agent ID that receives inbound Telegram messages via the reactive bus.
    /// Absent → messages are logged but not forwarded to any agent.
    #[serde(rename = "messaging:telegram:target", default, skip_serializing_if = "Option::is_none")]
    pub messaging_telegram_target: Option<String>,

    // -- Slack messaging bridge --

    /// Master enable for the Slack messaging bridge.
    /// When true, the bridge opens a Socket Mode connection at startup.
    #[serde(rename = "messaging:slack:enabled", default, skip_serializing_if = "is_false")]
    pub messaging_slack_enabled: bool,

    /// Slack bot token (`xoxb-...`). Used for Web API calls (chat.postMessage).
    /// Treat as a secret — do not log. Obtain from api.slack.com/apps → OAuth & Permissions
    /// → Bot User OAuth Token, after installing the app to the workspace.
    #[serde(rename = "messaging:slack:bot_token", default, skip_serializing_if = "Option::is_none")]
    pub messaging_slack_bot_token: Option<String>,

    /// Slack app-level token (`xapp-...`). Used only for apps.connections.open (Socket Mode).
    /// Treat as a secret — do not log. Obtain from api.slack.com/apps → Basic Information
    /// → App-Level Tokens, scope `connections:write`.
    #[serde(rename = "messaging:slack:app_token", default, skip_serializing_if = "Option::is_none")]
    pub messaging_slack_app_token: Option<String>,

    /// Channel ID to filter inbound messages and use as the default send target.
    #[serde(rename = "messaging:slack:channel", default, skip_serializing_if = "String::is_empty")]
    pub messaging_slack_channel: String,

    /// Agent ID that receives inbound Slack messages via the reactive bus.
    /// Absent → messages are logged but not forwarded to any agent.
    #[serde(rename = "messaging:slack:target", default, skip_serializing_if = "Option::is_none")]
    pub messaging_slack_target: Option<String>,

    // -- WhatsApp Cloud API messaging bridge --
    //
    // See docs/specs/SPEC_MESSAGING_INTEGRATION_WHATSAPP_2026_07_07.md.
    // No `messaging:whatsapp:mode` key — the spec's decision (§2.1) is
    // Cloud API only for v1, explicitly dropping the unofficial Baileys
    // path, so there is exactly one mode.

    /// Master enable for the WhatsApp Cloud API bridge.
    /// When true, the outbound sender starts and the `/webhook/whatsapp`
    /// routes become live (they're always registered on the router; this
    /// flag controls whether `WhatsAppBridge::get()` resolves).
    #[serde(rename = "messaging:whatsapp:enabled", default, skip_serializing_if = "is_false")]
    pub messaging_whatsapp_enabled: bool,

    /// WhatsApp Business phone number ID (Meta App Dashboard > WhatsApp > API Setup).
    #[serde(rename = "messaging:whatsapp:phone_number_id", default, skip_serializing_if = "String::is_empty")]
    pub messaging_whatsapp_phone_number_id: String,

    /// System User access token (permanent). Treat as a secret — do not log.
    #[serde(rename = "messaging:whatsapp:access_token", default, skip_serializing_if = "Option::is_none")]
    pub messaging_whatsapp_access_token: Option<String>,

    /// Meta App Secret, used to validate X-Hub-Signature-256 on inbound
    /// webhooks. Treat as a secret — do not log.
    #[serde(rename = "messaging:whatsapp:app_secret", default, skip_serializing_if = "Option::is_none")]
    pub messaging_whatsapp_app_secret: Option<String>,

    /// Verify token used in the GET /webhook/whatsapp handshake. User-chosen,
    /// must match what's entered in Meta App Dashboard > WhatsApp > Configuration.
    /// Treat as a secret — do not log.
    #[serde(rename = "messaging:whatsapp:webhook_verify_token", default, skip_serializing_if = "Option::is_none")]
    pub messaging_whatsapp_webhook_verify_token: Option<String>,

    /// Agent ID that receives inbound WhatsApp messages via the reactive bus.
    /// Absent → messages are logged but not forwarded to any agent.
    #[serde(rename = "messaging:whatsapp:target", default, skip_serializing_if = "Option::is_none")]
    pub messaging_whatsapp_target: Option<String>,

    /// Template name used for outbound sends outside the 24h customer
    /// service window. If unset and the window has expired, send() fails
    /// fast rather than round-tripping to the Graph API (spec §3.4).
    #[serde(rename = "messaging:whatsapp:fallback_template", default, skip_serializing_if = "Option::is_none")]
    pub messaging_whatsapp_fallback_template: Option<String>,

    /// Template language code (BCP-47). Default "en_US" if unset.
    #[serde(rename = "messaging:whatsapp:fallback_template_lang", default, skip_serializing_if = "Option::is_none")]
    pub messaging_whatsapp_fallback_template_lang: Option<String>,

    /// Public webhook origin (e.g. "wa.yourdomain.com") that a
    /// user-managed tunnel (Cloudflare Tunnel, ngrok, or otherwise) points
    /// at this instance's webhook port. **v1 does not spawn or supervise a
    /// tunnel subprocess** — this field is used only to print the full
    /// callback URL in the startup log as a setup reminder; the user is
    /// responsible for standing up the tunnel and registering
    /// `https://<this>/webhook/whatsapp` in Meta's App Dashboard themselves.
    /// See messaging/whatsapp/mod.rs for the full scoping rationale.
    #[serde(rename = "messaging:whatsapp:tunnel_domain", default, skip_serializing_if = "String::is_empty")]
    pub messaging_whatsapp_tunnel_domain: String,

    /// Per-connection settings: `settings.json` → `connections.<name>`
    /// (SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md §4, decision 5;
    /// SPEC_REMOTES_PANE_2026_10_05.md §4.3). Typed here so it reaches
    /// `FullConfigType::connections`, which every per-connection reader uses
    /// (`ConfigState::update_settings` copies it). Before this field the object
    /// fell into `extra` and no connection setting ever took effect.
    /// Read entry by entry ([`deserialize_connections`]), so one bad entry
    /// can't fail the whole file.
    #[serde(default, skip_serializing_if = "HashMap::is_empty", deserialize_with = "deserialize_connections")]
    pub connections: HashMap<String, ConnKeywords>,

    /// Catch-all for unknown/dynamic keys (a key this struct has no field for yet).
    /// These pass through serde unchanged so the frontend can access them as flat settings keys.
    #[serde(flatten, default, skip_serializing_if = "HashMap::is_empty")]
    pub extra: HashMap<String, serde_json::Value>,
}

// ---- Supporting config types ----

/// MIME type display configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MimeTypeConfigType {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,
}

/// File definition for block widgets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FileDef {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub content: String,

    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub meta: HashMap<String, Value>,
}

/// Block definition for widgets.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BlockDef {
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub files: HashMap<String, FileDef>,

    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub meta: MetaMapType,
}

/// Widget configuration.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WidgetConfigType {
    #[serde(rename = "display:order", default, skip_serializing_if = "is_zero_f64")]
    pub display_order: f64,

    /// Shown only inside its parent group's flyout, not on the bar, in More or in the pane
    /// pickers. Not the user's Hidden (`widget:hidden`). Older files call this `display:hidden`.
    #[serde(rename = "display:grouponly", alias = "display:hidden", default, skip_serializing_if = "is_false")]
    pub display_grouponly: bool,

    /// Whether this widget is pinned to the action bar by default on new installs.
    /// Once the user has a `widget:pinned` setting this field is ignored.
    #[serde(rename = "display:pinned", default, skip_serializing_if = "is_false")]
    pub display_pinned: bool,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub color: String,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,

    #[serde(default, skip_serializing_if = "is_false")]
    pub magnified: bool,

    /// A pane a person manages, of which one is the point (Memory, Connectors, Settings...): a click
    /// on this entry brings back the one already open (restores it, switches to its tab, focuses it)
    /// instead of opening another. Off, an entry opens a new pane each time. Absent, it follows the
    /// view it opens; a user's `false` is kept, so it can switch a built-in entry off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub singleton: Option<bool>,
    /// Where a click looks for the pane it would bring back, or opens it: `window` (the default) is
    /// this window only, `app` is every window of the app (a pane that holds something exclusive: an
    /// agent session, an Editor document, a browser tab on a named profile). Absent, it follows the
    /// view it opens (`widget-singleton.ts` `paneScope`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,

    /// Ordered short-names (no "defwidget@" prefix, same convention as
    /// `widget:pinned`) of this widget's children. A non-empty `children`
    /// list is what makes a widget entry a "parent" — it expands a submenu
    /// on the widget bar / More dropdown instead of opening a pane, so its
    /// own `blockdef` is unused.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub children: Vec<String>,

    /// A third-party pane tab (Pane Tab contract v1, Phase 6): path to the
    /// widget's ES module, relative to `~/.agentmux/widgets/` or absolute. The
    /// frontend loads it (`widget-loader.ts`); `blockdef.meta.view` names its
    /// `ext:` view. Empty for every built-in widget.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub module: String,

    /// The section of a sectioned pane this entry opens on (Warden's `kanban`),
    /// or `<section>/<its section>` for a section with sections of its own
    /// (`vault/cards`). `resolve_section` writes it into `blockdef.meta` as
    /// `<view>:section` (and `<section>:section`), the keys sectioned panes
    /// read, so whatever opens the blockdef opens that section. The frontend checks the id
    /// against the sections the pane declares (`pane-sections.ts`) and lists
    /// an unknown one in Settings ▸ Widgets.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub section: String,

    #[serde(rename = "blockdef", default)]
    pub block_def: BlockDef,
}

/// Sections that moved out of a pane, as `(old view, section, new view)`. An entry that still names
/// the old pair opens the pane that holds it now: the Drone pane (Warden's Jobs), a pane of its own
/// as the Kanban, Vault, History and Audit are, or the Swarm (Warden's old Host section). A
/// `vault/<sub>` section keeps its `<sub>` as the Vault pane's own section (`vault:section`). The
/// frontend has the same table (`MOVED_SECTIONS` in `frontend/app/store/pane-sections.ts`).
const MOVED_SECTIONS: &[(&str, &str, &str)] = &[
    ("warden", "jobs", "drone"),
    ("drone", "jobs", "drone"),
    ("warden", "kanban", "kanban"),
    ("swarm", "kanban", "kanban"),
    ("warden", "vault", "vault"),
    ("warden", "history", "history"),
    ("warden", "audit", "audit"),
    ("warden", "host", "swarm"),
];

/// The Swarm pane is being renamed Fleet (docs/specs/SPEC_SWARM_PANE_RENAMED_FLEET_2026_12_21.md).
/// Until the stored names change, a saved pane, widget entry or layout file that already uses the new
/// name is read as today's. The frontend does the same (`currentViewNames` in
/// `frontend/app/store/pane-sections.ts`).
pub fn current_view_name(view: &str) -> &str {
    if view == "fleet" {
        "swarm"
    } else {
        view
    }
}

/// A setting's name as this build writes it, for one written under its Fleet name.
pub fn current_setting_name(key: &str) -> &str {
    match key {
        "fleet:sharesummaries" => "swarm:sharesummaries",
        "fleet:retiredrows" => "swarm:retiredrows",
        _ => key,
    }
}

/// Panes that became a section of another pane, as `(old view, new view, section)`. An entry that names
/// the old view opens the new one on that section. The frontend has the same table (`MOVED_VIEWS` in
/// `frontend/app/store/pane-sections.ts`).
const MOVED_VIEWS: &[(&str, &str, &str)] = &[("history", "audit", "conversations")];

/// Sections that have no pane now, as `(view, section)`. An entry that names one keeps its view and
/// loses the section, so the pane opens on its default.
const RETIRED_SECTIONS: &[(&str, &str)] = &[("warden", "lan"), ("warden", "internet"), ("warden", "ambient")];

impl WidgetConfigType {
    /// A blockdef written with the Swarm pane's Fleet names gets today's (`current_view_name`).
    fn use_current_view_names(&mut self) {
        let meta = &mut self.block_def.meta;
        let Some(view) = meta.get("view").and_then(|v| v.as_str()) else {
            return;
        };
        if current_view_name(view) != "swarm" {
            return;
        }
        meta.insert("view".to_owned(), Value::String("swarm".to_owned()));
        let newer: Vec<String> = meta.keys().filter(|k| k.starts_with("fleet:")).cloned().collect();
        for key in newer {
            if let Some(value) = meta.remove(&key) {
                meta.entry(key.replacen("fleet:", "swarm:", 1)).or_insert(value);
            }
        }
    }

    /// A blockdef that names a view that is a section of another pane now (`MOVED_VIEWS`) names that
    /// pane and its section instead; a section already in the meta is kept.
    fn follow_moved_view(&mut self) {
        let Some(view) = self.block_def.meta.get("view").and_then(|v| v.as_str()) else {
            return;
        };
        let Some((from, to, section)) = MOVED_VIEWS.iter().find(|(from, _, _)| *from == view) else {
            return;
        };
        self.block_def.meta.remove(&format!("{from}:section"));
        self.block_def.meta.insert("view".to_owned(), Value::String((*to).to_owned()));
        self.block_def
            .meta
            .entry(format!("{to}:section"))
            .or_insert_with(|| Value::String((*section).to_owned()));
    }

    /// Writes `section` into the blockdef's meta under `<view>:section`, and a
    /// sub-section under `<section>:section`. Nothing without a section or a view.
    /// A section that moved panes (`MOVED_SECTIONS`) is written for the pane it lives in now,
    /// and the blockdef's `view` follows it. A retired one (`RETIRED_SECTIONS`) leaves no section.
    pub fn resolve_section(&mut self) {
        self.use_current_view_names();
        self.follow_moved_view();
        if self.section.is_empty() {
            return;
        }
        let Some(mut view) = self.block_def.meta.get("view").and_then(|v| v.as_str()).map(str::to_owned) else {
            return;
        };
        let (id, sub) = match self.section.split_once('/') {
            Some((id, sub)) => (id.to_owned(), Some(sub.to_owned())),
            None => (self.section.clone(), None),
        };
        if RETIRED_SECTIONS.iter().any(|(from, retired)| *from == view && *retired == id) {
            self.section.clear();
            return;
        }
        if let Some((from, moved, to)) = MOVED_SECTIONS.iter().find(|(from, moved, _)| *from == view && *moved == id) {
            self.block_def.meta.remove(&format!("{from}:section"));
            view = (*to).to_owned();
            self.block_def.meta.insert("view".to_owned(), Value::String(view.clone()));
            self.section.clear();
            if view == "vault" {
                if let Some(sub) = sub {
                    self.block_def.meta.insert("vault:section".to_owned(), Value::String(sub));
                }
            }
            // Warden's Jobs and the Drone pane's old jobs section land on the Drone pane's default (Drones), naming it
            // explicitly so old section entries stay recognizable as that section's pin.
            if view == "drone" && *moved == "jobs" {
                self.block_def.meta.insert("drone:section".to_owned(), Value::String("drones".to_owned()));
            }
            self.follow_moved_view();
            return;
        }
        if let Some(sub) = sub {
            self.block_def.meta.insert(format!("{id}:section"), Value::String(sub));
        }
        self.block_def.meta.insert(format!("{view}:section"), Value::String(id));
    }
}

/// Terminal color theme.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TermThemeType {
    #[serde(rename = "display:name", default, skip_serializing_if = "String::is_empty")]
    pub display_name: String,

    #[serde(rename = "display:order", default, skip_serializing_if = "is_zero_f64")]
    pub display_order: f64,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub black: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub red: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub green: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub yellow: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub blue: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub magenta: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cyan: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub white: String,

    #[serde(rename = "brightBlack", default, skip_serializing_if = "String::is_empty")]
    pub bright_black: String,
    #[serde(rename = "brightRed", default, skip_serializing_if = "String::is_empty")]
    pub bright_red: String,
    #[serde(rename = "brightGreen", default, skip_serializing_if = "String::is_empty")]
    pub bright_green: String,
    #[serde(rename = "brightYellow", default, skip_serializing_if = "String::is_empty")]
    pub bright_yellow: String,
    #[serde(rename = "brightBlue", default, skip_serializing_if = "String::is_empty")]
    pub bright_blue: String,
    #[serde(rename = "brightMagenta", default, skip_serializing_if = "String::is_empty")]
    pub bright_magenta: String,
    #[serde(rename = "brightCyan", default, skip_serializing_if = "String::is_empty")]
    pub bright_cyan: String,
    #[serde(rename = "brightWhite", default, skip_serializing_if = "String::is_empty")]
    pub bright_white: String,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub gray: String,
    #[serde(rename = "cmdtext", default, skip_serializing_if = "String::is_empty")]
    pub cmd_text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub foreground: String,
    #[serde(rename = "selectionBackground", default, skip_serializing_if = "String::is_empty")]
    pub selection_background: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub background: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cursor: String,
}

/// Web bookmark.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebBookmark {
    #[serde(default)]
    pub url: String,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub title: String,

    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub icon: String,

    #[serde(rename = "iconcolor", default, skip_serializing_if = "String::is_empty")]
    pub icon_color: String,

    #[serde(rename = "iconurl", default, skip_serializing_if = "String::is_empty")]
    pub icon_url: String,

    #[serde(rename = "display:order", default, skip_serializing_if = "is_zero_f64")]
    pub display_order: f64,
}

/// Per-connection configuration keywords.
/// Matches Go's `wconfig.ConnKeywords`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ConnKeywords {
    // -- Connection settings --
    #[serde(rename = "conn:shellpath", default, skip_serializing_if = "String::is_empty")]
    pub conn_shell_path: String,

    #[serde(rename = "conn:ignoresshconfig", default, skip_serializing_if = "Option::is_none")]
    pub conn_ignore_ssh_config: Option<bool>,

    /// Installing AgentMux's helper on this host: `ask` (unset), `always` or
    /// `never` (SPEC_REMOTES_PANE_2026_10_05.md §4.9).
    #[serde(rename = "conn:helper", default, skip_serializing_if = "String::is_empty")]
    pub conn_helper: String,

    // -- Display settings --
    /// A nickname shown instead of the connection name (Remotes, the picker).
    #[serde(rename = "display:name", default, skip_serializing_if = "String::is_empty")]
    pub display_name: String,

    /// A colour for the remote, `#rrggbb` (SPEC_REMOTES_PANE_2026_10_05.md §4.8).
    #[serde(rename = "display:color", default, skip_serializing_if = "String::is_empty")]
    pub display_color: String,

    /// Pinned to the top of Remotes and the picker.
    #[serde(rename = "display:pinned", default, skip_serializing_if = "Option::is_none")]
    pub display_pinned: Option<bool>,

    #[serde(rename = "display:hidden", default, skip_serializing_if = "Option::is_none")]
    pub display_hidden: Option<bool>,

    #[serde(rename = "display:order", default, skip_serializing_if = "is_zero_f32")]
    pub display_order: f32,

    // -- Terminal settings --
    #[serde(rename = "term:*", default, skip_serializing_if = "is_false")]
    pub term_clear: bool,

    #[serde(rename = "term:fontsize", default, skip_serializing_if = "is_zero_f64")]
    pub term_font_size: f64,

    #[serde(rename = "term:fontfamily", default, skip_serializing_if = "String::is_empty")]
    pub term_font_family: String,

    #[serde(rename = "term:theme", default, skip_serializing_if = "String::is_empty")]
    pub term_theme: String,

    /// This connection's panes durable or not (over the global `term:durable`).
    #[serde(rename = "term:durable", default, skip_serializing_if = "Option::is_none")]
    pub term_durable: Option<bool>,

    /// Use tmux for this connection's panes when the helper cannot be used (over the global
    /// `term:tmuxfallback`; docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md §4.5).
    #[serde(rename = "term:tmuxfallback", default, skip_serializing_if = "Option::is_none")]
    pub term_tmux_fallback: Option<bool>,

    /// Where tmux is on this connection, over the global `tmux:path`
    /// (docs/specs/SPEC_TMUX_SUPPORT_2026_12_05.md §3.1). Unset: search the connection.
    #[serde(rename = "tmux:path", default, skip_serializing_if = "String::is_empty")]
    pub tmux_path: String,

    // -- Command settings --
    #[serde(rename = "cmd:env", default, skip_serializing_if = "HashMap::is_empty")]
    pub cmd_env: HashMap<String, String>,

    #[serde(rename = "cmd:initscript", default, skip_serializing_if = "String::is_empty")]
    pub cmd_init_script: String,

    #[serde(rename = "cmd:initscript.sh", default, skip_serializing_if = "String::is_empty")]
    pub cmd_init_script_sh: String,

    #[serde(rename = "cmd:initscript.bash", default, skip_serializing_if = "String::is_empty")]
    pub cmd_init_script_bash: String,

    #[serde(rename = "cmd:initscript.zsh", default, skip_serializing_if = "String::is_empty")]
    pub cmd_init_script_zsh: String,

    #[serde(rename = "cmd:initscript.pwsh", default, skip_serializing_if = "String::is_empty")]
    pub cmd_init_script_pwsh: String,

    #[serde(rename = "cmd:initscript.fish", default, skip_serializing_if = "String::is_empty")]
    pub cmd_init_script_fish: String,

    // -- SSH settings --
    #[serde(rename = "ssh:user", default, skip_serializing_if = "Option::is_none")]
    pub ssh_user: Option<String>,

    #[serde(rename = "ssh:hostname", default, skip_serializing_if = "Option::is_none")]
    pub ssh_hostname: Option<String>,

    #[serde(rename = "ssh:port", default, skip_serializing_if = "Option::is_none")]
    pub ssh_port: Option<String>,

    #[serde(rename = "ssh:identityfile", default, skip_serializing_if = "Vec::is_empty")]
    pub ssh_identity_file: Vec<String>,

    #[serde(rename = "ssh:batchmode", default, skip_serializing_if = "Option::is_none")]
    pub ssh_batch_mode: Option<bool>,

    #[serde(rename = "ssh:pubkeyauthentication", default, skip_serializing_if = "Option::is_none")]
    pub ssh_pubkey_authentication: Option<bool>,

    #[serde(rename = "ssh:passwordauthentication", default, skip_serializing_if = "Option::is_none")]
    pub ssh_password_authentication: Option<bool>,

    #[serde(rename = "ssh:kbdinteractiveauthentication", default, skip_serializing_if = "Option::is_none")]
    pub ssh_kbd_interactive_authentication: Option<bool>,

    #[serde(rename = "ssh:preferredauthentications", default, skip_serializing_if = "Vec::is_empty")]
    pub ssh_preferred_authentications: Vec<String>,

    #[serde(rename = "ssh:addkeystoagent", default, skip_serializing_if = "Option::is_none")]
    pub ssh_add_keys_to_agent: Option<bool>,

    #[serde(rename = "ssh:identityagent", default, skip_serializing_if = "Option::is_none")]
    pub ssh_identity_agent: Option<String>,

    #[serde(rename = "ssh:identitiesonly", default, skip_serializing_if = "Option::is_none")]
    pub ssh_identities_only: Option<bool>,

    #[serde(rename = "ssh:proxyjump", default, skip_serializing_if = "Vec::is_empty")]
    pub ssh_proxy_jump: Vec<String>,

    #[serde(rename = "ssh:userknownhostsfile", default, skip_serializing_if = "Vec::is_empty")]
    pub ssh_user_known_hosts_file: Vec<String>,

    #[serde(rename = "ssh:globalknownhostsfile", default, skip_serializing_if = "Vec::is_empty")]
    pub ssh_global_known_hosts_file: Vec<String>,
}

/// Configuration error from parsing.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConfigError {
    pub file: String,
    pub err: String,
    /// Where in the file the problem is (1-based), when it is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub column: Option<u32>,
}

/// Webhook integration configuration.
#[allow(dead_code)]
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WebhookConfigType {
    #[serde(default)]
    pub version: String,

    #[serde(rename = "workspaceId", default)]
    pub workspace_id: String,

    #[serde(rename = "authToken", default)]
    pub auth_token: String,

    #[serde(rename = "cloudEndpoint", default)]
    pub cloud_endpoint: String,

    #[serde(default)]
    pub enabled: bool,

    #[serde(default)]
    pub terminals: Vec<String>,
}

// ---- Full config container ----

/// Complete application configuration.
/// Matches Go's `wconfig.FullConfigType`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FullConfigType {
    #[serde(default)]
    pub settings: SettingsType,

    #[serde(rename = "mimetypes", default)]
    pub mime_types: HashMap<String, MimeTypeConfigType>,

    #[serde(default)]
    pub widgets: HashMap<String, WidgetConfigType>,

    #[serde(default)]
    pub presets: HashMap<String, MetaMapType>,

    #[serde(rename = "termthemes", default)]
    pub term_themes: HashMap<String, TermThemeType>,

    #[serde(default)]
    pub connections: HashMap<String, ConnKeywords>,

    #[serde(default)]
    pub bookmarks: HashMap<String, WebBookmark>,

    #[serde(rename = "configerrors", default, skip_serializing_if = "Vec::is_empty")]
    pub config_errors: Vec<ConfigError>,

    /// The keys of `settings.json` that are not settings (the Settings view lists them, with a
    /// suggestion for a typo, and offers to remove each).
    #[serde(rename = "unrecognized", default, skip_serializing_if = "Vec::is_empty")]
    pub unrecognized: Vec<super::unrecognized::UnrecognizedSetting>,

    /// The browser pane's configured start page — `None` until the user
    /// sets one via the bookmarks menu's "Set as Start Page" row. Global
    /// across channels (`~/.agentmux/shared/browser-start-page.json`, NOT
    /// `settings.json` — see that file's own module doc comment), and
    /// deliberately living here rather than behind its own RPC so the
    /// frontend gets it for free from the same `GetFullConfig` call it
    /// already awaits before rendering, with live cross-window updates via
    /// the same file-watch/broadcast pipeline `settings` itself uses. See
    /// `docs/specs/SPEC_BROWSER_PANE_START_PAGE_2026_09_16.md`.
    #[serde(rename = "browserstartpage", default, skip_serializing_if = "Option::is_none")]
    pub browser_start_page: Option<String>,
}

#[cfg(test)]
mod statusbar_muxbus_cloud_tests {
    use super::SettingsType;

    // SPEC_STATUSBAR_HIDE_MUXBUS_SETTING_2026_10_08.md: absent means shown, so
    // only an explicit false is ever stored, and the default writes nothing.
    #[test]
    fn absent_by_default_and_not_serialised() {
        let s = SettingsType::default();
        assert_eq!(s.statusbar_show_muxbus_cloud, None);
        let json = serde_json::to_string(&s).unwrap();
        assert!(!json.contains("statusbar:showmuxbuscloud"), "{json}");
    }

    #[test]
    fn explicit_false_round_trips() {
        let s: SettingsType = serde_json::from_str(r#"{"statusbar:showmuxbuscloud": false}"#).unwrap();
        assert_eq!(s.statusbar_show_muxbus_cloud, Some(false));
        let json = serde_json::to_string(&s).unwrap();
        assert!(json.contains(r#""statusbar:showmuxbuscloud":false"#), "{json}");
    }

    #[test]
    fn explicit_true_round_trips() {
        let s: SettingsType = serde_json::from_str(r#"{"statusbar:showmuxbuscloud": true}"#).unwrap();
        assert_eq!(s.statusbar_show_muxbus_cloud, Some(true));
    }
}

#[cfg(test)]
mod moved_view_tests {
    use super::WidgetConfigType;

    fn resolved(json: &str) -> WidgetConfigType {
        let mut w: WidgetConfigType = serde_json::from_str(json).unwrap();
        w.resolve_section();
        w
    }

    fn view_and_section(w: &WidgetConfigType) -> (Option<&str>, Option<&str>) {
        (
            w.block_def.meta.get("view").and_then(|v| v.as_str()),
            w.block_def.meta.get("audit:section").and_then(|v| v.as_str()),
        )
    }

    #[test]
    fn an_entry_using_the_fleet_names_opens_the_swarm_pane() {
        let w = resolved(r#"{ "section": "broadcast", "blockdef": { "meta": { "view": "fleet", "fleet:filter": "x" } } }"#);
        let meta = &w.block_def.meta;
        for (key, value) in [("view", "swarm"), ("swarm:filter", "x"), ("swarm:section", "broadcast")] {
            assert_eq!(meta.get(key).and_then(|v| v.as_str()), Some(value), "{key}");
        }
        assert!(meta.keys().all(|k| !k.starts_with("fleet:")), "{meta:?}");
    }

    #[test]
    fn an_entry_naming_the_history_view_opens_audit_on_conversations() {
        let w = resolved(r#"{ "blockdef": { "meta": { "view": "history" } } }"#);
        assert_eq!(view_and_section(&w), (Some("audit"), Some("conversations")));
        assert!(!w.block_def.meta.contains_key("history:section"));
    }

    #[test]
    fn a_section_already_in_the_meta_is_kept() {
        let w = resolved(r#"{ "blockdef": { "meta": { "view": "history", "audit:section": "typed" } } }"#);
        assert_eq!(view_and_section(&w), (Some("audit"), Some("typed")));
    }

    #[test]
    fn wardens_old_history_section_lands_on_conversations_too() {
        let w = resolved(r#"{ "section": "history", "blockdef": { "meta": { "view": "warden" } } }"#);
        assert_eq!(view_and_section(&w), (Some("audit"), Some("conversations")));
        assert!(w.section.is_empty());
    }

    #[test]
    fn wardens_jobs_section_lands_on_the_drone_pane() {
        let w = resolved(r#"{ "section": "jobs", "blockdef": { "meta": { "view": "warden", "warden:section": "jobs" } } }"#);
        assert_eq!(view_and_section(&w), (Some("drone"), None));
        assert!(!w.block_def.meta.contains_key("warden:section"));
        assert_eq!(w.block_def.meta.get("drone:section").and_then(|v| v.as_str()), Some("drones"), "the old jobs section lands on Drones explicitly");
        assert!(w.section.is_empty());
    }

    #[test]
    fn the_drone_jobs_section_lands_on_drones_and_runs_stays() {
        let old = resolved(r#"{ "section": "jobs", "blockdef": { "meta": { "view": "drone", "drone:section": "jobs" } } }"#);
        assert_eq!(view_and_section(&old), (Some("drone"), None));
        assert_eq!(old.block_def.meta.get("drone:section").and_then(|v| v.as_str()), Some("drones"));
        assert!(old.section.is_empty());
        let runs = resolved(r#"{ "section": "runs", "blockdef": { "meta": { "view": "drone", "drone:section": "runs" } } }"#);
        assert_eq!(runs.block_def.meta.get("view").and_then(|v| v.as_str()), Some("drone"));
        assert_eq!(runs.block_def.meta.get("drone:section").and_then(|v| v.as_str()), Some("runs"));
    }

    #[test]
    fn audit_and_other_entries_are_left_alone() {
        let w = resolved(r#"{ "blockdef": { "meta": { "view": "audit" } } }"#);
        assert_eq!(view_and_section(&w), (Some("audit"), None));
        let w = resolved(r#"{ "section": "cards", "blockdef": { "meta": { "view": "vault" } } }"#);
        assert_eq!(w.block_def.meta.get("view").and_then(|v| v.as_str()), Some("vault"));
    }
}
