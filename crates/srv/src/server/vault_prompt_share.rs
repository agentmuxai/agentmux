// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A shared sign-in for a site's HTTP prompt, in an agent's own browser profile
//! (docs/specs/SPEC_VAULT_AGENTS_ENTER_CREDENTIALS_WHEREVER_ASKED_2026_11_16.md A11).
//!
//! The host's credential broker asks for a pane's profile, origin and realm, as it does for the profile's own
//! sign-ins ([`super::service::credential`]). When the profile is an agent's own and holds none, the login the person
//! shared with that agent answers. This module says whose profile it is, what the host is told, and which uses the
//! person has already said yes to: an "Always" from the share card, or the card's yes itself, which covers the one
//! prompt that was waiting for it.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use parking_lot::Mutex;

use crate::backend::browser_profiles_store::agent_profile_id;
use crate::backend::vault::{no_card, shares};
use crate::backend::vault::prompt_match;
use crate::backend::vault::signins::{self, ListedAs, ProfileOwner, Space};

use super::AppState;

/// How long the person's yes on a share card also answers the prompt that waited for it.
const YES_COVERS: Duration = Duration::from_secs(5 * 60);

/// The yeses given on a share card that no sign-in has used yet, by entry and agent uid, with when each lapses.
static YESES: LazyLock<Mutex<HashMap<(String, String), Instant>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// The person said yes on the share card of `entry` for agent `uid`: the next prompt it answers in the next
/// [`YES_COVERS`] is not asked about again.
pub(crate) fn yes_given(entry: &str, uid: &str) {
    yes_given_until(entry, uid, Instant::now() + YES_COVERS);
}

fn yes_given_until(entry: &str, uid: &str, until: Instant) {
    let mut yeses = YESES.lock();
    let now = Instant::now();
    yeses.retain(|_, lapses| *lapses > now);
    yeses.insert((entry.to_string(), uid.to_string()), until);
}

fn yes_waits(entry: &str, uid: &str) -> bool {
    YESES.lock().get(&(entry.to_string(), uid.to_string())).is_some_and(|lapses| *lapses > Instant::now())
}

/// The sign-in the yes was for has been given to the browser: the next one asks.
fn yes_used(entry: &str, uid: &str) {
    YESES.lock().remove(&(entry.to_string(), uid.to_string()));
}

/// The share of `entry` with `who` (an agent's uid, or `*`) was removed: a yes still waiting to be used goes with it.
pub(crate) fn share_removed(entry: &str, who: &str) {
    YESES.lock().retain(|(e, uid), _| e != entry || (who != shares::EVERY_AGENT && uid != who));
}

/// The agent whose own browser profile `profile` is: how its Vaults name it, and the name the person reads.
/// `None` for Personal, a named profile, and a profile whose agent is gone.
pub(crate) fn owner_of(state: &AppState, profile: &str) -> Option<(ProfileOwner, String)> {
    let id = profile.strip_prefix("profile:").filter(|id| id.starts_with("agent-"))?;
    let defs = state.mstore.agent_def_list().ok()?;
    let def = defs.into_iter().find(|d| agent_profile_id(&d.id) == id)?;
    Some((ProfileOwner { names: vec![def.slug.clone(), def.id.clone()], uid: def.id }, def.name))
}

/// Whether `space` is in the profile of an agent the person turned off for entry `entry_id`: nothing from the Vault
/// answers a prompt there.
pub(crate) fn turned_off(state: &AppState, space: &Space, entry_id: &str) -> bool {
    owner_of(state, &space.profile).is_some_and(|(owner, _)| owner.names.iter().any(|n| state.identity_store.vault_agent_is_off(n, entry_id).unwrap_or(true)))
}

/// What the host is told of a shared sign-in that answers a prompt: never the password, and the user name masked.
pub(crate) struct Found {
    pub username: String,
    /// The agent the login is shared with, as the person reads it.
    pub agent: String,
    /// The person already said yes to this use: the browser answers without asking.
    pub granted: bool,
}

