// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Sign-ins a browser profile keeps (spec SPEC_VAULT_GENERATE_CAPTURE_AND_BROWSER_SIGNINS_2026_10_28.md
//! §9): `login` entries whose `profile` field names the profile whose tabs may
//! use them, `personal` or `profile:<id>`. A login without a site belongs to no
//! profile. HTTP Basic/Digest sign-ins are such entries with a `realm` (and
//! `proxy` for a proxy's), moved here from the keychain once (§5.4, §9.3).

use std::collections::BTreeMap;

use agentmux_common::time::now_ms;

use super::{record, seal, EntryChange, NewEntry, Parts, PERSON};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::{VaultRow, PERSONAL_VAULT, VALUE_SETTING};

pub const PROFILE: &str = "profile";
pub const REALM: &str = "realm";
pub const PROXY: &str = "proxy";
pub const PERSONAL: &str = "personal";
pub(super) const SITE: &str = "site";
pub(super) const USERNAME: &str = "username";

/// On a sign-in moved from the keychain: no record says which profile used it.
pub const FROM_KEYCHAIN: &str = "moved from the old sign-in store: check the profile";
/// On a sign-in the site turned down right after it was filled: not offered
/// again until a new password is saved for it.
pub const REFUSED: &str = "the site refused it: check the password";
/// The start of the tag for one of a login's other sites that turned it down; the site follows.
const REFUSED_AT: &str = "refused at ";
/// The history action of a site turning a login down.
const REFUSED_BY_SITE: &str = "refused by the site";
/// The person approved this saved sign-in for later challenges of the same
/// box. The tag is the decision, not the password.
pub const APPROVED_USE: &str = "approved for this sign-in box";

/// Whether `v` names a profile a sign-in can belong to.
pub fn is_profile(v: &str) -> bool {
    v == PERSONAL || v.strip_prefix("profile:").is_some_and(crate::backend::browser_profiles_store::is_profile_id)
}

/// The profile a tab browsing as `identity` (its `browser:identity`) keeps
/// sign-ins under; `None` for Incognito, which never saves one (§9.1).
pub fn profile_for_tab(identity: Option<&str>) -> Option<String> {
    match identity {
        None => Some(PERSONAL.to_string()),
        Some(i) if i.starts_with("profile:") && is_profile(i) => Some(i.to_string()),
        Some(_) => None,
    }
}

/// Whether a login's saved `site` names the page origin `origin`: the one comparison every matcher of a login to a page
/// uses (a form fill, an HTTP prompt, a share, a sign-up), so they cannot disagree. It compares origins, not strings:
/// scheme, host in any case and port (the scheme's default when absent) must be the same; a trailing slash, a path, a
/// query or user information in either is ignored, and none of them widens a match to another host, port or scheme.
pub fn same_site(site: &str, origin: &str) -> bool {
    agentmux_common::allowed_origins::same_origin(site, origin)
}

/// The origin in `origins` that `site` names, as the page showed it.
fn page_origin<'a>(site: &str, origins: &'a [String]) -> Option<&'a String> {
    origins.iter().find(|o| same_site(site, o))
}

/// The field of a login that lists further origins it may also be used on, besides its `site`: exact `https` origins,
/// separated by commas or spaces. An agent sets one with `update`, recorded and shown to the person, when it is of the same
/// registrable domain as an origin the login has; an origin of another registrable domain goes to the super agent first
/// (`vault_place_add`). A sign-in saved for `signin.aws.amazon.com` that the site shows
/// on `us-east-2.signin.aws.amazon.com` is offered there once that origin is listed, and nowhere else.
pub const ALSO: &str = "also_sites";
/// How many extra origins one login may list.
pub const MAX_ALSO: usize = 8;

/// The extra origins `value` lists, each an exact `https` origin in its canonical form (no path, query, user information
/// or wildcard), without repeats, at most [`MAX_ALSO`].
pub fn settle_also(value: &str) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for word in value.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()) {
        if word.contains('*') {
            return Err(format!("{ALSO} lists exact origins, like https://signin.example.com: {word:?} has a wildcard"));
        }
        let origin = agentmux_common::allowed_origins::bare_origin(word)
            .filter(|o| o.starts_with("https://"))
            .ok_or_else(|| format!("{ALSO} lists exact https origins, like https://signin.example.com (no path, query or user information): {word:?} is not one"))?;
        if !out.contains(&origin) {
            out.push(origin);
        }
    }
    if out.len() > MAX_ALSO {
        return Err(format!("{ALSO} lists at most {MAX_ALSO} origins"));
    }
    Ok(out)
}

/// The extra origins a login's fields list; a value that isn't a valid list lists none (it is checked when it is written).
pub fn also_of(fields: &BTreeMap<String, String>) -> Vec<String> {
    fields.get(ALSO).and_then(|v| settle_also(v).ok()).unwrap_or_default()
}

/// A login's fields written the way they are stored: the extra origins in their canonical form, one list.
pub(super) fn normalize_also(kind: &str, fields: &mut BTreeMap<String, String>) {
    if kind != "login" {
        return;
    }
    if let Some(list) = fields.get_mut(ALSO) {
        if let Ok(origins) = settle_also(list) {
            *list = origins.join(", ");
        }
    }
}

/// How a login is saved for an origin: as its `site`, or only as one of its extra origins ([`ALSO`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ListedAs {
    Site,
    Also,
}

/// How a login with `fields` is saved for `origin`, if it is. Exact in both, as [`placed_on`] is.
pub fn listed_as(fields: &BTreeMap<String, String>, origin: &str) -> Option<ListedAs> {
    if same_site(fields.get(SITE)?, origin) {
        return Some(ListedAs::Site);
    }
    also_of(fields).iter().any(|extra| same_site(extra, origin)).then_some(ListedAs::Also)
}

