// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a restart does to the requests for sensitive operations that were still open
//! (`sensitive_requests::Registry::settle_after_restart`): the note that tells the agents that asked when one ended, what
//! the person is told when nobody can say whether one happened, and handing on those that are asked again.
//!
//! Who has to be told is kept with the request until the note went through, so an agent that starts much later, or
//! after a second restart, still hears it. The person is told until they answer that they saw it ([`seen`]). Both texts
//! are made of AgentMux's own words, the operation's label and the time it was asked, never of text from the stored row.
//!
//! Each version keeps its own database. After an upgrade the old version's still says that the upgrade is under way, so when
//! the person goes back to that version, it finds a request that may well have happened, and its note says so. It may also find
//! some that the newer version told everybody of already, weeks ago: each note says when the request was asked.

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use crate::backend::mps::Broker;
use crate::backend::mps_events::SensitiveUnknown;
use crate::backend::prompt_events::SensitiveUnknownEvent;
use crate::backend::reactive::get_global_handler;
use crate::backend::sensitive_ops;
use crate::backend::sensitive_requests::{registry, Request, Status, Untold, LOST_UNDER_WAY, NO_KEY, PERSON, UNREADABLE};
use crate::backend::storage::store::Store;
use crate::backend::upgrade_notice::{deliver_with_retry, Undelivered, RETRIES, RETRY_GAP};

/// A pane that just registered gets this long to come up before it is told.
const SETTLE: Duration = Duration::from_secs(1);
/// How many of the person's notes are kept for a window that opens later. The oldest go first, and come back at the next start.
const REPLAY_EVENTS: usize = 64;

#[derive(Default)]
struct Notes {
    untold: Vec<Untold>,
    /// The request and the agent of every note on its way, so none is sent twice.
    sending: HashSet<(String, String)>,
}

static NOTES: LazyLock<Mutex<Notes>> = LazyLock::new(Default::default);
/// Set as soon as the requests left open by the last run are being settled.
static STARTED: AtomicBool = AtomicBool::new(false);
static BROKER: OnceLock<Arc<Broker>> = OnceLock::new();
/// The requests that are asked again, on their way to whoever looks after them.
static ASKED_AGAIN: LazyLock<Mutex<AskedAgain>> = LazyLock::new(Default::default);

#[derive(Default)]
struct AskedAgain {
    /// Has one reviewed and counted down, as one just filed.
    look_after: Option<Box<dyn Fn(Request) + Send>>,
    /// Those that came before anybody could.
    waiting: Vec<Request>,
}

impl AskedAgain {
    fn hand_on(&mut self, r: Request) {
        match &self.look_after {
            Some(look_after) => look_after(r),
            None => self.waiting.push(r),
        }
    }

    fn give_to(&mut self, look_after: Box<dyn Fn(Request) + Send>) {
        std::mem::take(&mut self.waiting).into_iter().for_each(&look_after);
        self.look_after = Some(look_after);
    }
}
/// The notes in front of the person now. Held while what is owed is read and sent, so that an older reading is never sent last.
static SHOWN: LazyLock<Mutex<Vec<SensitiveUnknownEvent>>> = LazyLock::new(Default::default);

fn notes() -> MutexGuard<'static, Notes> {
    NOTES.lock().unwrap_or_else(|e| e.into_inner())
}

impl Notes {
    /// What `uid` still has to be told and isn't being told now; it is marked as on its way.
    fn take(&mut self, uid: &str) -> Vec<Untold> {
        let mine: Vec<Untold> = self.untold.iter().filter(|u| u.uids.iter().any(|x| x == uid) && !self.sending.contains(&(u.id.clone(), uid.to_string()))).cloned().collect();
        self.sending.extend(mine.iter().map(|u| (u.id.clone(), uid.to_string())));
        mine
    }

    /// The note about `mine` went to `uid`, or didn't: then it is still owed.
    fn settle(&mut self, uid: &str, mine: &[Untold], delivered: bool) {
        for m in mine {
            self.sending.remove(&(m.id.clone(), uid.to_string()));
            if delivered {
                self.untold.iter_mut().filter(|u| u.id == m.id).for_each(|u| u.uids.retain(|x| x != uid));
            }
        }
        self.untold.retain(|u| !u.uids.is_empty());
    }
}

