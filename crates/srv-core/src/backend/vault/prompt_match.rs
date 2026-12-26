// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Which saved login answers a site's HTTP sign-in prompt, and why none does when none does.
//!
//! A prompt names a site (its exact origin) and a realm the site chose. A login saved for that origin and realm
//! answers it ([`signins::find`], [`signins::find_shared`]): that is the match, and nothing here changes it. The
//! person is never asked to type a realm into a form; the browser captures it. So a login saved for the origin that
//! names no realm yet answers its first prompt as a **fallback**, once, and only when every one of these holds:
//!
//! * the origin is `https` (or loopback, for development): a prompt on plain `http` is never answered by guess;
//! * the login is for exactly this origin, names no realm and no proxy, is reachable from this profile (its own, or
//!   shared with the agent whose profile it is), and was not refused by the site;
//! * it is the only such login: two or more are never chosen between;
//! * it never filled a web form (a login a site's own form has used is the person's website login, not the browser's
//!   sign-in box);
//! * the person says yes to that use ("Allow once", never "Always"), see the broker in the host.
//!
//! The realm is written onto the login only after the site accepted the sign-in ([`record_realm`]); from then on it
//! is an ordinary login with a realm, and the first-use rules above no longer apply to it.
//!
//! **Other sites.** A login may list further origins it is used on (`also_sites`). Where no login is saved for the
//! prompt's own origin, one that lists it answers, under the same rules, and one that names a realm only for that
//! realm. The person is asked each time, with the login's own site named: a yes remembered for that site does not
//! count there. No realm is written, and a refusal there marks that site only ([`signins::refused_by_id`]): the login
//! still works on its own. What the person then types is saved for that origin.

use std::collections::{BTreeMap, BTreeSet};

use agentmux_common::time::now_ms;

use super::signins::{self, ProfileOwner, Space};
use super::{record, shares, vaults};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

/// The action a first-use fallback is logged as: apart from [`signins::SIGNED_IN`], which a web form's sign-in also
/// logs, so that "used at a prompt" can never be mistaken for "used in a form".
pub const SIGNED_IN_AT_PROMPT: &str = "signed in at a prompt";
/// The line that says the browser wrote the realm onto the login.
pub const REALM_RECORDED: &str = "realm recorded at first use";

/// What a login did before that makes it the person's website login: any of these in its history keeps it out of the
/// fallback. A sign-in at a prompt is not among them.
const FORM_USES: [&str; 5] = ["filled a web form", signins::SIGNED_IN, "filled on sign-up", "sent on sign-up", "filled on password change"];

/// The longest realm the browser writes onto a login. A longer one is still answered by asking, every time.
const MAX_REALM: usize = 200;

/// The login that answers a prompt.
#[derive(Debug, Clone)]
pub struct Match {
    pub row: VaultRow,
    pub username: String,
    /// The person shared it with the agent whose profile this is (the use is the agent's).
    pub shared: bool,
    /// `true` when the host asks with "Allow once" and "Deny" only: the first-use fallback (the login names no realm
    /// yet), or a login that answers at one of its other sites.
    pub first: bool,
    /// The prompt's origin is one of the login's other sites, not its own.
    pub extra_site: bool,
}

impl Match {
    /// The login's own site, for the question to name, when the prompt's origin is one of its other sites.
    pub fn saved_site(&self) -> Option<String> {
        self.extra_site.then(|| signins::fields_of(&self.row).remove(signins::SITE).unwrap_or_default())
    }
}

/// Why nothing answers a prompt. Never a value: at most the names of realms.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// No login is saved for this site that this profile may use.
    NoLogin,
    /// A login for this site exists in a Vault the agent may use, but it is not shared with this agent's profile.
    NotShared,
    /// The only logins for this site were refused by the site earlier.
    Refused,
    /// The prompt is a proxy's, or names no realm: there is nothing to record, so nothing is tried by guess.
    NoRealm,
    /// The site is not `https`: a login without a realm is never tried there.
    Insecure,
    /// Two or more logins for this site name no realm: the browser does not choose between them.
    Several(usize),
    /// Logins for this site are saved for other realms (named, sorted).
    RealmMismatch(Vec<String>),
    /// The one login without a realm has filled a web form: it is the person's website login.
    FormUse,
}

