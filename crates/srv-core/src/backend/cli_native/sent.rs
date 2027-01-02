// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The user turns srv writes to a CLI's stdin, by uuid.
//!
//! Launched with `--replay-user-messages`, the CLI echoes each user turn it is
//! given back on stdout as an `isReplay` frame carrying the uuid the turn came
//! with. The pane already records what it sent, so that echo is dropped; but the
//! CLI also marks frames of its own `isReplay` without the flag (a local
//! command's output such as `/compact`'s card), and those must stay. A uuid srv
//! put on a turn it wrote is the only thing that tells the two apart.
//!
//! The echo comes with the CLI's first answer, so it does not say when the CLI took a turn in. Its `command_lifecycle` frames
//! do: "queued" once it has read the line, and "started" when it takes the turn up. A turn that never started is lost when
//! the process ends, so its line is kept here until then ([`SentPrompts::take_unread`]). Not longer than it waits, or it would
//! come a second time: what the CLI had read when it says that it is idle does not wait.
//!
//! "started" does not say that a resumed session has the turn: in the first moments after it, it does not. So once srv has
//! decided to end the process with turns still to begin with ([`SentPrompts::end_for_unbegun`]), what it says of them no longer
//! counts, unless it has called a tool since, as then the turn has done something.
//!
//! A message with a disk copy (`reactive::queued_copy`) is done with only once the model has done something in the turn that
//! took it up, or that turn ended. Refused before that, or cut off with its process, it is given again.

use std::collections::{HashSet, VecDeque};
use std::sync::{Arc, Mutex, MutexGuard};

use serde_json::Value;

use crate::backend::blockcontroller::waiting_typed::take_from;
use crate::backend::message_origin::RecordOrigin;
use crate::backend::reactive::queued_copy::{QueuedCopy, Undelivered};

/// Turns remembered; far more than the CLI can be behind by.
const REMEMBERED: usize = 1024;

/// A turn the CLI has not said it began.
#[derive(Clone)]
pub struct Unread {
    uuid: String,
    /// As it was sent, without the uuid.
    pub line: String,
    pub record: RecordOrigin,
    pub expires_at_ms: Option<i64>,
    /// Its number in the controller's queue (`QueuedMessage::seq`).
    pub seq: u64,
    /// The CLI has it, and has said nothing of it but that.
    read: bool,
    /// The CLI took it up only after its end was decided.
    late: bool,
}

/// A turn written whose message has a disk copy still to be ended.
struct Owed {
    uuid: String,
    copy: QueuedCopy,
    /// The CLI took it up.
    begun: bool,
}

#[derive(Default)]
struct Sent {
    owed: VecDeque<Owed>,
    /// Written, and not echoed yet.
    uuids: VecDeque<String>,
    unread: VecDeque<Unread>,
    /// This CLI says when it begins a turn. One that doesn't has read nobody knows what.
    tells: bool,
    /// It has written something. Before that it is still starting, and has begun with nothing.
    wrote: bool,
    /// The turns given again after a process ended without beginning with them, by [`Unread::seq`].
    given_again: HashSet<u64>,
    /// What the person typed is going back to them: see [`SentPrompts::give_back`].
    going_back: bool,
    /// The process is being ended with turns still to begin with: what it says from now does not make one of them begun.
    ending: bool,
    /// The process was ended for a restart srv asked for: see [`SentPrompts::ended_for_restart`].
    restarted: bool,
    /// The process was asked to end: see [`SentPrompts::end_asked`].
    asked: bool,
    /// A turn is open, or about to be: what is written now joins it or waits behind it.
    open: bool,
    /// The program has begun a turn: it is past its start.
    began: bool,
    /// Copies ended while their turn may still run. Their mark goes with the turn.
    acted: Vec<QueuedCopy>,
}

impl Sent {
    fn unbegun(&self) -> bool {
        (self.tells || !self.wrote) && !self.unread.is_empty()
    }

    /// The CLI has taken up the turn `uuid`.
    fn begun(&mut self, uuid: &str) {
        if self.ending {
            if let Some(u) = self.unread.iter_mut().find(|u| u.uuid == uuid) {
                // Not taken up for its copy either: the next process gets it, unless a tool is called first.
                u.late = true;
                return;
            }
        } else {
            self.unread.retain(|u| u.uuid != uuid);
        }
        self.take_up(uuid);
    }