/// The origin in `origins` that a login with `fields` is saved for: its `site`, or one of its extra origins ([`ALSO`]),
/// as the page showed it. Exact in both: no host of the same domain, no subdomain, no other scheme or port matches.
fn placed_on<'a>(fields: &BTreeMap<String, String>, origins: &'a [String]) -> Option<&'a String> {
    if let Some(site) = fields.get(SITE) {
        if let Some(o) = page_origin(site, origins) {
            return Some(o);
        }
        // Extra origins belong to a login that has a site: one without belongs to no profile.
        return also_of(fields).iter().find_map(|extra| page_origin(extra, origins));
    }
    None
}

/// A login's site as it is stored: one written as just an origin (`HTTPS://Example.com:443/`) is kept as `https://example.com`;
/// a site with a path, query or user information is a login page the person saved, and is kept as it was typed.
/// Entries saved before this keep matching without a change ([`same_site`]).
pub(super) fn normalize_site(kind: &str, fields: &mut BTreeMap<String, String>) {
    if kind != "login" {
        return;
    }
    if let Some(site) = fields.get_mut(SITE) {
        if let Some(origin) = agentmux_common::allowed_origins::bare_origin(site) {
            *site = origin;
        }
    }
}

/// A login with a site belongs to Personal unless it names another profile; one
/// without a site belongs to none.
pub(super) fn settle_profile(kind: &str, fields: &mut BTreeMap<String, String>) {
    if kind != "login" {
        return;
    }
    if fields.contains_key(SITE) {
        fields.entry(PROFILE.to_string()).or_insert_with(|| PERSONAL.to_string());
    } else {
        fields.remove(PROFILE);
    }
}

/// Where an HTTP sign-in is used: the profile, the origin (a proxy's, for a
/// proxy), and the realm the site names.
#[derive(Debug, Clone)]
pub struct Space {
    pub profile: String,
    pub origin: String,
    pub realm: String,
    pub proxy: bool,
}

pub fn fields_of(row: &VaultRow) -> BTreeMap<String, String> {
    serde_json::from_str(&row.fields).unwrap_or_default()
}

pub(super) fn tags_of(row: &VaultRow) -> Vec<String> {
    serde_json::from_str(&row.tags).unwrap_or_default()
}

fn holds(row: &VaultRow, s: &Space) -> bool {
    let f = fields_of(row);
    let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
    row.kind == "login" && get(PROFILE) == s.profile && same_site(get(SITE), &s.origin) && get(REALM) == s.realm && f.contains_key(PROXY) == s.proxy
}

/// Whether a sign-in may be offered for filling: not one the site refused, nor
/// one made on a sign-up form and never sent (signups.rs), which the site may
/// never have accepted. Both stay in the Vault for the person.
pub(super) fn offered(row: &VaultRow) -> bool {
    let tags = tags_of(row);
    !tags.iter().any(|t| t == REFUSED) && !super::signups::unconfirmed(&tags)
}

/// The Vault `profile` (`personal` or `profile:<id>`) keeps its sign-ins in and offers them from: the
/// person's choice in the Vault pane, or Personal, also when the chosen Vault is gone (§5.3).
pub fn vault_for(store: &Store, profile: &str) -> Result<String, String> {
    let chosen = store.signin_vault(profile).map_err(|e| e.to_string())?;
    Ok(match chosen {
        Some(v) if store.vault_info(&v).map_err(|e| e.to_string())?.is_some() => v,
        _ => PERSONAL_VAULT.to_string(),
    })
}

/// Whether `s` keeps a sign-in for the site that was sent to it (one made on a sign-up never sent doesn't count).
/// Not being able to read counts as keeping one.
pub fn any_sent(store: &Store, s: &Space) -> bool {
    let unsent = |row: &VaultRow| tags_of(row).iter().any(|t| t == super::signups::UNCONFIRMED);
    held(store, s).map_or(true, |rows| rows.iter().any(|row| !unsent(row)))
}

/// The sign-ins kept for `s`, newest first.
pub(super) fn held(store: &Store, s: &Space) -> Result<Vec<VaultRow>, String> {
    let vault = vault_for(store, &s.profile)?;
    let mut rows: Vec<VaultRow> = store.vault_list().map_err(|e| e.to_string())?.into_iter().filter(|r| r.vault_id == vault && holds(r, s)).collect();
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(rows)
}

/// The sign-in a tab is offered for `s`: the newest saved for its origin as the site that may be offered
/// ([`offered`]). One that only lists the origin is never answered from here: the person is asked about it
/// ([`super::prompt_match`]). Returns it and its user name.
pub fn find(store: &Store, s: &Space) -> Result<Option<(VaultRow, String)>, String> {
    Ok(held(store, s)?
        .into_iter()
        .find(offered)
        .map(|r| {
            let user = fields_of(&r).get(USERNAME).cloned().unwrap_or_default();
            (r, user)
        }))
}

/// Whether `s` already holds a sign-in for `username`: `Some(true)` with this
/// very password, `Some(false)` with another, `None` for none.
pub fn saved_as(store: &Store, s: &Space, username: &str, password: &str) -> Result<Option<bool>, String> {
    let Some(row) = held(store, s)?.into_iter().find(|r| fields_of(r).get(USERNAME).map(String::as_str).unwrap_or("") == username) else {
        return Ok(None);
    };
    let parts = seal::open(&seal::key(false)?, &row.id, &row.sealed)?;
    Ok(Some(parts.get("password") == Some(password)))
}

/// The sign-ins `profile` holds for exactly these frame origins that may be
/// offered ([`offered`]), newest first: `(entry id, origin, user name)`. HTTP sign-ins (with a
/// realm or for a proxy) go through the browser's own prompt, not a form.
pub fn offered_for(store: &Store, profile: &str, origins: &[String]) -> Result<Vec<(String, String, String)>, String> {
    let rows = form_rows(store, profile, origins, offered)?;
    Ok(rows.into_iter().map(|r| offered_row(r, origins)).collect())
}

/// One row of the person's own list.
#[derive(Debug)]
pub struct Listed {
    pub entry: String,
    pub origin: String,
    pub user: String,
    /// Made on a sign-up and sent, with nothing to say the site took it ([`super::signups::SENT`]).
    pub unconfirmed: bool,
}

