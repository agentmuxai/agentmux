// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! What a leader is told about why a worker's turn failed, and what happens next (#2617): the class the
//! failure was stored under (`agent:last_failure`, written before the `agentfailure` event that
//! `worker_notes` hears), whether it is worth retrying, and who retries it.

use std::collections::HashMap;
use std::sync::LazyLock;

use parking_lot::Mutex;

use crate::agents::failure::FailureClass;
use crate::backend::obj::MetaMapType;

/// The failure stored in a block's meta, as a note reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct StoredFailure {
    pub code: FailureClass,
    pub title: Option<String>,
    pub retryable: bool,
    pub resets_at_ms: Option<u64>,
}

/// Whether `worker_notes`'s own note for a worker's failure was actually admitted (delivered), or held by its
/// one-note-a-minute throttle (`worker_notes::Gaps`, SPEC_AGENT_WORKERS_2026_10_15.md §"at most one note per
/// worker per minute") — keyed by the worker's own block id, the outcome of its most recent `Failed` event.
/// `sender_failure_note::already_tells_its_leader` reads this before skipping its own note: a held note tells
/// the leader nothing, so the sender's own note must go through instead (#2629). Set only by `worker_notes`'s
/// own processing of a `Failed` event, never read-and-cleared, since a later failure simply overwrites it.
pub(crate) static FAILURE_NOTE_ADMITTED: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);

/// Records whether `worker_notes` admitted (delivered) or held its own note for `block_id`'s failure.
pub(crate) fn record_failure_admission(block_id: &str, admitted: bool) {
    let mut map = FAILURE_NOTE_ADMITTED.lock();
    if map.len() > 4096 {
        map.clear(); // a long-running instance's worker count is nowhere near this; cheap enough to just reset
    }
    map.insert(block_id.to_string(), admitted);
}

/// Whether `worker_notes` is known to have admitted (delivered) its own note for `block_id`'s most recent
/// failure. `false` when nothing was ever recorded for it — the conservative default: tell the sender rather
/// than risk assuming a note went out that didn't.
pub(crate) fn failure_note_was_admitted(block_id: &str) -> bool {
    FAILURE_NOTE_ADMITTED.lock().get(block_id).copied().unwrap_or(false)
}

/// The panes asked for a turn since their agent was last stopped. Such a start that fails is news to the lead although the
/// block may still say stopped: it failed before any turn began, so nothing recorded the agent as running again
/// (`agent_wanted_running`). Kept by the order of the two calls, not by when a write lands.
static ASKED_SINCE_STOP: LazyLock<Mutex<std::collections::HashSet<String>>> = LazyLock::new(Default::default);

/// The agent on `block_id` was just stopped.
pub fn note_stopped(block_id: &str) {
    ASKED_SINCE_STOP.lock().remove(block_id);
}

/// A turn is being asked of the agent on `block_id`, before anything that can refuse or fail it.
pub fn note_turn_asked(block_id: &str) {
    let mut asked = ASKED_SINCE_STOP.lock();
    if asked.len() > 4096 {
        asked.clear();
    }
    asked.insert(block_id.to_string());
}

pub(crate) fn asked_since_stop(block_id: &str) -> bool {
    ASKED_SINCE_STOP.lock().contains(block_id)
}

thread_local! {
    static HELD_TRY: std::cell::RefCell<Option<String>> = const { std::cell::RefCell::new(None) };
}

/// Runs `send`, a try of the held message `id`. A start fails at once, on the thread that asked for it, so a failure
/// published meanwhile is this message's.
pub fn as_held_try<T>(id: &str, send: impl FnOnce() -> T) -> T {
    struct Restore(Option<String>);
    impl Drop for Restore {
        fn drop(&mut self) {
            HELD_TRY.set(self.0.take());
        }
    }
    let _restore = Restore(HELD_TRY.replace(Some(id.to_string())));
    send()
}

/// The held message being tried on this thread, if one is.
pub(crate) fn held_try() -> Option<String> {
    HELD_TRY.with_borrow(Clone::clone)
}

/// With `would_wait`, refuses a held message being tried on this thread, so that it is tried again later: its copy on disk
/// stays until it can be written.
pub fn refuse_waiting_held_try(would_wait: bool) -> Result<(), String> {
    if would_wait && held_try().is_some() {
        return Err("the agent can't be written to yet: try again shortly".to_string());
    }
    Ok(())
}

/// The note about a held message's failed tries, one copy per watcher. Its being here says a try failed and a note was
/// due; whether anyone has it, or is about to, is what silences the tries after it.
#[derive(Default)]
struct Told {
    /// A note was composed and queued. Before that the entry only says a failed try is being looked at.
    due: bool,
    /// Copies still on their way.
    owed: usize,
    /// A copy was delivered, or kept for its watcher's next turn.
    reached: bool,
}

