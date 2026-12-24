// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Passkeys in the Vault (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md §5).
//!
//! A passkey is an entry of its own kind, one per credential: the private key is the sealed part, and the site, the relying
//! party id, the credential id, the user handle, the user name and the sign count are plain fields. An agent never has the
//! key or the ids: `Browser` `passkey` asks the browser host to hold a credential in a virtual authenticator for one step,
//! and srv keeps the record. What an agent is told is the label, the user name as the Vault masks it, and the site.
//!
//! What this module holds is what needs no browser: which passkeys a tab may use, what the host is handed, what a new
//! credential becomes, and how often a passkey may be used.

use std::collections::BTreeMap;
use std::sync::{Mutex, OnceLock};

use base64::Engine;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use super::pace::{room_at, when, WINDOW_MS};
use super::signins::{self, fields_of, PROFILE, SITE, USERNAME};
use super::{seal, NewEntry, Parts};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

/// The kind's name, and its one sealed part.
pub const KIND: &str = "passkey";
pub const KEY: &str = "private_key";
/// The plain fields.
pub const RP_ID: &str = "rp_id";
pub const CREDENTIAL_ID: &str = "credential_id";
pub const USER_HANDLE: &str = "user_handle";
pub const DISPLAY_NAME: &str = "display_name";
pub const SIGN_COUNT: &str = "sign_count";
pub const RESIDENT: &str = "resident";
pub const BACKUP_ELIGIBLE: &str = "backup_eligible";
pub const BACKUP_STATE: &str = "backup_state";
/// The fields no agent is told: ids that would only help someone building a credential.
pub const HIDDEN_FROM_AGENTS: [&str; 5] = [CREDENTIAL_ID, USER_HANDLE, SIGN_COUNT, BACKUP_ELIGIBLE, BACKUP_STATE];
/// The history actions.
pub const REGISTERED: &str = "registered a passkey";
pub const USED: &str = "signed in with a passkey";

/// How many times one passkey may be used in an hour, for every agent together.
pub const USES_PER_PASSKEY: usize = 10;

/// A passkey a tab may use, as an agent is told of it: never an id or a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    pub id: String,
    pub label: String,
    /// The user name as `signins::mask` shows it.
    pub username: String,
    pub rp_id: String,
    pub site: String,
}

/// The host name of an origin (`https://host[:port]`), lower case.
pub fn host_of(origin: &str) -> Option<String> {
    let rest = origin.split("://").nth(1)?;
    let host = rest.split(['/', '?', '#']).next()?.rsplit('@').next()?;
    let host = if host.starts_with('[') { host.split(']').next().map(|h| format!("{h}]"))? } else { host.split(':').next()?.to_string() };
    (!host.is_empty()).then(|| host.to_ascii_lowercase())
}

/// Whether a credential for the relying party `rp_id` may be offered to a page on `host`: WebAuthn's own rule, that the id is
/// the page's host or a registrable parent of it. The browser enforces the same rule when the page asks, so this only keeps a
/// credential that could never answer out of the step.
pub fn rp_id_fits(rp_id: &str, host: &str) -> bool {
    let (rp, host) = (rp_id.trim().to_ascii_lowercase(), host.trim().to_ascii_lowercase());
    if rp.is_empty() || !rp.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
        return false;
    }
    if host == rp {
        return true;
    }
    host.ends_with(&format!(".{rp}")) && agentmux_common::popup_rules::same_site(&format!("https://{host}"), &format!("https://{rp}"))
}

/// The passkeys of Vaults `agent` may use that the tab of `profile` may use on `origin`: saved for that profile, with a
/// relying-party id that fits the page, so one made on a sibling of this host is offered too. Newest first. Whether the
/// person is asked is `no_card`'s rule.
pub fn offered_for_agent(store: &Store, profile: &str, origin: &str, agent: &str) -> Result<Vec<Offer>, String> {
    let host = host_of(origin).ok_or("this page has no site a passkey could be for")?;
    let vault = signins::vault_for(store, profile)?;
    let mut rows: Vec<VaultRow> = store
        .vault_list()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter(|r| {
            let f = fields_of(r);
            r.kind == KIND
                && r.vault_id == vault
                && f.get(PROFILE).map(String::as_str) == Some(profile)
                && f.get(RP_ID).is_some_and(|rp| rp_id_fits(rp, &host))
        })
        .collect();
    rows.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    let mut offers = Vec::new();
    for r in rows {
        if super::vaults::entry_usable(store, &r.id, Some(agent))? {
            let f = fields_of(&r);
            let get = |k: &str| f.get(k).cloned().unwrap_or_default();
            offers.push(Offer { id: r.id, label: r.label, username: signins::mask(&get(USERNAME)), rp_id: get(RP_ID), site: get(SITE) });
        }
    }
    Ok(offers)
}

