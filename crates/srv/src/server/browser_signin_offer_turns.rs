// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whose turn the strip of a browser pane is. A pane shows one offer or question at a time, and a question that is up
//! stays until it is answered or its time is over: what comes after it waits here and comes up a moment after the strip
//! is free. Only a newer one of the same site and account takes its place. Everything here is decided under the one lock
//! of [`OFFERS`], and the strip is always drawn from what the pane then holds ([`refresh`]).

use super::*;

/// How often a pane with something waiting is looked at.
#[cfg(not(test))]
const LOOK: Duration = Duration::from_millis(500);
#[cfg(test)]
const LOOK: Duration = Duration::from_millis(20);
/// How long the strip stays empty before the next one comes up, so that a click meant for the last one is over.
#[cfg(not(test))]
pub(super) const PAUSE: Duration = Duration::from_secs(1);
#[cfg(test)]
pub(super) const PAUSE: Duration = Duration::from_millis(60);

impl Held {
    /// Whether this is about `username` on `origin`.
    pub(super) fn of(&self, origin: &str, username: &str) -> bool {
        self.origin == origin && same_account(&self.username, username)
    }

    /// A sign-in the page sent that no strip has shown yet.
    pub(super) fn is_sign_in(&self) -> bool {
        self.shown_at.is_none() && self.saved.is_none() && !self.unconfirmed && !self.ask
    }

    /// Up, and nothing is saved without the person's answer.
    fn is_question(&self) -> bool {
        self.shown_at.is_some() && self.saved.is_none()
    }

    /// A password change that is saved only on the person's answer.
    pub(super) fn is_change(&self) -> bool {
        self.ask || (self.unconfirmed && self.made.is_none())
    }

    /// How long it may wait for its turn. A sign-in's password isn't kept past its two minutes.
    fn wait(&self) -> Duration {
        if self.is_sign_in() {
            HOLD
        } else {
            ASK_HOLD
        }
    }
}

impl Offers {
    /// Whether something waits in pane `block_id` that can come up as soon as the strip is free.
    fn next_is_ready(&self, block_id: &str) -> bool {
        self.waiting.get(block_id).is_some_and(|w| w.iter().any(|h| !h.is_sign_in() || h.moved_on))
    }

    /// Whether a sign-in of `username` on `origin` in pane `block_id` has to wait for its turn.
    pub(super) fn sign_in_waits(&self, block_id: &str, origin: &str, username: &str) -> bool {
        match self.held.get(block_id) {
            // One no strip has shown yet gives way to it, as its page's earlier try.
            Some(h) if h.of(origin, username) || h.is_sign_in() => false,
            up => up.is_some_and(Held::is_question) || self.answering.contains(block_id) || self.next_is_ready(block_id),
        }
    }

    /// Takes out of `profile`'s panes what waits there and is `older` than what is known now.
    pub(super) fn drop_waiting(&mut self, profile: &str, older: impl Fn(&Held) -> bool) -> Vec<(String, Held)> {
        let mut gone = Vec::new();
        for (pane, waiting) in &mut self.waiting {
            let (out, stay) = std::mem::take(waiting).into_iter().partition(|h: &Held| h.profile == profile && older(h));
            *waiting = stay;
            gone.extend(<Vec<Held>>::into_iter(out).map(|h| (pane.clone(), h)));
        }
        gone
    }

    /// Takes the first of pane `block_id` that `is`, up or waiting.
    pub(super) fn take(&mut self, block_id: &str, is: impl Fn(&Held) -> bool) -> Option<Held> {
        if self.held.get(block_id).is_some_and(&is) {
            return self.held.remove(block_id);
        }
        let waiting = self.waiting.get_mut(block_id)?;
        let i = waiting.iter().position(is)?;
        Some(waiting.remove(i))
    }

    /// Every offer and question, up or waiting, with its pane.
    pub(super) fn all(&self) -> impl Iterator<Item = (&String, &Held)> {
        self.held.iter().chain(self.waiting.iter().flat_map(|(pane, w)| w.iter().map(move |h| (pane, h))))
    }
}

/// Shows `held` in pane `block_id`, or lets it wait while the pane shows another account's. What waited there about the
/// same account goes: this is newer. `after_another`: it was held back for an earlier question, so it comes up only after
/// the pause even when the strip is free.
pub(super) fn put_up(state: &AppState, block_id: &str, mut held: Held, after_another: bool) {
    held.at = Instant::now();
    held.shown_at = None;
    let (id, turn, password) = (held.id.clone(), held.turn, held.password.clone());
    let (up, lasts, older) = {
        let mut guard = OFFERS.lock();
        let o = &mut *guard;
        let mut older = Vec::new();
        if let Some(waiting) = o.waiting.get_mut(block_id) {
            (older, *waiting) = std::mem::take(waiting).into_iter().partition(|h| h.of(&held.origin, &held.username));
        }
        let free = match o.held.get(block_id) {
            // The newer one takes its place, whatever else waits.
            Some(up) => up.of(&held.origin, &held.username),
            None => !o.answering.contains(block_id) && !o.next_is_ready(block_id),
        };
        if after_another || !free {
            let lasts = held.wait();
            o.waiting.entry(block_id.to_string()).or_default().push(held);
            (false, lasts, older)
        } else {
            held.shown_at = Some(held.at);
            let lasts = held.hold();
            older.extend(o.held.insert(block_id.to_string(), held));
            (true, lasts, older)
        }
    };
    older.iter().filter(|h| *h.password != *password).for_each(|h| not_shown(state, h));
    expire_later(state.clone(), block_id.to_string(), id, turn, lasts);
    if up {
        refresh(state, block_id);
    } else {
        look(state, block_id);
    }
}

