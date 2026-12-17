// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The person adds one-time code keys to their logins, from what an authenticator shows or exports: an `otpauth://totp/`
//! link, an `otpauth-migration://offline?data=` export (several accounts in one link), or a bare base32 key.
//!
//! Only the person's pane reaches this (host ops `code_inspect`, `code_commit` and `code_cancel`); no agent action
//! takes or returns a key. [`inspect`] reads what the pane sends, keeps the keys here in memory for a short while under a
//! token and answers with what a person reads (the issuer and the account name) and which logins they may belong to, never
//! a key. [`commit`] attaches each key the person picked as the `totp` part of the login the person picked, and writes a
//! line in the login's history that carries no key.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex, MutexGuard};

use agentmux_common::time::now_ms;
use serde::{Deserialize, Serialize};
use zeroize::Zeroizing;

use super::signins::{fields_of, SITE, USERNAME};
use super::totp::{self, unescaped};
use super::{login_tags, record_line, seal, EntryChange, Line, Parts, PERSON};
use crate::backend::storage::store::Store;
use crate::backend::storage::vault::VaultRow;

/// The history line of a code key added to a login.
pub const ADDED: &str = "added a one-time code";

/// Why a login flagged master takes no code key: with its password on the same computer the two are one factor.
pub const MASTER_WHY: &str = "this login is flagged master: its one-time code is not kept next to its password, because the two would be one factor";

/// How long the keys of an inspected batch wait for the person's picks.
const KEPT_MS: i64 = 15 * 60 * 1000;
pub(super) const MOST_TEXT: usize = 256 * 1024;
pub(super) const MOST_ACCOUNTS: usize = 100;
const MOST_MATCHES: usize = 8;

/// A login a key may belong to, as a person reads it.
#[derive(Debug, Serialize)]
pub struct Match {
    pub entry: String,
    pub label: String,
    pub site: String,
    pub username: String,
    /// It holds a code key already: adding replaces it.
    pub has_code: bool,
    /// It takes no code key (flagged master).
    pub master: bool,
}

/// An account found in what the person gave: never its key.
#[derive(Debug, Serialize)]
pub struct Account {
    pub id: String,
    pub issuer: String,
    pub account: String,
    /// Why it can't be added (a counter-based or MD5 code, no key in it); empty when it can.
    pub skipped: String,
    pub matches: Vec<Match>,
    /// The login that fits it best, when one clearly does; empty otherwise.
    pub suggested: String,
}

#[derive(Debug, Serialize)]
pub struct Inspected {
    pub token: String,
    pub accounts: Vec<Account>,
}

pub struct Parsed {
    pub(super) issuer: String,
    pub(super) account: String,
    pub(super) link: Zeroizing<String>,
    pub(super) skipped: String,
}

/// Never prints the key: a debug line or a failed assertion shows the names and the reason only.
impl std::fmt::Debug for Parsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parsed").field("issuer", &self.issuer).field("account", &self.account).field("skipped", &self.skipped).finish_non_exhaustive()
    }
}

impl Parsed {
    /// An account whose key can't be used: listed with its reason, never kept.
    pub(super) fn skipped(issuer: &str, account: &str, why: &str) -> Parsed {
        Parsed { issuer: issuer.to_string(), account: account.to_string(), link: Zeroizing::new(String::new()), skipped: why.to_string() }
    }

    /// An account from a link: skipped with the reason when the key can't make codes.
    pub(super) fn from_link(issuer: &str, account: &str, link: Zeroizing<String>) -> Parsed {
        match totp::Totp::parse(&link) {
            Ok(_) => Parsed { issuer: issuer.to_string(), account: account.to_string(), link, skipped: String::new() },
            Err(why) => Parsed::skipped(issuer, account, &format!("its key can't make codes: {why}")),
        }
    }
}

/// A key that waits for the person's (or an agent's) pick of a login.
pub(super) struct Held {
    pub(super) id: String,
    pub(super) link: Zeroizing<String>,
}

static PENDING: LazyLock<Mutex<HashMap<String, (i64, Vec<Held>)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn pending() -> MutexGuard<'static, HashMap<String, (i64, Vec<Held>)>> {
    PENDING.lock().unwrap_or_else(|p| p.into_inner())
}

