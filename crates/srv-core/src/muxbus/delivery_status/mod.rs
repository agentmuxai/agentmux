// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether cloud (MuxBus) messages are reaching this channel's agents, made
//! visible: a sign-in that stops working, or a relay that can't be reached,
//! used to leave nothing but a log line while agents silently stopped getting
//! review, CI and cross-machine messages.
//!
//! **State** (`muxbus.status`'s `delivery`, and the `muxbus:status` event on
//! every change) is derived in [`machine::derive`] from two things only: what
//! the cloud subscriber's loop last reported ([`set_link`], [`saw_session`])
//! and the credential broker's state for the sign-in. It never reads the
//! credential store itself.
//!
//! **What follows from it** ([`machine::Effect`]):
//! - one OS notification when a needs-sign-in episode starts (the notify
//!   Router's `CloudSignedOut` kind), taken down when it ends;
//! - after [`machine::PAUSE_NOTICE_MS`] paused, one AgentMux system note for
//!   every agent subscribed to the cloud, and one more when delivery resumes,
//!   with what was delivered and what expired meanwhile ([`notes`]). Each
//!   waits for the agent's next turn and never starts one
//!   (`reactive::held_notes`); a pause that ends before that turn is one
//!   note. The notes come from srv itself, never through the relay; see
//!   [`notes::NOTE_MARKER`] for why one can't be forged.

pub mod machine;
pub mod notes;

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

use agentmux_common::time::now_ms;
pub use machine::Link;
use machine::{Effect, Machine};
use notes::{ExpiredItem, Note, NoteBook, NoteKind, RetryQueue, OUTAGE_KEY, PAUSED_KEY, RESUMED_KEY};

use crate::backend::eventbus::EventBus;
use crate::backend::mps::Broker;
use crate::backend::rpc_types::{MuxBusDeliveryState, MuxBusDeliveryStatus};
use crate::broker::CredentialState;

/// The WebSocket event carrying a changed [`MuxBusDeliveryStatus`].
pub const EVENT_MUXBUS_STATUS: &str = "muxbus:status";

/// How often the state is re-derived (the broker can move on its own) and
/// the time-based notes are checked.
const TICK: Duration = Duration::from_secs(15);

struct Sinks {
    event_bus: Arc<EventBus>,
    broker: Arc<Broker>,
}

struct Runtime {
    machine: Mutex<Machine>,
    book: Mutex<NoteBook>,
    retry: Mutex<RetryQueue>,
    sinks: OnceLock<Sinks>,
}

static RUNTIME: OnceLock<Runtime> = OnceLock::new();

fn rt() -> &'static Runtime {
    RUNTIME.get_or_init(|| Runtime {
        machine: Mutex::new(Machine::new(now_ms())),
        book: Mutex::new(NoteBook::default()),
        retry: Mutex::new(RetryQueue::default()),
        sinks: OnceLock::new(),
    })
}

fn broker_state() -> Option<CredentialState> {
    crate::broker::get_global().and_then(|s| s.state(crate::muxbus::CREDENTIAL_ID))
}

fn subscribed_agents() -> Vec<String> {
    crate::muxbus::cloud_subscriber::get_global_subscriber()
        .map(|s| s.subscribed_agents())
        .unwrap_or_default()
}

/// Where status changes and the notification go. Call once at startup;
/// starts the tick. Before this, state is still tracked but nothing is sent.
pub fn install(event_bus: Arc<EventBus>, broker: Arc<Broker>) {
    if rt().sinks.set(Sinks { event_bus, broker }).is_err() {
        return;
    }
    if tokio::runtime::Handle::try_current().is_err() {
        return;
    }
    tokio::spawn(async {
        let mut tick = tokio::time::interval(TICK);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            run_tick();
        }
    });
}

/// Takes note of what the last read of the sign-in said about the keyring. While it is locked the lock is looked at
/// again here, without unlocking anything, so that an unlock made anywhere is picked up.
fn look_at_keyring() {
    look_at_keyring_with(reload_the_subscriber);
}