impl Told {
    fn heard(&self) -> bool {
        self.reached || self.owed > 0
    }
}

/// The held messages whose note about a failed try was due.
static TOLD_OF: LazyLock<Mutex<std::collections::HashMap<String, Told>>> = LazyLock::new(Default::default);

/// A try of the held message `id` failed, and its note is about to be composed. Said on the thread the failure was
/// published on, so it comes before anything that ends the message: what is queued after that end leaves no entry.
pub(crate) fn note_expected(id: &str) {
    let mut told = TOLD_OF.lock();
    if told.len() > 4096 {
        told.clear();
    }
    told.entry(id.to_string()).or_default();
}

/// No note came of the failure [`note_expected`] announced.
pub(crate) fn note_dropped(id: &str) {
    let mut told = TOLD_OF.lock();
    if told.get(id).is_some_and(|t| !t.due) {
        told.remove(id);
    }
}

/// A note about a failed try of the held message `id` is leaving for `copies` watchers. Counted from here, not from
/// its arrival, so a message that ends while the note still waits gets its closing note.
pub(crate) fn note_queued(id: &str, copies: usize) {
    if copies == 0 {
        return note_dropped(id);
    }
    if let Some(t) = TOLD_OF.lock().get_mut(id) {
        t.due = true;
        t.owed += copies;
    }
}

/// For tests of the layer above: a note about a failed try of the held message `id` is on its way.
#[cfg(any(test, feature = "test-support"))]
pub fn note_queued_for_test(id: &str) {
    note_expected(id);
    note_queued(id, 1);
}

/// What became of one copy.
pub(crate) fn note_sent(id: &str, reached: bool) {
    let mut told = TOLD_OF.lock();
    let Some(t) = told.get_mut(id) else { return };
    t.owed = t.owed.saturating_sub(1);
    t.reached |= reached;
}

/// Whether a copy of the note about `id` is on its way or arrived. With none, a later try says it again.
pub(crate) fn told_of(id: &str) -> bool {
    TOLD_OF.lock().get(id).is_some_and(Told::heard)
}

/// A note about a failed try of the held message `id` was due before this start; `heard`, a watcher got it. A copy that
/// was still on its way then is lost, so it counts as not heard.
pub fn restore_note(id: &str, heard: bool) {
    TOLD_OF.lock().entry(id.to_string()).or_insert(Told { due: true, owed: 0, reached: heard });
}

/// The held message `id` is over. `None` when no note about a failed try of it was due, else whether a copy arrived or
/// is on its way.
pub fn take_failed_note(id: &str) -> Option<bool> {
    TOLD_OF.lock().remove(id).filter(|t| t.due).map(|t| t.heard())
}

/// The block's stored failure, or `None` when it has none this build can read.
pub(crate) fn stored(meta: &MetaMapType) -> Option<StoredFailure> {
    let f = meta.get(crate::backend::blockcontroller::core::META_LAST_FAILURE)?;
    Some(StoredFailure {
        code: serde_json::from_value(f.get("code")?.clone()).ok()?,
        title: f.get("title").and_then(|t| t.as_str()).map(str::to_string),
        retryable: f.get("retryable").and_then(|r| r.as_bool()).unwrap_or(false),
        resets_at_ms: f.get("resetsAtMs").and_then(|r| r.as_u64()),
    })
}

/// The stored failure's class as the wire names it (`rate_limited`, `network`...), for the `detail` of an
/// agent whose last run ended in an error: `error` alone doesn't say whether to retry.
pub fn code_name(meta: &MetaMapType) -> Option<String> {
    let code = stored(meta)?.code;
    serde_json::to_value(code).ok()?.as_str().map(str::to_string)
}

/// When each worker pane's last `agentfailure` was heard: the exit of the turn it ended is not news of its own.
#[derive(Default)]
pub(crate) struct FailedAt {
    by_block: std::collections::HashMap<String, std::time::Instant>,
}

/// The pane's failure that belongs to an exit heard at `heard_at` came within this long before it or after it
/// (the exit and the failure are published back to back; either may come first).
const SAME_TURN: std::time::Duration = std::time::Duration::from_secs(2);

impl FailedAt {
    pub(crate) fn record(&mut self, block_id: &str, at: std::time::Instant) {
        self.by_block.retain(|_, t| at.saturating_duration_since(*t) < SAME_TURN * 5);
        self.by_block.insert(block_id.to_string(), at);
    }

    /// Whether a failure of this pane came within `SAME_TURN` of the exit heard at `heard_at`: its note says why.
    pub(crate) fn speaks_for_exit(&self, block_id: &str, heard_at: std::time::Instant) -> bool {
        self.by_block.get(block_id).is_some_and(|t| *t + SAME_TURN >= heard_at)
    }
}