/// The login of the account a passkey is registered on: one the agent may use, said the same whether it is missing or not open
/// to it.
pub fn login_for(store: &Store, id: &str, agent: &str) -> Result<VaultRow, String> {
    let gone = || format!("no login {id} is open to you: Vault list shows the logins you may use");
    let row = store.vault_get(id).map_err(|e| e.to_string())?.ok_or_else(gone)?;
    if row.kind != "login" || !super::vaults::entry_usable(store, id, Some(agent))? {
        return Err(gone());
    }
    Ok(row)
}

/// Which offer an agent means: the one it named, or the only one there is.
pub fn choose(mut offers: Vec<Offer>, entry: Option<&str>) -> Result<Offer, String> {
    if let Some(want) = entry.map(str::trim).filter(|e| !e.is_empty()) {
        return offers.into_iter().find(|o| o.id == want).ok_or_else(|| "that passkey isn't saved for this page's site in this tab's profile, so nothing was armed".to_string());
    }
    match offers.len() {
        0 => Err("no passkey saved in this tab's profile fits this page: register one with mode register, or ask the person for one".to_string()),
        1 => Ok(offers.remove(0)),
        n => {
            let listed: Vec<String> = offers.iter().map(|o| format!("{} ({} on {})", o.id, o.username, o.site)).collect();
            Err(format!("{n} passkeys fit this page; name one with entry: {}", listed.join(", ")))
        }
    }
}

/// What the browser host is handed to load into a virtual authenticator: the credential as `WebAuthn.addCredential` takes it.
/// The key is in it, so it goes only over the local channel to the host and is dropped when the step ends.
pub struct Loaded {
    pub id: String,
    pub body: Value,
    pub sign_count: u32,
}

/// Opens the passkey `id` for a step.
pub fn load(store: &Store, id: &str) -> Result<Loaded, String> {
    let row = store.vault_get(id).map_err(|e| e.to_string())?.filter(|r| r.kind == KIND).ok_or("no such passkey")?;
    let f = fields_of(&row);
    let get = |k: &str| f.get(k).cloned().unwrap_or_default();
    let key = Zeroizing::new(seal::open(&seal::key(false)?, &row.id, &row.sealed)?.get(KEY).unwrap_or("").to_string());
    if key.is_empty() {
        return Err("this passkey holds no key".to_string());
    }
    let sign_count = get(SIGN_COUNT).parse::<u32>().unwrap_or(0);
    let flag = |k: &str| get(k) == "1";
    let body = json!({
        "credentialId": get(CREDENTIAL_ID),
        "isResidentCredential": flag(RESIDENT),
        "rpId": get(RP_ID),
        "privateKey": key.as_str(),
        "userHandle": get(USER_HANDLE),
        "signCount": sign_count,
        "backupEligibility": flag(BACKUP_ELIGIBLE),
        "backupState": flag(BACKUP_STATE),
    });
    Ok(Loaded { id: row.id, body, sign_count })
}

/// A credential the browser made while a page registered a passkey, as the host reports it.
pub struct Registered {
    pub credential_id: String,
    pub rp_id: String,
    pub user_handle: String,
    pub private_key: Zeroizing<String>,
    pub sign_count: u32,
    pub resident: bool,
    pub backup_eligible: bool,
    pub backup_state: bool,
    pub user_name: String,
    pub display_name: String,
}

/// The DER of an ES256 private key (`PKCS#8`, `id-ecPublicKey`, `prime256v1`) holds these bytes: the only kind `addCredential`
/// takes, and the only one the Vault keeps.
const ES256_OIDS: [u8; 10] = [0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];

/// Whether `b64` is a PKCS#8 private key on the P-256 curve.
pub fn is_es256_key(b64: &str) -> bool {
    let Ok(der) = base64::engine::general_purpose::STANDARD.decode(b64.trim()) else { return false };
    (60..=400).contains(&der.len()) && der.first() == Some(&0x30) && der.windows(ES256_OIDS.len()).any(|w| w == ES256_OIDS)
}

