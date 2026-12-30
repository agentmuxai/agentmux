// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! "Save to Vault?" for a sign-in a browser pane saw
//! (SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md §5.1, §5.2).
//!
//! The host hands srv the user name and password a page sent (`credential.Offer`);
//! srv holds them here, in memory, for 2 minutes, never logged. When the page
//! moves on (`credential.Settled`: a navigation, or the password field left the
//! page) the pane shows the offer from its block meta [`OFFER_META_KEY`], which
//! holds only the exact origin and the masked user name, never page text. The
//! person's answer (`browser.signin_offer_answer`, from the window only) saves it
//! into the tab's profile, remembers "never for this site", or drops it. The
//! offer goes after 2 minutes or the next navigation, and the held pair with it.
//!
//! A question that is up stays until its answer or the end of its time; what comes after it waits for its turn
//! ([`turns`]).
//!
//! Incognito never saves (§9.1). A step that asks only for the user name is held
//! the same 2 minutes and joined to the password step that follows.

use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use crate::backend::vault::setting_key::AGENTMUX;
use crate::backend::vault::signins::{self, Space};
use crate::backend::vault::signups;

use super::AppState;

#[path = "browser_signin_offer_turns.rs"]
mod turns;

/// The block meta key the pane reads the offer from.
pub(crate) const OFFER_META_KEY: &str = "browser:signin_offer";
/// How long a sign-in is held for the person's answer.
const HOLD: Duration = Duration::from_secs(120);
/// The same for a password change whose outcome couldn't be told: the person may be looking elsewhere.
const ASK_HOLD: Duration = Duration::from_secs(10 * 60);
/// A navigation this soon after the offer showed is the same sign-in finishing
/// (a redirect, or the field leaving and then the page moving), not the person
/// moving on.
const SETTLING: Duration = Duration::from_secs(5);
/// One offer per site in this long: a page luring clicks can't stack them up.
const PER_SITE: Duration = Duration::from_secs(15);

struct Held {
    id: String,
    profile: String,
    origin: String,
    username: Zeroizing<String>,
    password: Zeroizing<String>,
    update: bool,
    at: Instant,
    shown_at: Option<Instant>,
    /// Set once the sign-in was saved when its strip showed: what to undo. The password is then gone from this struct.
    saved: Option<signins::Saved>,
    /// This sign-in follows one just kept for the same user with another password (the first was probably wrong): its strip
    /// is not held back by the one-strip-per-site limit.
    retry: bool,
    /// A password change that couldn't be confirmed: asked at once, saved only on the person's answer, and a page
    /// moving on doesn't take the question away.
    unconfirmed: bool,
    /// The entry made on a sign-up that this asks about: a yes confirms it.
    made: Option<String>,
    /// A password change the site took that is saved only on the person's answer: a page moving on doesn't take the
    /// question away.
    ask: bool,
    /// A sign-in that waits, whose page has moved on: it comes up in its turn.
    moved_on: bool,
    /// A sign-in with the very password a question about a change was waiting to ask about: it stands for that question.
    for_change: bool,
    /// Counts up as it comes up after a wait, so that a timer set before is not taken for its own.
    turn: u32,
}

impl Held {
    fn new(profile: String, origin: &str, username: Zeroizing<String>, password: Zeroizing<String>, update: bool) -> Self {
        Self {
            id: uuid::Uuid::new_v4().to_string(),
            profile,
            origin: origin.to_string(),
            username,
            password,
            update,
            at: Instant::now(),
            shown_at: None,
            saved: None,
            retry: false,
            unconfirmed: false,
            made: None,
            ask: false,
            moved_on: false,
            for_change: false,
            turn: 0,
        }
    }

    fn hold(&self) -> Duration {
        if self.unconfirmed || self.ask {
            ASK_HOLD
        } else {
            HOLD
        }
    }
}

struct Identifier {
    origin: String,
    username: Zeroizing<String>,
    at: Instant,
}