/// Reads what the pane sends (the text of QR codes, links or a pasted key), keeps the keys under a token, and says which
/// accounts it found and which logins fit them.
pub fn inspect(store: &Store, texts: &[String]) -> Result<Inspected, String> {
    inspect_with(store, texts, None)
}

/// [`inspect`], where the texts may also hold Aegis and 2FAS backups (plain, or protected by `password`).
pub fn inspect_with(store: &Store, texts: &[String], password: Option<&str>) -> Result<Inspected, String> {
    let parsed = super::code_files::read_texts(texts, password)?;
    let logins: Vec<VaultRow> = store.vault_list().map_err(|e| e.to_string())?.into_iter().filter(|r| r.kind == "login").collect();
    let (mut accounts, mut held) = (Vec::new(), Vec::new());
    for (n, p) in parsed.into_iter().enumerate() {
        let id = format!("a{n}");
        let (matches, suggested) = if p.skipped.is_empty() { fits(&logins, &p) } else { (Vec::new(), String::new()) };
        if p.skipped.is_empty() {
            held.push(Held { id: id.clone(), link: p.link });
        }
        accounts.push(Account { id, issuer: p.issuer, account: p.account, skipped: p.skipped, matches, suggested });
    }
    let token = uuid::Uuid::new_v4().to_string();
    let now = now_ms();
    let mut keep = pending();
    keep.retain(|_, (until, _)| *until > now);
    keep.insert(token.clone(), (now + KEPT_MS, held));
    Ok(Inspected { token, accounts })
}

/// Forgets the keys of an inspected batch.
pub fn cancel(token: &str) {
    pending().remove(token);
}

/// Forgets every inspected batch and the keys it holds (a restore of a Vault key ends them).
pub fn clear_pending() {
    pending().clear();
    super::code_add::clear_pending();
}

/// The person's pick for one account: the login that takes its key.
#[derive(Debug, Deserialize)]
pub struct Pick {
    pub id: String,
    pub entry: String,
}

#[derive(Debug, Serialize)]
pub struct Added {
    pub id: String,
    pub entry: String,
    pub label: String,
    /// The login held a code key, which this one replaced.
    pub replaced: bool,
}

#[derive(Debug, Serialize)]
pub struct Refused {
    pub id: String,
    pub why: String,
}

#[derive(Debug, Serialize)]
pub struct Committed {
    pub added: Vec<Added>,
    pub refused: Vec<Refused>,
}

/// Attaches each picked key to the login picked for it. A pick that can't be kept is listed with its reason, and the keys
/// not yet added stay for another try until the token runs out.
pub fn commit(store: &Store, token: &str, picks: &[Pick]) -> Result<Committed, String> {
    let (until, mut held) = pending().remove(token).ok_or("these keys were forgotten (they are kept for 15 minutes): add them again")?;
    if until <= now_ms() {
        return Err("these keys were forgotten (they are kept for 15 minutes): add them again".to_string());
    }
    let mut done = Committed { added: Vec::new(), refused: Vec::new() };
    // A login holds one key: a second account sent to the same login is left for the person to sort out.
    let mut taken: Vec<&str> = Vec::new();
    for pick in picks {
        if taken.contains(&pick.entry.as_str()) {
            done.refused.push(Refused { id: pick.id.clone(), why: "another account of this batch goes to the same login, which holds one key: pick a different login".to_string() });
            continue;
        }
        let Some(at) = held.iter().position(|h| h.id == pick.id) else {
            done.refused.push(Refused { id: pick.id.clone(), why: "that account was added already, or was never in this batch".to_string() });
            continue;
        };
        match attach(store, &pick.entry, &held[at].link) {
            Ok(added) => {
                taken.push(pick.entry.as_str());
                held.remove(at);
                done.added.push(Added { id: pick.id.clone(), ..added });
            }
            Err(why) => done.refused.push(Refused { id: pick.id.clone(), why }),
        }
    }
    if !held.is_empty() && !done.refused.is_empty() {
        pending().insert(token.to_string(), (until, held));
    }
    Ok(done)
}

