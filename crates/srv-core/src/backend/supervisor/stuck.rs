// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A turn that is running but going nowhere
//! (`SPEC_SWARM_SUPERVISOR_EVERY_HARNESS_AND_MUXAPI_2026_12_13.md` section 5), with no I/O: what counts as evidence, the
//! ladder a flagged turn climbs, and what the judge's look at it leads to.

use super::settings::SupervisorSettings;
use super::{SupervisorMode, Verdict};

/// A turn that ran over this many times the median of the agent's recent turns is overlong, when it also passed its floor.
pub const OVERLONG_FACTOR: u64 = 3;
/// How many of an agent's last turns the median is taken over, and the fewest it is worth taking it over.
pub const TURNS_KEPT: usize = 20;
pub const TURNS_FOR_MEDIAN: usize = 5;
/// The most times the Supervisor cancels one agent's turn in an hour; the next stop is for the person.
pub const CANCELS_PER_HOUR: usize = 2;
/// How long after a cancel the turn gets to end by itself before the person and the lead are told it did not.
pub const CANCEL_GIVE_UP_MS: u64 = 60_000;
/// How long a cancelled turn's note waits for the continuation that carries it.
pub const CANCEL_NOTE_KEPT_MS: u64 = 10 * 60_000;
/// The most times a "waiting" answer doubles the thresholds: the turn is looked at again after 2x, 4x, 8x, 16x.
const MAX_DOUBLINGS: u32 = 4;

const MINUTE_MS: u64 = 60_000;

/// The settings' thresholds in milliseconds. Silence of 0 minutes turns the monitor off.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Thresholds {
    /// No output for this long flags a turn.
    pub silent_ms: u64,
    /// ... or for this long while a tool the agent started has not returned (a build).
    pub silent_tool_ms: u64,
    /// The least a turn has to run to be overlong.
    pub overlong_ms: u64,
}

impl Thresholds {
    pub fn from_settings(s: &SupervisorSettings) -> Self {
        Thresholds {
            silent_ms: u64::from(s.stuck_minutes) * MINUTE_MS,
            // A tool in flight is never flagged sooner than a quiet turn is.
            silent_tool_ms: (u64::from(s.stuck_tool_minutes) * MINUTE_MS).max(u64::from(s.stuck_minutes) * MINUTE_MS),
            overlong_ms: u64::from(s.stuck_overlong_minutes) * MINUTE_MS,
        }
    }

    pub fn on(&self) -> bool {
        self.silent_ms > 0
    }
}

/// What the sweep read about a running turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reading {
    /// How long the turn has run.
    pub turn_age_ms: u64,
    /// How long since the agent last wrote anything (the turn's age when it has written nothing).
    pub silent_ms: u64,
    /// The tool the agent started and has not seen return, if the harness's record says.
    pub tool: Option<String>,
    /// The median of the agent's recent turns, once there are enough of them.
    pub median_ms: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// No output for too long.
    Silent,
    /// Running for far longer than its usual turn.
    Overlong,
}

/// Whether the turn a look judged is still the hung one it looked at: the same turn and, when it was flagged for its
/// silence, still silent. `running` is the pane's turn now and `output_ms` its last output.
pub fn still_hung(kind: Kind, turn: u64, flagged_at_ms: u64, running: Option<u64>, output_ms: u64) -> bool {
    running == Some(turn) && (kind != Kind::Silent || output_ms <= flagged_at_ms)
}

/// Why a turn was flagged, with what it was measured against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Evidence {
    pub kind: Kind,
    pub reading: Reading,
}

fn minutes(ms: u64) -> u64 {
    ms / MINUTE_MS
}

impl Evidence {
    /// The evidence in a few words, for the chip, the lead's note and the judge: "no output for 22 min while running Bash".
    pub fn describe(&self) -> String {
        let r = &self.reading;
        match self.kind {
            Kind::Silent => {
                let tool = r.tool.as_deref().map(|t| format!(" while running {t}")).unwrap_or_default();
                format!("no output for {} min{tool}", minutes(r.silent_ms))
            }
            Kind::Overlong => format!(
                "running for {} min, over {OVERLONG_FACTOR} times its usual {} min",
                minutes(r.turn_age_ms),
                minutes(r.median_ms.unwrap_or(0))
            ),
        }
    }
}

