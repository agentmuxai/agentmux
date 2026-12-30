// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! KeePass `.kdbx` databases (KeePass, KeePassXC, KeePassDX, KeeWeb, Strongbox;
//! KDBX 3.1 and 4), opened with the person's master password (spec §8.4).
//!
//! A database chooses its own key-stretching cost, and opening it spends that
//! cost before anything is known about the file. So the header is read first, by
//! hand, and a database asking for more than [`MAX_ARGON_MEMORY`],
//! [`MAX_ARGON_ITERATIONS`] or [`MAX_AES_ROUNDS`] is refused before the password is
//! ever tried (§8.7).

use base64::Engine as _;
use std::collections::BTreeMap;

use keepass::db::GroupRef;
use keepass::{Database, DatabaseKey};

use super::super::{kdbx_names, kinds, linked, source_link};
use super::{Imported, Incoming, ReadError, Source, MAX_ITEMS};

pub const MAGIC: [u8; 4] = [0x03, 0xD9, 0xA2, 0x9A];
/// The second signature of KDBX 2 and later; the original `.kdb` has another.
const SIGNATURE_2: [u8; 4] = [0x67, 0xFB, 0x4B, 0xB5];
const SIGNATURE_2_KDB: [u8; 4] = [0x65, 0xFB, 0x4B, 0xB5];

/// Argon2 memory a database may ask for: 1 GiB.
pub const MAX_ARGON_MEMORY: u64 = 1 << 30;
pub const MAX_ARGON_ITERATIONS: u64 = 100;
pub const MAX_ARGON_PARALLELISM: u64 = 64;
/// AES-KDF rounds: a few seconds on a current machine.
pub const MAX_AES_ROUNDS: u64 = 150_000_000;

const KDF_ARGON2D: [u8; 16] = [0xEF, 0x63, 0x6D, 0xDF, 0x8C, 0x29, 0x44, 0x4B, 0x91, 0xF7, 0xA9, 0xA4, 0x03, 0xE3, 0x0A, 0x0C];
const KDF_ARGON2ID: [u8; 16] = [0x9E, 0x29, 0x8B, 0x19, 0x56, 0xDB, 0x47, 0x73, 0xB2, 0x3D, 0xFC, 0x3E, 0xC6, 0xF0, 0xA1, 0xE6];

const DAMAGED: &str = "this KeePass database is damaged or isn't one";

/// A cursor over the header's bytes that never reads past the end.
struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        if self.0.len() < n {
            return Err(DAMAGED.to_string());
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
}

fn le_u64(b: &[u8]) -> Result<u64, String> {
    match b.len() {
        4 => Ok(u32::from_le_bytes(b.try_into().unwrap()) as u64),
        8 => Ok(u64::from_le_bytes(b.try_into().unwrap())),
        _ => Err(DAMAGED.to_string()),
    }
}

fn too_heavy(what: &str) -> String {
    format!("this KeePass database asks for more {what} to open than AgentMux will spend; open it in KeePassXC and export a CSV instead")
}

/// Refuses a database whose key-stretching is heavier than the caps, or whose
/// header doesn't parse. Reads nothing secret.
pub fn check_header(bytes: &[u8]) -> Result<(), String> {
    let mut b = Bytes(bytes);
    if b.take(4)? != MAGIC {
        return Err(DAMAGED.to_string());
    }
    let second = b.take(4)?;
    if second == SIGNATURE_2_KDB {
        return Err("this is a KeePass 1.x (.kdb) database, which AgentMux can't open; export it from KeePass as a CSV".to_string());
    }
    if second != SIGNATURE_2 {
        return Err(DAMAGED.to_string());
    }
    let _minor = b.u16()?;
    let major = b.u16()?;
    match major {
        3 => {
            // Fields: id (1), size (2), data.
            loop {
                let id = b.u8()?;
                let size = b.u16()? as usize;
                let data = b.take(size)?;
                match id {
                    0 => return Ok(()),
                    // TransformRounds
                    6 if le_u64(data)? > MAX_AES_ROUNDS => return Err(too_heavy("key-stretching")),
                    _ => {}
                }
            }
        }
        4 => {
            // Fields: id (1), size (4), data.
            loop {
                let id = b.u8()?;
                let size = b.u32()? as usize;
                let data = b.take(size)?;
                match id {
                    0 => return Ok(()),
                    // KdfParameters, a variant dictionary.
                    11 => return check_kdf(data),
                    _ => {}
                }
            }
        }
        _ => Err("this KeePass database is a version AgentMux doesn't know".to_string()),
    }
}