#[derive(Default)]
struct Offers {
    /// The sign-in each pane holds: one at a time.
    held: HashMap<String, Held>,
    /// What waits for its turn, by pane, oldest first.
    waiting: HashMap<String, Vec<Held>>,
    /// Panes whose strip is being answered.
    answering: HashSet<String>,
    /// Panes looked at because something waits there.
    looking: HashSet<String>,
    /// A user name sent alone, by pane, for the password step.
    identifiers: HashMap<String, Identifier>,
    /// When each site last showed an offer, by profile and origin.
    shown: HashMap<(String, String), Instant>,
}

static OFFERS: LazyLock<Mutex<Offers>> = LazyLock::new(|| Mutex::new(Offers::default()));

/// What the person answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    Save,
    Never,
    NotNow,
    /// Put back what the save at the strip did.
    Undo,
}

impl Answer {
    pub(crate) fn parse(s: &str) -> Option<Self> {
        match s {
            "save" => Some(Self::Save),
            "never" => Some(Self::Never),
            "not_now" => Some(Self::NotNow),
            "undo" => Some(Self::Undo),
            _ => None,
        }
    }
}

/// The profile a pane keeps sign-ins under; `None` for Incognito or a pane that is gone.
pub(crate) fn profile_of(state: &AppState, block_id: &str) -> Option<String> {
    let block = state.mstore.get::<crate::backend::obj::Block>(block_id).ok().flatten()?;
    signins::profile_for_tab(block.meta.get(super::browser_identity::IDENTITY_META_KEY).and_then(Value::as_str))
}

/// The user name pane `block_id` was sent alone on `origin`, for the password step that now follows.
pub(crate) fn take_name(block_id: &str, origin: &str) -> Option<Zeroizing<String>> {
    let mut offers = OFFERS.lock();
    let fits = offers.identifiers.get(block_id).is_some_and(|i| i.origin == origin && i.at.elapsed() < HOLD);
    fits.then(|| offers.identifiers.remove(block_id)).flatten().map(|i| i.username)
}

/// Whether keeping `password` for `username` on `origin` is still a question: not one the Vault already has, nor for a
/// site the person said never. A Vault that can't be read is still asked about.
pub(crate) fn worth_asking(state: &AppState, block_id: &str, origin: &str, username: &str, password: &str) -> bool {
    let Some(profile) = profile_of(state, block_id) else { return false };
    let space = Space { profile, origin: origin.to_string(), realm: String::new(), proxy: false };
    decide(state, &space, username, password).is_some() || signins::saved_as(&state.identity_store, &space, username, password).is_err()
}

/// A sign-in was kept: the Vault pane shows it, and the page's key button has it.
fn now_kept(state: &AppState, block_id: &str) {
    super::vault_handlers::publish(state);
    super::browser_signin_fill::publish(state, block_id);
}

/// The site took a password change the person made on `origin` ([`super::browser_change`]): kept as a sign-in is, with
/// the strip's Undo, or only on the person's answer when `ask`. Returns what was saved at once.
pub(crate) fn changed(state: &AppState, block_id: &str, origin: &str, username: Zeroizing<String>, password: Zeroizing<String>, ask: bool) -> Option<signins::Saved> {
    let profile = profile_of(state, block_id)?;
    let space = Space { profile: profile.clone(), origin: origin.to_string(), realm: String::new(), proxy: false };
    let update = match decide(state, &space, &username, &password) {
        Some(update) => update,
        // A Vault that can't be read (a locked keyring): the person is still asked.
        None if ask && signins::saved_as(&state.identity_store, &space, &username, &password).is_err() => true,
        None => {
            super::browser_change::not_asked(state, &(profile, origin.to_string(), username.to_string()), &password);
            return None;
        }
    };
    let mut held = Held::new(profile, origin, username, password, update);
    if !ask {
        save_now(state, &mut held);
    }
    held.ask = held.saved.is_none();
    let saved = held.saved.clone();
    turns::put_up(state, block_id, held, false);
    if saved.is_some() {
        now_kept(state, block_id);
    }
    saved
}

