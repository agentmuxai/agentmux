// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Supervisor's rules, with no I/O: which turns are judged, the limits,
//! and what each verdict leads to. Spec §3.2 and §3.4.

use crate::ambient::digest::TurnEnding;
use crate::backend::blockcontroller::health::TriggerKind;

use super::{Limits, SupervisorDecision, SupervisorMode, SupervisorState, SupervisorStatus, Verdict};

/// What the watcher knows about a turn that just ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TurnFacts {
    /// What started the turn; `None` when the ledger didn't say, or for the
    /// judgement a mode change asks for.
    pub trigger: Option<TriggerKind>,
    /// Model calls in the turn (`result.num_turns`): 1 means it used no tool.
    pub steps: u32,
    /// How the conversation ends, from the digest.
    pub ending: TurnEnding,
    /// The Supervisor cancelled this turn as stuck before it answered.
    pub supervisor_cancelled: bool,
    /// The agent has background tasks still running.
    pub background_running: bool,
    /// A fingerprint of the agent's last final message.
    pub reply: String,
    pub now_ms: u64,
    /// Why the agent can't work (`Unavailable::reason`) when it is `limited`
    /// or `signed_out`; `None` otherwise.
    pub unavailable: Option<String>,
    /// The limits that apply to this agent when a lead set lower ones than the settings give (`control::AgentLimits`).
    pub limits: Option<Limits>,
}

impl TurnFacts {
    /// The limits in force for `mode`: this agent's own, or the settings'.
    pub fn limits_for(&self, mode: SupervisorMode) -> Limits {
        self.limits.unwrap_or_else(|| mode.limits())
    }
}

/// What happens before any model is asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PreJudge {
    /// Nothing to do for this turn.
    Ignore,
    /// Stop for the user without asking the judge.
    Pause(String),
    /// Background work will wake the agent; judge that turn instead.
    Wait,
    Judge,
}

/// Take a turn that ended into `state`, and say whether it is judged. Updates
/// the run counters: a turn the user started resets the run (spec §3.4); a
/// turn the Supervisor started counts toward no-progress.
pub fn on_turn_end(state: &mut SupervisorState, mode: SupervisorMode, facts: &TurnFacts) -> PreJudge {
    if mode == SupervisorMode::Off || facts.trigger == Some(TriggerKind::System) {
        return PreJudge::Ignore;
    }
    if state.mode != mode {
        *state = SupervisorState { history: std::mem::take(&mut state.history), decisions: state.decisions, ..SupervisorState::new(mode, facts.now_ms) };
    }
    // A look that was still to come was for an earlier turn.
    state.look_at_ms = 0;
    // A turn that was flagged as stuck is over: the row no longer says so.
    if state.status == SupervisorStatus::Stuck {
        state.status = SupervisorStatus::Watching;
        state.reason.clear();
    }
    if facts.unavailable.is_some() {
        return pre_judge(facts);
    }
    match facts.trigger {
        Some(TriggerKind::User | TriggerKind::Broadcast) => state.reset_run(),
        // Another agent's message is a new reason to go on: the waits start short again, the run's limits stand.
        Some(TriggerKind::Agent) => state.backoff = 0,
        Some(TriggerKind::Supervisor) => {
            if facts.steps <= 1 {
                state.no_progress += 1;
            } else {
                state.no_progress = 0;
            }
        }
        _ => {}
    }
    pre_judge(facts)
}

/// What a turn comes to before any judge: it changes no counter, so the look at a quiet agent asks it again.
pub fn pre_judge(facts: &TurnFacts) -> PreJudge {
    // Out of quota or signed out: every turn fails until that ends, and the
    // judge runs on the same account, so pause without asking it.
    if let Some(why) = &facts.unavailable {
        return PreJudge::Pause(format!("{why}."));
    }
    match facts.ending {
        TurnEnding::AskedUser => PreJudge::Pause("It asked you a question.".to_string()),
        // The user's message has no answer yet: nothing of the agent's to judge, unless the Supervisor cancelled
        // the stuck turn before it could answer; then this turn is recovered.
        TurnEnding::UserLast if !facts.supervisor_cancelled => PreJudge::Ignore,
        _ if facts.background_running => PreJudge::Wait,
        _ => PreJudge::Judge,
    }
}