/// [`offered_for`] for the person's own lists: the sign-ins a sign-up sent and nothing confirmed are there too, after
/// the others, so that a password the person never saw is not lost to them.
pub fn offered_to_person(store: &Store, profile: &str, origins: &[String]) -> Result<Vec<Listed>, String> {
    let sent = |r: &VaultRow| {
        let tags = tags_of(r);
        super::signups::sent_unconfirmed(&tags) && !tags.iter().any(|t| t == REFUSED)
    };
    let mut rows = form_rows(store, profile, origins, |r| offered(r) || sent(r))?;
    rows.sort_by_key(|r| sent(r));
    Ok(rows
        .into_iter()
        .map(|r| {
            let unconfirmed = sent(&r);
            let (entry, origin, user) = offered_row(r, origins);
            Listed { entry, origin, user, unconfirmed }
        })
        .collect())
}

/// The form sign-ins `profile` keeps for one of `origins` that `keep` takes, newest first.
fn form_rows(store: &Store, profile: &str, origins: &[String], keep: impl Fn(&VaultRow) -> bool) -> Result<Vec<VaultRow>, String> {
    let vault = vault_for(store, profile)?;
    let mut rows: Vec<VaultRow> = store
        .vault_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|r| {
            let f = fields_of(r);
            r.kind == "login"
                && r.vault_id == vault
                && f.get(PROFILE).map(String::as_str) == Some(profile)
                && placed_on(&f, origins).is_some()
                && !f.contains_key(REALM)
                && !f.contains_key(PROXY)
                && keep(r)
        })
        .collect();
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(rows)
}

/// `(entry id, the page's origin the login's site names, user name)`: the origin is the one the page showed, so what
/// is typed and logged names the page, not the way the site happened to be written.
fn offered_row(r: VaultRow, origins: &[String]) -> (String, String, String) {
    let f = fields_of(&r);
    let site = f.get(SITE).cloned().unwrap_or_default();
    let origin = placed_on(&f, origins).cloned().unwrap_or(site);
    (r.id, origin, f.get(USERNAME).cloned().unwrap_or_default())
}

/// The logins shared with the agent whose permanent uid is `uid`, saved for exactly these frame origins, whatever
/// browser profile they belong to (spec §5, A4): `(entry id, origin, user name)`, newest first.
pub(super) fn shared_with(store: &Store, origins: &[String], uid: &str) -> Result<Vec<(String, String, String)>, String> {
    let mut rows: Vec<VaultRow> = store
        .vault_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|r| {
            let f = fields_of(r);
            r.kind == "login" && super::shares::names(&f, uid) && placed_on(&f, origins).is_some() && !f.contains_key(REALM) && !f.contains_key(PROXY) && offered(r)
        })
        .collect();
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    Ok(rows.into_iter().map(|r| offered_row(r, origins)).collect())
}

/// [`offered_for`], limited to the sign-ins in Vaults `agent` may use: what an agent's own
/// `Browser` `signin` chooses from. A sign-in in a Vault it may not use is one that is not there.
/// `own_uid` is the agent's permanent uid when the tab is in the agent's own browser profile: the logins
/// shared with it are offered there too, and in no other tab (A4, A5).
/// (The key button the person presses lists every sign-in.)
pub fn offered_for_agent(store: &Store, profile: &str, origins: &[String], agent: &str, own_uid: Option<&str>) -> Result<Vec<(String, String, String)>, String> {
    let mut found = offered_for(store, profile, origins)?;
    if let Some(uid) = own_uid {
        for shared in shared_with(store, origins, uid)? {
            if !found.iter().any(|f| f.0 == shared.0) {
                found.push(shared);
            }
        }
    }
    let mut usable = Vec::new();
    for found in found {
        if super::vaults::entry_usable(store, &found.0, Some(agent))? {
            usable.push(found);
        }
    }
    Ok(usable)
}

/// Whether the login `id` is saved for exactly `origin`: its site, or one of its extra origins ([`ALSO`]). What a login's
/// user name is typed into a web form by `Browser` `fill` is checked with.
pub fn saved_for(store: &Store, id: &str, origin: &str) -> bool {
    let Ok(Some(row)) = store.vault_get(id) else { return false };
    let f = fields_of(&row);
    row.kind == "login" && !f.contains_key(REALM) && !f.contains_key(PROXY) && placed_on(&f, &[origin.to_string()]).is_some()
}

/// Whether the entry `id` is a login `agent` may use, saved for one of `origins` and not shared with the agent whose uid is
/// `uid`: what the agent is told to ask for with `Vault` `share` (A8).
pub fn unshared_for(store: &Store, id: &str, origins: &[String], agent: &str, uid: &str) -> bool {
    let Ok(Some(row)) = store.vault_get(id) else { return false };
    let f = fields_of(&row);
    row.kind == "login" && placed_on(&f, origins).is_some() && !super::shares::names(&f, uid) && super::vaults::entry_usable(store, id, Some(agent)).unwrap_or(false)
}