fn attach(store: &Store, entry: &str, link: &str) -> Result<Added, String> {
    let row = store.vault_get(entry).map_err(|e| e.to_string())?.ok_or_else(|| "that login is gone".to_string())?;
    if row.kind != "login" {
        return Err("only a login holds a one-time code key".to_string());
    }
    if login_tags::is_person_only_login(&row) {
        return Err(MASTER_WHY.to_string());
    }
    let replaced = has_code(&row);
    let change = EntryChange {
        id: row.id.clone(),
        label: row.label.clone(),
        fields: fields_of(&row),
        tags: serde_json::from_str(&row.tags).unwrap_or_default(),
        parts: Parts([("totp".to_string(), link.to_string())].into()),
        clear: Vec::new(),
    };
    super::update(store, change)?;
    record_line(store, Line { entry_id: &row.id, label: &row.label, actor: PERSON, action: ADDED, target: "", outcome: "done", reason: "" });
    Ok(Added { id: String::new(), entry: row.id, label: row.label, replaced })
}

pub(super) fn has_code(row: &VaultRow) -> bool {
    seal::key(false).ok().and_then(|k| seal::open(&k, &row.id, &row.sealed).ok()).is_some_and(|p| p.get("totp").is_some())
}

/// The logins that may be the account's, best first, and the one that clearly is.
fn fits(logins: &[VaultRow], p: &Parsed) -> (Vec<Match>, String) {
    fits_for(logins, &p.issuer, &p.account)
}

/// [`fits`] for an account known by its issuer and name.
pub(super) fn fits_for(logins: &[VaultRow], issuer: &str, account: &str) -> (Vec<Match>, String) {
    let mut scored: Vec<(u8, &VaultRow)> = logins.iter().map(|r| (score(r, issuer, account), r)).filter(|(s, _)| *s > 0).collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.label.cmp(&b.1.label)));
    let best = scored.first().map(|(s, _)| *s).unwrap_or(0);
    let clear = scored.iter().filter(|(s, _)| *s == best).count() == 1 && (best >= 3 || (best == 2 && issuer.is_empty()));
    let suggested = if clear { scored.first().map(|(_, r)| r.id.clone()).unwrap_or_default() } else { String::new() };
    let matches = scored
        .into_iter()
        .take(MOST_MATCHES)
        .map(|(_, r)| {
            let f = fields_of(r);
            Match {
                entry: r.id.clone(),
                label: r.label.clone(),
                site: f.get(SITE).cloned().unwrap_or_default(),
                username: f.get(USERNAME).cloned().unwrap_or_default(),
                has_code: has_code(r),
                master: login_tags::is_person_only_login(r),
            }
        })
        .collect();
    (matches, suggested)
}

/// 2 for the same user name, 1 for the issuer in the site or the label.
fn score(row: &VaultRow, issuer: &str, account: &str) -> u8 {
    let fields = fields_of(row);
    let user = fields.get(USERNAME).map(|u| u.trim().to_lowercase()).unwrap_or_default();
    let (site, issuer) = (squash(fields.get(SITE).map(String::as_str).unwrap_or("")), squash(issuer));
    let mut s = 0;
    if !account.is_empty() && user == account.trim().to_lowercase() {
        s += 2;
    }
    if issuer.len() >= 3 && (site.contains(&issuer) || squash(&row.label).contains(&issuer)) {
        s += 1;
    }
    s
}