/// The KDF variant dictionary of a KDBX 4 header.
fn check_kdf(data: &[u8]) -> Result<(), String> {
    let mut b = Bytes(data);
    let _version = b.u16()?;
    let mut uuid: Option<Vec<u8>> = None;
    let mut numbers: BTreeMap<String, u64> = BTreeMap::new();
    loop {
        let kind = b.u8()?;
        if kind == 0 {
            break;
        }
        let key_len = b.u32()? as usize;
        let key = String::from_utf8_lossy(b.take(key_len)?).into_owned();
        let value_len = b.u32()? as usize;
        let value = b.take(value_len)?;
        match (kind, key.as_str()) {
            (0x42, "$UUID") => uuid = Some(value.to_vec()),
            // UInt32, UInt64, Int32, Int64
            (0x04 | 0x05 | 0x0C | 0x0D, _) => {
                numbers.insert(key, le_u64(value)?);
            }
            _ => {}
        }
    }
    let uuid = uuid.ok_or_else(|| DAMAGED.to_string())?;
    if uuid == KDF_ARGON2D || uuid == KDF_ARGON2ID {
        let get = |k: &str| numbers.get(k).copied().ok_or_else(|| DAMAGED.to_string());
        if get("M")? > MAX_ARGON_MEMORY {
            return Err(too_heavy("memory"));
        }
        if get("I")? > MAX_ARGON_ITERATIONS || get("P")? > MAX_ARGON_PARALLELISM {
            return Err(too_heavy("key-stretching"));
        }
    } else if numbers.get("R").copied().unwrap_or(0) > MAX_AES_ROUNDS {
        return Err(too_heavy("key-stretching"));
    }
    Ok(())
}

/// The field names KeePass itself uses; any other field is the person's own.
const STANDARD: &[&str] = &["Title", "UserName", "Password", "URL", "Notes", "otp"];

/// The most a key file may be: KeePass's own are a few hundred bytes (an XML file, or 32 random ones).
pub const MAX_KEY_FILE: usize = 1024 * 1024;