impl Thresholds {
    /// Whether `reading` is stuck, once the judge has said "waiting" `waited` times (each doubles the thresholds).
    pub fn assess(&self, reading: &Reading, waited: u32) -> Option<Evidence> {
        if !self.on() {
            return None;
        }
        let scale = 1u64 << waited.min(MAX_DOUBLINGS);
        let quiet = if reading.tool.is_some() { self.silent_tool_ms } else { self.silent_ms };
        if reading.silent_ms >= quiet.saturating_mul(scale) {
            return Some(Evidence { kind: Kind::Silent, reading: reading.clone() });
        }
        // A median under a minute is no usual turn length to measure against ("over 3 times its usual 0 min"): only the
        // silence thresholds judge such an agent.
        let usual = reading.median_ms.filter(|m| *m >= MINUTE_MS)?;
        let overlong = usual.saturating_mul(OVERLONG_FACTOR).max(self.overlong_ms);
        (reading.turn_age_ms >= overlong.saturating_mul(scale)).then(|| Evidence { kind: Kind::Overlong, reading: reading.clone() })
    }
}

/// The median of `durations` (ms), or `None` when there are too few turns to say what is usual.
pub fn median(durations: &[u64]) -> Option<u64> {
    if durations.len() < TURNS_FOR_MEDIAN {
        return None;
    }
    let mut sorted = durations.to_vec();
    sorted.sort_unstable();
    let mid = sorted.len() / 2;
    Some(if sorted.len() % 2 == 1 { sorted[mid] } else { (sorted[mid - 1] + sorted[mid]) / 2 })
}

/// Where one pane's running turn is on the ladder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Ladder {
    /// The turn this is about (its start); another start is a new turn and a new ladder.
    pub turn: u64,
    /// The turn was flagged and the judge is looking, or has looked.
    pub flagged: bool,
    /// How many times the judge said it is fine to wait.
    pub waited: u32,
    /// When the Supervisor cancelled the turn, if it did.
    pub cancelled_at: Option<u64>,
    /// The person and the lead were told the cancel did not end the turn.
    pub gave_up: bool,
}

/// What a sweep does for one running turn.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Nothing,
    /// Newly stuck: say so, and look.
    Flag(Evidence),
    /// Cancelled, and the turn is still running: tell the person and the lead.
    GiveUp,
}

/// Move `ladder` along for the turn that started at `turn_started_ms`, read as `reading` at `now_ms`.
pub fn step(ladder: &mut Ladder, turn_started_ms: u64, reading: &Reading, th: &Thresholds, now_ms: u64) -> Step {
    if ladder.turn != turn_started_ms {
        *ladder = Ladder { turn: turn_started_ms, ..Ladder::default() };
    }
    if let Some(at) = ladder.cancelled_at {
        if !ladder.gave_up && now_ms.saturating_sub(at) >= CANCEL_GIVE_UP_MS {
            ladder.gave_up = true;
            return Step::GiveUp;
        }
        return Step::Nothing;
    }
    // Past the last doubling the judge has been asked, and said wait, at the longest threshold: it is not asked again.
    if ladder.flagged || ladder.waited > MAX_DOUBLINGS {
        return Step::Nothing;
    }
    match th.assess(reading, ladder.waited) {
        Some(evidence) => {
            ladder.flagged = true;
            Step::Flag(evidence)
        }
        None => Step::Nothing,
    }
}

/// What the judge's look at a flagged turn leads to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next {
    /// A long job that is fine: look again at twice the threshold.
    Wait(String),
    /// Cancel the turn, which the Supervisor then continues.
    Cancel(String),
    /// It is stuck, and cancelling it is the person's to do (Steady, or no verdict).
    Leave(String),
    /// Only the person can unstick it, or a cancel cap was reached: stop for them.
    Stop(String),
}

/// The step after a look: `verdict` is what the judge said (`None` when it gave none), `cancels` how many times this agent's
/// turn was cancelled in the last hour. Cancelling is for Drive only.
pub fn after_look(verdict: Option<(Verdict, &str)>, mode: SupervisorMode, cancels: usize) -> Next {
    match verdict {
        Some((Verdict::Waiting, why)) => Next::Wait(why.to_string()),
        Some((Verdict::Continue, why)) if mode == SupervisorMode::Drive => {
            if cancels >= CANCELS_PER_HOUR {
                Next::Stop(format!("Cancelled {cancels} times in the last hour already; over to you. {why}"))
            } else {
                Next::Cancel(why.to_string())
            }
        }
        Some((Verdict::Continue, why)) => Next::Leave(why.to_string()),
        Some((_, why)) => Next::Stop(why.to_string()),
        None => Next::Leave("The judge could not say.".to_string()),
    }
}