/// The host saw a sign-in sent in pane `block_id`'s frame of `origin`: hold it
/// until the page moves on. `password` is `None` for a step that asks only for
/// the user name.
pub(crate) fn offer(state: &AppState, block_id: &str, origin: &str, username: Zeroizing<String>, password: Option<Zeroizing<String>>) {
    // What came of a password change sent before this can't be told any more.
    super::browser_change::give_up(state, block_id);
    super::browser_signup::give_up(state, block_id);
    let Some(profile) = profile_of(state, block_id) else { return };
    // What was held for panes that never moved on goes with time.
    let over: Vec<Held> = OFFERS.lock().held.extract_if(|_, h| h.at.elapsed() >= h.hold()).map(|(_, h)| h).collect();
    over.iter().for_each(|h| turns::not_shown(state, h));
    let mut guard = OFFERS.lock();
    let offers = &mut *guard;
    offers.identifiers.retain(|_, i| i.at.elapsed() < HOLD);
    let Some(password) = password.filter(|p| !p.is_empty()) else {
        if !username.is_empty() {
            let now = Instant::now();
            offers.identifiers.insert(block_id.to_string(), Identifier { origin: origin.to_string(), username, at: now });
            forget_identifier_later(block_id.to_string(), now);
        }
        return;
    };
    let joined = match offers.identifiers.remove(block_id) {
        Some(i) if username.is_empty() && i.origin == origin && i.at.elapsed() < HOLD => i.username,
        _ => username,
    };
    // What waits about this account is older than this sign-in. One that names no account says nothing of a named one.
    let older = |h: &Held| h.origin == origin && (*h.username == *joined || h.username.is_empty());
    let mut out_of_date: Vec<Held> = offers.drop_waiting(&profile, older).into_iter().map(|(_, h)| h).collect();
    // The one before it took the site's turn to show a strip, and showed none.
    let mut retry = out_of_date.iter().any(|h| h.moved_on);
    // A sign-in waiting here whose page never moved on didn't go through, or can't be told to have.
    if let Some(waiting) = offers.waiting.get_mut(block_id) {
        out_of_date.extend(waiting.extract_if(.., |h| h.is_sign_in() && !h.moved_on));
    }
    let held_back = super::browser_change::take_held(&profile, origin, &joined);
    let waits = offers.sign_in_waits(block_id, origin, &joined);
    // A newer sign-in in the pane replaces what it held, offered or not: an
    // earlier wrong password's "Update" must not outlive the right one. A question
    // about another account stays.
    let mut replaced = if waits { None } else { offers.held.remove(block_id) };
    out_of_date.extend(replaced.take_if(|h| h.is_sign_in()));
    let space = Space { profile: profile.clone(), origin: origin.to_string(), realm: String::new(), proxy: false };
    // The same user signing in again with another password right after one was kept: the kept one was probably the wrong
    // password (the person's Undo is gone with the strip), so what that save did is put back before this one is looked at.
    if let Some(saved) = replaced.as_ref().filter(|h| h.origin == origin && *h.username == *joined).and_then(|h| h.saved.as_ref()) {
        if signins::saved_as(&state.identity_store, &space, &joined, &password) == Ok(Some(false)) {
            match undo(state, block_id, saved) {
                Ok(()) => retry = true,
                Err(e) => tracing::warn!(error = %e, "[signin-offer] couldn't put back the sign-in a retry follows"),
            }
        }
    }
    // A password a sign-up sent and nothing confirmed: this sign-in confirms it, if the site takes it.
    let made = sent_on_sign_up(state, &space, &joined, &password);
    let update = if made.is_some() { Some(false) } else { decide(state, &space, &joined, &password) };
    match update {
        Some(update) => {
            let mut held = Held::new(profile.clone(), origin, joined.clone(), password.clone(), update);
            (held.made, held.retry) = (made, retry);
            let stood_for = |h: &Held| (h.is_change() || h.for_change) && h.of(origin, &joined) && *h.password == *password;
            held.for_change = out_of_date.iter().any(stood_for) || held_back.iter().any(|(_, p)| **p == *password);
            // Dropped after HOLD whether or not its offer ever shows (a failed sign-in
            // leaves the field up, a tab closes): the password isn't kept past that.
            expire_later(state.clone(), block_id.to_string(), held.id.clone(), held.turn, HOLD);
            if waits {
                offers.waiting.entry(block_id.to_string()).or_default().push(held);
            } else {
                offers.held.insert(block_id.to_string(), held);
            }
        }
        // A question about a password change stays unless this sign-in has one of its own to ask.
        None => offers.held.extend(replaced.filter(|h| h.unconfirmed || h.ask).map(|h| (block_id.to_string(), h))),
    }
    drop(guard);
    if waits {
        turns::look(state, block_id);
    }
    // One with this very password is this sign-in's own to offer, or the Vault has it by now.
    let stands = update.is_some() || signins::saved_as(&state.identity_store, &space, &joined, &password) == Ok(Some(true));
    out_of_date.iter().filter(|h| !stands || *h.password != *password).for_each(|h| turns::not_shown(state, h));
    let gone = held_back.iter().filter(|(_, p)| !stands || **p != *password);
    gone.for_each(|(account, p)| super::browser_change::not_asked(state, account, p));
    // The pair a showing bar offered is gone: so is the bar.
    turns::refresh(state, block_id);
}

