// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The messages that wait to go to a harness as one prompt (ACP takes one prompt at a time; Muse none before its session is
//! open). They are joined when they are sent, and until then each keeps who sent it, so that the person's own words can go back
//! to the message box and another agent's can follow the agent to another pane.

use super::waiting_others::WaitingOther;
use super::waiting_typed::typed_words;
use crate::backend::message_origin::RecordOrigin;

#[derive(Clone, Debug, PartialEq, Eq)]
struct Part {
    text: String,
    record: Option<RecordOrigin>,
}

/// One message or more, never none.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WaitingPrompt {
    /// The parts as one prompt.
    joined: String,
    parts: Vec<Part>,
}

impl WaitingPrompt {
    pub(super) fn new(text: String, record: Option<RecordOrigin>) -> Self {
        Self { joined: text.clone(), parts: vec![Part { text, record }] }
    }

    fn of_parts(parts: Vec<Part>) -> Option<Self> {
        let joined = parts.iter().map(|p| p.text.as_str()).collect::<Vec<_>>().join("\n\n");
        (!parts.is_empty()).then_some(Self { joined, parts })
    }

    /// A queue holds these now, for a process already started, and will say when it writes them
    /// (`reactive::queued_copy`). Dropped unwritten, that was a failed try: a process that keeps dying is not started
    /// again at once.
    pub(super) fn queued(&self) {
        self.parts.iter().filter_map(|p| p.record.as_ref()).for_each(|r| r.origin.copy.turn_began());
    }

    /// Whether any of them has a disk copy.
    pub(super) fn is_kept(&self) -> bool {
        self.parts.iter().any(|p| p.record.as_ref().is_some_and(|r| r.origin.copy.is_kept()))
    }

    /// The messages of `waiting` that have a disk copy (another sender's): what a stop keeps.
    pub(super) fn with_disk_copy(mut waiting: Option<Self>) -> Option<Self> {
        Self::take(&mut waiting, |p| (!p.record.as_ref().is_some_and(|r| r.origin.copy.is_kept())).then_some(()));
        waiting
    }

    /// Drop what another person under one of `person_ids` sent; its disk copy goes too. How many were dropped.
    pub(super) fn drop_from(waiting: &mut Option<Self>, person_ids: &[String]) -> usize {
        Self::take(waiting, |p| p.record.as_ref().filter(|r| r.from_other_person_in(person_ids)).map(|r| r.origin.copy.discarded())).len()
    }

    /// Leave out what is over (stopped, expired, given up) before the rest goes to the agent.
    pub(super) fn drop_over(waiting: &mut Option<Self>) {
        Self::take(waiting, |p| p.record.as_ref().is_some_and(|r| r.origin.copy.is_over()).then_some(()));
    }

    /// They are written to the agent's process.
    pub(super) fn written(&self) {
        self.parts.iter().filter_map(|p| p.record.as_ref()).for_each(|r| r.origin.copy.written());
    }

    /// `earlier`, when something waits already, with `self` behind it.
    pub(super) fn behind(self, earlier: Option<Self>) -> Self {
        let Some(mut all) = earlier else { return self };
        all.joined = format!("{}\n\n{}", all.joined, self.joined);
        all.parts.extend(self.parts);
        all
    }

    /// Where the whole prompt came from: known only when every message in it came from there.
    pub(super) fn source(&self) -> Option<&RecordOrigin> {
        let first = self.parts.first()?.record.as_ref()?;
        self.parts.iter().all(|p| p.record.as_ref() == Some(first)).then_some(first)
    }

    /// Take the messages `wanted` answers for out of `waiting`, which is `None` once nothing is left.
    fn take<W>(waiting: &mut Option<Self>, wanted: impl Fn(&Part) -> Option<W>) -> Vec<W> {
        let (mut taken, mut left) = (Vec::new(), Vec::new());
        for part in waiting.take().map(|w| w.parts).unwrap_or_default() {
            match wanted(&part) {
                Some(found) => taken.push(found),
                None => left.push(part),
            }
        }
        *waiting = Self::of_parts(left);
        taken
    }

    /// `Controller::take_waiting_typed` of a controller that keeps its queue as `waiting`.
    pub(super) fn take_typed(waiting: &mut Option<Self>) -> Vec<String> {
        // Without a record it can't be told whose a text of several messages is.
        Self::take(waiting, |p| p.record.as_ref().and_then(|r| typed_words(&p.text, &r.notes, Some(&r.origin))))
    }

    /// `Controller::take_waiting_others`; `recorded`: the transcript has what waits already.
    pub(super) fn take_others(waiting: &mut Option<Self>, recorded: bool) -> Vec<WaitingOther> {
        Self::take(waiting, |p| WaitingOther::of(&p.text, p.record.as_ref(), recorded))
    }
}

impl std::ops::Deref for WaitingPrompt {
    type Target = str;
    fn deref(&self) -> &str {
        &self.joined
    }
}

impl std::fmt::Display for WaitingPrompt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.joined)
    }
}

impl From<String> for WaitingPrompt {
    fn from(text: String) -> Self {
        Self::new(text, None)
    }
}

#[cfg(test)]
#[path = "waiting_prompt_tests.rs"]
mod tests;