    /// The CLI is at the turn `uuid`: its copy ends with what the turn does.
    fn take_up(&mut self, uuid: &str) {
        self.began = true;
        self.open = true;
        self.owed.iter_mut().filter(|o| o.uuid == uuid).for_each(|o| {
            o.begun = true;
            o.copy.turn_began();
        });
    }

    /// Ends with `how`, and forgets, each copy whose turn the CLI has taken up. A CLI that does not say when it does has
    /// taken up all it was written, once it has written something itself.
    fn end_taken(&mut self, how: impl Fn(&QueuedCopy)) {
        let all = !self.tells && self.wrote;
        let acted = &mut self.acted;
        self.owed.retain(|o| {
            let taken = o.begun || all;
            if taken {
                how(&o.copy);
                acted.push(o.copy.clone());
            }
            !taken
        });
    }

    /// The turn is over: no stop from now on is about what it had.
    fn turn_over(&mut self) {
        self.acted.drain(..).for_each(|copy| copy.own_turn(false));
        self.open = false;
    }
}

#[derive(Clone, Default)]
pub struct SentPrompts(Arc<Mutex<Sent>>);

/// `line` with a uuid, its own if it has one. `None` for anything but a user turn.
fn with_uuid(line: &str) -> Option<(String, String)> {
    let Ok(Value::Object(mut turn)) = serde_json::from_str::<Value>(line) else { return None };
    if turn.get("type").and_then(Value::as_str) != Some("user") {
        return None;
    }
    let own = turn.get("uuid").and_then(Value::as_str).filter(|u| !u.is_empty()).map(str::to_string);
    let uuid = own.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    turn.insert("uuid".to_string(), Value::String(uuid.clone()));
    Some((serde_json::to_string(&Value::Object(turn)).ok()?, uuid))
}