/// The shared sign-in that answers `space`, when its profile is an agent's own.
pub(crate) fn lookup(state: &AppState, space: &Space) -> Result<Option<Found>, String> {
    let Some((owner, agent)) = owner_of(state, &space.profile) else { return Ok(None) };
    let store = &state.identity_store;
    let Some((row, username)) = signins::find_shared(store, space, &owner)? else { return Ok(None) };
    if turned_off(state, space, &row.id) {
        return Ok(None);
    }
    let name = owner.names.first().map(String::as_str).unwrap_or_default();
    // The yes was given for the login's site; at an origin it only lists it counts for an entry that asks nobody.
    let covered = signins::listed_as(&signins::fields_of(&row), &space.origin) == Some(ListedAs::Site) || no_card::yes_covers_extra_origins(&row);
    // A person-only or master login is never answered on a standing yes; the one the person just gave on the card still counts.
    let standing = !no_card::holds_back_row(&row) && shares::prompt_always(store, &row, (name, &owner.uid), &space.profile);
    let granted = covered && (standing || yes_waits(&row.id, &owner.uid));
    Ok(Some(Found { username: signins::mask(&username), agent, granted }))
}

/// The user name and password of the shared sign-in that answers `space`, for the browser to give the site. The use
/// is recorded as the agent's, and a yes from the share card is used up by it.
pub(crate) fn fill(state: &AppState, space: &Space) -> Result<Option<(String, zeroize::Zeroizing<String>)>, String> {
    let Some((owner, _)) = owner_of(state, &space.profile) else { return Ok(None) };
    let actor = owner.names.first().cloned().unwrap_or_default();
    let Some((shared, _)) = signins::find_shared(&state.identity_store, space, &owner)? else { return Ok(None) };
    if turned_off(state, space, &shared.id) {
        return Ok(None);
    }
    let Some((row, username, password)) = signins::fill_shared(&state.identity_store, space, &owner, &actor)? else { return Ok(None) };
    yes_used(&row.id, &owner.uid);
    Ok(Some((username, password)))
}

/// The profile pane `block_id` keeps its sign-ins under (`personal` or `profile:<id>`); empty for an Incognito pane, which
/// keeps none, and for a pane that is gone.
pub(crate) fn tab_profile(state: &AppState, block_id: &str) -> String {
    use crate::backend::obj::Block;
    state
        .mstore
        .get::<Block>(block_id)
        .ok()
        .flatten()
        .and_then(|b| signins::profile_for_tab(b.meta.get(crate::server::browser_identity::IDENTITY_META_KEY).and_then(|v| v.as_str())))
        .unwrap_or_default()
}

/// The login the browser may offer for the first time at a prompt that names a realm no login holds yet (the first-use
/// fallback, [`prompt_match`]), as the host is told of it: never the password, the user name masked.
pub(crate) struct First {
    pub username: String,
    /// The agent it is shared with, as the person reads it, when it reaches the pane by a share.
    pub agent: Option<String>,
}

/// The fallback login for `space`, if the first-use rules (see [`prompt_match`]) leave exactly one.
pub(crate) fn lookup_first(state: &AppState, space: &Space) -> Result<Option<First>, String> {
    let owner = owner_of(state, &space.profile);
    let found = prompt_match::resolve(&state.identity_store, space, owner.as_ref().map(|(o, _)| o))?;
    Ok(match found {
        Ok(m) if m.first && !turned_off(state, space, &m.row.id) => {
            // The question is asked: the `Fill` that follows may take this login, once, and nothing else.
            super::prompt_realm::offer(space, &m.row.id);
            Some(First { username: signins::mask(&m.username), agent: m.shared.then(|| owner.map(|(_, name)| name)).flatten() })
        }
        _ => None,
    })
}

