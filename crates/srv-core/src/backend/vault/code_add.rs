// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! An agent brings authenticator keys into the Vault, on its reason, with no card
//! (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §3.2, §3.3).
//!
//! The keys come from a file in the agent's own workspace, read by srv ([`super::code_files`]); the agent never gives or is
//! given a key, and every answer lists only an issuer, an account name and what happened. Each account is attached to a login
//! the agent may use: the one it names, the one that clearly fits, or a code-only login (a login with a user name and a
//! one-time code key, and a password later) whose site is one exact https origin. An account that fits no login clearly waits
//! under a token for 15 minutes for the agent to place it. Nothing here is written as the person: every history line is the
//! agent's, with its reason.
//!
//! The same key already on the login is "already there" and changes nothing; the same key on another login is reported as a
//! duplicate and added only when the caller says so; a different key replaces the one there (which is kept 7 days, as a
//! replaced password is). One file gives a login one key: another of its accounts that fits the same login is left not placed.
//! The file may go only when every code in it is saved. A login the person flagged `person-only` or `master` takes no key from an agent. A site no login the
//! agent may use already has goes to the super agent as a sensitive request (`vault_place_add`), as for every login's first site.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use agentmux_common::time::now_ms;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::code_import::{self, Match, Parsed};
use super::signins::{self, fields_of, USERNAME};
use super::pace::Act;
use super::{history, inspect, login_tags, no_card, seal, totp, vaults, EntryChange, NewEntry, Parts};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

/// The history line of a key replaced by another.
pub const REPLACED: &str = "replaced a one-time code";
/// How long the accounts that fit no login wait for the agent to place them.
const KEPT_MS: i64 = 15 * 60 * 1000;
const FORGOTTEN: &str = "these accounts were forgotten (they are kept for 15 minutes, for the agent that added them): add the file again";

/// One account waiting for a login.
struct Waiting {
    id: String,
    issuer: String,
    account: String,
    link: Zeroizing<String>,
}

/// Until when, whose, the accounts, and the logins their file has given a key already.
type Batch = (i64, String, Vec<Waiting>, Vec<String>);

static PENDING: LazyLock<Mutex<HashMap<String, Batch>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn pending() -> MutexGuard<'static, HashMap<String, Batch>> {
    PENDING.lock().unwrap_or_else(|p| p.into_inner())
}

/// Forgets every account waiting for a login (a restore of the Vault key ends them).
pub fn clear_pending() {
    pending().clear();
}

/// Where the agent places one waiting account.
#[derive(Debug, Default, Deserialize)]
pub struct Place {
    pub id: String,
    /// A login the agent may use.
    #[serde(default)]
    pub entry: Option<String>,
    /// A code-only login at this exact https origin (found if it exists, made if not), for this user name.
    #[serde(default)]
    pub site: Option<String>,
    #[serde(default)]
    pub username: Option<String>,
    /// What a new code-only login is called.
    #[serde(default)]
    pub label: Option<String>,
}

/// What an agent asks for.
#[derive(Debug, Default)]
pub struct Ask {
    pub agent: String,
    pub reason: String,
    /// The agent's own browser profile (`profile:<id>`), set on a code-only login it makes for a site.
    pub own_profile: Option<String>,
    /// For a file of one account: the login, or the site (and user name, and label) of a code-only login.
    pub entry: Option<String>,
    pub site: Option<String>,
    pub username: Option<String>,
    pub label: Option<String>,
    /// The token of an earlier answer, whose accounts `place` places.
    pub token: Option<String>,
    pub place: Vec<Place>,
    /// Add a key although the same key is on another login.
    pub duplicate: bool,
    /// The origin of the page the key was read from (a key an agent captured off a page): the login that takes it must be
    /// saved for that very site, as for every use of a login.
    pub page: Option<String>,
}