impl SentPrompts {
    fn sent(&self) -> MutexGuard<'_, Sent> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn remember(&self, uuid: String) {
        let mut g = self.sent();
        if g.uuids.len() >= REMEMBERED {
            g.uuids.pop_front();
        }
        g.uuids.push_back(uuid);
    }

    /// `line`, about to be sent to the CLI: as it is to go, and kept until the CLI begins with it. Before it goes, as the CLI
    /// can be faster than its sender.
    pub fn keep(&self, line: &str, record: &RecordOrigin, expires_at_ms: Option<i64>, seq: u64) -> String {
        let Some((tagged, uuid)) = with_uuid(line) else { return line.to_string() };
        let mut g = self.sent();
        if g.unread.len() >= REMEMBERED {
            g.unread.pop_front();
        }
        // A turn is a message's own only with nothing in it or ahead of it at the write, and nothing written after.
        let alone = !g.open && g.unread.is_empty() && g.owed.is_empty();
        g.owed.iter().for_each(|o| o.copy.own_turn(false));
        g.acted.iter().for_each(|copy| copy.own_turn(false));
        g.open = true;
        if record.origin.copy.is_kept() {
            record.origin.copy.handed_over();
            record.origin.copy.own_turn(alone);
            g.owed.push_back(Owed { uuid: uuid.clone(), copy: record.origin.copy.clone(), begun: false });
        }
        g.unread.push_back(Unread { uuid, line: line.to_string(), record: record.clone(), expires_at_ms, seq, read: false, late: false });
        tagged
    }

    /// `tagged`, which [`Self::keep`] answered, was not sent after all.
    pub fn not_sent(&self, tagged: &str) {
        if let Some((_, uuid)) = with_uuid(tagged) {
            let mut g = self.sent();
            g.unread.retain(|u| u.uuid != uuid);
            g.owed.retain(|o| {
                let not_sent = o.uuid == uuid;
                if not_sent {
                    o.copy.taken_back();
                }
                !not_sent
            });
        }
    }

    /// The store for the next process: empty, but for what has been given again.
    pub fn successor(&self) -> SentPrompts {
        self.process_gone();
        let given_again = self.sent().given_again.clone();
        SentPrompts(Arc::new(Mutex::new(Sent { given_again, ..Sent::default() })))
    }

    /// Whether the turn `seq` has not been given again before. From now on it has.
    pub fn give_again_once(&self, seq: u64) -> bool {
        self.sent().given_again.insert(seq)
    }

    /// The turns `theirs` answers for are not to be given again, whatever becomes of the process that has them.
    pub fn forget(&self, theirs: impl Fn(&RecordOrigin) -> bool) {
        self.sent().unread.retain(|u| {
            let forgotten = theirs(&u.record);
            if forgotten {
                u.record.origin.copy.discarded();
            }
            !forgotten
        });
    }

    /// The model has said or done something: what was taken up has been acted on.
    pub fn worked(&self) {
        let mut g = self.sent();
        g.began = true;
        g.end_taken(QueuedCopy::written);
    }

    pub fn has_begun_a_turn(&self) -> bool {
        self.sent().began
    }

    /// The turn ended. `refused`: before doing anything, for the sign-in, the account or the API being unreachable.
    pub fn turn_ended(&self, refused: bool) {
        let mut g = self.sent();
        g.began = true;
        g.end_taken(|copy| if refused { copy.refused() } else { copy.written() });
        g.turn_over();
        // Written behind the turn that ended, and nothing else waits: the next turn is its own.
        if let (1, Some(next)) = (g.unread.len(), g.unread.front()) {
            g.owed.iter().filter(|o| o.uuid == next.uuid).for_each(|o| o.copy.own_turn(true));
        }
    }

    /// The person pressed Stop: what was taken up is in the conversation, and is not given again.
    pub fn stopped(&self) {
        let mut g = self.sent();
        // Stopped during its start: what it was given for that ends as stopped, or the hold would start it again. Said
        // first: a program not yet heard to report its turns is otherwise taken to have had all it was written.
        if !g.began {
            g.owed.drain(..).for_each(|o| o.copy.undelivered(Undelivered::Stopped));
        }
        g.end_taken(QueuedCopy::written);
        g.turn_over();
    }

    /// A job's interrupt of its run `run_id`. Before a turn has begun, what others were written goes back to the hold now:
    /// a stopped process is given nothing again. Later it is as for [`Self::stopped`].
    pub fn stopped_by_job(&self, run_id: &str) {
        let mut g = self.sent();
        if !g.began {
            g.owed.drain(..).for_each(|o| match o.copy.job_run().as_deref() == Some(run_id) {
                true => o.copy.undelivered(Undelivered::Stopped),
                false => o.copy.again(false),
            });
        }
        g.end_taken(QueuedCopy::written);
        g.turn_over();
    }

    /// The job runs whose message this holds, in the turn or behind it.
    pub fn job_runs(&self) -> Vec<String> {
        self.sent().owed.iter().filter_map(|o| o.copy.job_run()).collect()
    }

    /// A person stopped the agent: a job's message waiting behind the turn ends as stopped.
    pub fn stop_waiting_jobs(&self) {
        self.sent().owed.retain(|o| {
            let ends = !o.begun && o.copy.job_run().is_some();
            if ends {
                o.copy.undelivered(Undelivered::Stopped);
            }
            !ends
        });
    }

    /// The process is being ended because somebody, or AgentMux, asked: that is no failed try of what it has.
    pub fn end_asked(&self) {
        self.sent().asked = true;
    }

    /// The process is gone. What it had taken up and not acted on is given again, as a failed try if it ended by itself.
    /// What it never took up can run out of time again while it waits for the next one.
    pub fn process_gone(&self) {
        let mut g = self.sent();
        let counted = !(g.asked || g.restarted);
        g.end_taken(|copy| copy.again(counted));
        g.turn_over();
        // No turn is left to be its own: a stop now must not reach the next start. The next write decides anew.
        g.owed.iter().for_each(|o| {
            o.copy.own_turn(false);
            o.copy.taken_back();
        });
    }

    /// The process ended by itself and nothing follows it: what it was given and never began with goes to the hold, as a
    /// counted try. Its copy is over then, so a line queued again later is left out (`next_queued`).
    pub fn give_unbegun_to_hold(&self) {
        let mut g = self.sent();
        if !(g.asked || g.restarted) {
            g.owed.drain(..).for_each(|o| o.copy.again(true));
        }
    }

    /// The CLI threw the turn `uuid` away. Never taken up, its message goes back to the hold.
    pub fn cancelled(&self, uuid: &str) {
        self.sent().owed.retain(|o| o.uuid != uuid || o.begun);
        self.done_with(uuid);
    }

    /// The CLI says that it takes the turn `uuid` up.
    pub fn started(&self, uuid: &str) {
        self.read(uuid);
        let mut g = self.sent();
        g.tells = true;
        g.begun(uuid);
    }

    /// The CLI has called a tool. A turn it took up after its end was decided has then done something: it does not run again.
    pub fn acted(&self) {
        let mut g = self.sent();
        let late: Vec<String> = g.unread.iter().filter(|u| u.late).map(|u| u.uuid.clone()).collect();
        g.unread.retain(|u| !u.late);
        late.iter().for_each(|uuid| g.take_up(uuid));
    }

    /// The CLI says that it has answered the turn `uuid`, or that it threw it away.
    pub fn done_with(&self, uuid: &str) {
        self.read(uuid);
        let mut g = self.sent();
        g.tells = true;
        g.began = true;
        g.owed.iter_mut().filter(|o| o.uuid == uuid).for_each(|o| o.begun = true);
        g.unread.retain(|u| u.uuid != uuid);
    }

    /// The CLI says that it has the turn `uuid`, so also those written before.
    pub fn read(&self, uuid: &str) {
        let mut g = self.sent();
        if let Some(at) = g.unread.iter().position(|u| u.uuid == uuid) {
            g.unread.iter_mut().take(at + 1).for_each(|u| u.read = true);
        }
    }

    /// The CLI has written a line, whatever it says.
    pub fn wrote(&self) {
        self.sent().wrote = true;
    }

    /// The CLI says that it is idle: nothing it has read waits any more, whatever it said of it. A turn written since then, or
    /// just before, does.
    pub fn idle(&self) {
        let mut g = self.sent();
        if g.ending {
            return;
        }
        g.turn_over();
        let read: Vec<String> = g.unread.iter().filter(|u| u.read).map(|u| u.uuid.clone()).collect();
        g.unread.retain(|u| !u.read);
        // Nothing will say more of them, so their copies end here.
        g.owed.retain(|o| {
            let had = read.contains(&o.uuid);
            if had {
                o.copy.own_turn(false);
                o.copy.written();
            }
            !had
        });
    }

    /// What `wanted` answers for among the turns the CLI never began with, taken out into `taken`. Ask only when the process is
    /// gone: until then it can still begin with them.
    pub fn take_unread<W>(&self, taken: &mut Vec<W>, wanted: impl Fn(&Unread) -> Option<W>) {
        let mut g = self.sent();
        if g.tells || !g.wrote {
            take_from(&mut g.unread, taken, wanted);
        }
    }

    /// Whether there may be a turn for [`Self::take_unread`] once the process is gone.
    pub fn any_unread(&self) -> bool {
        !self.sent().unread.is_empty()
    }

    /// What the person typed is going back to them, the process about to be ended: what it has not begun with of theirs
    /// must not be begun with now.
    pub fn give_back(&self) {
        self.sent().going_back = true;
    }

    /// Whether [`Self::give_back`] was said and there is such a turn, `theirs`, still to begin with. If so the process is to be
    /// ended at once, and from now that it takes one up does not count.
    pub fn end_to_give_back(&self, theirs: impl Fn(&Unread) -> bool) -> bool {
        let mut g = self.sent();
        let waits = g.going_back && g.unbegun() && g.unread.iter().any(theirs);
        g.ending |= waits;
        waits
    }

    /// Whether there is a turn that [`Self::take_unread`] would find, as things stand.
    pub fn has_unbegun(&self) -> bool {
        self.sent().unbegun()
    }

    /// As [`Self::end_to_give_back`], for a process that another is to replace: whether there is a turn, anyone's, that it has
    /// not begun with and that the next one is to get.
    pub fn end_for_unbegun(&self) -> bool {
        let mut g = self.sent();
        let unbegun = g.unbegun();
        g.ending |= unbegun;
        g.restarted = true;
        unbegun
    }

    /// Whether this process was ended for a restart ([`Self::end_for_unbegun`]): what it had not begun with did not end it.
    pub fn ended_for_restart(&self) -> bool {
        self.sent().restarted
    }

    /// True, and forgotten, if `uuid` is a turn srv wrote.
    pub fn take(&self, uuid: &str) -> bool {
        let mut g = self.sent();
        match g.uuids.iter().position(|u| u == uuid) {
            Some(i) => {
                g.uuids.remove(i);
                g.begun(uuid);
                true
            }
            None => false,
        }
    }

    /// `line` as it is written to the CLI: a user turn gets a uuid (its own if it has
    /// one), remembered here. Anything else (a control response, text that is not
    /// JSON) is written as it is.
    pub fn tag(&self, line: &str) -> String {
        let Some((tagged, uuid)) = with_uuid(line) else { return line.to_string() };
        self.remember(uuid);
        tagged
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::message_origin::MessageOrigin;
    use serde_json::json;

    fn uuid_of(line: &str) -> String {
        serde_json::from_str::<Value>(line).unwrap()["uuid"].as_str().unwrap().to_string()
    }

    #[test]
    fn the_next_process_s_store_remembers_only_what_was_given_again() {
        let first = SentPrompts::default();
        kept(&first, "hello");
        assert!(first.give_again_once(7));
        let next = first.successor();
        assert!(!next.any_unread());
        assert!(!next.give_again_once(7), "it was, in the process before");
        assert!(next.give_again_once(8));
    }

    #[test]
    fn a_user_turn_gets_a_uuid_that_is_remembered_once() {
        let sent = SentPrompts::default();
        let tagged = sent.tag(r#"{"type":"user","message":{"role":"user","content":"hi"}}"#);
        let id = uuid_of(&tagged);
        assert!(sent.take(&id));
        assert!(!sent.take(&id), "an echo is dropped once");
        assert!(serde_json::from_str::<Value>(&tagged).unwrap()["message"]["content"] == "hi");
    }

    #[test]
    fn a_turn_that_has_a_uuid_keeps_it() {
        let sent = SentPrompts::default();
        let tagged = sent.tag(r#"{"type":"user","uuid":"own-1","message":{"role":"user","content":"hi"}}"#);
        assert_eq!(uuid_of(&tagged), "own-1");
        assert!(sent.take("own-1"));
    }

    #[test]
    fn control_responses_and_non_json_are_written_as_they_are() {
        let sent = SentPrompts::default();
        for line in [r#"{"type":"control_response","response":{"request_id":"r"}}"#, "not json", r#"[1,2]"#] {
            assert_eq!(sent.tag(line), line);
        }
        assert!(!sent.take(""));
    }

    #[test]
    fn a_uuid_srv_never_wrote_is_not_taken() {
        let sent = SentPrompts::default();
        sent.tag(r#"{"type":"user","message":{"role":"user","content":"hi"}}"#);
        assert!(!sent.take("the-clis-own-frame"));
    }

    #[test]
    fn the_oldest_are_forgotten_past_the_bound() {
        let sent = SentPrompts::default();
        for i in 0..REMEMBERED + 5 {
            sent.tag(&format!(r#"{{"type":"user","uuid":"u{i}","message":{{"role":"user","content":"x"}}}}"#));
        }
        assert!(!sent.take("u0"));
        assert!(sent.take(&format!("u{}", REMEMBERED + 4)));
    }

    fn kept(sent: &SentPrompts, text: &str) -> String {
        let line = json!({ "type": "user", "message": { "role": "user", "content": text } }).to_string();
        sent.keep(&line, &RecordOrigin::new(MessageOrigin::user()), None, 0)
    }

    fn unread(sent: &SentPrompts) -> Vec<String> {
        let mut lines = Vec::new();
        sent.take_unread(&mut lines, |u| Some(serde_json::from_str::<Value>(&u.line).unwrap()["message"]["content"].as_str().unwrap().to_string()));
        lines
    }

    /// A stop of a message's run ends a turn only when that turn is the message's own.
    #[test]
    fn a_turn_is_a_messages_own_only_with_nothing_else_in_it() {
        let written = |sent: &SentPrompts, kept: bool| {
            let (copy, ticket) = QueuedCopy::new();
            let mut origin = MessageOrigin::from_sender("an-agent");
            if kept {
                origin.copy = copy;
            }
            let line = json!({ "type": "user", "message": { "role": "user", "content": "x" } }).to_string();
            (uuid_of(&sent.keep(&line, &RecordOrigin::new(origin), None, 0)), ticket)
        };
        let own = |what: &dyn Fn(&SentPrompts, &str)| {
            let sent = SentPrompts::default();
            let (uuid, ticket) = written(&sent, true);
            what(&sent, &uuid);
            ticket.call_back()
        };
        assert!(own(&|_, _| {}), "alone, into an idle program");
        assert!(!own(&|s, _| s.process_gone()), "the process it was alone in is gone");
        // The CLI begins with a waiting message that has no copy: what is written then is behind it.
        let sent = SentPrompts::default();
        let (typed, _) = written(&sent, false);
        sent.turn_ended(false);
        sent.started(&typed);
        assert!(!written(&sent, true).1.call_back(), "behind one the CLI began with");
        assert!(own(&|s, uuid| {
            s.started(uuid);
            s.worked();
        }));
        assert!(!own(&|s, _| drop(written(s, false))), "another written before the program began with it");
        assert!(!own(&|s, uuid| {
            s.started(uuid);
            s.turn_ended(false);
        }), "its turn is over");

        let sent = SentPrompts::default();
        let (ahead, _) = written(&sent, false);
        sent.started(&ahead);
        let (_, behind) = written(&sent, true);
        assert!(!behind.call_back(), "behind another's turn");
        let sent = SentPrompts::default();
        let (ahead, _) = written(&sent, false);
        sent.started(&ahead);
        let (_, next) = written(&sent, true);
        sent.turn_ended(false);
        assert!(next.call_back(), "the turn ahead ended: the next is its own");
    }

    /// The signal alone (a job's time limit sends it too) leaves a waiting message; a person's stop ends a job's, no other.
    #[test]
    fn only_a_persons_stop_ends_a_jobs_waiting_message() {
        use crate::backend::reactive::queued_copy::{QueuedEnd, Undelivered};
        let sent = SentPrompts::default();
        sent.wrote();
        sent.started("the turn at work");
        let [job, other] = [true, false].map(|of_a_job| {
            let (copy, ticket) = QueuedCopy::new();
            if of_a_job {
                copy.set_job_run("run-1");
            }
            let mut origin = MessageOrigin::from_sender("a-sender");
            origin.copy = copy;
            let line = json!({ "type": "user", "message": { "role": "user", "content": "x" } }).to_string();
            let record = RecordOrigin::new(origin);
            sent.keep(&line, &record, None, 0);
            (ticket, record)
        });
        sent.stopped();
        assert_eq!((job.0.end(), other.0.end()), (None, None));
        assert_eq!(sent.job_runs(), ["run-1"]);
        sent.stop_waiting_jobs();
        assert_eq!(job.0.end(), Some(QueuedEnd::Undelivered(Undelivered::Stopped)));
        assert_eq!(other.0.end(), None);
    }

    /// A written turn keeps its message's copy until the model acts on it, or the turn ends; refused, or cut off with the
    /// process, it is given again.
    #[test]
    fn a_disk_copy_ends_by_what_became_of_the_turn() {
        use crate::backend::reactive::queued_copy::{CopyTicket, QueuedEnd};
        let written = |sent: &SentPrompts| -> (String, CopyTicket) {
            let (copy, ticket) = QueuedCopy::new();
            let mut origin = MessageOrigin::from_sender("an-agent");
            origin.copy = copy;
            let line = json!({ "type": "user", "message": { "role": "user", "content": "x" } }).to_string();
            (uuid_of(&sent.keep(&line, &RecordOrigin::new(origin), None, 0)), ticket)
        };
        let after = |begun: bool, what: &dyn Fn(&SentPrompts)| {
            let sent = SentPrompts::default();
            sent.wrote();
            let (uuid, ticket) = written(&sent);
            sent.read(&uuid);
            if begun {
                sent.started(&uuid);
            } else {
                sent.started("another");
            }
            what(&sent);
            ticket.end()
        };
        assert_eq!(after(true, &|_| {}), None, "taken up, nothing done yet");
        assert_eq!(after(true, &|s| s.worked()), Some(QueuedEnd::Written));
        assert_eq!(after(true, &|s| s.turn_ended(false)), Some(QueuedEnd::Written));
        assert_eq!(after(true, &|s| s.turn_ended(true)), Some(QueuedEnd::Refused));
        assert_eq!(after(true, &|s| s.process_gone()), Some(QueuedEnd::Again { counted: true }));
        assert_eq!(after(true, &|s| s.stopped()), Some(QueuedEnd::Written));
        let asked = |s: &SentPrompts| {
            s.end_asked();
            s.process_gone();
        };
        assert_eq!(after(true, &asked), Some(QueuedEnd::Again { counted: false }));

        // Never taken up when its process went: its time runs out again.
        let sent = SentPrompts::default();
        sent.wrote();
        let (_, ticket) = written(&sent);
        sent.started("another");
        ticket.set_deadline(1);
        ticket.expire(2);
        assert_eq!(ticket.end(), None, "the CLI has it");
        sent.process_gone();
        ticket.expire(2);
        assert_eq!(ticket.end(), Some(QueuedEnd::Lost));

        // Nor was one that could not be sent after all; its queue still holds it.
        let (copy, ticket) = QueuedCopy::new();
        let mut origin = MessageOrigin::from_sender("an-agent");
        origin.copy = copy;
        let queued = RecordOrigin::new(origin);
        let line = json!({ "type": "user", "message": { "role": "user", "content": "x" } }).to_string();
        let tagged = sent.keep(&line, &queued, None, 0);
        sent.not_sent(&tagged);
        ticket.set_deadline(1);
        ticket.expire(2);
        assert_eq!(ticket.end(), Some(QueuedEnd::Lost));
        assert_eq!(after(false, &|s| s.turn_ended(true)), None, "not the turn that was refused");
        assert_eq!(after(false, &|s| s.stopped()), None);
        assert_eq!(after(false, &|s| s.idle()), Some(QueuedEnd::Written), "read, and the CLI is idle again");
    }

    #[test]
    fn what_the_cli_never_began_with_is_there_once_in_its_order() {
        let sent = SentPrompts::default();
        let [first, _second, _third] = ["first", "second", "third"].map(|text| kept(&sent, text));
        sent.done_with(&uuid_of(&first));
        assert_eq!(unread(&sent), ["second", "third"]);
        assert!(unread(&sent).is_empty());
    }

    #[test]
    fn what_was_echoed_or_not_sent_is_not_unread() {
        let sent = SentPrompts::default();
        let [first, echoed, refused] = ["first", "echoed", "refused"].map(|text| kept(&sent, text));
        sent.done_with(&uuid_of(&first));
        assert_eq!(uuid_of(&sent.tag(&echoed)), uuid_of(&echoed));
        assert!(sent.take(&uuid_of(&echoed)));
        sent.not_sent(&refused);
        assert!(unread(&sent).is_empty());
    }

    #[test]
    fn once_the_cli_is_idle_only_what_it_had_not_read_waits() {
        let sent = SentPrompts::default();
        let [first, _silent, _strange, last, _just_written] = ["first", "silent", "strange", "last", "just written"].map(|text| kept(&sent, text));
        sent.done_with(&uuid_of(&first));
        // It said nothing of the two before this one, and of this one only that it has it.
        sent.read(&uuid_of(&last));
        sent.idle();
        assert_eq!(unread(&sent), ["just written"]);
    }

    #[test]
    fn what_is_begun_after_the_end_was_decided_is_still_unread_unless_a_tool_was_called_since() {
        for (to_give_back, tool) in [(false, false), (false, true), (true, false), (true, true)] {
            let sent = SentPrompts::default();
            let [first, second, third, answered, waits] = ["first", "second", "third", "answered", "waits"].map(|text| kept(&sent, text));
            sent.started(&uuid_of(&first));
            if to_give_back {
                sent.give_back();
                assert!(sent.end_to_give_back(|_| true));
            } else {
                assert!(sent.end_for_unbegun());
            }
            sent.started(&uuid_of(&second));
            sent.tag(&third);
            assert!(sent.take(&uuid_of(&third)), "its echo is dropped all the same");
            sent.done_with(&uuid_of(&answered));
            sent.read(&uuid_of(&waits));
            sent.idle();
            if tool {
                sent.acted();
            }
            let left: &[&str] = if tool { &["waits"] } else { &["second", "third", "waits"] };
            assert_eq!(unread(&sent), left, "to give back {to_give_back}, tool {tool}");
        }
    }

    #[test]
    fn what_was_begun_before_the_end_was_decided_is_not_unread() {
        let sent = SentPrompts::default();
        let first = kept(&sent, "first");
        sent.started(&uuid_of(&first));
        assert!(!sent.end_for_unbegun(), "nothing waits");
        let second = kept(&sent, "second");
        sent.started(&uuid_of(&second));
        assert!(unread(&sent).is_empty());
    }

    #[test]
    fn a_cli_that_does_not_tell_when_it_begins_leaves_nothing_unread() {
        let sent = SentPrompts::default();
        kept(&sent, "first");
        sent.wrote();
        assert!(unread(&sent).is_empty());
    }

    #[test]
    fn a_cli_that_has_written_nothing_yet_has_begun_with_nothing() {
        let sent = SentPrompts::default();
        kept(&sent, "first");
        assert_eq!(unread(&sent), ["first"]);
        assert!(unread(&sent).is_empty(), "once");
    }
}