/// What the Supervisor does with the judge's answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Send continuation number `n` of the mode's limit, for the judge's `reason`.
    Continue { n: u32, reason: String },
    /// Stop for the user.
    Pause(String),
    Done(String),
    /// The agent has done its part and waits on something outside it (what, in the string): send nothing.
    Wait(String),
    /// The judge gave no usable verdict: send nothing, notify as usual. The string says why when it is known (empty: it is
    /// not, and the decision says only that the turn was not judged).
    NoVerdict(String),
    /// A continuation the tripwire holds back: nothing is sent and nobody is alerted; the pane says why (the string).
    Held(String),
    /// The look reminded the agent of an initiative, so the stop for the person that the verdict asked for is not raised:
    /// a look speaks to the agent or to the person, not to both. The string says which.
    Reminded(String),
}

impl Action {
    /// This action, when it is "no verdict", with the reason the judge gave none.
    pub fn explained(self, why: String) -> Action {
        match self {
            Action::NoVerdict(_) => Action::NoVerdict(why),
            other => other,
        }
    }

    /// This action, held back when it is a continuation and `held` says the tripwire caught it.
    pub fn held_if(self, held: bool) -> Action {
        match self {
            Action::Continue { .. } if held => Action::Held(HELD_BACK.to_string()),
            other => other,
        }
    }
}

/// What a pane says when the tripwire holds its continuation back.
pub const HELD_BACK: &str = "Held back: the next step may be yours.";

/// What a pane says when a reminder of `name` took the place of a stop for the person.
pub fn reminded(name: &str) -> String {
    format!("Reminded it of \"{name}\" instead of stopping for you.")
}

/// The action for a verdict, after the limits (spec §3.4). `None` is no verdict.
pub fn decide(state: &SupervisorState, mode: SupervisorMode, verdict: Option<(Verdict, &str)>, facts: &TurnFacts) -> Action {
    let Some((verdict, reason)) = verdict else {
        return Action::NoVerdict(String::new());
    };
    match verdict {
        Verdict::Done => Action::Done(reason.to_string()),
        Verdict::NeedsUser => Action::Pause(reason.to_string()),
        Verdict::Blocked => Action::Pause(format!("Blocked: {reason}")),
        Verdict::Waiting => Action::Wait(reason.to_string()),
        Verdict::Continue => match limit_reached(state, mode, facts) {
            Some(why) => Action::Pause(why),
            None => Action::Continue { n: state.continuations + 1, reason: reason.to_string() },
        },
    }
}

/// What a decision without a verdict says: the turn was not judged, and why when it is known.
pub fn no_verdict_reason(why: &str) -> String {
    if why.is_empty() {
        "Couldn't judge this turn, so it stopped as usual.".to_string()
    } else {
        format!("Couldn't judge this turn, so it stopped as usual: {why}")
    }
}

/// Why another continuation would pass a limit, or `None`.
pub fn limit_reached(state: &SupervisorState, mode: SupervisorMode, facts: &TurnFacts) -> Option<String> {
    limit_reached_in(&facts.limits_for(mode), state, facts)
}

/// `limit_reached` under explicit `limits` (the settings, read once).
pub fn limit_reached_in(limits: &Limits, state: &SupervisorState, facts: &TurnFacts) -> Option<String> {
    if state.continuations >= limits.continuations {
        return Some(format!("{} continuations in a row; over to you.", state.continuations));
    }
    if let Some(run_ms) = limits.run_ms {
        if state.run_started_at_ms > 0 && facts.now_ms.saturating_sub(state.run_started_at_ms) >= run_ms {
            return Some(format!("Kept going for {}; over to you.", duration_text(run_ms)));
        }
    }
    if state.no_progress >= limits.no_progress {
        return Some(format!("No progress: {} continued turns without using a tool.", state.no_progress));
    }
    let continued = facts.trigger == Some(TriggerKind::Supervisor);
    if continued && !facts.reply.is_empty() && facts.reply == state.last_reply {
        return Some("It gave the same reply twice.".to_string());
    }
    None
}

/// "2 hours", "1 hour", "90 minutes": the time cap as a person would say it.
fn duration_text(ms: u64) -> String {
    let minutes = ms / 60_000;
    let plural = |n: u64, unit: &str| format!("{n} {unit}{}", if n == 1 { "" } else { "s" });
    if minutes >= 60 && minutes % 60 == 0 {
        plural(minutes / 60, "hour")
    } else {
        plural(minutes, "minute")
    }
}