/// What happened to one account. Never a key.
#[derive(Debug, Serialize)]
pub struct Item {
    pub id: String,
    pub issuer: String,
    pub account: String,
    /// `added`, `replaced`, `already there`, `duplicate`, `skipped`, `not placed` or `refused`.
    pub outcome: &'static str,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub entry: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
    /// For `not placed`: the logins it may belong to.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub matches: Vec<Match>,
}

impl Item {
    fn of(w: &Waiting, outcome: &'static str) -> Item {
        Item { id: w.id.clone(), issuer: w.issuer.clone(), account: w.account.clone(), outcome, entry: String::new(), label: String::new(), why: String::new(), matches: Vec::new() }
    }

    fn on(mut self, entry: &str, label: &str) -> Item {
        self.entry = entry.to_string();
        self.label = label.to_string();
        self
    }

    fn because(mut self, why: impl Into<String>) -> Item {
        self.why = why.into();
        self
    }
}

#[derive(Debug, Default)]
pub struct Outcome {
    pub items: Vec<Item>,
    /// Set when some account waits for a login: the token that places it.
    pub token: Option<String>,
    /// New code-only logins whose site is held for the super agent's review.
    pub held: Vec<inspect::Updated>,
}

impl Outcome {
    /// Whether the file may be deleted: every code in it is saved. A skipped, refused, duplicate or not placed account is
    /// still only in the file (a token is memory only and runs out).
    pub fn file_is_spent(&self) -> bool {
        self.items.iter().all(|i| matches!(i.outcome, "added" | "replaced" | "already there"))
    }

    /// The accounts that were not saved and that no token holds, each by name with why.
    pub fn not_saved(&self) -> Vec<String> {
        let left = self.items.iter().filter(|i| matches!(i.outcome, "skipped" | "refused" | "duplicate"));
        left.map(|i| match names_of(&i.issuer, &i.account) {
            name if name.is_empty() => i.why.clone(),
            name => format!("{name} ({})", i.why),
        })
        .collect()
    }

    /// Whether anything in the Vault changed.
    pub fn changed(&self) -> bool {
        self.items.iter().any(|i| matches!(i.outcome, "added" | "replaced"))
    }
}

enum Target {
    Entry(String),
    Code { site: String, username: String, label: String },
    Unplaced,
}

/// What the caller does before each write: counts it against the agent's pace, or refuses it with the time there is room.
pub type Spend<'a> = &'a mut dyn FnMut(Act) -> Result<(), String>;

/// Adds the accounts `found` in the agent's file, or places those a token holds, as `ask` says. Each login made or changed is
/// one write for `spend`, so a file of many accounts is paced as many.
pub fn run(store: &Store, found: Option<Vec<Parsed>>, ask: &Ask, spend: Spend) -> Result<Outcome, String> {
    let reason = history::require_reason(Some(&ask.reason))?;
    let logins: Vec<VaultRow> = inspect::usable(store, Some(&ask.agent))?.into_iter().filter(|r| r.kind == "login").collect();
    let (work, mut items, token, mut taken) = batch(found, ask)?;
    let names_one_login = [&ask.entry, &ask.site, &ask.username, &ask.label].iter().any(|v| given(v.as_deref()).is_some());
    if names_one_login && work.len() > 1 {
        // The accounts a token held are put back: a refused call changes nothing.
        if token.is_some() {
            keep(token, &ask.agent, work, taken);
        }
        return Err("entry, site, username and label name one login, so they go with a file of one account: with several, place each by its id (call again with the token and place)".to_string());
    }
    let alone = work.len() == 1;
    let mut out = Outcome::default();
    let mut left: Vec<Waiting> = Vec::new();
    for w in work {
        match target_for(&w, ask, alone, &logins) {
            Err(why) => items.push(Item::of(&w, "refused").because(why)),
            Ok(Target::Unplaced) => {
                items.push(not_placed(&w, &logins));
                left.push(w);
            }
            Ok(target) => {
                let item = place_one(store, ask, &reason, &w, target, &logins, (&mut out.held, &mut *spend, taken.as_slice()));
                match item.outcome {
                    "added" | "replaced" | "already there" => taken.push(item.entry.clone()),
                    "not placed" => left.push(w),
                    _ => {}
                }
                items.push(item);
            }
        }
    }
    out.items = items;
    out.token = keep(token, &ask.agent, left, taken);
    Ok(out)
}