/// The sent, unconfirmed entry this sign-in is with ([`signups::sent_as`]).
fn sent_on_sign_up(state: &AppState, space: &Space, username: &str, password: &str) -> Option<String> {
    signups::sent_as(&state.identity_store, space, username, password).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "[signin-offer] couldn't read the sign-ups' sign-ins");
        None
    })
}

/// The site took a sign-in with a password a sign-up sent: the entry `held` names is confirmed. Nothing is shown.
fn confirm_sign_up(state: &AppState, held: &Held) -> bool {
    let Some(made) = &held.made else { return false };
    signups::confirm_by(&state.identity_store, made, &held.username, &held.password, AGENTMUX).unwrap_or_else(|e| {
        tracing::warn!(error = %e, "[signin-offer] couldn't confirm the sign-up's sign-in");
        false
    })
}

/// A sign-up's entry confirmed by a sign-in just taken, while the next page can still show the site turned it down.
struct Confirmed {
    at: Instant,
    entry: String,
    origin: String,
    password: Zeroizing<String>,
    /// Documents the pane has loaded since.
    documents: u8,
}

static CONFIRMED: LazyLock<Mutex<HashMap<String, Confirmed>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
/// How long after such a sign-in the next page's sign-in form still takes the confirmation back.
const TAKEN_BACK_WITHIN: Duration = Duration::from_secs(60);

fn remember_confirmed(block_id: &str, held: Held) {
    let Some(entry) = held.made else { return };
    let at = Instant::now();
    let kept = Confirmed { at, entry, origin: held.origin, password: held.password, documents: 0 };
    CONFIRMED.lock().insert(block_id.to_string(), kept);
    // It carries the password: it goes when it can no longer be used, whether or not anything else happens.
    let block_id = block_id.to_string();
    tokio::spawn(async move {
        tokio::time::sleep(TAKEN_BACK_WITHIN).await;
        let mut confirmed = CONFIRMED.lock();
        if confirmed.get(&block_id).is_some_and(|c| c.at == at) {
            confirmed.remove(&block_id);
        }
    });
}

#[cfg(test)]
pub(crate) fn holds_confirmed(block_id: &str) -> bool {
    CONFIRMED.lock().contains_key(block_id)
}

/// Pane `block_id` loaded a new page: only the first one after a sign-in says what came of it.
pub(crate) fn navigated(block_id: &str) {
    let mut confirmed = CONFIRMED.lock();
    if let Some(c) = confirmed.get_mut(block_id) {
        c.documents += 1;
        if c.documents > 1 {
            confirmed.remove(block_id);
        }
    }
}

/// A sign-in form of `origin` shows in pane `block_id`. On the page after a sign-in that confirmed a sign-up's entry,
/// for the same site, the site may have turned it down: the entry is sent and unconfirmed again. Nothing is asked.
pub(crate) fn form_shown(state: &AppState, block_id: &str, origin: &str) {
    let back = {
        let mut confirmed = CONFIRMED.lock();
        match confirmed.get(block_id) {
            Some(c) if c.at.elapsed() < TAKEN_BACK_WITHIN && signins::same_site(&c.origin, origin) => confirmed.remove(block_id),
            _ => None,
        }
    };
    let Some(c) = back else { return };
    match signups::unconfirm(&state.identity_store, &c.entry, &c.password) {
        Ok(true) => super::vault_handlers::publish(state),
        Ok(false) => {}
        Err(e) => tracing::warn!(error = %e, "[signin-offer] couldn't take back a sign-up's confirmation"),
    }
}