fn look_at_keyring_with(reload: impl FnOnce()) {
    use crate::identity::linux_keyring::{refuse_while_locked, seen_locked};
    if seen_locked() {
        let _ = refuse_while_locked();
    }
    // Decided by what was noted here before, not by what the last read found: any other read may have been the first
    // to see the unlock.
    let was_locked = rt().machine.lock().unwrap_or_else(|e| e.into_inner()).keyring_locked();
    let locked = seen_locked();
    if was_locked && !locked {
        keyring_unlocked_with(reload);
    } else {
        set_keyring_locked(locked);
    }
}

/// A read refused for a locked keyring is noted with whatever is told to the status next, not up to a tick later. It is
/// only ever noted here, never taken back: the tick is what sees the unlock and acts on it.
fn note_refused_read(machine: &mut Machine, broker: Option<&CredentialState>, now_ms: i64) -> Vec<Effect> {
    if crate::identity::linux_keyring::seen_locked() {
        machine.set_keyring_locked(true, broker, now_ms)
    } else {
        Vec::new()
    }
}

/// A call a person made was just refused for a locked keyring: the status says so now, not up to a tick later, so that
/// what offered the call shows why.
pub fn keyring_refused_a_call() {
    if crate::identity::linux_keyring::seen_locked() {
        set_keyring_locked(true);
    }
}

fn set_keyring_locked(locked: bool) {
    let broker = broker_state();
    let effects = rt().machine.lock().unwrap_or_else(|e| e.into_inner()).set_keyring_locked(locked, broker.as_ref(), now_ms());
    apply(effects);
}

type OnKeyBack = std::sync::Arc<dyn Fn() + Send + Sync>;

static ON_VAULT_KEY_BACK: std::sync::Mutex<Vec<OnKeyBack>> = std::sync::Mutex::new(Vec::new());

/// What was left out for want of the Vault key is done again by `again`, once an unlock has brought the key. Each one
/// registered runs, in the order registered.
pub fn on_vault_key_back(again: impl Fn() + Send + Sync + 'static) {
    ON_VAULT_KEY_BACK.lock().unwrap_or_else(|e| e.into_inner()).push(std::sync::Arc::new(again));
}

/// The keyring is unlocked again: the status says so, and a subscriber that is not connected reads the sign-in now.
pub fn keyring_unlocked() {
    keyring_unlocked_with(reload_the_subscriber);
}

fn keyring_unlocked_with(reload: impl FnOnce()) {
    set_keyring_locked(false);
    // The Vault key was not read while it was locked, and some of its readers only look at the copy already read. A
    // thread of its own: this is called from the tick, and reading the store blocks.
    std::thread::spawn(|| match crate::backend::vault::seal::stored_key() {
        Ok(Some(_)) => {
            let all = ON_VAULT_KEY_BACK.lock().unwrap_or_else(|e| e.into_inner()).clone();
            for again in all {
                again();
            }
        }
        Ok(None) => {}
        Err(e) => tracing::warn!(error = %e, "the Vault key could not be read after the unlock"),
    });
    if status().state != MuxBusDeliveryState::Connected {
        reload();
    }
}

fn reload_the_subscriber() {
    if let Some(subscriber) = crate::muxbus::cloud_subscriber::get_global_subscriber() {
        subscriber.reload_token();
    }
}

fn run_tick() {
    look_at_keyring();
    let broker = broker_state();
    let now = now_ms();
    let agents = subscribed_agents();
    let effects = {
        let mut machine = rt().machine.lock().unwrap_or_else(|e| e.into_inner());
        machine.keep_pull_errors_of(&agents);
        machine.tick(broker.as_ref(), now)
    };
    apply(effects);
    send_owed_sign_in_notice();
    let retries = rt().retry.lock().unwrap_or_else(|e| e.into_inner()).take();
    for (note, attempts) in retries {
        hold_one(note, attempts + 1);
    }
    let notes = {
        let mut book = rt().book.lock().unwrap_or_else(|e| e.into_inner());
        let mut notes = book.pause_late_joiners(&agents);
        notes.extend(book.tick(now));
        notes
    };
    hold(notes);
}

/// The current state, for `muxbus.status`.
pub fn status() -> MuxBusDeliveryStatus {
    rt().machine.lock().unwrap_or_else(|e| e.into_inner()).status().clone()
}