fn squash(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

pub(super) fn parse_texts<T: AsRef<str>>(texts: &[T]) -> Result<Vec<Parsed>, String> {
    let mut out: Vec<Parsed> = Vec::new();
    let mut total = 0;
    for text in texts {
        let text = text.as_ref();
        total += text.len();
        if total > MOST_TEXT {
            return Err("that is too much at once: add the codes in smaller batches".to_string());
        }
        let text = text.trim();
        if text.is_empty() {
            continue;
        }
        if text.to_ascii_lowercase().contains("otpauth") {
            for word in text.split_whitespace().filter(|w| w.to_ascii_lowercase().starts_with("otpauth")) {
                parse_link(word, &mut out)?;
            }
        } else {
            totp::Totp::parse(text)?;
            out.push(Parsed { issuer: String::new(), account: String::new(), link: Zeroizing::new(text.split_whitespace().collect()), skipped: String::new() });
        }
        if out.len() > MOST_ACCOUNTS {
            return Err(format!("at most {MOST_ACCOUNTS} accounts at once: add the rest in another batch"));
        }
    }
    if out.is_empty() {
        return Err("no one-time code key was found in that".to_string());
    }
    Ok(out)
}

fn parse_link(word: &str, out: &mut Vec<Parsed>) -> Result<(), String> {
    let lower = word.to_ascii_lowercase();
    if lower.starts_with("otpauth-migration://") {
        for p in migration(word)? {
            push_new(out, p);
        }
    } else if lower.starts_with("otpauth://") {
        totp::Totp::parse(word)?;
        let (issuer, account) = names_of(word);
        push_new(out, Parsed { issuer, account, link: Zeroizing::new(word.to_string()), skipped: String::new() });
    } else {
        return Err("that is not a link an authenticator makes (otpauth://totp/ or otpauth-migration://offline)".to_string());
    }
    Ok(())
}

/// A key given twice (the same QR code pasted again) is one account.
fn push_new(out: &mut Vec<Parsed>, p: Parsed) {
    if p.skipped.is_empty() && out.iter().any(|o| o.skipped.is_empty() && *o.link == *p.link) {
        return;
    }
    out.push(p);
}

/// `(issuer, account)` of an `otpauth://totp/Issuer:account?...&issuer=Issuer` link.
fn names_of(link: &str) -> (String, String) {
    let rest = link.split_once("://").map_or("", |(_, r)| r);
    let after = rest.split_once('/').map_or("", |(_, a)| a);
    let (path, query) = after.split_once('?').unwrap_or((after, ""));
    let label = unescaped(path);
    let (from_label, account) = match label.split_once(':') {
        Some((i, a)) => (i.trim().to_string(), a.trim().to_string()),
        None => (String::new(), label.trim().to_string()),
    };
    let from_query = query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| k.eq_ignore_ascii_case("issuer")).map(|(_, v)| unescaped(v).trim().to_string());
    (from_query.filter(|i| !i.is_empty()).unwrap_or(from_label), account)
}

/// The accounts of an `otpauth-migration://offline?data=` export: a protobuf batch, base64 in the link.
fn migration(link: &str) -> Result<Vec<Parsed>, String> {
    let query = link.split_once('?').map_or("", |(_, q)| q);
    let data = query.split('&').filter_map(|p| p.split_once('=')).find(|(k, _)| *k == "data").map(|(_, v)| unescaped(v)).ok_or("the export link has no data")?;
    let bytes = Zeroizing::new(unbase64(data.trim())?);
    Ok(proto_params(&bytes)?.into_iter().map(from_params).collect())
}

fn unbase64(text: &str) -> Result<Vec<u8>, String> {
    use base64::engine::general_purpose::{STANDARD_NO_PAD, URL_SAFE_NO_PAD};
    use base64::Engine;
    let t = Zeroizing::new(text.trim_end_matches('=').replace(' ', "+"));
    STANDARD_NO_PAD.decode(t.as_bytes()).or_else(|_| URL_SAFE_NO_PAD.decode(t.as_bytes())).map_err(|_| "the export link's data is not base64".to_string())
}

/// One account of an export, as its protobuf names it.
struct Params {
    secret: Zeroizing<Vec<u8>>,
    name: String,
    issuer: String,
    algorithm: u64,
    digits: u64,
    kind: u64,
}

enum Wire<'a> {
    Num(u64),
    Bytes(&'a [u8]),
}

fn varint(b: &[u8], i: &mut usize) -> Option<u64> {
    let (mut v, mut shift) = (0u64, 0u32);
    loop {
        let byte = *b.get(*i)?;
        *i += 1;
        if shift >= 64 {
            return None;
        }
        v |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(v);
        }
        shift += 7;
    }
}