/// Whether `origin` is one a login without a realm may be tried on by guess: `https`, or loopback for development.
pub fn secure_origin(origin: &str) -> bool {
    let Ok(u) = url::Url::parse(origin.trim()) else { return false };
    match u.scheme() {
        "https" => true,
        "http" => matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]" | "::1")),
        _ => false,
    }
}

/// A login for `s.origin` this profile may reach, and whether it reaches it by a share.
struct Reach {
    row: VaultRow,
    shared: bool,
}

/// Every login whose fields `covers` takes (those of the prompt's origin) that `s.profile` can use: its own (kept for
/// the profile, in the Vault the profile keeps its sign-ins in) and the ones shared with the agent whose own profile it
/// is, in a Vault that agent may use. Refused ones are included; the caller tells them apart. The second value counts
/// the ones in a Vault the agent may use that are not shared with it (only for an agent's own profile).
fn reach(store: &Store, s: &Space, owner: Option<&ProfileOwner>, covers: &dyn Fn(&BTreeMap<String, String>) -> bool) -> Result<(Vec<Reach>, usize), String> {
    let vault = signins::vault_for(store, &s.profile)?;
    let agent = owner.filter(|o| s.profile == format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(&o.uid)));
    let mut within = Vec::new();
    let mut unshared = 0;
    for row in store.vault_list().map_err(|e| e.to_string())? {
        let f = signins::fields_of(&row);
        if row.kind != "login" || !covers(&f) {
            continue;
        }
        if f.get(signins::PROFILE).map(String::as_str) == Some(s.profile.as_str()) && row.vault_id == vault {
            within.push(Reach { row, shared: false });
            continue;
        }
        let Some(o) = agent else { continue };
        let mut usable = false;
        for name in &o.names {
            usable = usable || vaults::entry_row_usable(store, &row.vault_id, Some(name))?;
        }
        if !usable {
            continue;
        }
        if shares::names(&f, &o.uid) {
            within.push(Reach { row, shared: true });
        } else {
            unshared += 1;
        }
    }
    within.sort_by(|a, b| b.row.updated_at.cmp(&a.row.updated_at));
    Ok((within, unshared))
}

/// Whether the login's own site is `origin`.
fn saved_for_site(f: &BTreeMap<String, String>, origin: &str) -> bool {
    signins::same_site(f.get(signins::SITE).map(String::as_str).unwrap_or(""), origin)
}

/// Whether the login has ever been used in a web form (or a sign-up, or a password change): in its history, whatever
/// the outcome.
fn used_in_forms(store: &Store, row: &VaultRow) -> Result<bool, String> {
    Ok(!store.vault_activity_for_entry(&row.id, &FORM_USES, row.created_at, 1).map_err(|e| e.to_string())?.is_empty())
}

/// The login that answers the prompt `s`, or why none does. The order: the profile's own login for the origin and
/// realm, then the one shared with the agent, then (a site prompt that names a realm) the first-use fallback.
pub fn resolve(store: &Store, s: &Space, owner: Option<&ProfileOwner>) -> Result<Result<Match, Why>, String> {
    if let Some((row, username)) = signins::find(store, s)? {
        return Ok(Ok(Match { row, username, shared: false, first: false, extra_site: false }));
    }
    if let Some(o) = owner {
        if let Some((row, username)) = signins::find_shared(store, s, o)? {
            return Ok(Ok(Match { row, username, shared: true, first: false, extra_site: false }));
        }
    }
    let (all, unshared) = reach(store, s, owner, &|f| saved_for_site(f, &s.origin))?;
    if all.is_empty() && unshared == 0 {
        return on_other_site(store, s, owner);
    }
    let live: Vec<&Reach> = all.iter().filter(|r| signins::offered(&r.row)).collect();
    if live.is_empty() {
        return Ok(Err(if all.is_empty() { Why::NotShared } else { Why::Refused }));
    }
    let fields: Vec<_> = live.iter().map(|r| signins::fields_of(&r.row)).collect();
    if s.proxy {
        return Ok(Err(Why::NoRealm));
    }
    let candidates: Vec<usize> = (0..live.len()).filter(|&i| !shares::answers_prompt(&fields[i])).collect();
    if candidates.is_empty() {
        let realms: BTreeSet<String> = fields.iter().filter_map(|f| f.get(signins::REALM).cloned()).collect();
        return Ok(Err(if realms.is_empty() { Why::NoLogin } else { Why::RealmMismatch(realms.into_iter().collect()) }));
    }
    if s.realm.is_empty() {
        return Ok(Err(Why::NoRealm));
    }
    if !secure_origin(&s.origin) {
        return Ok(Err(Why::Insecure));
    }
    if candidates.len() > 1 {
        return Ok(Err(Why::Several(candidates.len())));
    }
    let one = live[candidates[0]];
    if used_in_forms(store, &one.row)? {
        return Ok(Err(Why::FormUse));
    }
    let username = fields[candidates[0]].get(signins::USERNAME).cloned().unwrap_or_default();
    Ok(Ok(Match { row: one.row.clone(), username, shared: one.shared, first: true, extra_site: false }))
}

