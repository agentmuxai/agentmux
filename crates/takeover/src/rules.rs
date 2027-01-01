// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What each input event does during a takeover: pass, swallow, or end.
//! Plain data with the clock passed in, so it is tested without hooks.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use crate::{COUNTDOWN_MS, ESC_RELEASE_MS, IDLE_WAIT_MS};

pub const VK_ESCAPE: u16 = 0x1B;

/// Why a takeover ended, or never started.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EndReason {
    Esc,
    TimeUp,
    ActionCap,
    GivenBack,
    TurnEnded,
    AgentGone,
    Stopped,
    NeedsPerson,
    AgentMuxGone,
    Locked,
    SecureDesktop,
    Sleep,
    SessionChanged,
    ElevatedWindow,
    MonitorsChanged,
    CannotBlock,
    KeysHeld,
    AlreadyTaken,
    NotSupported,
}

impl EndReason {
    /// The sentence the agent and the audit log get.
    pub fn say(self) -> &'static str {
        match self {
            Self::Esc => "the person pressed Esc",
            Self::TimeUp => "the time was up",
            Self::ActionCap => "the limit on actions was reached",
            Self::GivenBack => "you gave it back",
            Self::TurnEnded => "your turn ended",
            Self::AgentGone => "your agent stopped or its pane closed",
            Self::Stopped => "the person pressed Stop",
            Self::NeedsPerson => "something needs the person",
            Self::AgentMuxGone => "AgentMux stopped answering",
            Self::Locked => "the screen was locked",
            Self::SecureDesktop => "Windows showed a secure screen",
            Self::Sleep => "the computer slept",
            Self::SessionChanged => "the Windows session changed (user switch or remote session)",
            Self::ElevatedWindow => "a window running as administrator came to the front",
            Self::MonitorsChanged => "a monitor was added, removed or moved",
            Self::CannotBlock => "Windows did not let AgentMux keep input blocked",
            Self::KeysHeld => "a key or mouse button stayed held down",
            Self::AlreadyTaken => "another agent has control of this computer",
            Self::NotSupported => "full control is not supported on this system yet",
        }
    }
}

/// One input event, as a low-level hook sees it. `extra` is `dwExtraInfo`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Input {
    Key { vk: u16, down: bool, extra: usize },
    Button { button: u8, down: bool, extra: usize },
    /// Pointer movement or a wheel.
    Motion { extra: usize },
}

impl Input {
    fn extra(self) -> usize {
        match self {
            Self::Key { extra, .. } | Self::Button { extra, .. } | Self::Motion { extra } => extra,
        }
    }