/// The one account in what a page showed (a bare key, or the link a QR code held): a key that makes codes, or why not.
pub fn one_account(text: &str) -> Result<Parsed, String> {
    let mut found = code_import::parse_texts(&[text])?;
    if found.len() != 1 {
        return Err("that holds more than one account: give the picture of one".to_string());
    }
    let account = found.remove(0);
    if account.skipped.is_empty() {
        Ok(account)
    } else {
        Err(account.skipped)
    }
}

/// The accounts to place: those of the file (the ones that can't be added are listed at once), or those a token holds.
fn batch(found: Option<Vec<Parsed>>, ask: &Ask) -> Result<(Vec<Waiting>, Vec<Item>, Option<String>, Vec<String>), String> {
    if let Some(token) = ask.token.as_deref().map(str::trim).filter(|t| !t.is_empty()) {
        let mut keep = pending();
        keep.retain(|_, (until, ..)| *until > now_ms());
        let mine = keep.get(token).is_some_and(|(_, owner, ..)| history::actor_label(owner) == history::actor_label(&ask.agent));
        if !mine {
            return Err(FORGOTTEN.to_string());
        }
        let (_, _, waiting, taken) = keep.remove(token).ok_or(FORGOTTEN)?;
        return Ok((waiting, Vec::new(), Some(token.to_string()), taken));
    }
    let found = found.ok_or("give a file in your workspace (file), or the token of an earlier answer (token) with place")?;
    let (mut work, mut items) = (Vec::new(), Vec::new());
    for (n, p) in found.into_iter().enumerate() {
        let w = Waiting { id: format!("a{n}"), issuer: p.issuer, account: p.account, link: p.link };
        if p.skipped.is_empty() {
            work.push(w);
        } else {
            items.push(Item::of(&w, "skipped").because(p.skipped));
        }
    }
    Ok((work, items, None, Vec::new()))
}

/// Keeps the accounts still waiting for a login under a token (the one they came with, or a new one); `None` when none wait.
fn keep(token: Option<String>, agent: &str, left: Vec<Waiting>, taken: Vec<String>) -> Option<String> {
    if left.is_empty() {
        return None;
    }
    let token = token.unwrap_or_else(|| uuid::Uuid::new_v4().to_string());
    let mut all = pending();
    all.retain(|_, (until, ..)| *until > now_ms());
    all.insert(token.clone(), (now_ms() + KEPT_MS, agent.to_string(), left, taken));
    Some(token)
}

fn not_placed(w: &Waiting, logins: &[VaultRow]) -> Item {
    let candidates: Vec<VaultRow> = logins.iter().filter(|r| !no_card::holds_back_row(r)).cloned().collect();
    let mut item = Item::of(w, "not placed").because("no login clearly fits it: place it by naming a login (entry), or a site and user name for a code-only login");
    item.matches = code_import::fits_for(&candidates, &w.issuer, &w.account).0;
    item
}