/// The login that lists the prompt's origin among its other sites, when none is saved for the origin itself. One that
/// names the prompt's realm is taken before one that names none, which is tried under the first-use rules.
fn on_other_site(store: &Store, s: &Space, owner: Option<&ProfileOwner>) -> Result<Result<Match, Why>, String> {
    if s.proxy {
        return Ok(Err(Why::NoLogin));
    }
    let listed = |f: &BTreeMap<String, String>| f.contains_key(signins::SITE) && !f.contains_key(signins::PROXY) && signins::also_of(f).iter().any(|o| signins::same_site(o, &s.origin));
    let (all, unshared) = reach(store, s, owner, &listed)?;
    let live: Vec<&Reach> = all.iter().filter(|r| signins::offered(&r.row) && !signins::still_refused_at(store, &r.row, &s.origin).unwrap_or(true)).collect();
    if live.is_empty() {
        return Ok(Err(if !all.is_empty() {
            Why::Refused
        } else if unshared > 0 {
            Why::NotShared
        } else {
            Why::NoLogin
        }));
    }
    if s.realm.is_empty() {
        return Ok(Err(Why::NoRealm));
    }
    if !secure_origin(&s.origin) {
        return Ok(Err(Why::Insecure));
    }
    let realm_of = |r: &&Reach| signins::fields_of(&r.row).get(signins::REALM).cloned();
    let mut candidates: Vec<&Reach> = live.iter().copied().filter(|r| realm_of(r).as_deref() == Some(s.realm.as_str())).collect();
    let by_realm = !candidates.is_empty();
    if !by_realm {
        candidates = live.iter().copied().filter(|r| realm_of(r).is_none()).collect();
    }
    let one = match candidates.as_slice() {
        [] => {
            let realms: BTreeSet<String> = live.iter().filter_map(realm_of).collect();
            return Ok(Err(Why::RealmMismatch(realms.into_iter().collect())));
        }
        [one] => *one,
        many => return Ok(Err(Why::Several(many.len()))),
    };
    if !by_realm && used_in_forms(store, &one.row)? {
        return Ok(Err(Why::FormUse));
    }
    let username = signins::fields_of(&one.row).get(signins::USERNAME).cloned().unwrap_or_default();
    Ok(Ok(Match { row: one.row.clone(), username, shared: one.shared, first: true, extra_site: true }))
}

/// What a first-use fill hands the browser, and who it is logged as.
pub struct Filled {
    pub username: String,
    pub password: zeroize::Zeroizing<String>,
    /// The login's entry id: what [`record_realm`] is told once the site accepted the sign-in.
    pub id: String,
    /// Who the use is the record of: the agent (`agent_actor`) for a shared login, the person for the profile's own.
    pub actor: String,
}

/// The password of the fallback login `id` for `s`, once the person said yes, logged as a sign-in at a prompt under
/// the actor in [`Filled`]. Refuses unless the login is still, now, the one [`resolve`] finds as the fallback: a login
/// that changed between the question and the answer (a second one saved, a form filled, a realm set) is never used.
pub fn fill_first(store: &Store, s: &Space, owner: Option<&ProfileOwner>, id: &str, agent_actor: &str) -> Result<Option<Filled>, String> {
    let Ok(found) = resolve(store, s, owner)? else { return Ok(None) };
    if !found.first || found.row.id != id {
        return Ok(None);
    }
    let parts = super::seal::open(&super::seal::key(false)?, &found.row.id, &found.row.sealed)?;
    let password = zeroize::Zeroizing::new(parts.get("password").unwrap_or("").to_string());
    let actor = if found.shared { agent_actor } else { super::PERSON }.to_string();
    record(store, &found.row.id, &found.row.label, &actor, SIGNED_IN_AT_PROMPT, &s.origin, "done");
    if let Err(e) = store.vault_touch(&found.row.id, now_ms()) {
        tracing::warn!(error = %e, "vault: couldn't note a sign-in's use");
    }
    Ok(Some(Filled { username: found.username, password, id: found.row.id, actor }))
}