/// A password change of `username` on `origin` couldn't be confirmed: the pane asks at once whether `password` is now
/// the one that works. Nothing is saved unless the person says so. `after_another`: it was held back for an earlier
/// question about the account.
pub(crate) fn ask_change(state: &AppState, block_id: &str, origin: &str, username: Zeroizing<String>, password: Zeroizing<String>, after_another: bool) {
    ask_unconfirmed(state, block_id, origin, username, password, None, after_another);
}

/// A sign-up sent with the password made for entry `made` couldn't be confirmed: the pane asks at once whether to keep
/// it as the sign-in. The entry stays unconfirmed unless the person says so.
pub(crate) fn ask_sign_up(state: &AppState, block_id: &str, origin: &str, username: Zeroizing<String>, password: Zeroizing<String>, made: String) {
    ask_unconfirmed(state, block_id, origin, username, password, Some(made), false);
}

/// Takes down the question about the change to `password` of `username` on `origin`, which the site turns out not to have
/// taken. Whether it was up or waiting.
pub(crate) fn drop_change_question(state: &AppState, block_id: &str, origin: &str, username: &str, password: &str) -> bool {
    let this = |h: &Held| h.ask && h.origin == origin && *h.username == *username && *h.password == *password;
    let was_up = OFFERS.lock().take(block_id, this).is_some();
    turns::refresh(state, block_id);
    was_up
}

/// Takes down the strip of what `saved` did in pane `block_id`, up or waiting: it has been put back.
pub(crate) fn drop_saved_strip(state: &AppState, block_id: &str, saved: &signins::Saved) {
    OFFERS.lock().take(block_id, |h| h.saved.as_ref() == Some(saved));
    turns::refresh(state, block_id);
}

/// Whether two changes may be of one account. A form that named none may be of any.
pub(crate) fn same_account(a: &str, b: &str) -> bool {
    a.is_empty() || b.is_empty() || a == b
}

/// Whether a question is up or waits, in a pane that is still there, about a change the site took of `username`'s password on
/// `origin`.
pub(crate) fn took_change_asked(state: &AppState, profile: &str, origin: &str, username: &str) -> bool {
    let there = |pane: &str| state.mstore.get::<crate::backend::obj::Block>(pane).ok().flatten().is_some();
    OFFERS.lock().all().any(|(pane, h)| h.ask && h.profile == profile && h.of(origin, username) && there(pane))
}

/// Takes down the questions about a password change of `username` on `origin` in `profile`, in every pane: a newer change
/// of that account, to `password`, is the one to ask about. What else waits about the account is older than the change
/// and goes too: sign-ins from before `at`, and the strip of an earlier change that was saved.
pub(crate) fn drop_change_questions(state: &AppState, profile: &str, origin: &str, username: &str, password: &str, at: Instant) {
    let older = |h: &Held| ((h.is_sign_in() && h.at < at) || h.saved.is_some()) && h.of(origin, username);
    let mut gone = OFFERS.lock().drop_waiting(profile, older);
    {
        let mut offers = OFFERS.lock();
        let of_account = |h: &Held| h.is_change() && h.profile == profile && h.of(origin, username);
        let panes: Vec<String> = offers.all().filter(|(_, h)| of_account(h)).map(|(pane, _)| pane.clone()).collect();
        gone.extend(panes.into_iter().filter_map(|pane| offers.take(&pane, of_account).map(|h| (pane, h))));
    }
    replaced(state, &gone, password);
    gone.iter().for_each(|(pane, _)| turns::refresh(state, pane));
}

/// `gone` went for a newer change to `password`, which stands for one to that very password.
fn replaced(state: &AppState, gone: &[(String, Held)], password: &str) {
    gone.iter().filter(|(_, h)| *h.password != password).for_each(|(_, h)| turns::not_shown(state, h));
}

/// The same for the sign-ins only: a change of that account sent `at`, which may have happened, is held back.
pub(crate) fn drop_waiting_sign_ins(state: &AppState, profile: &str, origin: &str, username: &str, password: &str, at: Instant) {
    let gone = OFFERS.lock().drop_waiting(profile, |h| h.is_sign_in() && h.at < at && h.of(origin, username));
    replaced(state, &gone, password);
}