/// Where `w` goes: what the agent said for it, else the login that clearly fits, else nowhere yet.
fn target_for(w: &Waiting, ask: &Ask, alone: bool, logins: &[VaultRow]) -> Result<Target, String> {
    let said = ask.place.iter().find(|p| p.id == w.id);
    let (entry, site, username, label) = match said {
        Some(p) => (p.entry.as_deref(), p.site.as_deref(), p.username.as_deref(), p.label.as_deref()),
        None if alone => (ask.entry.as_deref(), ask.site.as_deref(), ask.username.as_deref(), ask.label.as_deref()),
        None => (None, None, None, None),
    };
    if let Some(entry) = given(entry) {
        return Ok(Target::Entry(entry.to_string()));
    }
    if let Some(site) = given(site) {
        let origin = inspect::agent_origin(site)?;
        if !origin.starts_with("https://") {
            return Err("a code-only login is for one exact https origin, like https://example.com".to_string());
        }
        let user = given(username).unwrap_or(&w.account).to_string();
        if let Some(row) = logins.iter().find(|r| login_tags::own_origins(r).contains(&origin) && fields_of(r).get(USERNAME).is_some_and(|u| u.trim().eq_ignore_ascii_case(&user))) {
            return Ok(Target::Entry(row.id.clone()));
        }
        let label = given(label).map(str::to_string).unwrap_or_else(|| default_label(w, &origin));
        return Ok(Target::Code { site: origin, username: user, label });
    }
    if given(site).is_none() && (given(username).is_some() || given(label).is_some()) {
        return Err("a user name or a label goes with a site (the code-only login's origin) or an entry".to_string());
    }
    let candidates: Vec<VaultRow> = logins.iter().filter(|r| !no_card::holds_back_row(r)).cloned().collect();
    let (_, suggested) = code_import::fits_for(&candidates, &w.issuer, &w.account);
    Ok(if suggested.is_empty() { Target::Unplaced } else { Target::Entry(suggested) })
}

/// What the agent gave, trimmed; `None` when it gave nothing.
fn given(v: Option<&str>) -> Option<&str> {
    v.map(str::trim).filter(|v| !v.is_empty())
}

fn default_label(w: &Waiting, origin: &str) -> String {
    let name = if w.issuer.is_empty() { origin.trim_start_matches("https://").to_string() } else { w.issuer.clone() };
    format!("{name} one-time code")
}

fn place_one(store: &Store, ask: &Ask, reason: &str, w: &Waiting, target: Target, logins: &[VaultRow], (held, spend, taken): (&mut Vec<inspect::Updated>, Spend, &[String])) -> Item {
    let done = match target {
        Target::Entry(id) => attach(store, ask, reason, w, &id, (logins, taken, spend)),
        Target::Code { site, username, label } => make_code_login(store, ask, reason, w, (&site, &username, &label), (logins, held, spend)),
        Target::Unplaced => return not_placed(w, logins),
    };
    done.unwrap_or_else(|why| Item::of(w, "refused").because(why))
}

fn names_of(issuer: &str, account: &str) -> String {
    match (issuer.is_empty(), account.is_empty()) {
        (false, false) => format!("{issuer}: {account}"),
        (false, true) => issuer.to_string(),
        _ => account.to_string(),
    }
}

/// The key a login holds, when it holds one that makes codes.
fn key_of(key: &seal::Key, row: &VaultRow) -> Option<totp::Totp> {
    let parts = seal::open(key, &row.id, &row.sealed).ok()?;
    parts.get("totp").and_then(|t| totp::Totp::parse(t).ok())
}