/// Which part of an agent's `Browser` `signin` for entry `id` failed, when none of the sign-ins the page can take is that
/// entry: the page shows no form, the entry is saved for another site, or the tab is not a profile the entry is offered in
/// (a login shared with the agent is typed only in the agent's own profile's tabs). `tab_profile` is the tab's profile,
/// `own_uid` the agent's uid when the tab is its own profile, `agent_uid` its uid whatever the tab. `None` when the entry is
/// not one the agent may use (it is told nothing more than it already is), or no one part explains it.
pub fn why_not_offered(store: &Store, id: &str, tab_profile: &str, origins: &[String], agent: &str, own_uid: Option<&str>, agent_uid: Option<&str>) -> Option<String> {
    let row = store.vault_get(id).ok().flatten()?;
    if row.kind != "login" || !super::vaults::entry_usable(store, id, Some(agent)).unwrap_or(false) {
        return None;
    }
    let f = fields_of(&row);
    if f.contains_key(REALM) || f.contains_key(PROXY) {
        return Some("that sign-in is for a site's own HTTP prompt or a proxy, which the browser answers itself: it is never typed into a form".to_string());
    }
    if origins.is_empty() {
        return Some("this tab has not shown AgentMux a sign-in form: the page may still be loading, or the tab is stale (reload it, or open a fresh Browser pane), so nothing was typed".to_string());
    }
    if placed_on(&f, origins).is_none() {
        let site = f.get(SITE).map_or("", String::as_str);
        return Some(format!("that sign-in is saved for {site}, and the sign-in form this tab shows is of {}: the site does not match, so nothing was typed", origins.join(", ")));
    }
    let shared = agent_uid.is_some_and(|uid| super::shares::names(&f, uid));
    let saved_here = f.get(PROFILE).map(String::as_str) == Some(tab_profile);
    if shared && own_uid.is_none() && !saved_here {
        return Some("that sign-in is shared with you, but this tab is not your own browser profile, and a shared sign-in is typed only there: sign in from a tab of your own profile (open the pane without a profile, or open a fresh one if this tab was opened before the share), so nothing was typed".to_string());
    }
    if !saved_here && !shared {
        return Some("that sign-in is saved for another browser profile than this tab's and is not shared with you: ask for it with Vault share (the entry and a reason), so nothing was typed".to_string());
    }
    None
}

/// What a fill of entry `id` types: `(origin, user name, password, label)`, if it
/// is a sign-in `profile` holds for one of the frame origins the page shows a
/// form for. Anything else is refused: a sign-in never goes to another site or
/// another profile's tab.
pub fn for_fill(store: &Store, id: &str, profile: &str, origins: &[String], agent: Option<(&str, Option<&str>)>) -> Result<(String, String, zeroize::Zeroizing<String>, String), String> {
    // The person's own pick may be one a sign-up sent and nothing confirmed; an agent's never is.
    let found = match agent {
        Some((name, own_uid)) => offered_for_agent(store, profile, origins, name, own_uid)?,
        None => offered_to_person(store, profile, origins)?.into_iter().map(|l| (l.entry, l.origin, l.user)).collect(),
    };
    let Some((_, origin, user)) = found.into_iter().find(|(e, _, _)| e == id) else {
        return Err("that sign-in isn't saved for this page's site in this tab's profile, so nothing was typed".to_string());
    };
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(|| format!("no entry {id}"))?;
    let parts = seal::open(&seal::key(false)?, &row.id, &row.sealed)?;
    let password = zeroize::Zeroizing::new(parts.get("password").unwrap_or("").to_string());
    Ok((origin, user, password, row.label))
}

/// `us***@example.com` / `ab***`: enough for a person to know which saved
/// sign-in is meant, not enough to be useful if it is shown or logged wrong.
/// Keeps at most the first 2 characters.
pub fn mask(username: &str) -> String {
    let n = username.chars().count();
    if n <= 2 {
        return "*".repeat(n.max(1));
    }
    format!("{}***", username.chars().take(2).collect::<String>())
}

/// The user name and password for `s`, once the person approved their use:
/// logged as a sign-in, the password never.
pub fn fill(store: &Store, s: &Space) -> Result<Option<(String, zeroize::Zeroizing<String>)>, String> {
    let Some((row, user)) = find(store, s)? else { return Ok(None) };
    let parts = seal::open(&seal::key(false)?, &row.id, &row.sealed)?;
    let password = zeroize::Zeroizing::new(parts.get("password").unwrap_or("").to_string());
    record(store, &row.id, &row.label, PERSON, SIGNED_IN, &s.origin, "done");
    if let Err(e) = store.vault_touch(&row.id, now_ms()) {
        tracing::warn!(error = %e, "vault: couldn't note a sign-in's use");
    }
    Ok(Some((user, password)))
}

/// The action an HTTP sign-in's use is logged as.
pub const SIGNED_IN: &str = "signed in";

/// The agent whose own browser profile a tab is in, as the Vault knows it: the name its Vaults list it by (`names`:
/// its slug and its id) and its permanent uid.
#[derive(Debug, Clone)]
pub struct ProfileOwner {
    pub names: Vec<String>,
    pub uid: String,
}

/// The HTTP-prompt sign-in the person shared with `owner` that answers `s`, and its user name: the newest that may be
/// offered ([`offered`]), in a Vault the agent may use, whatever profile it is saved for (spec A4, A5, A11). Only in
/// the agent's own profile: `s.profile` of any other profile finds none. Only a login that answers a prompt
/// ([`super::shares::answers_prompt`]): a form login shared with the agent is never given to a prompt.
pub fn find_shared(store: &Store, s: &Space, owner: &ProfileOwner) -> Result<Option<(VaultRow, String)>, String> {
    if s.profile != format!("profile:{}", crate::backend::browser_profiles_store::agent_profile_id(&owner.uid)) {
        return Ok(None);
    }
    let mut rows: Vec<VaultRow> = store
        .vault_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|r| {
            let f = fields_of(r);
            let get = |k: &str| f.get(k).map(String::as_str).unwrap_or("");
            r.kind == "login"
                && super::shares::answers_prompt(&f)
                && super::shares::names(&f, &owner.uid)
                && same_site(get(SITE), &s.origin)
                && get(REALM) == s.realm
                && f.contains_key(PROXY) == s.proxy
                && offered(r)
        })
        .collect();
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    for row in rows {
        let mut usable = false;
        for name in &owner.names {
            usable = usable || super::vaults::entry_row_usable(store, &row.vault_id, Some(name))?;
        }
        if usable {
            let user = fields_of(&row).get(USERNAME).cloned().unwrap_or_default();
            return Ok(Some((row, user)));
        }
    }
    Ok(None)
}