/// What the agent is told after its turn was cancelled, to go in front of the continuation's reason.
pub fn cancelled_note(evidence: &Evidence) -> String {
    format!("Your turn was cancelled ({}); take another approach or ask for help.", evidence.describe())
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_turn_that_wrote_again_or_was_replaced_is_no_longer_the_hung_one() {
        use super::{still_hung, Kind};
        assert!(still_hung(Kind::Silent, 7, 1_000, Some(7), 900));
        assert!(!still_hung(Kind::Silent, 7, 1_000, Some(7), 1_001), "it wrote while the judge looked");
        assert!(!still_hung(Kind::Silent, 7, 1_000, Some(8), 900), "another turn runs now");
        assert!(!still_hung(Kind::Silent, 7, 1_000, None, 900), "it ended");
        assert!(still_hung(Kind::Overlong, 7, 1_000, Some(7), 5_000), "an overlong turn is one that still writes");
    }

    use super::*;

    const MIN: u64 = MINUTE_MS;

    fn th() -> Thresholds {
        Thresholds { silent_ms: 20 * MIN, silent_tool_ms: 60 * MIN, overlong_ms: 45 * MIN }
    }

    fn reading(turn: u64, silent: u64) -> Reading {
        Reading { turn_age_ms: turn * MIN, silent_ms: silent * MIN, tool: None, median_ms: None }
    }

    #[test]
    fn a_turn_with_no_output_is_stuck_after_the_silence_and_a_running_tool_gets_longer() {
        assert_eq!(th().assess(&reading(30, 19), 0), None);
        let e = th().assess(&reading(30, 22), 0).unwrap();
        assert_eq!((e.kind, e.describe()), (Kind::Silent, "no output for 22 min".to_string()));
        let build = Reading { tool: Some("Bash".into()), ..reading(50, 50) };
        assert_eq!(th().assess(&build, 0), None, "a build may be quiet for an hour");
        let long = Reading { tool: Some("Bash".into()), ..reading(70, 61) };
        assert_eq!(th().assess(&long, 0).unwrap().describe(), "no output for 61 min while running Bash");
    }

    #[test]
    fn a_turn_far_over_its_usual_length_is_overlong_even_with_output() {
        let usual = |m: u64| Reading { median_ms: Some(m * MIN), ..reading(0, 1) };
        // A median of 10 min: three times is 30, the floor is 45.
        assert_eq!(th().assess(&Reading { turn_age_ms: 44 * MIN, ..usual(10) }, 0), None);
        let e = th().assess(&Reading { turn_age_ms: 46 * MIN, ..usual(10) }, 0).unwrap();
        assert_eq!(e.kind, Kind::Overlong);
        assert_eq!(e.describe(), "running for 46 min, over 3 times its usual 10 min");
        // A median of 30 min: three times is 90, above the floor.
        assert_eq!(th().assess(&Reading { turn_age_ms: 80 * MIN, ..usual(30) }, 0), None);
        assert!(th().assess(&Reading { turn_age_ms: 91 * MIN, ..usual(30) }, 0).is_some());
        // With no median there is nothing to compare with.
        assert_eq!(th().assess(&Reading { turn_age_ms: 500 * MIN, ..reading(0, 1) }, 0), None);
        // A median under a minute is no baseline either: 45 minutes is not "over 3 times its usual 0 min".
        for usual_ms in [0, 20_000, MIN - 1] {
            let quick = Reading { median_ms: Some(usual_ms), ..reading(0, 1) };
            assert_eq!(th().assess(&Reading { turn_age_ms: 500 * MIN, ..quick }, 0), None, "a usual turn of {usual_ms} ms");
        }
        // A minute is one (the floor still holds: 45 min).
        let one = Reading { median_ms: Some(MIN), ..reading(0, 1) };
        assert_eq!(th().assess(&Reading { turn_age_ms: 44 * MIN, ..one.clone() }, 0), None);
        assert!(th().assess(&Reading { turn_age_ms: 46 * MIN, ..one }, 0).is_some());
    }

    #[test]
    fn each_wait_the_judge_allows_doubles_the_thresholds() {
        let r = reading(100, 45);
        assert!(th().assess(&r, 0).is_some());
        assert!(th().assess(&r, 1).is_some(), "45 min is over twice 20");
        assert_eq!(th().assess(&r, 2), None, "four times 20 is 80");
        assert!(th().assess(&reading(100, 81), 2).is_some());
        assert_eq!(th().assess(&reading(100, 81), 3), None);
    }

    #[test]
    fn a_tool_in_flight_is_never_flagged_sooner_than_a_quiet_turn() {
        let s = SupervisorSettings { stuck_minutes: 20, stuck_tool_minutes: 0, ..SupervisorSettings::default() };
        let th = Thresholds::from_settings(&s);
        assert_eq!(th.silent_tool_ms, 20 * MIN);
        let build = Reading { tool: Some("Bash".into()), ..reading(5, 5) };
        assert_eq!(th.assess(&build, 0), None, "a tool setting of 0 does not flag every turn");
    }

    #[test]
    fn no_silence_setting_is_no_monitor() {
        let off = Thresholds { silent_ms: 0, ..th() };
        assert!(!off.on());
        assert_eq!(off.assess(&reading(500, 500), 0), None);
    }

    #[test]
    fn the_median_needs_enough_turns_and_takes_the_middle() {
        assert_eq!(median(&[1, 2, 3, 4]), None);
        assert_eq!(median(&[5, 1, 9, 3, 7]), Some(5));
        assert_eq!(median(&[10, 20, 30, 40, 50, 60]), Some(35));
    }

    #[test]
    fn a_turn_is_flagged_once_and_a_new_turn_starts_a_new_ladder() {
        let mut ladder = Ladder::default();
        let stuck = reading(30, 25);
        assert!(matches!(step(&mut ladder, 1_000, &stuck, &th(), 0), Step::Flag(_)));
        assert_eq!(step(&mut ladder, 1_000, &stuck, &th(), 30_000), Step::Nothing, "already flagged");
        assert!(matches!(step(&mut ladder, 2_000, &stuck, &th(), 60_000), Step::Flag(_)), "another turn, another ladder");
        assert_eq!(step(&mut ladder, 2_000, &reading(1, 1), &th(), 90_000), Step::Nothing);
    }

    #[test]
    fn a_wait_lets_the_turn_be_flagged_again_only_at_the_doubled_threshold() {
        let mut ladder = Ladder::default();
        assert!(matches!(step(&mut ladder, 1, &reading(30, 25), &th(), 0), Step::Flag(_)));
        // The judge said it is fine to wait: the watcher clears the flag and counts the wait.
        ladder.flagged = false;
        ladder.waited += 1;
        assert_eq!(step(&mut ladder, 1, &reading(40, 35), &th(), 1), Step::Nothing, "not yet twice the silence");
        assert!(matches!(step(&mut ladder, 1, &reading(50, 41), &th(), 2), Step::Flag(_)));
    }

    #[test]
    fn a_turn_the_judge_let_wait_at_the_longest_threshold_is_not_flagged_again() {
        let mut ladder = Ladder { turn: 1, waited: MAX_DOUBLINGS, ..Ladder::default() };
        assert!(matches!(step(&mut ladder, 1, &reading(1_000, 900), &th(), 0), Step::Flag(_)), "looked at once at 16 times the threshold");
        ladder.flagged = false;
        ladder.waited += 1;
        assert_eq!(step(&mut ladder, 1, &reading(2_000, 1_900), &th(), 1), Step::Nothing, "and then left alone until it ends");
    }

    #[test]
    fn a_cancel_that_does_not_end_the_turn_is_given_up_on_once() {
        let mut ladder = Ladder { turn: 1, flagged: true, cancelled_at: Some(1_000), ..Ladder::default() };
        let r = reading(60, 60);
        assert_eq!(step(&mut ladder, 1, &r, &th(), 1_000 + CANCEL_GIVE_UP_MS - 1), Step::Nothing);
        assert_eq!(step(&mut ladder, 1, &r, &th(), 1_000 + CANCEL_GIVE_UP_MS), Step::GiveUp);
        assert_eq!(step(&mut ladder, 1, &r, &th(), 1_000 + 2 * CANCEL_GIVE_UP_MS), Step::Nothing, "told once");
    }

    #[test]
    fn only_drive_cancels_and_never_more_than_twice_an_hour() {
        let said = |v, why| Some((v, why));
        assert_eq!(after_look(said(Verdict::Waiting, "a build"), SupervisorMode::Drive, 0), Next::Wait("a build".into()));
        assert_eq!(after_look(said(Verdict::Continue, "hung"), SupervisorMode::Drive, 1), Next::Cancel("hung".into()));
        assert!(matches!(after_look(said(Verdict::Continue, "hung"), SupervisorMode::Drive, 2), Next::Stop(why) if why.contains("over to you")));
        assert_eq!(after_look(said(Verdict::Continue, "hung"), SupervisorMode::Steady, 0), Next::Leave("hung".into()));
        for v in [Verdict::NeedsUser, Verdict::Blocked, Verdict::Done] {
            assert_eq!(after_look(said(v, "ask"), SupervisorMode::Drive, 0), Next::Stop("ask".into()));
        }
        assert!(matches!(after_look(None, SupervisorMode::Drive, 0), Next::Leave(_)), "no verdict is never a cancel");
    }

    #[test]
    fn the_agent_is_told_what_happened_to_its_turn() {
        let e = th().assess(&Reading { tool: Some("Bash".into()), ..reading(90, 70) }, 0).unwrap();
        assert_eq!(
            cancelled_note(&e),
            "Your turn was cancelled (no output for 70 min while running Bash); take another approach or ask for help."
        );
    }
}
