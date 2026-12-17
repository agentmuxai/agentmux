// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The isolated-settings switch: whether a channel keeps its own `settings.json`, or shares `stable`'s.
//! A channel's accounts and credential folders are its own by construction
//! (`SPEC_CHANNELS_FULLY_ISOLATED_2026_12_17.md`): there is no switch for them.

/// Isolated per-channel `settings.json`; see
/// `docs/specs/SPEC_SETTINGS_ISOLATED_BY_CHANNEL_2026_08_19.md`.
///
/// Resolution order:
/// 1. `AGENTMUX_ISOLATED_SETTINGS=1` / `=0` — explicit override, always wins.
/// 2. Otherwise, defaults to isolated for every channel except `"stable"`.
///    `stable` is the real release channel — the daily-driver install(s)
///    this machine's actual work depends on — and keeps the old
///    always-global behavior, so nobody's real window theme/pinned
///    widgets/voice API key gets silently blanked by a channel-name
///    coincidence. Every `task dev` branch and every `task package` local
///    build now starts with a genuinely default `settings.json` — the
///    motivating case was `network:lan_discovery` silently carrying
///    `true` into a brand-new build from a decision made in an unrelated
///    channel weeks earlier.
/// 3. If `AGENTMUX_CHANNEL` isn't set yet, stays global — conservative
///    default when channel context is unknown, not a guess.
pub fn isolated_settings_enabled() -> bool {
    isolated_settings_reason().is_isolated()
}

/// Which rule decided [`isolated_settings_enabled`]'s result — for
/// boot-time diagnostics, one resolution, two views, so the boolean and
/// the log line can never drift apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IsolatedSettingsReason {
    /// `AGENTMUX_ISOLATED_SETTINGS=1`.
    ExplicitOptIn,
    /// `AGENTMUX_ISOLATED_SETTINGS` is set to anything other than exactly
    /// `"1"` — fail-safe by construction, a
    /// typo'd opt-out attempt must not silently isolate a non-stable
    /// channel instead of falling back to the safe (global) state.
    ExplicitOptOut,
    /// No override; `AGENTMUX_CHANNEL` is set and isn't `"stable"`.
    ChannelDefaultIsolated,
    /// No override; `AGENTMUX_CHANNEL` is `"stable"` or unset entirely.
    ChannelDefaultGlobal,
}

impl IsolatedSettingsReason {
    pub fn is_isolated(self) -> bool {
        matches!(self, Self::ExplicitOptIn | Self::ChannelDefaultIsolated)
    }

    /// Short, log-friendly label.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ExplicitOptIn => "explicit opt-in",
            Self::ExplicitOptOut => "explicit opt-out",
            Self::ChannelDefaultIsolated => "channel default — isolated",
            Self::ChannelDefaultGlobal => "channel default — global",
        }
    }
}

/// Reads both inputs from the process env; the rule itself is
/// [`crate::settings_path::isolated_settings_reason_for`].
pub fn isolated_settings_reason() -> IsolatedSettingsReason {
    let opt = std::env::var(crate::settings_path::ISOLATED_SETTINGS_ENV).ok();
    crate::settings_path::isolated_settings_reason_for(opt.as_deref(), std::env::var("AGENTMUX_CHANNEL").ok().as_deref())
}