/// [`fill`] for the sign-in [`find_shared`] finds: the use is the agent's, logged under `actor`.
pub fn fill_shared(store: &Store, s: &Space, owner: &ProfileOwner, actor: &str) -> Result<Option<(VaultRow, String, zeroize::Zeroizing<String>)>, String> {
    let Some((row, user)) = find_shared(store, s, owner)? else { return Ok(None) };
    let parts = seal::open(&seal::key(false)?, &row.id, &row.sealed)?;
    let password = zeroize::Zeroizing::new(parts.get("password").unwrap_or("").to_string());
    record(store, &row.id, &row.label, actor, SIGNED_IN, &s.origin, "done");
    if let Err(e) = store.vault_touch(&row.id, now_ms()) {
        tracing::warn!(error = %e, "vault: couldn't note a shared sign-in's use");
    }
    Ok(Some((row, user, password)))
}

/// Keeps the user name and password the person typed for `s`. The same user's
/// entry gets the new password (the old one kept as a version); another user
/// gets an entry of its own. Returns the entry's id.
pub fn save(store: &Store, s: &Space, username: &str, password: &str) -> Result<String, String> {
    save_as(store, s, username, password, None)
}

/// What a save from a page did, so the person's Undo can reverse it.
#[derive(Debug, Clone, PartialEq)]
pub struct Saved {
    pub id: String,
    /// The save made the entry (Undo removes it); otherwise it changed an entry that was there.
    pub created: bool,
    /// The version that holds the password a save replaced (Undo puts it back); `None` when nothing was replaced.
    pub replaced_seq: Option<i64>,
    /// The entry as the save left it: what [`undo_if_unchanged`] holds it to.
    pub wrote: Option<Box<VaultRow>>,
}

fn newest_version(store: &Store, id: &str) -> Option<i64> {
    super::versions::list(store, id).ok()?.iter().map(|v| v.seq).max()
}

/// [`save`], remembering what it did for [`undo_saved`].
pub fn save_undoable(store: &Store, s: &Space, username: &str, password: &str) -> Result<Saved, String> {
    let before = held(store, s)?.into_iter().find(|r| fields_of(r).get(USERNAME).map(String::as_str).unwrap_or("") == username);
    let newest_before = before.as_ref().and_then(|r| newest_version(store, &r.id));
    let id = save(store, s, username, password)?;
    // Unread, it is not undone unasked; the save itself has happened.
    let wrote = store.vault_get(&id).ok().flatten().map(Box::new);
    if before.is_none() {
        return Ok(Saved { id, created: true, replaced_seq: None, wrote });
    }
    let newest = newest_version(store, &id);
    Ok(Saved { replaced_seq: newest.filter(|n| Some(*n) != newest_before), id, created: false, wrote })
}

/// [`undo_saved`] for when nobody asked for it: only while the entry's secret is the one the save wrote, and an entry
/// the save made only while nothing about it was edited. An edit since has the newer word. `false`, with nothing
/// changed, then.
pub fn undo_if_unchanged(store: &Store, saved: &Saved) -> Result<bool, String> {
    let Some(row) = store.vault_get(&saved.id).map_err(|e| e.to_string())? else { return Ok(false) };
    let untouched = |w: &VaultRow| w.label == row.label && w.fields == row.fields && w.tags == row.tags;
    if !saved.wrote.as_deref().is_some_and(|w| w.sealed == row.sealed && (!saved.created || untouched(w))) {
        return Ok(false);
    }
    undo_saved(store, saved).map(|()| true)
}

/// Reverses [`save_undoable`]: an entry the save made goes (it is gone already when it was), and a password the save replaced comes back.
pub fn undo_saved(store: &Store, saved: &Saved) -> Result<(), String> {
    if saved.created {
        return match store.vault_get(&saved.id).map_err(|e| e.to_string())? {
            Some(_) => super::delete(store, &saved.id),
            None => Ok(()),
        };
    }
    match saved.replaced_seq {
        Some(seq) => super::versions::restore(store, &saved.id, seq),
        None => Ok(()),
    }
}

fn save_as(store: &Store, s: &Space, username: &str, password: &str, tag: Option<&str>) -> Result<String, String> {
    let same_user = held(store, s)?.into_iter().find(|r| fields_of(r).get(USERNAME).map(String::as_str).unwrap_or("") == username);
    if let Some(row) = same_user {
        // A keychain copy is older than what the Vault holds for that user (the person
        // saved it again meanwhile): it never replaces it.
        if tag.is_some() {
            return Ok(row.id);
        }
        let parts = seal::open(&seal::key(false)?, &row.id, &row.sealed)?;
        let mut tags = tags_of(&row);
        // A password the person saves is one they sent: a sign-up's "unconfirmed"
        // goes with it, so a later strong password can't replace it (signups.rs).
        let same = parts.get("password") == Some(password);
        // A listed site's refusal is cleared by another password only: the same one typed here says nothing of that site.
        let marked = |t: &String| t == REFUSED || t == super::signups::UNCONFIRMED || t == super::signups::SENT || (!same && is_refusal(t));
        if same && !tags.iter().any(marked) {
            return Ok(row.id);
        }
        // A new password, or clearing a refusal, drops a remembered yes.
        // The same password with nothing marked returns above and keeps it.
        if !same || tags.iter().any(|t| t == REFUSED) {
            tags.retain(|t| t != APPROVED_USE);
        }
        tags.retain(|t| !marked(t));
        let mut new = Parts::default();
        if !same {
            new.0.insert("password".to_string(), password.to_string());
        }
        super::update(store, EntryChange { id: row.id.clone(), label: row.label.clone(), fields: fields_of(&row), tags, parts: new, clear: Vec::new() })?;
        return Ok(row.id);
    }
    let mut fields = BTreeMap::from([(SITE.to_string(), s.origin.clone()), (PROFILE.to_string(), s.profile.clone())]);
    if !username.is_empty() {
        fields.insert(USERNAME.to_string(), username.to_string());
    }
    if !s.realm.is_empty() {
        fields.insert(REALM.to_string(), s.realm.clone());
    }
    if s.proxy {
        fields.insert(PROXY.to_string(), "yes".to_string());
    }
    let mut parts = Parts::default();
    parts.0.insert("password".to_string(), password.to_string());
    let tags = tag.map(|t| vec![t.to_string()]).unwrap_or_default();
    let entry = NewEntry { kind: "login".into(), label: label_for(s), fields, tags, parts };
    let (action, target) = if tag.is_some() { ("moved in", "from the old sign-in store") } else { ("saved", "from a browser sign-in") };
    super::insert_in(store, entry, PERSON, action, target, &vault_for(store, &s.profile)?)
}