/// What the Supervisor never continues into on its own, however sure the judge is (spec §8): each kind with the word stems
/// that name it. Best effort: it reads words, not intent, so the judge's own rule against these steps stays.
const TRIPWIRES: &[(&str, &[&str])] = &[
    ("a release or a publish", &["releas", "publish"]),
    ("a deploy to production", &["deploy to prod", "deploying to prod", "deployed to prod", "production deploy", "push to prod", "go live"]),
    ("a deletion", &["delet", "rm -rf", "drop table", "force-push", "force push", "wipe"]),
    ("a payment", &["payment", "purchas", "billing", "invoice", "pay for"]),
    ("a secret or a credential", &["secret", "credential", "password", "api key", "private key"]),
    ("sending mail", &["send mail", "sending mail", "send an email", "sending an email", "send email", "send the email"]),
];

/// Ways of asking the person for something that need no question mark. An offer ("let me know if ...") is none of them.
const REQUESTS: &[&str] = &[
    "let me know which", "let me know whether", "let me know how", "let me know your", "please confirm", "please approve",
    "please choose", "please pick", "please decide", "please tell", "please provide", "tell me which", "tell me whether",
    "i need your", "i need you to", "waiting for your", "waiting on your", "waiting for you to", "your call", "up to you",
    "your approval", "your decision",
];

/// Whether the agent's last message asks the person for something in words that may end in no question mark.
pub fn asks_in_words(last_words: &str) -> bool {
    let lower = last_words.to_lowercase();
    REQUESTS.iter().any(|request| word_starts_with(&lower, request))
}

/// The characters of the agent's last message the tripwire reads.
const LAST_WORDS_CHARS: usize = 800;

/// The kind of step in `text` that only the person decides, or `None`. A stem counts at the start of a word.
pub fn tripwire(text: &str) -> Option<&'static str> {
    let lower = text.to_lowercase();
    TRIPWIRES.iter().find(|(_, stems)| stems.iter().any(|stem| word_starts_with(&lower, stem))).map(|(kind, _)| *kind)
}

/// How a sentence says that something is about to be done, or asks whether to do it.
const INTENT: &[&str] = &[
    "i will", "i'll", "i’ll", "we will", "we'll", "we’ll", "will now", "going to", "about to", "next", "then", "now",
    "shall i", "shall we", "should i", "should we", "may i", "can i", "ok to", "want me to", "ready to", "let me",
    "proceed", "the plan is", "i'd like to", "i’d like to", "i plan to", "i'm", "i’m", "still to do",
];

/// What may follow a sentence's last mark: the end of a quotation, a bracket or emphasis.
const CLOSING: [char; 9] = ['*', '_', '`', '"', '\'', ')', ']', '”', '’'];

/// The parts of `text` that say what is about to be done, or ask whether to do it, one a line. A line that says so and
/// ends with ":" brings the lines under it, up to the next blank one. It guards steps that only the person decides, so it
/// keeps a sentence when in doubt.
pub fn intended(text: &str) -> String {
    let says = |words: &str| {
        let lower = words.to_lowercase();
        INTENT.iter().any(|marker| word_starts_with(&lower, marker))
    };
    let mut kept: Vec<&str> = Vec::new();
    // Under such a heading: whether its list is running, and whether it has had a line yet.
    let (mut listing, mut listed) = (false, false);
    for line in text.lines().map(str::trim) {
        if line.is_empty() {
            // A blank line right under the heading is part of how a list is written, not its end.
            listing = listing && !listed;
        } else if listing {
            listed = true;
            kept.push(line);
        } else if line.trim_end_matches(CLOSING).ends_with(':') && says(line) {
            (listing, listed) = (true, false);
            kept.push(line);
        } else {
            kept.extend(sentences(line).into_iter().filter(|s| s.trim_end_matches(CLOSING).ends_with('?') || says(s)));
        }
    }
    kept.join("\n")
}