pub(crate) static FAILED_AT: std::sync::LazyLock<parking_lot::Mutex<FailedAt>> = std::sync::LazyLock::new(Default::default);

fn minutes_until(at_ms: u64, now_ms: u64) -> u64 {
    at_ms.saturating_sub(now_ms).div_ceil(60_000).max(1)
}

/// The sentence that follows "stopped with an error: <title>.": the class, and what happens to the
/// turn's message. Empty for a class with nothing useful to add.
pub(crate) fn what_next(f: &StoredFailure, now_ms: u64) -> String {
    match (f.code, f.resets_at_ms) {
        (FailureClass::UsageLimit, Some(at)) if at > now_ms => format!(
            "Its account is out of quota (usage limit), which lifts in about {} min; AgentMux wakes it a little after that. Messages sent to it wait until then.",
            minutes_until(at, now_ms)
        ),
        (FailureClass::UsageLimit, _) => {
            "Its account is out of quota (usage limit) and the provider gave no reset time; AgentMux can't wake it by itself.".to_string()
        }
        (FailureClass::Auth, _) => "Its sign-in was refused; it can't work until someone signs it in again.".to_string(),
        (FailureClass::AccountRefused, _) => {
            "Its account was refused by the provider (no license, or not eligible); it can't work until it is moved to another account. Messages sent to it wait until then.".to_string()
        }
        (FailureClass::RateLimited | FailureClass::Overloaded | FailureClass::Network, _) if f.retryable => {
            let why = match f.code {
                FailureClass::RateLimited => "The provider rate-limited it (HTTP 429)",
                FailureClass::Overloaded => "The provider was overloaded (HTTP 529)",
                _ => "It could not reach the provider",
            };
            // No `resets_at_ms` here is normal: a rate limit is a short burst, not an account quota with a reset.
            format!(
                "{why}; this is transient and has no reset time. The message it was working on was not answered, and AgentMux retries it by itself only while the worker's pane is open in a window. Otherwise send it another message to start a new turn."
            )
        }
        _ => String::new(),
    }
}

/// The note for whoever sent a message whose turn then exited on `f`, naming `target_name` (the agent that was
/// sent the message): `None` for anything but a retryable transient failure (#2627) — a usage limit or a
/// refused sign-in has its own path (the availability view, the limit wake), and is not a silently lost message.
pub(crate) fn sender_body(target_name: &str, f: &StoredFailure) -> Option<String> {
    if !f.retryable {
        return None;
    }
    let why = match f.code {
        FailureClass::RateLimited => "The provider rate-limited it (HTTP 429)",
        FailureClass::Overloaded => "The provider was overloaded (HTTP 529)",
        FailureClass::Network => "It could not reach the provider",
        _ => return None,
    };
    Some(format!(
        "Your message to {target_name} wasn't answered: its turn ended on an error, not a reply. {why}; this is \
         transient and has no reset time. AgentMux retries it by itself only while {target_name}'s own pane is \
         open in a window; otherwise send it another message if it still matters."
    ))
}