/// Takes down a question about a sign-up: another password is being made or sent for it.
pub(crate) fn drop_sign_up_question(state: &AppState, block_id: &str) {
    let gone = OFFERS.lock().take(block_id, |h| h.made.is_some());
    gone.iter().for_each(|h| turns::not_shown(state, h));
    turns::refresh(state, block_id);
}

fn ask_unconfirmed(state: &AppState, block_id: &str, origin: &str, username: Zeroizing<String>, password: Zeroizing<String>, made: Option<String>, after_another: bool) {
    let Some(profile) = profile_of(state, block_id) else { return };
    let mut held = Held::new(profile, origin, username, password, made.is_none());
    (held.unconfirmed, held.made) = (true, made);
    turns::put_up(state, block_id, held, after_another);
}

/// Whether to offer saving `username` and `password` for `space`: `None` when
/// the person said never for the site or the Vault already holds exactly that;
/// `Some(true)` when it holds another password for that user (an update).
fn decide(state: &AppState, space: &Space, username: &str, password: &str) -> Option<bool> {
    let store = &state.identity_store;
    match store.browser_signin_never_has(&space.profile, &space.origin) {
        Ok(false) => {}
        Ok(true) => return None,
        Err(e) => {
            tracing::warn!(error = %e, "[signin-offer] couldn't read the never-save list");
            return None;
        }
    }
    match signins::saved_as(store, space, username, password) {
        Ok(None) => Some(false),
        Ok(Some(same)) => (!same).then_some(true),
        Err(e) => {
            tracing::warn!(error = %e, "[signin-offer] couldn't read the saved sign-ins");
            None
        }
    }
}

/// Pane `block_id`'s page moved on (a navigation, or the password field left the
/// page): a held sign-in's offer shows; one already showing goes, unless the
/// sign-in is still finishing.
pub(crate) fn settled(state: &AppState, block_id: &str) {
    let (mut kept, mut confirmed, mut unseen) = (false, None, Vec::new());
    {
        let mut guard = OFFERS.lock();
        let o = &mut *guard;
        let mut stays = true;
        if let Some(held) = o.held.get_mut(block_id) {
            match held.shown_at {
                _ if held.at.elapsed() >= held.hold() => stays = false,
                Some(_) if held.unconfirmed || held.ask => {}
                Some(at) => stays = at.elapsed() < SETTLING,
                None if held.made.is_some() => (stays, confirmed) = (false, Some(confirm_sign_up(state, held))),
                None if one_per_site(&mut o.shown, held) => {
                    held.shown_at = Some(Instant::now());
                    save_now(state, held);
                    kept = held.saved.is_some();
                }
                // A site that just showed one.
                None => stays = false,
            }
        }
        let gone = if stays { None } else { o.held.remove(block_id) };
        // A sign-in waiting behind a question comes up in its turn, now that its page has moved on.
        let behind = o.take(block_id, |h| h.is_sign_in() && !h.moved_on);
        let gone = match behind {
            Some(held) if held.made.is_some() => {
                unseen.extend(gone);
                confirmed = Some(confirm_sign_up(state, &held));
                Some(held)
            }
            Some(mut held) if one_per_site(&mut o.shown, &held) => {
                held.moved_on = true;
                o.waiting.entry(block_id.to_string()).or_default().push(held);
                gone
            }
            _ => gone,
        };
        match gone {
            Some(held) if confirmed == Some(true) => remember_confirmed(block_id, held),
            gone => unseen.extend(gone),
        }
    }
    unseen.iter().for_each(|h| turns::not_shown(state, h));
    if kept || confirmed == Some(true) {
        now_kept(state, block_id);
    }
    turns::refresh(state, block_id);
}

/// Whether the site of `held` may show a strip: one in [`PER_SITE`], but for a retry, and for one that stands for a
/// question. It counts as shown then.
fn one_per_site(shown: &mut HashMap<(String, String), Instant>, held: &Held) -> bool {
    let site = (held.profile.clone(), held.origin.clone());
    shown.retain(|_, at| at.elapsed() < PER_SITE);
    let may = held.retry || held.for_change || !shown.contains_key(&site);
    if may {
        shown.insert(site, Instant::now());
    }
    may
}