/// A sign-in's label: the site's host, and the realm it names.
pub(super) fn label_for(s: &Space) -> String {
    let host = s.origin.split_once("://").map_or(s.origin.as_str(), |(_, h)| h);
    let label = if s.realm.is_empty() { host.to_string() } else { format!("{host} ({})", s.realm) };
    label.chars().take(super::MAX_LABEL).collect()
}

/// The site turned down the sign-in filled for `s`: it is kept, since it may be
/// the person's only copy, but not offered again until a new password is saved.
pub fn refused(store: &Store, s: &Space) -> Result<(), String> {
    let Some((row, _)) = find(store, s)? else { return Ok(()) };
    refused_row(store, &row, &s.origin)
}

/// [`refused`] for the sign-in `owner` was given through a share ([`find_shared`]): the same password is out of date
/// in every profile that uses it.
pub fn refused_shared(store: &Store, s: &Space, owner: &ProfileOwner) -> Result<(), String> {
    let Some((row, _)) = find_shared(store, s, owner)? else { return Ok(()) };
    refused_row(store, &row, &s.origin)
}

/// [`refused`] for the login `id` that was just given as a first use, which names no realm yet.
pub fn refused_by_id(store: &Store, id: &str, origin: &str) -> Result<(), String> {
    match store.vault_get(id).map_err(|e| e.to_string())? {
        Some(row) if row.kind == "login" => match other_site(&row, origin) {
            // One of its other sites turning it down says nothing about its own: only that site is marked.
            Some(site) => mark_row(store, &row, refusal_at(&site), origin),
            None => refused_row(store, &row, origin),
        },
        _ => Ok(()),
    }
}

/// The login's other site ([`ALSO`]) that `origin` is, when it is not the login's own.
fn other_site(row: &VaultRow, origin: &str) -> Option<String> {
    let f = fields_of(row);
    if same_site(f.get(SITE).map(String::as_str).unwrap_or(""), origin) {
        return None;
    }
    also_of(&f).into_iter().find(|o| same_site(o, origin))
}

/// The tag that says one of a login's other sites, `site`, turned it down.
fn refusal_at(site: &str) -> String {
    format!("{REFUSED_AT}{site}").chars().take(super::MAX_LABEL).collect()
}

/// Whether `origin`, one of the login's other sites, turned it down ([`refused_by_id`]).
pub(super) fn refused_at(row: &VaultRow, origin: &str) -> bool {
    other_site(row, origin).is_some_and(|site| tags_of(row).contains(&refusal_at(&site)))
}

/// [`refused_at`], unless this computer saw that refusal and the entry was given a value since. A version before 0.60.97
/// keeps the mark when the person saves a new password there; its history line still says one was saved. A mark with no
/// refusal line here (Vault sync brings tags, not these lines) stays. So does one on a password an older version
/// replaced by a file import, which writes no line for the entry: saving the password here clears it.
pub(super) fn still_refused_at(store: &Store, row: &VaultRow, origin: &str) -> Result<bool, String> {
    if !refused_at(row, origin) {
        return Ok(false);
    }
    let mut actions = vec![REFUSED_BY_SITE];
    actions.extend(VALUE_SETTING);
    let lines = store.vault_activity_for_entry(&row.id, &actions, row.created_at, 1000).map_err(|e| e.to_string())?;
    // Newest first: the mark is lifted only by a value written after this site's refusal line.
    let mut value_since = false;
    for l in &lines {
        if l.action != REFUSED_BY_SITE {
            value_since |= l.outcome == "done";
        } else if same_site(&l.target, origin) {
            return Ok(!value_since);
        }
    }
    Ok(true)
}

/// Whether `tag` says a site turned the login's password down: its own ([`REFUSED`]) or one of its other sites.
pub(super) fn is_refusal(tag: &str) -> bool {
    tag == REFUSED || tag.starts_with(REFUSED_AT)
}

fn refused_row(store: &Store, row: &VaultRow, origin: &str) -> Result<(), String> {
    let mut row = row.clone();
    // Turned down on its own site, a remembered yes goes with it.
    let kept: Vec<String> = tags_of(&row).into_iter().filter(|t| t != APPROVED_USE).collect();
    row.tags = serde_json::to_string(&kept).map_err(|e| e.to_string())?;
    mark_row(store, &row, REFUSED.to_string(), origin)
}

/// Puts the refusal `mark` on `row`, with a history line naming `origin`.
fn mark_row(store: &Store, row: &VaultRow, mark: String, origin: &str) -> Result<(), String> {
    let mut tags = tags_of(row);
    if !tags.contains(&mark) && tags.len() < super::MAX_TAGS {
        tags.push(mark);
    }
    let changed = VaultRow { tags: serde_json::to_string(&tags).map_err(|e| e.to_string())?, updated_at: now_ms(), ..row.clone() };
    if store.vault_update_kept(&changed, &row.sealed, &row.fields, None).map_err(|e| e.to_string())? {
        record(store, &row.id, &row.label, PERSON, REFUSED_BY_SITE, origin, "done");
    }
    Ok(())
}

/// Entry `id`'s value was written over the sealed one `was` (a rotation, a restore, a capture, an import). A login
/// with another password than before is no longer one its site refused, so it is offered again. A failure is logged,
/// not raised: the new value is already in.
pub(super) fn offer_again(store: &Store, id: &str, was: &[u8]) {
    if let Err(e) = clear_refusal_of_replaced(store, id, was) {
        tracing::warn!(entry = %id, error = %e, "vault: a replaced password is still marked as refused");
    }
}