pub fn read(bytes: &[u8], passphrase: &str, keyfile: Option<&[u8]>) -> Result<Imported, ReadError> {
    check_header(bytes)?;
    if passphrase.is_empty() && keyfile.is_none() {
        return Err(ReadError::NeedsPassphrase);
    }
    // A database may be opened by its password, its key file, or both.
    let mut key = DatabaseKey::new();
    if !passphrase.is_empty() {
        key = key.with_password(passphrase);
    }
    if let Some(file) = keyfile {
        if file.len() > MAX_KEY_FILE {
            return Err("that key file is too large to be a KeePass key file".into());
        }
        key = key.with_keyfile(&mut std::io::Cursor::new(file)).map_err(|_| ReadError::from("that isn't a KeePass key file"))?;
    }
    let (what, wrong) = match keyfile {
        Some(_) => ("that password and key file", "the password or the key file is wrong"),
        None => ("that password", "the password is wrong, or the database also needs a key file: choose it too"),
    };
    let db = Database::parse(bytes, key).map_err(|e| {
        use keepass::db::DatabaseOpenError as E;
        match e {
            E::Key(keepass::error::DatabaseKeyError::IncorrectKey) => ReadError::from(format!("{what} didn't open the database ({wrong})")),
            E::Key(keepass::error::DatabaseKeyError::InvalidKeyFile | keepass::error::DatabaseKeyError::Xml(_)) => ReadError::from("that isn't a KeePass key file"),
            E::Key(_) => ReadError::from(format!("{what} didn't open the database")),
            // A KDBX 3 file has no check of the key before it decrypts: a wrong password comes out as
            // garbage that fails to unpad, the same as a damaged file does.
            E::Cryptography(_) => ReadError::from(format!("{what} didn't open the database, or the file is damaged")),
            // The XML inside didn't parse. The crate's detail can quote the file, so it is not passed on.
            E::Format(_) => ReadError::from(
                "this KeePass database couldn't be read: it is damaged, or was written by a tool that lays its entries out differently from KeePass (files from KeePass and KeePassXC read fine)",
            ),
            _ => ReadError::from(DAMAGED),
        }
    })?;
    let recycle = db.recycle_bin().map(|g| g.id());
    let mut entries = Vec::new();
    let mut skipped = Vec::new();
    walk(db.root(), &[], recycle, &mut entries, &mut skipped)?;
    Ok(Imported { source: Source::KeePass, entries, skipped, plaintext: false })
}

fn walk(group: GroupRef<'_>, path: &[String], recycle: Option<keepass::db::GroupId>, entries: &mut Vec<Incoming>, skipped: &mut Vec<(String, String)>) -> Result<(), ReadError> {
    if recycle == Some(group.id()) {
        return Ok(());
    }
    // The root group's own name ("Root", "Database") says nothing; below it, the path does.
    let mut here = path.to_vec();
    if !path.is_empty() || group.parent().is_some() {
        here.push(group.name.clone());
    }
    let tag = here.join("/");
    for entry in group.entries() {
        if entries.len() + skipped.len() >= MAX_ITEMS {
            return Err(format!("this database has more than {MAX_ITEMS} entries, more than the Vault imports").into());
        }
        entry_into(&entry, &tag, entries, skipped);
    }
    for child in group.groups() {
        walk(child, &here, recycle, entries, skipped)?;
    }
    Ok(())
}