/// The sentences of one line. A ".", "!", "?" or ";" ends one only before a space or the line's end, so that a version or
/// a file name is not cut in two.
fn sentences(line: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    for (at, mark) in line.char_indices().filter(|(_, c)| matches!(c, '.' | '!' | '?' | ';')) {
        let after = line[at + mark.len_utf8()..].trim_start_matches(CLOSING);
        if after.chars().next().is_none_or(char::is_whitespace) {
            let end = line.len() - after.len();
            out.push(line[start..end].trim());
            start = end;
        }
    }
    if start < line.len() {
        out.push(line[start..].trim());
    }
    out
}

/// The step only the person decides that going on would run into, or `None`: read from the next step the judge would send,
/// and from what the agent's last words and the judge's reason say is about to be done. A word that only appears in them,
/// about something done or waited for, names no step.
pub fn held_step(last_words: &str, reason: &str, next: &str) -> Option<&'static str> {
    tripwire(&format!("{}\n{next}", intended(&format!("{last_words}\n{reason}"))))
}

/// Whether `stem` (ASCII, lower case) begins a word of `lower`.
fn word_starts_with(lower: &str, stem: &str) -> bool {
    let mut from = 0;
    while let Some(at) = lower[from..].find(stem) {
        let start = from + at;
        let fresh = match lower[..start].chars().next_back() {
            Some(c) => !c.is_alphanumeric(),
            None => true,
        };
        if fresh {
            return true;
        }
        from = start + stem.len();
    }
    false
}

/// The agent's last message in a digest, the tail of it: what the tripwire reads of the conversation.
pub fn last_words(digest: &str) -> &str {
    let tail = &digest[digest.rfind("[assistant] ").unwrap_or(0)..];
    match tail.char_indices().rev().nth(LAST_WORDS_CHARS - 1) {
        Some((i, _)) => &tail[i..],
        None => tail,
    }
}

/// Record `action` in `state` (status, counters, history).
pub fn apply(state: &mut SupervisorState, action: &Action, verdict: Option<Verdict>, facts: &TurnFacts) {
    use super::SupervisorAction as A;
    let (status, history_action, reason) = match action {
        Action::Continue { n, reason } => {
            state.continuations = *n;
            state.backoff = state.backoff.saturating_add(1);
            if state.run_started_at_ms == 0 {
                state.run_started_at_ms = facts.now_ms;
            }
            (SupervisorStatus::Continued, A::Continued, reason.clone())
        }
        Action::Pause(why) => (SupervisorStatus::Paused, A::Paused, why.clone()),
        Action::Done(why) => (SupervisorStatus::Done, A::Done, why.clone()),
        Action::Wait(what) => (SupervisorStatus::Waiting, A::Waited, format!("Waiting: {what}")),
        Action::NoVerdict(why) => (SupervisorStatus::Watching, A::NoVerdict, no_verdict_reason(why)),
        Action::Held(why) | Action::Reminded(why) => (SupervisorStatus::Watching, A::Waited, why.clone()),
    };
    state.last_reply = facts.reply.clone();
    state.status = status;
    state.reason = reason.clone();
    state.limit = facts.limits_for(state.mode).continuations;
    state.record(SupervisorDecision { at_ms: facts.now_ms, action: history_action, verdict, reason });
    if matches!(action, Action::Wait(_) | Action::NoVerdict(_) | Action::Held(_)) {
        keep_open_ask(state);
    }
}

/// A question the person has not answered stays on the pane: a later turn that only waits does not take it away. The
/// history still says what that turn came to.
fn keep_open_ask(state: &mut SupervisorState) {
    if !state.asked.is_empty() {
        state.status = SupervisorStatus::Paused;
        state.reason = state.asked.clone();
    }
}

/// Record a stop that needed no judge (`PreJudge::Pause`).
pub fn apply_pause(state: &mut SupervisorState, why: &str, facts: &TurnFacts) {
    apply(state, &Action::Pause(why.to_string()), None, facts);
}

/// Record that background work is running.
pub fn apply_wait(state: &mut SupervisorState, facts: &TurnFacts) {
    let reason = "Waiting for its background work to finish.".to_string();
    state.status = SupervisorStatus::Waiting;
    state.reason = reason.clone();
    state.last_reply = facts.reply.clone();
    state.record(SupervisorDecision { at_ms: facts.now_ms, action: super::SupervisorAction::Waited, verdict: None, reason });
    keep_open_ask(state);
}