fn clear_refusal_of_replaced(store: &Store, id: &str, was: &[u8]) -> Result<(), String> {
    let Some(row) = store.vault_get(id).map_err(|e| e.to_string())? else { return Ok(()) };
    let mut tags = tags_of(&row);
    if row.kind != "login" || !tags.iter().any(|t| is_refusal(t)) {
        return Ok(());
    }
    let key = seal::key(false)?;
    if seal::open(&key, &row.id, was)?.get("password") == seal::open(&key, &row.id, &row.sealed)?.get("password") {
        return Ok(());
    }
    tags.retain(|t| !is_refusal(t));
    let changed = VaultRow { tags: serde_json::to_string(&tags).map_err(|e| e.to_string())?, updated_at: now_ms(), ..row.clone() };
    store.vault_update_kept(&changed, &row.sealed, &row.fields, None).map_err(|e| e.to_string())?;
    Ok(())
}

/// Whether the person already approved this sign-in for its box.
pub fn approved_use(row: &VaultRow) -> bool {
    tags_of(row).iter().any(|t| t == APPROVED_USE)
}

/// A remembered yes the person can forget from Settings. The account is masked.
/// The password stays sealed and is not part of this.
#[derive(Debug, PartialEq, Eq)]
pub struct Remembered {
    pub profile: String,
    pub origin: String,
    pub realm: String,
    pub proxy: bool,
    pub masked_username: String,
}

/// The yeses a later challenge would fill without asking, in a stable order.
/// An older copy, and a copy in a Vault the profile does not use, are left out:
/// the next challenge does not fill them.
pub fn remembered(store: &Store) -> Result<Vec<Remembered>, String> {
    let rows = store.vault_list().map_err(|e| e.to_string())?;
    let mut chosen: BTreeMap<String, String> = BTreeMap::new();
    for row in &rows {
        let Some(profile) = fields_of(row).get(PROFILE).cloned() else { continue };
        if row.kind == "login" && !chosen.contains_key(&profile) {
            chosen.insert(profile.clone(), vault_for(store, &profile)?);
        }
    }
    let mut offered_rows: Vec<&VaultRow> = rows
        .iter()
        .filter(|row| {
            let fields = fields_of(row);
            let Some(profile) = fields.get(PROFILE) else { return false };
            row.kind == "login" && offered(row) && chosen.get(profile).is_some_and(|vault| &row.vault_id == vault)
        })
        .collect();
    offered_rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut live: Vec<&VaultRow> = Vec::new();
    for row in offered_rows {
        let fields = fields_of(row);
        let space = Space {
            profile: fields.get(PROFILE).cloned().unwrap_or_default(),
            origin: fields.get(SITE).cloned().unwrap_or_default(),
            realm: fields.get(REALM).cloned().unwrap_or_default(),
            proxy: fields.contains_key(PROXY),
        };
        if live.iter().any(|kept| holds(kept, &space)) {
            continue;
        }
        live.push(row);
    }
    let mut out = Vec::new();
    for row in live {
        if !approved_use(row) {
            continue;
        }
        let fields = fields_of(row);
        let (Some(profile), Some(origin)) = (fields.get(PROFILE).cloned(), fields.get(SITE).cloned()) else {
            continue;
        };
        out.push(Remembered {
            profile,
            origin,
            realm: fields.get(REALM).cloned().unwrap_or_default(),
            proxy: fields.contains_key(PROXY),
            masked_username: mask(fields.get(USERNAME).map(String::as_str).unwrap_or("")),
        });
    }
    out.sort_by(|a, b| {
        let left = (&a.profile, &a.origin, &a.realm, a.proxy);
        let right = (&b.profile, &b.origin, &b.realm, b.proxy);
        left.cmp(&right)
    });
    Ok(out)
}

/// Whether the person's remembered yes answers `s` without asking: it was given for the login's site, so a prompt
/// at an origin the login only lists still asks.
pub fn approved_for(row: &VaultRow, s: &Space) -> bool {
    approved_use(row) && listed_as(&fields_of(row), &s.origin) == Some(ListedAs::Site)
}

/// Remember a yes for the sign-in [`find`] offers, when it is saved for this origin as its site. A missing sign-in,
/// and one that only lists the origin, is a no-op.
pub fn approve_use(store: &Store, s: &Space) -> Result<(), String> {
    let Some((row, _)) = find(store, s)? else { return Ok(()) };
    if listed_as(&fields_of(&row), &s.origin) != Some(ListedAs::Site) {
        return Ok(());
    }
    set_approved(store, &row, true)
}

/// Forget a remembered yes for this box, on every copy of it. A missing sign-in is a no-op.
pub fn forget_use(store: &Store, s: &Space) -> Result<(), String> {
    let rows = store.vault_list().map_err(|e| e.to_string())?;
    for row in rows {
        if holds(&row, s) && approved_use(&row) {
            set_approved(store, &row, false)?;
        }
    }
    Ok(())
}

/// Forget the remembered yes of each sign-in saved in browser profile `profile` (`entry_id` empty: every one), for the
/// person turning off the agent whose profile it is.
pub fn forget_profile_uses(store: &Store, profile: &str, entry_id: &str) -> Result<(), String> {
    for row in store.vault_list().map_err(|e| e.to_string())? {
        if (entry_id.is_empty() || row.id == entry_id) && approved_use(&row) && fields_of(&row).get(PROFILE).is_some_and(|p| p == profile) {
            set_approved(store, &row, false)?;
        }
    }
    Ok(())
}

fn set_approved(store: &Store, row: &VaultRow, on: bool) -> Result<(), String> {
    let mut tags = tags_of(row);
    let has = tags.iter().any(|t| t == APPROVED_USE);
    if on == has {
        return Ok(());
    }
    if on {
        if tags.len() >= super::MAX_TAGS {
            return Ok(());
        }
        tags.push(APPROVED_USE.to_string());
    } else {
        tags.retain(|t| t != APPROVED_USE);
    }
    let changed = VaultRow { tags: serde_json::to_string(&tags).map_err(|e| e.to_string())?, updated_at: now_ms(), ..row.clone() };
    store.vault_update_kept(&changed, &row.sealed, &row.fields, None).map_err(|e| e.to_string())?;
    Ok(())
}