/// Keep the sign-in `held` offers, as the strip shows: nobody is asked first (the strip's Undo is the person's way back).
/// A failure leaves it unsaved, and the strip then asks as it did before.
fn save_now(state: &AppState, held: &mut Held) {
    let space = Space { profile: held.profile.clone(), origin: held.origin.clone(), realm: String::new(), proxy: false };
    match signins::save_undoable(&state.identity_store, &space, &held.username, &held.password) {
        Ok(saved) => {
            held.saved = Some(saved);
            // Kept sealed in the Vault now: the pane's copy is not needed, and Undo needs none.
            held.password = Zeroizing::new(String::new());
        }
        Err(e) => tracing::warn!(error = %e, "[signin-offer] couldn't save the sign-in at once: the strip asks"),
    }
}

/// What the pane shows: the exact origin and the masked user name, and whether
/// it replaces a saved password. Never the password, never page text.
fn banner(held: &Held) -> Value {
    json!({
        "id": held.id,
        "origin": held.origin,
        "user": if held.username.is_empty() { String::new() } else { signins::mask(&held.username) },
        "update": held.update,
        "saved": held.saved.is_some(),
        "unconfirmed": held.unconfirmed,
    })
}

fn show(state: &AppState, block_id: &str, banner: Value) {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(OFFER_META_KEY.to_string(), banner);
    if let Err(e) = super::http_shell::broadcast_meta_update(state, block_id, &meta) {
        tracing::warn!(error = %e, "[signin-offer] couldn't show the offer");
    }
}

/// Clear the bars saved with every pane srv holds no sign-in for. Called when
/// the host registers: a held sign-in never outlives srv, and a bar saved with a
/// pane must not keep offering one.
pub(crate) fn reset_bars(state: &AppState) {
    let live: std::collections::BTreeSet<String> = OFFERS.lock().held.keys().cloned().collect();
    clear_stale(state, OFFER_META_KEY, &live, "[signin-offer]");
}

/// Set block meta `key` to null on every pane that has it and isn't in `live`.
pub(crate) fn clear_stale(state: &AppState, key: &str, live: &std::collections::BTreeSet<String>, tag: &str) {
    let blocks = match state.mstore.get_all::<crate::backend::obj::Block>() {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(error = %e, "{tag} couldn't list panes to clear what they saved");
            return;
        }
    };
    for b in blocks.into_iter().filter(|b| !live.contains(&b.oid) && b.meta.get(key).is_some_and(|v| !v.is_null())) {
        let mut meta = crate::backend::obj::MetaMapType::new();
        meta.insert(key.to_string(), Value::Null);
        if let Err(e) = crate::server::http_shell::broadcast_meta_update(state, &b.oid, &meta) {
            tracing::debug!(pane = %b.oid, error = %e, "{tag} stale meta not cleared");
        }
    }
}

/// Drop the user name pane `block_id` sent alone at `at`, after HOLD.
fn forget_identifier_later(block_id: String, at: Instant) {
    tokio::spawn(async move {
        tokio::time::sleep(HOLD).await;
        let mut offers = OFFERS.lock();
        if offers.identifiers.get(&block_id).is_some_and(|i| i.at == at) {
            offers.identifiers.remove(&block_id);
        }
    });
}

/// Drop sign-in `id` after `after`, up or waiting, and take its offer down if it is up. Not once it came up from a wait:
/// it has a time of its own then.
fn expire_later(state: AppState, block_id: String, id: String, turn: u32, after: Duration) {
    tokio::spawn(async move {
        tokio::time::sleep(after).await;
        let gone = OFFERS.lock().take(&block_id, |h| h.id == id && h.turn == turn);
        gone.iter().for_each(|h| turns::not_shown(&state, h));
        turns::refresh(&state, &block_id);
    });
}