/// The body of the note for a failed worker.
/// Only attaches `what_next` from `agent:last_failure` when its title matches `title`, so a newer
/// error that did not overwrite `agent:last_failure` is never explained with an older stored failure.
pub(crate) fn failed_body(worker: &str, title: &str, meta: &MetaMapType, now_ms: u64) -> String {
    let base = format!("Your worker {worker} stopped with an error: {title}.");
    match stored(meta)
        .filter(|f| f.title.as_deref() == Some(title))
        .map(|f| what_next(&f, now_ms))
        .filter(|s| !s.is_empty())
    {
        Some(next) => format!("{base} {next}"),
        None => base,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn meta(f: serde_json::Value) -> MetaMapType {
        MetaMapType::from([("agent:last_failure".to_string(), f)])
    }

    /// The default, with nothing recorded yet, is `false` (not admitted): the conservative read, so a
    /// caller that finds no record tells the sender rather than assume a note went out that didn't (#2629).
    #[test]
    fn failure_note_admission_defaults_to_false_and_round_trips() {
        let block = format!("block-{}", uuid::Uuid::new_v4());
        assert!(!failure_note_was_admitted(&block), "nothing recorded yet");
        record_failure_admission(&block, true);
        assert!(failure_note_was_admitted(&block));
        record_failure_admission(&block, false);
        assert!(!failure_note_was_admitted(&block), "the latest record wins");
    }

    #[test]
    fn a_rate_limit_says_it_is_transient_has_no_reset_and_who_retries() {
        let m = meta(json!({ "code": "rate_limited", "title": "Rate limited", "detail": "", "retryable": true }));
        let body = failed_body("Pulp", "Rate limited", &m, 1_000);
        assert!(body.starts_with("Your worker Pulp stopped with an error: Rate limited. The provider rate-limited it (HTTP 429)"), "{body}");
        assert!(body.contains("transient and has no reset time"), "{body}");
        assert!(body.contains("only while the worker's pane is open"), "{body}");
        assert!(body.contains("send it another message"), "{body}");
    }

    #[test]
    fn a_usage_limit_names_its_reset_or_says_there_is_none() {
        let with = meta(json!({ "code": "usage_limit", "title": "Usage limit reached", "retryable": false, "resetsAtMs": 1_000 + 90 * 60_000 }));
        assert!(failed_body("W", "Usage limit reached", &with, 1_000).contains("lifts in about 90 min"));
        let without = meta(json!({ "code": "usage_limit", "title": "Usage limit reached", "retryable": false }));
        assert!(failed_body("W", "Usage limit reached", &without, 1_000).contains("no reset time"));
        let past = meta(json!({ "code": "usage_limit", "title": "x", "retryable": false, "resetsAtMs": 5 }));
        assert!(failed_body("W", "x", &past, 1_000).contains("no reset time"), "a reset already past says nothing to wait for");
    }

    /// An exit is silenced only by a failure heard around it, never by one stored by an earlier turn (#2617).
    #[test]
    fn only_a_failure_heard_around_the_exit_speaks_for_it() {
        use std::time::{Duration, Instant};
        let t0 = Instant::now();
        let mut failed = FailedAt::default();
        assert!(!failed.speaks_for_exit("b", t0), "no failure heard");
        failed.record("b", t0 + Duration::from_millis(30));
        assert!(failed.speaks_for_exit("b", t0), "the failure came just after the exit");
        assert!(failed.speaks_for_exit("b", t0 + Duration::from_secs(1)), "or just before it");
        assert!(!failed.speaks_for_exit("b", t0 + Duration::from_secs(60)), "a failure of an earlier turn");
        assert!(!failed.speaks_for_exit("other", t0), "another pane");
    }

    #[test]
    fn a_senders_note_is_only_for_a_retryable_transient_failure() {
        let retryable = StoredFailure { code: FailureClass::RateLimited, title: None, retryable: true, resets_at_ms: None };
        let body = sender_body("Lowly", &retryable).unwrap();
        assert!(body.starts_with("Your message to Lowly wasn't answered: its turn ended on an error, not a reply. The provider rate-limited it (HTTP 429)"), "{body}");
        assert!(body.contains("Lowly's own pane is open") && body.contains("send it another message"), "{body}");
        assert!(sender_body("Lowly", &StoredFailure { code: FailureClass::UsageLimit, title: None, retryable: false, resets_at_ms: None }).is_none(), "its own path tells it");
        assert!(sender_body("Lowly", &StoredFailure { code: FailureClass::Auth, title: None, retryable: false, resets_at_ms: None }).is_none());
        assert!(
            sender_body("Lowly", &StoredFailure { code: FailureClass::RateLimited, title: None, retryable: false, resets_at_ms: None }).is_none(),
            "a class that is usually transient but wasn't marked retryable this time"
        );
    }

    #[test]
    fn the_error_states_reason_is_the_stored_class() {
        assert_eq!(code_name(&meta(json!({ "code": "rate_limited", "title": "x", "retryable": true }))).as_deref(), Some("rate_limited"));
        assert_eq!(code_name(&MetaMapType::new()), None);
    }

    #[test]
    fn a_failure_with_nothing_to_add_or_none_stored_keeps_the_plain_note() {
        let plain = "Your worker W stopped with an error: Boom.";
        assert_eq!(failed_body("W", "Boom", &MetaMapType::new(), 1), plain);
        let unknown = meta(json!({ "code": "unknown_non_zero", "title": "Boom", "retryable": false }));
        assert_eq!(failed_body("W", "Boom", &unknown, 1), plain);
        let unreadable = meta(json!({ "code": "no_such_class", "title": "Boom" }));
        assert_eq!(failed_body("W", "Boom", &unreadable, 1), plain);
        let not_retryable_429 = meta(json!({ "code": "rate_limited", "title": "Boom", "retryable": false }));
        assert_eq!(failed_body("W", "Boom", &not_retryable_429, 1), plain, "only a retryable one promises a retry");
    }

    #[test]
    fn an_older_stored_failure_with_a_different_title_does_not_explain_a_new_error() {
        let older_rate_limit = meta(json!({ "code": "rate_limited", "title": "Rate limited", "detail": "", "retryable": true }));
        assert_eq!(
            failed_body("W", "Prompt failed", &older_rate_limit, 1_000),
            "Your worker W stopped with an error: Prompt failed."
        );
        let untitled = meta(json!({ "code": "rate_limited", "detail": "", "retryable": true }));
        assert_eq!(
            failed_body("W", "Prompt failed", &untitled, 1_000),
            "Your worker W stopped with an error: Prompt failed."
        );
    }
}