    /// The key or button, and whether this presses it.
    fn held(self) -> Option<(Held, bool)> {
        match self {
            Self::Key { vk, down, .. } => Some((Held::Key(vk), down)),
            Self::Button { button, down, .. } => Some((Held::Button(button), down)),
            Self::Motion { .. } => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Held {
    Key(u16),
    Button(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    Pass,
    Swallow,
}

/// What the guard must do now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Input is blocked from now: paint the band.
    Block,
    /// The agent must stop now; input is handed back when Esc is released.
    Ending(EndReason),
    /// Give input back and remove the overlays.
    Finished(EndReason),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    Countdown { until: u64 },
    AwaitIdle { by: u64 },
    Active { until: u64 },
    Releasing { reason: EndReason, by: u64 },
    Done,
}

#[derive(Debug)]
pub struct Blocker {
    mark: usize,
    probe: usize,
    limit_ms: u64,
    phase: Phase,
    probes_seen: u64,
    /// Keys and buttons the person pressed before the block: their release passes.
    person_down: BTreeSet<Held>,
    /// Keys and buttons the agent holds: released when the takeover ends.
    agent_down: BTreeSet<Held>,
}

impl Blocker {
    pub fn new(mark: u32, probe: u32, limit_ms: u64, now: u64) -> Self {
        Self {
            mark: mark as usize,
            probe: probe as usize,
            limit_ms,
            phase: Phase::Countdown { until: now + COUNTDOWN_MS },
            probes_seen: 0,
            person_down: BTreeSet::new(),
            agent_down: BTreeSet::new(),
        }
    }

    pub fn blocking(&self) -> bool {
        matches!(self.phase, Phase::Active { .. } | Phase::Releasing { .. })
    }

    pub fn done(&self) -> bool {
        self.phase == Phase::Done
    }

    /// Seconds the countdown still shows, while it runs.
    pub fn countdown(&self, now: u64) -> Option<u64> {
        match self.phase {
            Phase::Countdown { until } => Some(until.saturating_sub(now).div_ceil(1000).max(1)),
            _ => None,
        }
    }

    /// How many self-check events the hooks have seen.
    pub fn probes_seen(&self) -> u64 {
        self.probes_seen
    }

    pub fn agent_held(&self) -> Vec<Held> {
        self.agent_down.iter().copied().collect()
    }

    pub fn on(&mut self, input: Input, now: u64) -> (Verdict, Option<Step>) {
        if input.extra() == self.probe {
            self.probes_seen += 1;
            return (Verdict::Swallow, None);
        }
        if input.extra() == self.mark {
            if !matches!(self.phase, Phase::Active { .. }) {
                // The agent may not act yet, or no more: what it still sends goes nowhere.
                return (Verdict::Swallow, None);
            }
            if let Some((held, down)) = input.held() {
                if down {
                    self.agent_down.insert(held);
                } else {
                    self.agent_down.remove(&held);
                }
            }
            return (Verdict::Pass, None);
        }
        if self.phase == Phase::Done {
            return (Verdict::Pass, None);
        }
        // From here on it is the person's, or another program's, which counts the same.
        if let Input::Key { vk: VK_ESCAPE, down, .. } = input {
            return (Verdict::Swallow, self.on_escape(down, now));
        }
        match input.held() {
            Some((held, false)) if self.person_down.remove(&held) => (Verdict::Pass, None),
            _ if self.blocking() => (Verdict::Swallow, None),
            Some((held, true)) => {
                self.person_down.insert(held);
                (Verdict::Pass, None)
            }
            _ => (Verdict::Pass, None),
        }
    }

    fn on_escape(&mut self, down: bool, now: u64) -> Option<Step> {
        match (self.phase, down) {
            (Phase::Releasing { reason, .. }, false) => {
                self.phase = Phase::Done;
                Some(Step::Finished(reason))
            }
            (Phase::Countdown { .. } | Phase::AwaitIdle { .. } | Phase::Active { .. }, true) => {
                self.phase = Phase::Releasing { reason: EndReason::Esc, by: now + ESC_RELEASE_MS };
                Some(Step::Ending(EndReason::Esc))
            }
            _ => None,
        }
    }

    /// `anything_held`: a key or mouse button is down right now.
    pub fn tick(&mut self, now: u64, anything_held: bool) -> Option<Step> {
        if let Phase::Countdown { until } = self.phase {
            if now < until {
                return None;
            }
            self.phase = Phase::AwaitIdle { by: now + IDLE_WAIT_MS };
        }
        match self.phase {
            Phase::AwaitIdle { .. } if !anything_held => {
                self.phase = Phase::Active { until: now + self.limit_ms };
                Some(Step::Block)
            }
            Phase::AwaitIdle { by } if now >= by => self.finish(EndReason::KeysHeld),
            Phase::Active { until } if now >= until => self.finish(EndReason::TimeUp),
            Phase::Releasing { reason, by } if now >= by => self.finish(reason),
            _ => None,
        }
    }

    /// End now, for `reason`; an Esc already pressed stays the reason.
    pub fn end(&mut self, reason: EndReason) -> Option<Step> {
        match self.phase {
            Phase::Done => None,
            Phase::Releasing { reason, .. } => self.finish(reason),
            _ => self.finish(reason),
        }
    }

    fn finish(&mut self, reason: EndReason) -> Option<Step> {
        self.phase = Phase::Done;
        Some(Step::Finished(reason))
    }
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