fn is_base64(s: &str) -> bool {
    !s.is_empty() && s.len() <= 2048 && base64::engine::general_purpose::STANDARD.decode(s.trim()).is_ok()
}

impl Registered {
    /// The credential as the host's `passkey_wait` answers: snake case, strings and flags only.
    pub fn from_host(v: &Value) -> Result<Self, String> {
        let text = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").trim().to_string();
        let flag = |k: &str| v.get(k).and_then(Value::as_bool).unwrap_or(false);
        let r = Registered {
            credential_id: text("credential_id"),
            rp_id: text("rp_id").to_ascii_lowercase(),
            user_handle: text("user_handle"),
            private_key: Zeroizing::new(text("private_key")),
            sign_count: v.get("sign_count").and_then(Value::as_u64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0),
            resident: flag("resident"),
            backup_eligible: flag("backup_eligible"),
            backup_state: flag("backup_state"),
            user_name: text("user_name").chars().take(200).collect(),
            display_name: text("display_name").chars().take(200).collect(),
        };
        if !is_base64(&r.credential_id) {
            return Err("the browser made a passkey with no readable credential id, so nothing was saved".to_string());
        }
        if !r.user_handle.is_empty() && !is_base64(&r.user_handle) {
            return Err("the browser made a passkey with an unreadable user handle, so nothing was saved".to_string());
        }
        if !is_es256_key(&r.private_key) {
            return Err("the browser made a passkey of a kind other than ES256, which the Vault can't keep, so nothing was saved: if the site now lists a new passkey, ask the person to remove it".to_string());
        }
        if r.rp_id.is_empty() {
            return Err("the browser made a passkey with no relying party, so nothing was saved".to_string());
        }
        Ok(r)
    }
}

/// A passkey that comes in from a file (an import, or an export of this Vault by another way): the checks of one the browser made.
pub fn check_incoming(fields: &BTreeMap<String, String>, parts: &Parts) -> Result<(), String> {
    if !parts.get(KEY).is_some_and(is_es256_key) {
        return Err("its key is not ES256 (P-256), the only kind the Vault keeps".to_string());
    }
    if !fields.get(CREDENTIAL_ID).is_some_and(|c| is_base64(c)) {
        return Err("its credential id could not be read".to_string());
    }
    if fields.get(USER_HANDLE).is_some_and(|h| !h.is_empty() && !is_base64(h)) {
        return Err("its user handle could not be read".to_string());
    }
    if fields.get(RP_ID).map_or(true, |r| r.trim().is_empty()) {
        return Err("it names no relying party (the site the passkey is for)".to_string());
    }
    Ok(())
}

/// Where a new passkey was made and for whom.
pub struct Where<'a> {
    pub origin: &'a str,
    pub profile: &'a str,
    /// The login of the account it is for: its label and user name name the entry.
    pub login_label: &'a str,
    pub login_user: &'a str,
}

/// The entry a registered credential becomes.
pub fn new_entry(w: &Where<'_>, r: &Registered) -> NewEntry {
    let user = if r.user_name.is_empty() { w.login_user } else { r.user_name.as_str() };
    let flag = |b: bool| if b { "1" } else { "0" }.to_string();
    let mut fields: BTreeMap<String, String> = BTreeMap::new();
    fields.insert(SITE.to_string(), w.origin.to_string());
    fields.insert(PROFILE.to_string(), w.profile.to_string());
    fields.insert(RP_ID.to_string(), r.rp_id.clone());
    fields.insert(CREDENTIAL_ID.to_string(), r.credential_id.clone());
    fields.insert(SIGN_COUNT.to_string(), r.sign_count.to_string());
    fields.insert(RESIDENT.to_string(), flag(r.resident));
    fields.insert(BACKUP_ELIGIBLE.to_string(), flag(r.backup_eligible));
    fields.insert(BACKUP_STATE.to_string(), flag(r.backup_state));
    for (k, v) in [(USER_HANDLE, &r.user_handle), (USERNAME, &user.to_string()), (DISPLAY_NAME, &r.display_name)] {
        if !v.is_empty() {
            fields.insert(k.to_string(), v.clone());
        }
    }
    let label: String = format!("{} passkey", w.login_label).chars().take(200).collect();
    NewEntry { kind: KIND.to_string(), label, fields, tags: Vec::new(), parts: Parts([(KEY.to_string(), r.private_key.to_string())].into()) }
}