/// Writes the realm of `s` onto login `id`, which the site accepted a first-use fallback for. Only when the login is
/// still, now, the one [`resolve`] finds as the fallback for `s` (so nothing changed it since, and every rule above
/// still holds) and the realm is a plain label. History says who and when. Returns whether it was written.
pub fn record_realm(store: &Store, s: &Space, owner: Option<&ProfileOwner>, id: &str, actor: &str) -> Result<bool, String> {
    // A realm is the server's own text: only a plain line (no control, format or separator characters) is written.
    if s.realm.is_empty() || s.realm.chars().count() > MAX_REALM || !agentmux_common::plain_label::is_plain(&s.realm) {
        return Ok(false);
    }
    let Ok(found) = resolve(store, s, owner)? else { return Ok(false) };
    if !found.first || found.extra_site || found.row.id != id {
        return Ok(false);
    }
    let row = found.row;
    let mut fields = signins::fields_of(&row);
    fields.insert(signins::REALM.to_string(), s.realm.clone());
    let changed = VaultRow { fields: serde_json::to_string(&fields).map_err(|e| e.to_string())?, updated_at: now_ms(), ..row.clone() };
    if !store.vault_update_kept(&changed, &row.sealed, &row.fields, None).map_err(|e| e.to_string())? {
        return Ok(false);
    }
    record(store, &row.id, &row.label, actor, REALM_RECORDED, &format!("{} (realm {})", s.origin, s.realm), "done");
    // For muxlog: the entry, the site and who. No user name and no value.
    tracing::info!(entry = %row.id, origin = %s.origin, actor = %actor, "vault: realm recorded at first use of a sign-in at a prompt");
    Ok(true)
}

/// What an agent, or a person, is told when nothing answers the prompt for `realm` of `origin`. Names a site and at most
/// a few realms, never a user name or a value.
pub fn words(why: &Why, origin: &str, realm: &str) -> String {
    let site = origin_words(origin);
    match why {
        Why::NoLogin => format!("No saved sign-in for {site} is available to this pane's profile, so nothing could answer its sign-in prompt. One counts when that exact origin is its site or one of its also_sites (Vault update adds one), and it is saved for this profile or shared with its agent (Vault share), in a Vault the agent may use."),
        Why::NotShared => format!("A saved sign-in for {site} exists, but it is not shared with this agent's profile: ask the person to share it with Vault `share`."),
        Why::Refused => format!("The saved sign-in for {site} was turned down by the site earlier, so it is not tried again: the person can check its password in the Vault."),
        Why::NoRealm => format!("{site} asked for a sign-in that names no realm (or a proxy's), and a saved sign-in is only answered for a site prompt that names its realm."),
        Why::Insecure => format!("{site} is not served over https, so a saved sign-in that names no realm is never tried on it: the person can set the realm on the sign-in."),
        Why::Several(n) => format!("{n} saved sign-ins for {site} name no realm, so none was chosen for realm \"{}\": the person can set the realm on the right one.", shown(realm)),
        Why::RealmMismatch(realms) => {
            let named: Vec<String> = realms.iter().take(3).map(|r| format!("\"{}\"", shown(r))).collect();
            let more = if realms.len() > 3 { format!(" and {} more", realms.len() - 3) } else { String::new() };
            format!("The saved sign-ins for {site} are for realm {}{more}, not \"{}\": the person can save or edit one for this realm.", named.join(", "), shown(realm))
        }
        Why::FormUse => format!("The saved sign-in for {site} has been used on the site's own web forms, so it is not tried at a prompt for realm \"{}\" by guess: the person can set its realm.", shown(realm)),
    }
}

fn origin_words(origin: &str) -> String {
    if origin.trim().is_empty() { "this site".to_string() } else { shown(origin) }
}

/// A realm or origin as a sentence shows it: one line, bounded.
fn shown(text: &str) -> String {
    agentmux_common::plain_label::plain(text, 80)
}

#[cfg(test)]
#[path = "prompt_match_tests.rs"]
mod tests;