/// `status` as it is told while the stored sign-in can't be read (`unreadable`: since when, and why): never
/// "connected", even while the relay link made before still stands, and dated from when the reads began to fail.
pub fn with_sign_in(mut status: MuxBusDeliveryStatus, unreadable: Option<(i64, String)>) -> MuxBusDeliveryStatus {
    let Some((since_ms, _)) = unreadable else { return status };
    status.sign_in_unreadable_since_ms = Some(since_ms);
    if status.state == MuxBusDeliveryState::Connected {
        status.state = if status.keyring_locked { MuxBusDeliveryState::KeyringLocked } else { MuxBusDeliveryState::Reconnecting };
        status.since_ms = since_ms;
        status.last_error = Some("the sign-in can't be read".to_string());
    }
    status
}

/// The subscriber found a stored sign-in, or a sign-in just succeeded.
pub fn saw_session(email: Option<String>) {
    let broker = broker_state();
    let now = now_ms();
    let effects = {
        let mut machine = rt().machine.lock().unwrap_or_else(|e| e.into_inner());
        let mut effects = note_refused_read(&mut machine, broker.as_ref(), now);
        effects.extend(machine.saw_session(email, broker.as_ref(), now));
        effects
    };
    apply(effects);
}

/// The user just signed in (`muxbus.login`).
pub fn fresh_sign_in(email: Option<String>) {
    let effects = rt().machine.lock().unwrap_or_else(|e| e.into_inner()).fresh_sign_in(email, now_ms());
    apply(effects);
}

/// The user signed out (`muxbus.disconnect`).
pub fn signed_out() {
    let effects = rt().machine.lock().unwrap_or_else(|e| e.into_inner()).signed_out(now_ms());
    apply(effects);
}

/// What the subscriber's loop is doing now.
pub fn set_link(link: Link) {
    let broker = broker_state();
    let now = now_ms();
    let effects = {
        let mut machine = rt().machine.lock().unwrap_or_else(|e| e.into_inner());
        let mut effects = note_refused_read(&mut machine, broker.as_ref(), now);
        effects.extend(machine.set_link(link, broker.as_ref(), now));
        effects
    };
    apply(effects);
}

/// One agent's pull answered: `delivered` messages reached it and the relay
/// reported `expired`. Holds its resume or expiry note, if it has one; call
/// after the pull's own messages are delivered, so the note comes last.
pub fn fetched(agent: &str, delivered: usize, expired: &[ExpiredItem]) {
    if !expired.is_empty() {
        tracing::info!(agent, delivered, expired = expired.len(), "muxbus: the relay reports messages that expired undelivered for this agent");
    }
    crate::connectivity::report(crate::connectivity::Service::Muxbus, crate::connectivity::Outcome::Answered);
    let broker = broker_state();
    let effects = rt().machine.lock().unwrap_or_else(|e| e.into_inner()).relay_answered(agent, broker.as_ref(), now_ms());
    apply(effects);
    let note = rt().book.lock().unwrap_or_else(|e| e.into_inner()).fetched(agent, delivered, expired);
    hold(note.into_iter().collect());
}

/// Review or CI notices for `agent` that were out of date when they came and were not delivered: held as one note for
/// its next turn, which asks nothing. Nothing when `items` is empty.
pub fn overtaken(agent: &str, items: &[ExpiredItem]) {
    if let Some(note) = notes::overtaken_note(agent, items) {
        tracing::info!(agent, notices = items.len(), "muxbus: review or CI notices were out of date when they came; not delivered");
        hold(vec![note]);
    }
}

/// A relay message for `agent` was left at the relay, because the agent can't work now (out of quota, signed
/// out). Remembered, so it is told once when it can.
pub fn left_at_relay(agent: &str) {
    rt().book.lock().unwrap_or_else(|e| e.into_inner()).left_at_relay(agent, now_ms());
}

/// Whether relay messages for `agent` were left at the relay and it has not been told.
pub fn has_left_at_relay(agent: &str) -> bool {
    rt().book.lock().unwrap_or_else(|e| e.into_inner()).has_left_at_relay(agent)
}