/// The person answered offer `id` in pane `block_id`.
pub(crate) fn answer(state: &AppState, block_id: &str, id: &str, answer: Answer) -> Result<(), String> {
    // A late or repeated answer to an offer that has gone leaves a newer one up,
    // and takes down a bar of its own that is still showing.
    let Some((held, answering)) = turns::Answering::of(block_id, id) else {
        turns::refresh(state, block_id);
        return Err("that offer has gone: the sign-in wasn't kept".to_string());
    };
    let store = &state.identity_store;
    let done = match (answer, held.saved.as_ref()) {
        // The strip showed a sign-in already kept: keeping it is nothing to do, and the other answers put it back.
        (Answer::Save | Answer::NotNow, Some(_)) => Ok(()),
        (Answer::Undo, Some(saved)) => undo(state, block_id, saved),
        (Answer::Never, Some(saved)) => undo(state, block_id, saved).and_then(|()| never(state, &held)),
        (Answer::Undo, None) => Err("nothing was saved, so there is nothing to undo".to_string()),
        (Answer::Save, None) => {
            let space = Space { profile: held.profile.clone(), origin: held.origin.clone(), realm: String::new(), proxy: false };
            keep(store, &space, &held).map(|()| now_kept(state, block_id))
        }
        (Answer::Never, None) => never(state, &held),
        (Answer::NotNow, None) => Ok(()),
    };
    if done.is_err() {
        keep_after_failure(block_id, held);
    }
    drop(answering);
    turns::refresh(state, block_id);
    done
}

/// The person's yes: the entry made on the sign-up is confirmed, or the pair is saved.
fn keep(store: &crate::backend::storage::store::Store, space: &Space, held: &Held) -> Result<(), String> {
    if let Some(made) = &held.made {
        if signups::confirm(store, made, &held.username, &held.password)? {
            return Ok(());
        }
    }
    signins::save(store, space, &held.username, &held.password).map(|_| ())
}

/// Put back what the save at the strip did, and tell the Vault pane and the page's key button.
fn undo(state: &AppState, block_id: &str, saved: &signins::Saved) -> Result<(), String> {
    signins::undo_saved(&state.identity_store, saved)?;
    now_kept(state, block_id);
    Ok(())
}

/// Never offer to save for this site again.
fn never(state: &AppState, held: &Held) -> Result<(), String> {
    state.identity_store.browser_signin_never_add(&held.profile, &held.origin, agentmux_common::time::now_ms()).map_err(|e| e.to_string())
}

/// An answer to `held` failed. The pair and its bar stay, so the person sees why
/// and can try again, unless its two minutes ran out while the answer was tried:
/// its expiry then found nothing to drop, and the password isn't kept past them.
fn keep_after_failure(block_id: &str, held: Held) {
    let mut offers = OFFERS.lock();
    // Checked under the lock the expiry takes: either it hasn't run yet and drops
    // the pair restored here, or it has, and the time is up. A newer one of the
    // same account that waits by now is the one to ask about.
    let newer = offers.waiting.get(block_id).is_some_and(|w| w.iter().any(|h| h.of(&held.origin, &held.username)));
    if held.at.elapsed() < held.hold() && !newer {
        offers.held.entry(block_id.to_string()).or_insert(held);
    }
}

/// `browser.signin_offer_answer`, from the window only: an agent can't save,
/// refuse or drop the person's sign-in for them.
pub(crate) fn register(engine: &std::sync::Arc<crate::backend::rpc::engine::WshRpcEngine>, state: &AppState) {
    use crate::backend::rpc_types::{CommandBrowserSigninOfferAnswerData, COMMAND_BROWSER_SIGNIN_OFFER_ANSWER};
    let st = state.clone();
    engine.register_typed(COMMAND_BROWSER_SIGNIN_OFFER_ANSWER, move |req: CommandBrowserSigninOfferAnswerData, ctx| {
        let state = st.clone();
        async move {
            ctx.operator_only("only the person answers an offer to save their sign-in")?;
            let answer = Answer::parse(&req.answer).ok_or_else(|| format!("answer is save, never, not_now or undo, not {:?}", req.answer))?;
            let st = state.clone();
            tokio::task::spawn_blocking(move || self::answer(&st, &req.block_id, &req.id, answer)).await.map_err(|e| e.to_string())?
        }
    });
}

#[cfg(test)]
#[path = "browser_signin_offer_tests.rs"]
mod tests;