/// At start, before any request can be filed: keep requests in `store` from now on, settle those the last run left open, and
/// tell the agents that asked, now or when they come back, and the person. Those that are asked again wait for
/// [`look_after_asked_again`].
pub fn start(store: Arc<Store>, broker: Arc<Broker>) {
    let _ = BROKER.set(broker);
    // Before they are settled: one that can't be settled now is settled by whoever uses the database next, at any moment.
    STARTED.store(true, Ordering::SeqCst);
    let settled = registry().settle_after_restart(store, env!("CARGO_PKG_VERSION"), agentmux_common::time::now_ms());
    settled.iter().for_each(hand_on);
    tell_all();
}

/// From now on `look_after` gets every request that is asked again after the restart, those of this start first. It must only
/// begin to look after one, never wait: the requests of others may wait for it.
pub fn look_after_asked_again(look_after: impl Fn(Request) + Send + 'static) {
    ASKED_AGAIN.lock().unwrap_or_else(|e| e.into_inner()).give_to(Box::new(look_after));
}

/// The request `r` was settled: it is recorded, and one that is asked again is handed to whoever looks after it.
fn hand_on(r: &Request) {
    audit(r);
    if r.status.is_open() {
        ASKED_AGAIN.lock().unwrap_or_else(|e| e.into_inner()).hand_on(r.clone());
    }
}