fn attach(store: &Store, ask: &Ask, reason: &str, w: &Waiting, id: &str, (logins, taken, spend): (&[VaultRow], &[String], Spend)) -> Result<Item, String> {
    let row = inspect::entry_for(store, id, Some(&ask.agent))?;
    if row.kind != "login" {
        return Err("only a login holds a one-time code key".to_string());
    }
    if no_card::holds_back_row(&row) {
        return Err("this login is flagged person-only or master: its one-time code key is the person's to add, in the Vault pane".to_string());
    }
    if let Some(page) = ask.page.as_deref() {
        if !login_tags::own_origins(&row).iter().any(|o| signins::same_site(page, o)) {
            return Err(format!("this login is not saved for {page}, the site the key is on: a key goes only to a login of its own site (record the site with Vault update first)"));
        }
    }
    let new = totp::Totp::parse(&w.link)?;
    let key = seal::key(false)?;
    let had = key_of(&key, &row);
    if had.as_ref().is_some_and(|h| h.same_key(&new)) {
        return Ok(Item::of(w, "already there").on(&row.id, &row.label));
    }
    if taken.contains(&row.id) {
        // Replacing it would leave the file's first code only in the login's history, and the file would go.
        return Ok(not_placed(w, logins).because(format!("another code of this file is on {} already, and a login holds one key: place this one on another login", row.label)));
    }
    if !ask.duplicate {
        if let Some(other) = logins.iter().filter(|r| r.id != row.id).find(|r| key_of(&key, r).is_some_and(|k| k.same_key(&new))) {
            return Ok(Item::of(w, "duplicate").on(&other.id, &other.label).because("this key is already on that login: name it there, or add it here as well with duplicate"));
        }
    }
    spend(if had.is_some() { Act::Replace(row.id.clone()) } else { Act::Edit })?;
    let change = EntryChange { id: row.id.clone(), label: row.label.clone(), fields: fields_of(&row), tags: serde_json::from_str(&row.tags).unwrap_or_default(), parts: Parts([("totp".to_string(), w.link.to_string())].into()), clear: Vec::new() };
    let action = if had.is_some() { REPLACED } else { code_import::ADDED };
    super::update_as(store, change, &ask.agent, reason, Some(action))?;
    Ok(Item::of(w, if had.is_some() { "replaced" } else { "added" }).on(&row.id, &row.label))
}

/// Makes a login that holds a user name and the key, for a site the agent gives. A site that a login the agent may use has
/// already is set at once, as for a login it generates; any other site is asked of the super agent.
fn make_code_login(store: &Store, ask: &Ask, reason: &str, w: &Waiting, (site, username, label): (&str, &str, &str), (logins, held, spend): (&[VaultRow], &mut Vec<inspect::Updated>, Spend)) -> Result<Item, String> {
    let known = logins.iter().any(|r| login_tags::own_origins(r).iter().any(|o| agentmux_common::popup_rules::same_site(site, o)));
    let profile = ask.own_profile.as_deref().filter(|_| known);
    let mut fields: std::collections::BTreeMap<String, String> = [(USERNAME.to_string(), username.to_string())].into();
    if known {
        fields.insert(signins::SITE.to_string(), site.to_string());
        let own = profile.ok_or("a login for a site is made for your own browser profile, and this call doesn't name one: sign in to AgentMux as the agent")?;
        fields.insert(signins::PROFILE.to_string(), own.to_string());
    }
    let vault_id = vaults::default_for(store, Some(&ask.agent))?;
    spend(Act::New)?;
    let entry = NewEntry { kind: "login".to_string(), label: label.to_string(), fields, tags: Vec::new(), parts: Parts([("totp".to_string(), w.link.to_string())].into()) };
    let id = super::insert_in_why(store, entry, &ask.agent, code_import::ADDED, &names_of(&w.issuer, &w.account), &vault_id, reason)?;
    if known {
        super::agent_set::mark_site(store, &id, &ask.agent);
    } else {
        let req = inspect::UpdateRequest { id: id.clone(), label: None, fields: [(signins::SITE.to_string(), site.to_string())].into(), tags: None, reason: Some(reason.to_string()), pane: String::new() };
        let updated = inspect::update_details_for(store, &req, &ask.agent, ask.own_profile.as_deref())?;
        if !updated.held.is_empty() {
            held.push(updated);
        }
    }
    Ok(Item::of(w, "added").on(&id, label).because(if known { "a new code-only login: give it a password later with Vault request".to_string() } else { "a new code-only login; its site was sent to the super agent for review (the person can veto it), and the key can't be used there until it is made".to_string() }))
}

#[cfg(test)]
#[path = "code_add_tests.rs"]
mod tests;