/// `agent` can work: holds its one note about relay messages left at the relay, if any were. Call after its
/// pull's own messages are delivered, so the note comes last.
pub fn can_work_again(agent: &str) {
    let note = rt().book.lock().unwrap_or_else(|e| e.into_inner()).can_work_again(agent);
    hold(note.into_iter().collect());
}

/// `agent`'s pull (fetch or claim) got no usable answer from the relay,
/// though the WebSocket may be open: its messages aren't arriving.
pub fn pull_failed(agent: &str, reason: impl Into<String>) {
    let broker = broker_state();
    let effects =
        rt().machine.lock().unwrap_or_else(|e| e.into_inner()).pull_failed(agent, reason.into(), broker.as_ref(), now_ms());
    apply(effects);
}

/// The episode's notification is owed but had no router to go to (no window
/// had connected yet); [`run_tick`] sends it once one exists.
static SIGN_IN_NOTICE_OWED: AtomicBool = AtomicBool::new(false);

fn send_owed_sign_in_notice() {
    if SIGN_IN_NOTICE_OWED.load(Ordering::SeqCst) {
        if let Some(router) = router() {
            if SIGN_IN_NOTICE_OWED.swap(false, Ordering::SeqCst) {
                router.cloud_signed_out();
            }
        }
    }
}

fn apply(effects: Vec<Effect>) {
    for effect in effects {
        match effect {
            Effect::Changed(status) => {
                tracing::info!(
                    state = ?status.state,
                    error = status.last_error.as_deref().unwrap_or(""),
                    "muxbus delivery: state changed"
                );
                if let Some(sinks) = rt().sinks.get() {
                    sinks.event_bus.broadcast_event(&crate::backend::eventbus::EventBus::typed_ws_event::<crate::backend::mps_events::MuxbusStatus>(&status, String::new()));
                }
            }
            Effect::NotifySignInNeeded => {
                SIGN_IN_NOTICE_OWED.store(true, Ordering::SeqCst);
                send_owed_sign_in_notice();
            }
            Effect::RetractSignInNeeded => {
                SIGN_IN_NOTICE_OWED.store(false, Ordering::SeqCst);
                if let Some(router) = router() {
                    router.resolve("", crate::backend::notify::policy::Family::Cloud);
                }
            }
            Effect::PauseNote { since_ms, reason } => {
                tracing::warn!(reason, "muxbus delivery: paused for two minutes, a note waits for each agent's next turn");
                let notes = rt().book.lock().unwrap_or_else(|e| e.into_inner()).pause(since_ms, reason, &subscribed_agents());
                hold(notes);
            }
            Effect::Resumed { at_ms } => {
                rt().retry.lock().unwrap_or_else(|e| e.into_inner()).drop_pause_notes();
                // Asked before the book is locked: the handler takes its own lock.
                let told = rt().book.lock().unwrap_or_else(|e| e.into_inner()).told_paused();
                let handler = crate::backend::reactive::handler::get_global_handler();
                let waiting: std::collections::HashSet<(String, &str)> = told
                    .iter()
                    .flat_map(|agent| [PAUSED_KEY, OUTAGE_KEY].map(|key| (agent.clone(), key)))
                    .filter(|(agent, key)| handler.holds_system_note(agent, key))
                    .collect();
                let notes = rt()
                    .book
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .resumed(at_ms, |agent, key| waiting.contains(&(agent.to_string(), key)));
                hold(notes);
            }
        }
    }
}

fn router() -> Option<Arc<crate::backend::notify::router::Router>> {
    let sinks = rt().sinks.get()?;
    let router = crate::backend::notify::router::get(&sinks.broker);
    if router.is_none() {
        tracing::debug!("muxbus delivery: no notification router yet (no window connected)");
    }
    router
}

fn hold(notes: Vec<Note>) {
    for note in notes {
        hold_one(note, 1);
    }
}