fn entry_into(e: &keepass::db::Entry, tag: &str, entries: &mut Vec<Incoming>, skipped: &mut Vec<(String, String)>) {
    let get = |k: &str| e.get(k).map(str::trim).unwrap_or("");
    let site = get("URL");
    let label = match get("Title") {
        "" if !site.is_empty() => site.to_string(),
        "" => get("UserName").to_string(),
        t => t.to_string(),
    };
    let label = if label.is_empty() { "(unnamed)".to_string() } else { label };
    let mut made = Vec::new(); take_passkey(e, &label, site, &mut made, skipped);
    let (code, code_lines) = code_key(e, &label, skipped);
    // A password is kept exactly as saved, spaces and all.
    let password = e.get("Password").unwrap_or("");
    let mut unridden = None;
    if !password.is_empty() {
        let mut login = Incoming::new("login", &label).part("password", password).field("site", site).field("username", get("UserName"));
        if let Some(t) = &code {
            login = login.part("totp", t);
        }
        made.push(login);
    } else if let Some(t) = &code {
        unridden = code_alone(&label, get("UserName"), site, t, &mut made, skipped);
    }
    // Custom fields: one named like a kind's secret (SSN, Card number, API key, …) makes an entry of
    // that kind, with the fields that belong to it (a card's expiry, an owner); the rest are kept
    // sealed in a note, since a custom field is often a recovery code or a PIN.
    let custom = custom_fields(e);
    let (mut used, mut link, marked) = link_fields(&custom);
    let mut typed: Vec<Incoming> = Vec::new();
    for primary in kdbx_names::PRIMARY {
        let Some(i) = custom.iter().position(|(n, _)| kdbx_names::matches(primary.aliases, n)) else { continue };
        if used[i] {
            continue;
        }
        used[i] = true;
        let mut entry = Incoming::new(primary.kind, &label).part(primary.part, &custom[i].1);
        for c in kdbx_names::COMPANIONS.iter().filter(|c| c.kind == primary.kind) {
            if let Some(j) = custom.iter().position(|(n, _)| kdbx_names::matches(c.aliases, n)).filter(|j| !used[*j]) {
                used[j] = true;
                entry = entry.part(c.part, &custom[j].1);
            }
        }
        typed.push(entry);
    }
    match marked.filter(|_| typed.is_empty() && password.is_empty()) {
        Some(i) => typed.push(linked_entry(&custom[i].1, &label, site, get("UserName"))),
        None => date_stays_text(&custom, &mut used, &mut link),
    }
    // The details (an owner, a bank, an expiry) go to the entries that take them.
    for detail in kdbx_names::DETAILS {
        let Some(j) = custom.iter().position(|(n, _)| kdbx_names::matches(detail.aliases, n) || n.trim().eq_ignore_ascii_case(detail.title)).filter(|j| !used[*j]) else { continue };
        let mut taken = false;
        for t in typed.iter_mut() {
            if kinds::kind(&t.kind).is_some_and(|k| k.fields.contains(&detail.name)) {
                *t = std::mem::take(t).field(detail.name, &custom[j].1);
                taken = true;
            }
        }
        if taken {
            used[j] = true;
        }
    }
    // An entry that is nothing but one typed secret keeps its own title; one with a password too (or
    // several secrets) names each by what it holds.
    if typed.len() == 1 && password.is_empty() && made.iter().all(|m| m.kind != "login") {
        typed[0].label = label.clone();
    } else {
        for t in typed.iter_mut() {
            let what = kdbx_names::primary_for(&t.kind).map(|p| p.title).unwrap_or("secret");
            t.label = format!("{label} ({what})");
        }
    }
    made.extend(typed);
    let mut extra = String::new();
    for (i, (name, value)) in custom.iter().enumerate() {
        if used[i] {
            continue;
        }
        if !extra.is_empty() {
            extra.push('\n');
        }
        extra.push_str(&format!("{name}: {value}"));
    }
    for line in unridden.into_iter().chain(code_lines) {
        if !extra.is_empty() {
            extra.push('\n');
        }
        extra.push_str(&line);
    }
    // Notes and the remaining custom fields, kept together and sealed.
    let notes = get("Notes");
    let text = match (notes.is_empty(), extra.is_empty()) {
        (true, _) => extra,
        (false, true) => notes.to_string(),
        (false, false) => format!("{notes}
{extra}"),
    };
    if !text.is_empty() {
        // An entry with no password of its own is just a note.
        let name = if made.is_empty() { label.clone() } else { format!("{label} (notes)") };
        made.push(Incoming::new("note", &name).part("text", &text));
    }
    if made.is_empty() {
        skipped.push((label, "it has no password, note or secret field".to_string()));
        return;
    }
    entries.extend(with_link(made, link).into_iter().map(|m| m.tag(tag)));
}

/// A code key with no password to go with it: the login it makes. One that can't make codes is listed, and the line
/// returned keeps it in the entry's sealed note.
fn code_alone(label: &str, username: &str, site: &str, code: &str, made: &mut Vec<Incoming>, skipped: &mut Vec<(String, String)>) -> Option<String> {
    match super::shared::code_only_login(label, username, site, code) {
        Ok(login) => {
            made.push(login);
            None
        }
        Err(why) => {
            skipped.push((super::shared::code_label(label), why));
            Some(format!("otp: {code}"))
        }
    }
}

/// The entry's one-time code key (KeePassXC's `otp` field, else KeePass 2's own `TimeOtp-*` fields), and the lines its
/// note must keep so that nothing is lost: the `TimeOtp-*` fields when they did not become the key.
fn code_key(e: &keepass::db::Entry, label: &str, skipped: &mut Vec<(String, String)>) -> (Option<String>, Vec<String>) {
    let otp = e.get_raw_otp_value().map(str::trim).filter(|v| !v.is_empty()).map(str::to_string);
    let timed = time_otp(e);
    let kept = || {
        let mut lines: Vec<String> = e.fields.keys().filter(|k| k.starts_with("TimeOtp-")).filter_map(|k| e.get(k).filter(|v| !v.is_empty()).map(|v| format!("{k}: {v}"))).collect();
        lines.sort();
        lines
    };
    match (otp, timed) {
        (Some(otp), None) => (Some(otp), Vec::new()),
        // Both: the two may hold different keys, so the one not taken stays in the note.
        (Some(otp), Some(_)) => (Some(otp), kept()),
        (None, Some(Ok(link))) => (Some(link), Vec::new()),
        (None, Some(Err(why))) => {
            skipped.push((super::shared::code_label(label), why));
            (None, kept())
        }
        (None, None) => (None, Vec::new()),
    }
}

/// KeePass 2's one-time code fields as the link a code key is kept as. `None` when the entry has no secret among them,
/// an error when the secret can't be read or can't make codes.
fn time_otp(e: &keepass::db::Entry) -> Option<Result<String, String>> {
    let get = |k: &str| e.get(k).filter(|v| !v.trim().is_empty());
    let unreadable = || "its KeePass one-time code secret can't be read".to_string();
    // The secret is kept as text in one of four ways; a code key is base32.
    let secret = if let Some(v) = get("TimeOtp-Secret-Base32") {
        let text: String = v.chars().filter(|c| !c.is_whitespace() && *c != '=' && *c != '-').collect();
        if text.chars().all(|c| c.is_ascii_alphanumeric()) { Ok(text) } else { Err(unreadable()) }
    } else if let Some(v) = get("TimeOtp-Secret-Hex") {
        let text: String = v.chars().filter(|c| !c.is_whitespace()).collect();
        hex::decode(text).map(|bytes| super::super::totp::base32_of(&bytes)).map_err(|_| unreadable())
    } else if let Some(v) = get("TimeOtp-Secret-Base64") {
        base64::engine::general_purpose::STANDARD.decode(v.trim()).map(|bytes| super::super::totp::base32_of(&bytes)).map_err(|_| unreadable())
    } else {
        // As it is typed: the text's own bytes are the secret.
        Ok(super::super::totp::base32_of(get("TimeOtp-Secret")?.as_bytes()))
    };
    let algorithm = match get("TimeOtp-Algorithm").map(str::trim) {
        None | Some("HMAC-SHA-1") => Ok("SHA1"),
        Some("HMAC-SHA-256") => Ok("SHA256"),
        Some("HMAC-SHA-512") => Ok("SHA512"),
        Some(_) => Err("its KeePass one-time code uses an algorithm that is not supported".to_string()),
    };
    let digits = get("TimeOtp-Length").map_or("6", str::trim);
    let period = get("TimeOtp-Period").map_or("30", str::trim);
    Some(secret.and_then(|secret| {
        let link = format!("otpauth://totp/?secret={secret}&algorithm={}&digits={digits}&period={period}", algorithm?);
        super::super::totp::Totp::parse(&link).map(|_| link)
    }))
}

/// A KeePassXC passkey on the entry (its `KPEX_PASSKEY_*` attributes), as an entry of its own or as skipped with the reason. The
/// attributes are the passkey's whatever became of it, and are kept out of the entry's note (`custom_fields`).
fn take_passkey(e: &keepass::db::Entry, label: &str, site: &str, made: &mut Vec<Incoming>, skipped: &mut Vec<(String, String)>) {
    let attribute = |k: &str| e.get(k).map(str::trim).unwrap_or("").to_string();
    match super::passkey::from_keepass(label, site, &attribute) {
        Some(Ok(passkey)) => made.push(passkey),
        Some(Err(why)) => skipped.push((format!("{label} (passkey)"), why)),
        None => {}
    }
}

/// The entry's custom fields that hold something, by name: not the standard ones, nor another app's own.
fn custom_fields(e: &keepass::db::Entry) -> Vec<(String, String)> {
    let mut custom: Vec<(String, String)> = e
        .fields
        .keys()
        .filter(|k| !STANDARD.contains(&k.as_str()) && !super::passkey::is_keepass_attribute(k) && !k.starts_with("TimeOtp-") && !k.starts_with("KPH: ") && !k.starts_with("_etm_"))
        .filter_map(|k| {
            let v = e.get(k).map(str::trim).unwrap_or("");
            (!v.is_empty()).then(|| (k.clone(), v.to_string()))
        })
        .collect();
    custom.sort();
    custom
}

/// A linked entry, as an export from the Vault writes one: no secret, and a field that says its kind (`said`). It
/// comes back as a link of that kind, an API key when the kind isn't one the Vault has.
fn linked_entry(said: &str, label: &str, site: &str, username: &str) -> Incoming {
    let kind = kinds::kind(said.trim()).map(|k| k.name).unwrap_or("api-key");
    let entry = Incoming::new(kind, label).field(linked::LINK, linked::ONLY);
    if kind == "login" {
        return entry.field("site", site).field("username", username);
    }
    entry
}

/// An entry that is not a linked one (it never was, or it has since been given a password or a secret field) holds
/// a value, and the date a key last changed is a linked entry's own: the Vault's history dates a value it holds. The
/// date goes back among the custom fields kept as text in the entry's note.
fn date_stays_text(custom: &[(String, String)], used: &mut [bool], link: &mut Vec<(&'static str, String)>) {
    link.retain(|(name, _)| *name != linked::ROTATED);
    let titled = linked::TITLES.iter().find(|(name, _)| *name == linked::ROTATED).map_or("", |(_, title)| *title);
    if let Some(i) = custom.iter().position(|(n, _)| n.trim().eq_ignore_ascii_case(titled)) {
        used[i] = false;
    }
}

/// Which custom fields say where the entry's machine copy is and what is said of the key there (who reads it, when
/// it last changed, where else it is kept), as an export from the Vault writes them: they come back as plain fields,
/// not note text. What is said of the key is read only from an entry the Vault wrote (one that marks a link or
/// names a place): another app's field called "Read by" stays text in the note. Returns which of `custom` are used
/// up, the fields, and which field marks a linked entry.
fn link_fields(custom: &[(String, String)]) -> (Vec<bool>, Vec<(&'static str, String)>, Option<usize>) {
    let mut used = vec![false; custom.len()];
    let mut link = Vec::new();
    let marked = custom.iter().position(|(n, _)| n.trim().eq_ignore_ascii_case(linked::KIND_TITLE));
    if let Some(i) = marked {
        used[i] = true;
    }
    let mut take = |titles: &[(&'static str, &'static str)], link: &mut Vec<(&'static str, String)>| {
        for (name, title) in titles {
            if let Some(i) = custom.iter().position(|(n, _)| n.trim().eq_ignore_ascii_case(title)) {
                used[i] = true;
                link.push((*name, custom[i].1.clone()));
            }
        }
    };
    take(&source_link::TITLES, &mut link);
    if marked.is_some() || !link.is_empty() {
        take(&linked::TITLES, &mut link);
    }
    (used, link, marked)
}

/// `made` with the link on its first entry: the one the KeePass entry is about.
fn with_link(mut made: Vec<Incoming>, link: Vec<(&'static str, String)>) -> Vec<Incoming> {
    if let Some(first) = made.first_mut() {
        for (name, value) in &link {
            *first = std::mem::take(first).field(name, value);
        }
    }
    made
}

#[cfg(test)]
#[path = "kdbx_tests.rs"]
mod tests;