/// Refused when the Vault a passkey of `profile` would be kept in isn't open to `agent`. Asked before the browser makes
/// one: a site holding a key nobody kept can lock the person out.
pub fn may_keep(store: &Store, profile: &str, agent: &str) -> Result<(), String> {
    let vault_id = signins::vault_for(store, profile)?;
    if super::vaults::entry_row_usable(store, &vault_id, Some(agent))? {
        return Ok(());
    }
    Err("the Vault this browser profile keeps its sign-ins in isn't open to this agent, so a passkey made here couldn't be kept: nothing was armed".to_string())
}

/// Saves a credential the browser made for `agent`, in the Vault the profile keeps its sign-ins in (where a later step looks for
/// it), recorded with the agent's reason. Returns the entry's id and label.
pub fn save_registered(store: &Store, agent: &str, reason: &str, w: &Where<'_>, r: &Registered) -> Result<(String, String), String> {
    // The page may have moved on while the step was armed: a passkey for another site is not filed under this one.
    if !host_of(w.origin).is_some_and(|host| rp_id_fits(&r.rp_id, &host)) {
        return Err(format!("the browser made a passkey for {}, which doesn't fit {}, so it was not kept: if a site now lists a new passkey, ask the person to remove it", r.rp_id, w.origin));
    }
    let vault_id = signins::vault_for(store, w.profile)?;
    if !super::vaults::entry_row_usable(store, &vault_id, Some(agent))? {
        return Err("the Vault this browser profile keeps its sign-ins in isn't open to this agent, so the passkey was not saved".to_string());
    }
    let entry = new_entry(w, r);
    let label = entry.label.clone();
    let id = super::insert_in_why(store, entry, agent, REGISTERED, w.origin, &vault_id, reason)?;
    Ok((id, label))
}

/// Records the sign count a use reported, when it is higher than the Vault's (a count only goes up). Returns whether it changed.
pub fn record_use(store: &Store, id: &str, count: u32) -> Result<bool, String> {
    let Some(row) = store.vault_get(id).map_err(|e| e.to_string())?.filter(|r| r.kind == KIND) else { return Ok(false) };
    let mut fields = fields_of(&row);
    let had = fields.get(SIGN_COUNT).and_then(|c| c.parse::<u32>().ok()).unwrap_or(0);
    if count <= had {
        return Ok(false);
    }
    fields.insert(SIGN_COUNT.to_string(), count.to_string());
    let json = serde_json::to_string(&fields).map_err(|e| e.to_string())?;
    let now = agentmux_common::time::now_ms().max(row.updated_at + 1);
    store.vault_set_fields_if(&row.id, row.created_at, &row.sealed, &row.fields, &json, now).map_err(|e| e.to_string())
}

/// How often one passkey is used in an hour: a sign-in needs one, never eleven.
#[derive(Default)]
pub struct UsePace {
    log: Mutex<std::collections::HashMap<String, Vec<i64>>>,
}

impl UsePace {
    /// Counts one use of `entry` at `now` (ms), or refuses it, saying when there is room.
    pub fn admit(&self, entry: &str, now: i64) -> Result<(), String> {
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        let mine = log.entry(entry.to_string()).or_default();
        mine.retain(|at| now - at < WINDOW_MS);
        if mine.len() >= USES_PER_PASSKEY {
            let at = room_at(mine.clone(), USES_PER_PASSKEY, 1);
            return Err(format!("this passkey was used {} times in the last hour (at most {USES_PER_PASSKEY}); the Vault gives it room again {}", mine.len(), when(now, at)));
        }
        mine.push(now);
        Ok(())
    }

    /// Gives back the use `admit` counted at `now`: a step that never armed is not a use.
    pub fn refund(&self, entry: &str, now: i64) {
        let mut log = self.log.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(mine) = log.get_mut(entry) {
            if let Some(i) = mine.iter().rposition(|t| *t == now) {
                mine.remove(i);
            }
        }
    }
}

/// The one budget every passkey use counts against.
pub fn use_pace() -> &'static UsePace {
    static PACE: OnceLock<UsePace> = OnceLock::new();
    PACE.get_or_init(UsePace::default)
}

#[cfg(test)]
#[path = "passkeys_tests.rs"]
mod tests;