/// The `(field number, value)` pairs of one protobuf message; `None` when it is cut short or of a shape not used here.
fn fields(b: &[u8]) -> Option<Vec<(u64, Wire<'_>)>> {
    let (mut i, mut out) = (0usize, Vec::new());
    while i < b.len() {
        let key = varint(b, &mut i)?;
        let (num, wire) = (key >> 3, key & 7);
        match wire {
            0 => out.push((num, Wire::Num(varint(b, &mut i)?))),
            2 => {
                let n = usize::try_from(varint(b, &mut i)?).ok()?;
                let end = i.checked_add(n)?;
                out.push((num, Wire::Bytes(b.get(i..end)?)));
                i = end;
            }
            1 => i = i.checked_add(8).filter(|e| *e <= b.len())?,
            5 => i = i.checked_add(4).filter(|e| *e <= b.len())?,
            _ => return None,
        }
    }
    Some(out)
}

fn proto_params(payload: &[u8]) -> Result<Vec<Params>, String> {
    let bad = || "that export could not be read".to_string();
    let mut out = Vec::new();
    for (num, wire) in fields(payload).ok_or_else(bad)? {
        let (1, Wire::Bytes(inner)) = (num, wire) else { continue };
        let mut p = Params { secret: Zeroizing::new(Vec::new()), name: String::new(), issuer: String::new(), algorithm: 0, digits: 0, kind: 0 };
        for (n, v) in fields(inner).ok_or_else(bad)? {
            match (n, v) {
                (1, Wire::Bytes(s)) => p.secret = Zeroizing::new(s.to_vec()),
                (2, Wire::Bytes(s)) => p.name = String::from_utf8_lossy(s).trim().to_string(),
                (3, Wire::Bytes(s)) => p.issuer = String::from_utf8_lossy(s).trim().to_string(),
                (4, Wire::Num(x)) => p.algorithm = x,
                (5, Wire::Num(x)) => p.digits = x,
                (6, Wire::Num(x)) => p.kind = x,
                _ => {}
            }
        }
        out.push(p);
        if out.len() > MOST_ACCOUNTS {
            return Err(format!("at most {MOST_ACCOUNTS} accounts at once: add the rest in another batch"));
        }
    }
    if out.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

fn from_params(p: Params) -> Parsed {
    // An export names an account "Issuer:name" as often as "name".
    let account = match p.name.split_once(':') {
        Some((i, a)) if !p.issuer.is_empty() && i.trim().eq_ignore_ascii_case(&p.issuer) => a.trim().to_string(),
        _ => p.name.clone(),
    };
    let skipped = if p.kind == 1 {
        "counter-based codes (HOTP) are not supported"
    } else if p.algorithm == 4 {
        "MD5 codes are not supported"
    } else if p.secret.is_empty() {
        "it has no key"
    } else {
        ""
    };
    let none = || Zeroizing::new(String::new());
    if !skipped.is_empty() {
        return Parsed { issuer: p.issuer, account, link: none(), skipped: skipped.to_string() };
    }
    let algo = match p.algorithm {
        2 => "SHA256",
        3 => "SHA512",
        _ => "SHA1",
    };
    let digits = if p.digits == 2 { 8 } else { 6 };
    let label = if p.issuer.is_empty() { account.clone() } else { format!("{}:{}", p.issuer, account) };
    let link = Zeroizing::new(format!("otpauth://totp/{}?secret={}&issuer={}&algorithm={algo}&digits={digits}", escape(&label), base32_of(&p.secret).as_str(), escape(&p.issuer)));
    if totp::Totp::parse(&link).is_err() {
        return Parsed { issuer: p.issuer, account, link: none(), skipped: "its key can't be used".to_string() };
    }
    Parsed { issuer: p.issuer, account, link, skipped: String::new() }
}

pub(super) fn escape(s: &str) -> String {
    s.bytes()
        .map(|b| if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') { (b as char).to_string() } else { format!("%{b:02X}") })
        .collect()
}

fn base32_of(bytes: &[u8]) -> Zeroizing<String> {
    const A: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = Zeroizing::new(String::new());
    let (mut bits, mut have) = (0u32, 0u32);
    for b in bytes {
        bits = (bits << 8) | u32::from(*b);
        have += 8;
        while have >= 5 {
            have -= 5;
            out.push(A[((bits >> have) & 31) as usize] as char);
        }
        bits &= (1u32 << have) - 1;
    }
    if have > 0 {
        out.push(A[((bits << (5 - have)) & 31) as usize] as char);
    }
    out
}

#[cfg(test)]
#[path = "code_import_tests.rs"]
mod tests;