/// The user name and password of the fallback login for `space`, for the browser to give the site once the person said
/// yes. The use is logged as a sign-in at a prompt, and the realm is written onto the login after the wait in
/// [`super::prompt_realm`] unless the site asks again first.
pub(crate) fn fill_first(state: &AppState, space: &Space) -> Result<Option<(String, zeroize::Zeroizing<String>)>, String> {
    let owner = owner_of(state, &space.profile);
    let store = &state.identity_store;
    let o = owner.as_ref().map(|(o, _)| o);
    let Ok(found) = prompt_match::resolve(store, space, o)? else { return Ok(None) };
    // Only the login `Lookup` offered, once: a `Fill` that follows no question gives nothing, whoever calls it.
    if !found.first || turned_off(state, space, &found.row.id) || !super::prompt_realm::take_offer(space, &found.row.id) {
        return Ok(None);
    }
    let agent_actor = o.and_then(|o| o.names.first().cloned()).unwrap_or_default();
    let Some(filled) = prompt_match::fill_first(store, space, o, &found.row.id, &agent_actor)? else { return Ok(None) };
    let (st, sp, id, actor) = (state.clone(), space.clone(), filled.id.clone(), filled.actor.clone());
    super::prompt_realm::note_filled(space, &filled.id);
    super::prompt_realm::arm(space, super::prompt_realm::commit_after(), move || record_realm(&st, &sp, &id, &actor));
    Ok(Some((filled.username, filled.password)))
}

/// The site did not ask again: write the realm onto the login the browser used, if it is still the one.
fn record_realm(state: &AppState, space: &Space, id: &str, actor: &str) {
    let owner = owner_of(state, &space.profile);
    match prompt_match::record_realm(&state.identity_store, space, owner.as_ref().map(|(o, _)| o), id, actor) {
        Ok(true) => super::vault_handlers::publish(state),
        Ok(false) => {}
        Err(e) => tracing::warn!("[credential] couldn't record a realm at first use: {e}"),
    }
}

/// Why nothing answers the prompt pane `block_id` met (a site's, or a proxy's), in words an agent reads; `None` when
/// something does. Never a value.
pub(crate) fn why_not(state: &AppState, block_id: &str, origin: &str, realm: &str, proxy: bool) -> Option<String> {
    let profile = tab_profile(state, block_id);
    if !signins::is_profile(&profile) {
        return Some("This pane keeps no saved sign-ins (a private pane keeps none), so nothing could answer its sign-in prompt.".to_string());
    }
    let space = Space { profile, origin: origin.to_string(), realm: realm.to_string(), proxy };
    let owner = owner_of(state, &space.profile);
    match prompt_match::resolve(&state.identity_store, &space, owner.as_ref().map(|(o, _)| o)) {
        Ok(Err(why)) => Some(prompt_match::words(&why, origin, realm)),
        _ => None,
    }
}

/// The site refused the shared sign-in given for `space`: it is marked, as the profile's own would be.
pub(crate) fn refused(state: &AppState, space: &Space) -> Result<(), String> {
    let Some((owner, _)) = owner_of(state, &space.profile) else { return Ok(()) };
    signins::refused_shared(&state.identity_store, space, &owner)
}

/// The site refused the first-use login it was just given for `space` (a login that names no realm yet, which neither
/// the profile's own nor a shared lookup by realm finds): it is marked like any refused login, and not offered again.
pub(crate) fn refused_first(state: &AppState, space: &Space) -> Result<(), String> {
    match super::prompt_realm::take_filled(space) {
        Some(id) => signins::refused_by_id(&state.identity_store, &id, &space.origin),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_yes_on_the_card_covers_one_use_and_lapses() {
        yes_given("login-a", "uid-1");
        assert!(yes_waits("login-a", "uid-1"));
        assert!(!yes_waits("login-a", "uid-2"), "another agent's prompt is still asked about");
        assert!(!yes_waits("login-b", "uid-1"), "another login's prompt is still asked about");
        yes_used("login-a", "uid-1");
        assert!(!yes_waits("login-a", "uid-1"), "the second prompt asks again");

        yes_given_until("login-c", "uid-1", Instant::now() - Duration::from_secs(1));
        assert!(!yes_waits("login-c", "uid-1"), "a yes nobody used in time is gone");
    }

    #[test]
    fn removing_the_share_ends_a_yes_that_still_waits() {
        yes_given("login-d", "uid-1");
        yes_given("login-d", "uid-2");
        yes_given("login-e", "uid-1");
        share_removed("login-d", "uid-1");
        assert!(!yes_waits("login-d", "uid-1"));
        assert!(yes_waits("login-d", "uid-2") && yes_waits("login-e", "uid-1"), "only the removed share's yes ends");
        share_removed("login-d", shares::EVERY_AGENT);
        assert!(!yes_waits("login-d", "uid-2"), "removing every agent's share ends them all for the login");
        assert!(yes_waits("login-e", "uid-1"));
    }
}