/// Hold `note` for its agent's next turn (its `attempt`-th try); a failure is
/// retried on later ticks. An outage note takes the place of the agent's
/// waiting pause note, or, if that went with a turn meanwhile, its `seen` note
/// is held instead.
fn hold_one(note: Note, attempt: u32) {
    let handler = crate::backend::reactive::handler::get_global_handler();
    let held = match &note.kind {
        NoteKind::Outage { seen } => handler
            .replace_held_system_note(&note.agent, PAUSED_KEY, OUTAGE_KEY, &note.text)
            .and_then(|replaced| if replaced { Ok(()) } else { handler.hold_system_note(&note.agent, RESUMED_KEY, seen) }),
        _ => handler.hold_system_note(&note.agent, &note.key(), &note.text),
    };
    if let Err(e) = held {
        let agent = note.agent.clone();
        if rt().retry.lock().unwrap_or_else(|e| e.into_inner()).failed(note, attempt) {
            tracing::info!(agent = %agent, attempt, error = %e, "muxbus delivery: system note not held, will retry");
        } else {
            tracing::warn!(agent = %agent, error = %e, "muxbus delivery: system note not held, giving up");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sign_in_that_cannot_be_read_is_never_told_as_connected() {
        let connected = |keyring_locked| MuxBusDeliveryStatus { state: MuxBusDeliveryState::Connected, since_ms: 5, keyring_locked, ..Default::default() };
        let why = Some((1_000, "no answer".to_string()));
        let locked = with_sign_in(connected(true), why.clone());
        assert_eq!((locked.state, locked.since_ms, locked.sign_in_unreadable_since_ms), (MuxBusDeliveryState::KeyringLocked, 1_000, Some(1_000)));
        let silent = with_sign_in(connected(false), why.clone());
        assert_eq!(silent.state, MuxBusDeliveryState::Reconnecting);
        assert_eq!(silent.last_error.as_deref(), Some("the sign-in can't be read"));
        // A state that already says why is left, with the time added.
        let refused = MuxBusDeliveryStatus { state: MuxBusDeliveryState::NeedsSignIn, since_ms: 5, ..Default::default() };
        let told = with_sign_in(refused, why);
        assert_eq!((told.state, told.since_ms, told.sign_in_unreadable_since_ms), (MuxBusDeliveryState::NeedsSignIn, 5, Some(1_000)));
        assert_eq!(with_sign_in(connected(false), None), connected(false));
    }
    use crate::backend::reactive::held_notes;

    fn note(agent: &str, text: &str, kind: NoteKind) -> Note {
        Note { agent: agent.to_string(), text: text.to_string(), kind }
    }

    /// What was seen of the lock is the process's own: a test of it starts from a keyring nobody has seen locked.
    fn start_unlocked() {
        use crate::identity::linux_keyring::{fake, refuse_while_locked};
        fake::set_locked(false);
        refuse_while_locked().expect("unlocked");
        set_keyring_locked(false);
    }

    /// A read refused for the lock shows with the next thing the subscriber says, not up to a tick later.
    #[test]
    fn a_refused_read_shows_as_soon_as_the_sign_in_is_seen() {
        start_unlocked();
        use crate::identity::linux_keyring::{fake, refuse_while_locked};
        fake::set_locked(true);
        let _ = refuse_while_locked();
        saw_session(None);
        assert!(status().keyring_locked);
    }

    #[test]
    fn a_refused_read_shows_as_soon_as_the_link_changes() {
        start_unlocked();
        use crate::identity::linux_keyring::{fake, refuse_while_locked};
        saw_session(None);
        assert!(!status().keyring_locked);
        fake::set_locked(true);
        let _ = refuse_while_locked();
        set_link(Link::Unreachable("no token".to_string()));
        assert!(status().keyring_locked);
    }

    /// The Vault key is not read while the keyring is locked, and some of its readers only look at the copy already
    /// read: noticing the unlock reads it again.
    #[test]
    fn an_unlock_reads_the_vault_key_again() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        start_unlocked();
        use crate::backend::vault::seal;
        use crate::identity::linux_keyring::{fake, refuse_while_locked};
        seal::forget_cached();
        crate::identity::secret_store::put_plain(seal::KEY_ID, &hex::encode(&seal::test_key()[..])).unwrap();
        fake::set_locked(true);
        let _ = refuse_while_locked();
        set_keyring_locked(true);

        fake::set_locked(false);
        look_at_keyring_with(|| {});

        for _ in 0..200 {
            if seal::cached().is_some() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(seal::cached().is_some(), "read again after the unlock");
    }

    #[test]
    fn a_call_refused_for_a_locked_keyring_is_said_at_once() {
        start_unlocked();
        use crate::identity::linux_keyring::{fake, refuse_while_locked};
        // The status shows a lock only where there is a sign-in for it to hold up.
        saw_session(Some("me@example.com".to_string()));
        fake::set_locked(true);
        let _ = refuse_while_locked();
        keyring_refused_a_call();
        let locked = status().keyring_locked;
        fake::set_locked(false);
        assert!(locked, "not left to the next tick");
    }

    #[test]
    fn an_unlock_reads_again_what_was_left_out_for_want_of_the_vault_key() {
        if crate::test_support::ran_in_own_process() { return; } // it forgets the Vault key, which every test here shares
        start_unlocked();
        use crate::backend::vault::seal;
        use crate::identity::linux_keyring::{fake, refuse_while_locked};
        seal::forget_cached();
        crate::identity::secret_store::put_plain(seal::KEY_ID, &hex::encode(&seal::test_key()[..])).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let tx = std::sync::Mutex::new(tx);
        on_vault_key_back(move || {
            let _ = tx.lock().unwrap().send(seal::cached().is_some());
        });
        fake::set_locked(true);
        let _ = refuse_while_locked();
        set_keyring_locked(true);

        fake::set_locked(false);
        look_at_keyring_with(|| {});

        assert_eq!(rx.recv_timeout(std::time::Duration::from_secs(5)), Ok(true), "called once the key is read");
    }

    /// Any read of the sign-in looks at the keyring, so one between two ticks can be the first to find it unlocked.
    /// The subscriber is told all the same.
    #[test]
    fn an_unlock_another_read_saw_first_still_reaches_the_subscriber() {
        start_unlocked();
        use crate::identity::linux_keyring::{fake, refuse_while_locked};
        let told = std::cell::Cell::new(0);
        let tick = || look_at_keyring_with(|| told.set(told.get() + 1));
        fake::set_locked(true);
        let _ = refuse_while_locked();
        // What the tick that found it locked left behind.
        set_keyring_locked(true);

        fake::set_locked(false);
        refuse_while_locked().expect("unlocked");
        tick();
        assert_eq!(told.get(), 1);
        tick();
        assert_eq!(told.get(), 1, "told once");
    }

    /// The notes are held, never sent: the global handler here has no sender
    /// at all, so any attempt to send one would fail and be queued for retry.
    #[test]
    fn a_pause_note_waits_for_the_next_turn_and_its_end_replaces_it() {
        let handler = crate::backend::reactive::handler::get_global_handler();
        let (agent, block) = ("delivery-status-test-a", "delivery-status-test-block-a");
        handler.register_agent(agent, block, None).unwrap();
        hold(vec![note(agent, "[AgentMux] paused", NoteKind::Paused)]);
        assert!(handler.holds_system_note(agent, PAUSED_KEY));
        hold(vec![note(agent, "[AgentMux] were paused", NoteKind::Outage { seen: "[AgentMux] resumed".into() })]);
        assert!(!handler.holds_system_note(agent, PAUSED_KEY));
        let (message, notes) = held_notes::attach(block, "hi");
        notes.delivered();
        assert_eq!(message, "hi\n\n[AgentMux] were paused", "one note, not two");
        assert!(rt().retry.lock().unwrap().take().iter().all(|(n, _)| n.agent != agent), "nothing failed");
        handler.unregister_block(block);
    }

    #[test]
    fn an_agent_that_saw_the_pause_gets_the_plain_resume_note() {
        let handler = crate::backend::reactive::handler::get_global_handler();
        let (agent, block) = ("delivery-status-test-b", "delivery-status-test-block-b");
        handler.register_agent(agent, block, None).unwrap();
        hold(vec![note(agent, "[AgentMux] paused", NoteKind::Paused)]);
        let (_, notes) = held_notes::attach(block, "a turn during the pause");
        notes.delivered();
        hold(vec![note(agent, "[AgentMux] were paused", NoteKind::Outage { seen: "[AgentMux] resumed".into() })]);
        let (message, notes) = held_notes::attach(block, "hi");
        notes.delivered();
        assert_eq!(message, "hi\n\n[AgentMux] resumed");
        handler.unregister_block(block);
    }
}