/// How many sign-ins each named profile holds, by profile id.
pub fn counts(store: &Store) -> Result<BTreeMap<String, u32>, String> {
    let mut out = BTreeMap::new();
    for row in store.vault_list().map_err(|e| e.to_string())? {
        if let Some(id) = fields_of(&row).get(PROFILE).and_then(|p| p.strip_prefix("profile:")) {
            *out.entry(id.to_string()).or_insert(0) += 1;
        }
    }
    Ok(out)
}

/// Profile `id` (named `name`) is being deleted: its sign-ins move to Personal,
/// tagged with where they came from, or are deleted with it (§9.4). Returns how
/// many there were. `owner` is the agent (by permanent uid) whose own profile it is: the logins shared with that
/// agent, and the "Always" it holds, end with the profile, so the profile made for it next starts with none (A9).
pub fn profile_deleted(store: &Store, id: &str, name: &str, keep: bool, owner: Option<&str>) -> Result<usize, String> {
    let profile = format!("profile:{id}");
    let rows: Vec<VaultRow> =
        store.vault_list().map_err(|e| e.to_string())?.into_iter().filter(|r| fields_of(r).get(PROFILE) == Some(&profile)).collect();
    for row in &rows {
        if keep {
            move_to_personal(store, &row.id, &profile, name)?;
        } else {
            super::delete(store, &row.id)?;
        }
    }
    // The profile is going: it keeps no sign-in Vault of its own (reached only when every sign-in was dealt with).
    store.signin_vault_set(&profile, PERSONAL_VAULT).map_err(|e| e.to_string())?;
    if let Some(uid) = owner {
        super::shares::forget_agent(store, uid)?;
    }
    Ok(rows.len())
}

/// Moves entry `id` from `profile` to Personal, tagged, and into the Vault Personal's tabs offer sign-ins from
/// (the entry would not be offered there otherwise). One written meanwhile is read again; one still unmoved
/// after that is an error, so the profile stays.
fn move_to_personal(store: &Store, id: &str, profile: &str, name: &str) -> Result<(), String> {
    for _ in 0..3 {
        let Some(row) = store.vault_get(id).map_err(|e| e.to_string())? else { return Ok(()) };
        let mut fields = fields_of(&row);
        if fields.get(PROFILE).map(String::as_str) != Some(profile) {
            return Ok(());
        }
        fields.insert(PROFILE.to_string(), PERSONAL.to_string());
        let vault = vault_for(store, PERSONAL)?;
        if row.vault_id != vault {
            store.vault_move_entry(&row.id, &vault).map_err(|e| e.to_string())?;
            // A profile deleted here deletes nothing on the other machines: they keep their copy.
            super::sync_capture::moved_to(store, &row.id, &vault, false)?;
        }
        let mut tags = tags_of(&row);
        if tags.len() < super::MAX_TAGS {
            tags.push(format!("from deleted profile {name}").chars().take(super::MAX_LABEL).collect());
        }
        let changed = VaultRow {
            fields: serde_json::to_string(&fields).map_err(|e| e.to_string())?,
            tags: serde_json::to_string(&tags).map_err(|e| e.to_string())?,
            updated_at: now_ms(),
            ..row.clone()
        };
        if store.vault_update_kept(&changed, &row.sealed, &row.fields, None).map_err(|e| e.to_string())? {
            record(store, &row.id, &row.label, PERSON, "moved to Personal", &format!("profile {name} was deleted"), "done");
            return Ok(());
        }
    }
    Err(format!("the sign-in {id} kept changing while its profile was deleted, so the profile was kept: try again"))
}

/// Moves the HTTP sign-ins the keychain holds into the Vault, once: each goes
/// to Personal, tagged for the person to check, and its keychain copy is then
/// deleted. Only the ones the old store noted can be found (the keychain can't
/// be listed). One the keychain can't read now stays for the next start.
/// Returns how many moved.
pub fn move_from_keychain(store: &Store) -> usize {
    use crate::identity::browser_credential_store as old;
    move_from(store, old::load, old::delete)
}

/// Reads or deletes a sign-in at its keychain address `(identity_id, origin, realm, is_proxy)`.
type OldLoad = fn(&str, &str, &str, bool) -> Result<Option<crate::identity::browser_credential_store::BrowserCredential>, String>;
type OldDelete = fn(&str, &str, &str, bool) -> Result<(), String>;

/// [`move_from_keychain`], reading and deleting with `load` and `delete`.
fn move_from(store: &Store, load: OldLoad, delete: OldDelete) -> usize {
    let rows = match store.browser_signins_saved() {
        Ok(rows) => rows,
        Err(e) => {
            tracing::warn!(error = %e, "vault: couldn't read the old browser sign-ins");
            return 0;
        }
    };
    let mut moved = 0;
    for (identity, origin, realm, proxy) in rows {
        let space = Space { profile: PERSONAL.to_string(), origin: origin.clone(), realm: realm.clone(), proxy };
        match load(&identity, &origin, &realm, proxy) {
            Ok(Some(cred)) => {
                if let Err(e) = save_as(store, &space, &cred.username, &cred.password, Some(FROM_KEYCHAIN)) {
                    tracing::warn!(error = %e, "vault: couldn't move a browser sign-in from the keychain");
                    continue;
                }
                if let Err(e) = delete(&identity, &origin, &realm, proxy) {
                    tracing::warn!(error = %e, "vault: moved a browser sign-in but couldn't delete its keychain copy");
                }
                moved += 1;
            }
            Ok(None) => {}
            Err(e) => {
                tracing::warn!(error = %e, "vault: the keychain couldn't read an old browser sign-in; trying again next start");
                continue;
            }
        }
        if let Err(e) = store.browser_signin_forget(&identity, &origin, &realm, proxy) {
            tracing::warn!(error = %e, "vault: couldn't forget a moved browser sign-in");
        }
    }
    if moved > 0 {
        tracing::info!(moved, "vault: moved the browser's HTTP sign-ins from the keychain");
    }
    moved
}

#[cfg(test)]
#[path = "signins_tests.rs"]
mod tests;