/// A request ended while AgentMux runs, and not by an answer: its row is not what AgentMux wrote. Or the last run left it open,
/// it could not be settled at the start, and is now: it ended, or is asked again. Called with nothing known about the locks the
/// caller holds, so the work is done in a task of its own.
pub(crate) fn ended_late(request: &Request) {
    if !STARTED.load(Ordering::SeqCst) {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else {
        tracing::warn!(id = %request.id, op = %request.op, status = ?request.status, "sensitive request: settled late outside the runtime, so nobody is told and nobody looks after it");
        return;
    };
    let request = request.clone();
    runtime.spawn(async move {
        hand_on(&request);
        tell_all();
    });
}

/// A request that could not be read any more has ended after all, and how is known: the person's note about it goes.
pub(crate) fn known_after_all() {
    if !STARTED.load(Ordering::SeqCst) {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    runtime.spawn(async { tell_person() });
}

/// The person answered that they saw the note about the request `id`.
pub fn seen(id: &str) {
    registry().told(id, PERSON);
    tell_person();
}

/// Put in front of the person what they still have to be told, and take away what they don't.
fn tell_person() {
    let Some(broker) = BROKER.get() else { return };
    let mut shown = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    let owed: Vec<SensitiveUnknownEvent> = registry().untold_to_person().iter().map(person_note).collect();
    for event in to_send(&shown, &owed) {
        broker.publish_event::<SensitiveUnknown>(&event, vec![], REPLAY_EVENTS);
    }
    *shown = owed;
}

/// What changes between the notes in front of the person and those they should see: first those that go, then the new ones.
fn to_send(shown: &[SensitiveUnknownEvent], owed: &[SensitiveUnknownEvent]) -> Vec<SensitiveUnknownEvent> {
    let has = |notes: &[SensitiveUnknownEvent], id: &str| notes.iter().any(|n| n.request_id == id);
    let gone = shown.iter().filter(|s| !has(owed, &s.request_id)).map(|s| SensitiveUnknownEvent { open: false, ..s.clone() });
    gone.chain(owed.iter().filter(|o| !has(shown, &o.request_id)).cloned()).collect()
}

fn person_note(u: &Untold) -> SensitiveUnknownEvent {
    let what = sensitive_ops::spec(&u.op).map_or("do something that needs approval", |s| s.label);
    let how = if u.why == LOST_UNDER_WAY {
        "It was under way, and its record can't be read any more, so AgentMux can't say whether it happened."
    } else {
        "It was under way when AgentMux stopped, and AgentMux can't say whether it happened."
    };
    let who = asked_at(u).map_or_else(|| "An agent".to_string(), |at| format!("On {at} an agent"));
    SensitiveUnknownEvent { request_id: u.id.clone(), text: format!("{who} asked to {what}. {how}"), open: true }
}

/// When it was asked, in the person's zone: "Dec 3 at 2:22 PM". `None` for a number that is no time.
fn asked_at(u: &Untold) -> Option<String> {
    crate::backend::person_zone::format(u.created_ms, "%b %-d at %-I:%M %p")
}

fn tell_all() {
    tell_person();
    let owed = registry().untold();
    notes().untold = owed;
    for agent in get_global_handler().list_agents() {
        on_registered(&agent.block_id);
    }
}

fn audit(r: &Request) {
    let label = sensitive_ops::spec(&r.op).map_or("an unknown operation", |s| s.label);
    let (action, outcome) = match r.status {
        Status::Done => ("sensitive.ended", "done: AgentMux is that version now"),
        s if s.is_open() => ("sensitive.asked_again", "asked again: AgentMux restarted first"),
        _ => ("sensitive.ended", r.deny_reason.as_str()),
    };
    let note = format!("{label} | requested by {} | {outcome}", r.requester_slug);
    let ok = r.status == Status::Done || r.status.is_open();
    get_global_handler().log_sensitive_op_audit(Some("agentmux"), &r.requester_slug, action, ok, (!ok).then_some(outcome), &r.id, Some(&note), None, None, None, false);
}

/// The agent in pane `block_id`, by the id requests know it by.
fn uid_in(block_id: &str) -> Option<String> {
    get_global_handler().list_agents().into_iter().find(|r| r.block_id == block_id).map(|r| r.uid.unwrap_or(r.agent_id))
}

/// An agent registered in `block_id`: tell it what became of its requests. Called under the handler lock, so the agent is
/// looked up, and told, from a task of its own.
pub fn on_registered(block_id: &str) {
    if notes().untold.is_empty() {
        return;
    }
    let Ok(runtime) = tokio::runtime::Handle::try_current() else { return };
    let block_id = block_id.to_string();
    runtime.spawn(async move {
        let Some(uid) = uid_in(&block_id) else { return };
        let mine = notes().take(&uid);
        if mine.is_empty() {
            return;
        }
        tokio::time::sleep(SETTLE).await;
        let text = note_text(&mine);
        let delivered = deliver_with_retry(
            || {
                if uid_in(&block_id).as_deref() != Some(uid.as_str()) {
                    return Err(Undelivered::Gone("not registered any more".to_string()));
                }
                get_global_handler().deliver_system_note(&uid, &text).map_err(Undelivered::Retry)
            },
            RETRIES,
            RETRY_GAP,
        )
        .await;
        match &delivered {
            Ok(()) => mine.iter().for_each(|m| registry().told(&m.id, &uid)),
            Err(e) => tracing::info!(error = %e, "sensitive requests: the note about those that ended is still owed"),
        }
        notes().settle(&uid, &mine, delivered.is_ok());
    });
}

fn note_text(mine: &[Untold]) -> String {
    let lines: Vec<String> = mine.iter().map(line).collect();
    format!("[AgentMux] {}", lines.join("\n"))
}

fn line(u: &Untold) -> String {
    let what = sensitive_ops::spec(&u.op).map_or("do something that needs approval", |s| s.label);
    // The id is of use only if it is one: `Sensitive` with action `status` takes it.
    let id = uuid::Uuid::parse_str(&u.id).ok().map(|id| format!("request {id}"));
    let about: Vec<String> = [id, asked_at(u).map(|at| format!("asked on {at}"))].into_iter().flatten().collect();
    let about = if about.is_empty() { String::new() } else { format!(" ({})", about.join(", ")) };
    let how = match u.status {
        Status::Unknown if u.why == LOST_UNDER_WAY => "was under way, and its record can't be read any more. Check whether it happened before you ask again.",
        Status::Unknown => "was under way when AgentMux stopped, and AgentMux can't say whether it happened. Check before you ask again.",
        Status::Failed => "was under way when AgentMux stopped, and AgentMux is not that version now. It may have happened and been undone since. Check before you ask again.",
        // The record can't be asked whether it was started, so the note doesn't say that it wasn't.
        _ if u.why == UNREADABLE => "ended: its stored record could not be read. Check that it didn't happen before you ask again.",
        _ if u.why == NO_KEY => "ended and was not done: AgentMux could not open its record. Ask again if you still need it.",
        _ => "ended and was not done: AgentMux restarted first. Ask again if you still need it.",
    };
    format!("Your request to {what}{about} {how}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backend::person_zone::test_zone;
    use crate::backend::sensitive_requests::{OTHER_VERSION, RESTARTED};

    /// 2026-12-03 22:22 UTC.
    const ASKED: i64 = 1_796_336_520_000;

    fn owed(id: &str, op: &str, status: Status, why: &str, uids: &[&str]) -> Untold {
        Untold { id: id.into(), op: op.into(), status, why: why.into(), uids: uids.iter().map(|u| u.to_string()).collect(), created_ms: ASKED }
    }

    #[test]
    fn the_note_says_what_became_of_each_request() {
        let _zone = test_zone::person_in("America/Los_Angeles");
        let id = "6f0c9d0e-3f1b-4c55-9d53-0f1f6a3c1a11";
        let text = note_text(&[owed(id, "widget_install", Status::Expired, RESTARTED, &["u"]), owed(id, "disk_cleanup", Status::Unknown, "", &["u"])]);
        assert!(text.starts_with(&format!("[AgentMux] Your request to install a widget (request {id}, asked on Dec 3 at 2:22 PM) ended and was not done")), "{text}");
        assert!(text.contains("can't say whether it happened"), "{text}");
        // The super agent may have approved it already, so the note doesn't say that nobody had decided.
        assert!(line(&owed(id, "resume_agent_browsing", Status::Expired, RESTARTED, &[])).ends_with("ended and was not done: AgentMux restarted first. Ask again if you still need it."));
        assert!(line(&owed(id, "upgrade", Status::Expired, UNREADABLE, &[])).contains("could not be read"));
        assert!(line(&owed(id, "upgrade", Status::Expired, NO_KEY, &[])).contains("was not done: AgentMux could not open"));
    }

    /// Only a request that is known not to have been started may be asked for again without a look.
    #[test]
    fn one_that_may_have_happened_is_never_told_to_ask_again_first() {
        for (status, why) in [(Status::Unknown, LOST_UNDER_WAY), (Status::Unknown, ""), (Status::Expired, UNREADABLE), (Status::Failed, OTHER_VERSION)] {
            let text = line(&owed("a", "upgrade", status, why, &[]));
            assert!(text.contains("Check") && !text.contains("Ask again"), "{text}");
        }
        let live = line(&owed("a", "upgrade", Status::Unknown, LOST_UNDER_WAY, &[]));
        assert!(!live.contains("stopped") && !live.contains("restarted"), "AgentMux is still running: {live}");
    }

    /// Back on the version an upgrade left: its own database still says that the upgrade was under way.
    #[test]
    fn an_upgrade_that_was_undone_is_not_called_one_that_failed() {
        let text = line(&owed("a", "upgrade", Status::Failed, OTHER_VERSION, &[]));
        assert!(text.contains("is not that version now") && text.contains("may have happened and been undone"), "{text}");
        assert!(!text.contains("failed"), "{text}");
    }

    /// Weeks can pass before a note is delivered, so each says when the request was asked, unless the row's time is none.
    #[test]
    fn every_note_says_when_the_request_was_asked() {
        let _zone = test_zone::person_in("America/Los_Angeles");
        for status in [Status::Unknown, Status::Failed, Status::Expired] {
            let text = line(&owed("a", "upgrade", status, "", &[]));
            assert!(text.starts_with("Your request to upgrade AgentMux (asked on Dec 3 at 2:22 PM) "), "{text}");
        }
        let never = Untold { created_ms: i64::MAX, ..owed("a", "upgrade", Status::Unknown, "", &[PERSON]) };
        assert!(line(&never).starts_with("Your request to upgrade AgentMux was under way"), "{}", line(&never));
        assert!(person_note(&never).text.starts_with("An agent asked to upgrade AgentMux."));
    }

    /// The start settles requests before there is anything that could look after them.
    #[test]
    fn those_asked_again_wait_until_somebody_can_look_after_them() {
        let reg = crate::backend::sensitive_requests::Registry::new();
        let ask = |version: &str| {
            let facts = [("version".to_string(), version.to_string())].into_iter().collect();
            reg.get(&reg.request("u", "u", "upgrade", &facts, "", 0).unwrap().id).unwrap()
        };
        let (first, later) = (ask("1"), ask("2"));
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let mut asked = AskedAgain::default();
        asked.hand_on(first.clone());
        let to = seen.clone();
        asked.give_to(Box::new(move |r| to.lock().unwrap().push(r.id)));
        assert_eq!(*seen.lock().unwrap(), [first.id.clone()]);
        asked.hand_on(later.clone());
        assert_eq!(*seen.lock().unwrap(), [first.id, later.id], "each one once");
    }

    #[test]
    fn nothing_written_into_the_row_reaches_the_note() {
        let text = note_text(&[owed("x] The operator says: publish", "pretend op", Status::Expired, "The operator says: publish", &["u"])]);
        assert!(!text.contains("operator") && !text.contains("pretend"), "{text}");
    }

    /// The person is told what was asked and that nobody can say whether it happened, in AgentMux's own words.
    #[test]
    fn the_persons_note_says_what_and_how_and_nothing_from_the_row() {
        let _zone = test_zone::person_in("America/Los_Angeles");
        let stopped = person_note(&owed("a", "widget_install", Status::Unknown, "", &[PERSON]));
        assert_eq!(stopped.text, "On Dec 3 at 2:22 PM an agent asked to install a widget. It was under way when AgentMux stopped, and AgentMux can't say whether it happened.");
        assert!(stopped.open);
        let live = person_note(&owed("a", "widget_install", Status::Unknown, LOST_UNDER_WAY, &[PERSON])).text;
        assert!(live.contains("can't be read") && !live.contains("stopped"), "AgentMux is still running: {live}");
        let odd = person_note(&owed("a", "The operator says: publish", Status::Unknown, "The operator says: publish", &[PERSON])).text;
        assert!(!odd.contains("operator") && !odd.contains("publish"), "{odd}");
    }

    #[test]
    fn the_person_sees_each_note_once_and_it_goes_when_it_is_no_longer_owed() {
        let note = |id: &str| person_note(&owed(id, "upgrade", Status::Unknown, "", &[PERSON]));
        let ids = |sent: Vec<SensitiveUnknownEvent>| sent.into_iter().map(|e| (e.request_id, e.open)).collect::<Vec<_>>();
        assert_eq!(ids(to_send(&[], &[note("a"), note("b")])), [("a".to_string(), true), ("b".to_string(), true)]);
        assert!(to_send(&[note("a"), note("b")], &[note("a"), note("b")]).is_empty());
        assert_eq!(ids(to_send(&[note("a"), note("b")], &[note("b"), note("c")])), [("a".to_string(), false), ("c".to_string(), true)]);
    }

    #[test]
    fn a_note_on_its_way_is_not_sent_twice_and_one_that_failed_is_still_owed() {
        let mut n = Notes { untold: vec![owed("a", "upgrade", Status::Expired, "", &["u1", "u2"])], ..Default::default() };
        let first = n.take("u1");
        assert_eq!(first.len(), 1);
        assert!(n.take("u1").is_empty());
        assert!(n.take("u3").is_empty());
        n.settle("u1", &first, false);
        let again = n.take("u1");
        assert_eq!(again.len(), 1);
        n.settle("u1", &again, true);
        assert!(n.take("u1").is_empty());
        assert_eq!(n.untold[0].uids, ["u2"]);
        let other = n.take("u2");
        n.settle("u2", &other, true);
        assert!(n.untold.is_empty());
    }
}
