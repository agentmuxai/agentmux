// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The trust ladder of a proposer model (SPEC_DREAMS_ANY_RUNNER §6): `new` → `review` → `trusted`, and `demoted`. Pure: a
//! [`Trust`] holds the counts of one (harness or route, model), and [`Trust::apply`] moves it on each event. A model earns
//! autonomy by the checker's agreement and a person's lack of objection; one revert, one invariant refusal or a poor run
//! of agreement sends it back, and it then needs the same bar again from zero.

use std::collections::VecDeque;

/// The numbers of the ladder, settings with these defaults.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bar {
    /// Completed passes needed to be trusted.
    pub passes: u32,
    /// The least share of proposed operations the checker agreed, in percent, to be trusted.
    pub agreed_percent: u32,
    /// Agreement over the last [`Bar::window`] passes under this share, in percent, demotes.
    pub demote_below_percent: u32,
    pub window: usize,
}

impl Default for Bar {
    fn default() -> Self {
        Self { passes: 5, agreed_percent: 90, demote_below_percent: 70, window: 10 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    /// Never run: every pass waits for the person.
    New,
    /// Has run, has not yet earned autonomy.
    Review,
    Trusted,
    Demoted,
}

impl State {
    /// The state a row names; `None` for a word this build does not know.
    pub fn parse(s: &str) -> Option<State> {
        match s {
            "new" => Some(State::New),
            "review" => Some(State::Review),
            "trusted" => Some(State::Trusted),
            "demoted" => Some(State::Demoted),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            State::New => "new",
            State::Review => "review",
            State::Trusted => "trusted",
            State::Demoted => "demoted",
        }
    }
}

/// Why a model was sent back.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Demotion {
    Reverted,
    InvariantRefused,
    PoorAgreement,
}

impl Demotion {
    /// The word a row keeps, and `parse` reads back.
    pub fn code(self) -> &'static str {
        match self {
            Demotion::Reverted => "reverted",
            Demotion::InvariantRefused => "invariant_refused",
            Demotion::PoorAgreement => "poor_agreement",
        }
    }

    pub fn parse(s: &str) -> Option<Demotion> {
        [Demotion::Reverted, Demotion::InvariantRefused, Demotion::PoorAgreement].into_iter().find(|d| d.code() == s)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Demotion::Reverted => "a person reverted an operation it proposed",
            Demotion::InvariantRefused => "an invariant refused an operation it proposed",
            Demotion::PoorAgreement => "the checker's agreement over its last passes fell too low",
        }
    }
}

/// What happened to a model's work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    /// A completed pass: `ops` operations proposed, the checker agreed `agreed`, and an invariant refused `refused`.
    Pass { ops: u32, agreed: u32, refused: u32 },
    /// A person reverted an operation the model proposed and applied.
    Reverted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trust {
    pub state: State,
    pub passes: u32,
    /// Lifetime counts: wide, so a model that runs for years cannot overflow them.
    pub ops: u64,
    pub agreed: u64,
    /// The last passes' `(ops, agreed)`, newest last.
    pub recent: VecDeque<(u32, u32)>,
    pub demoted_for: Option<Demotion>,
}

impl Trust {
    /// A model that has never run.
    pub fn new() -> Self {
        Self { state: State::New, passes: 0, ops: 0, agreed: 0, recent: VecDeque::new(), demoted_for: None }
    }

    /// A model that starts trusted: the shipped starting state of the two models the lab measured.
    pub fn trusted() -> Self {
        Self { state: State::Trusted, ..Self::new() }
    }

    /// Whether a pass may apply on its own: only a trusted model's.
    pub fn may_apply(&self) -> bool {
        self.state == State::Trusted
    }

    /// The line the runner row shows: "new: 2 of 5 passes", "trusted", "demoted: ...".
    pub fn label(&self, bar: &Bar) -> String {
        match self.state {
            State::Trusted => "trusted".to_string(),
            State::Demoted => format!("demoted: {} ({} of {} passes since)", self.demoted_for.map_or("", Demotion::as_str), self.passes.min(bar.passes), bar.passes),
            s => format!("{}: {} of {} passes", s.as_str(), self.passes.min(bar.passes), bar.passes),
        }
    }

    /// Move on one event. `test_ok`: a harness runner's runner test is fresh and passed (a route runner passes `true`).
    pub fn apply(&mut self, event: Event, test_ok: bool, bar: &Bar) {
        match event {
            Event::Reverted => self.demote(Demotion::Reverted),
            Event::Pass { ops, agreed, refused } => {
                if refused > 0 {
                    return self.demote(Demotion::InvariantRefused);
                }
                self.passes += 1;
                self.ops += u64::from(ops);
                self.agreed += u64::from(agreed.min(ops));
                self.recent.push_back((ops, agreed.min(ops)));
                while self.recent.len() > bar.window {
                    self.recent.pop_front();
                }
                if self.state == State::New {
                    self.state = State::Review;
                }
                if self.poor_run(bar) {
                    return self.demote(Demotion::PoorAgreement);
                }
                if self.state != State::Trusted && self.earned(bar, test_ok) {
                    self.state = State::Trusted;
                    self.demoted_for = None;
                }
            }
        }
    }

    fn earned(&self, bar: &Bar, test_ok: bool) -> bool {
        test_ok && self.passes >= bar.passes && self.ops > 0 && self.agreed * 100 >= self.ops * u64::from(bar.agreed_percent)
    }

    /// Agreement over a full window of passes is under the demotion share.
    fn poor_run(&self, bar: &Bar) -> bool {
        if self.recent.len() < bar.window {
            return false;
        }
        let (ops, agreed) = self.recent.iter().fold((0u64, 0u64), |(o, a), (po, pa)| (o + u64::from(*po), a + u64::from(*pa)));
        ops > 0 && agreed * 100 < ops * u64::from(bar.demote_below_percent)
    }

    /// Back to review, and the bar starts again from zero.
    fn demote(&mut self, why: Demotion) {
        *self = Self { state: State::Demoted, demoted_for: Some(why), ..Self::new() };
    }
}

impl Default for Trust {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
#[path = "dream_trust_tests.rs"]
mod tests;