/// Brings up what waits in pane `block_id`, one at a time, for as long as something does.
pub(super) fn look(state: &AppState, block_id: &str) {
    if !OFFERS.lock().looking.insert(block_id.to_string()) {
        return;
    }
    let (state, block_id) = (state.clone(), block_id.to_string());
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(LOOK).await;
            if state.mstore.get::<crate::backend::obj::Block>(&block_id).ok().flatten().is_none() {
                let gone = {
                    let mut o = OFFERS.lock();
                    o.looking.remove(&block_id);
                    o.waiting.remove(&block_id).unwrap_or_default()
                };
                return gone.iter().for_each(|h| not_shown(&state, h));
            }
            {
                let mut o = OFFERS.lock();
                if o.waiting.get(&block_id).is_none_or(Vec::is_empty) {
                    o.waiting.remove(&block_id);
                    o.looking.remove(&block_id);
                    return;
                }
                if !free(&o, &block_id) || !o.next_is_ready(&block_id) {
                    continue;
                }
            }
            tokio::time::sleep(PAUSE).await;
            come_up(&state, &block_id);
        }
    });
}

fn free(o: &Offers, block_id: &str) -> bool {
    !o.held.contains_key(block_id) && !o.answering.contains(block_id)
}

/// The next one that waits in pane `block_id` comes up, if the strip is still free.
fn come_up(state: &AppState, block_id: &str) {
    let (id, turn, lasts, kept) = {
        let mut guard = OFFERS.lock();
        let o = &mut *guard;
        if !free(o, block_id) {
            return;
        }
        let Some(mut held) = o.take(block_id, |h| !h.is_sign_in() || h.moved_on) else { return };
        // The person may have said never for the site since, or the Vault may have this very password by now.
        if held.saved.is_none() && held.made.is_none() && !still_open(state, &held) {
            drop(guard);
            return not_shown(state, &held);
        }
        let keep = held.is_sign_in();
        // A timer from while it waited is not its own any more.
        held.turn += 1;
        let now = Instant::now();
        held.shown_at = Some(now);
        if keep {
            save_now(state, &mut held);
        }
        // A sign-in's password that couldn't be saved isn't kept past the two minutes it had when it was sent.
        if !keep || held.saved.is_some() {
            held.at = now;
        }
        let up = (held.id.clone(), held.turn, held.hold().saturating_sub(held.at.elapsed()), keep && held.saved.is_some());
        o.held.insert(block_id.to_string(), held);
        up
    };
    expire_later(state.clone(), block_id.to_string(), id, turn, lasts);
    if kept {
        now_kept(state, block_id);
    }
    refresh(state, block_id);
}

fn still_open(state: &AppState, h: &Held) -> bool {
    let space = Space { profile: h.profile.clone(), origin: h.origin.clone(), realm: String::new(), proxy: false };
    decide(state, &space, &h.username, &h.password).is_some() || signins::saved_as(&state.identity_store, &space, &h.username, &h.password).is_err()
}

/// `h` goes. If it never came up, Activity says so of a password change, asked about or saved. Anything else goes as an
/// offer does.
pub(super) fn not_shown(state: &AppState, h: &Held) {
    use crate::server::browser_change::{not_asked, saved_unseen};
    if h.shown_at.is_some() {
        return;
    }
    if let Some(saved) = &h.saved {
        saved_unseen(state, &saved.id, &h.origin);
    } else if h.is_change() || h.for_change {
        not_asked(state, &(h.profile.clone(), h.origin.clone(), h.username.to_string()), &h.password);
    }
}

/// Draws pane `block_id`'s strip from what the pane holds now, whoever changed that last.
pub(super) fn refresh(state: &AppState, block_id: &str) {
    static DRAWING: Mutex<()> = Mutex::new(());
    let _one_at_a_time = DRAWING.lock();
    let Some(block) = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten() else { return };
    let strip = OFFERS.lock().held.get(block_id).filter(|h| h.shown_at.is_some()).map_or(Value::Null, banner);
    if block.meta.get(OFFER_META_KEY).unwrap_or(&Value::Null) != &strip {
        show(state, block_id, strip);
    }
}

/// An answer being carried out: until it is, the pane's strip is nobody else's.
pub(super) struct Answering<'a>(&'a str);

impl<'a> Answering<'a> {
    /// Takes offer `id` out of pane `block_id` for its answer; `None` when it is not the one up.
    pub(super) fn of(block_id: &'a str, id: &str) -> Option<(Held, Self)> {
        let mut o = OFFERS.lock();
        if o.held.get(block_id).is_none_or(|h| h.id != id) {
            return None;
        }
        let held = o.held.remove(block_id)?;
        o.answering.insert(block_id.to_string());
        Some((held, Self(block_id)))
    }
}

impl Drop for Answering<'_> {
    fn drop(&mut self) {
        OFFERS.lock().answering.remove(self.0);
    }
}
