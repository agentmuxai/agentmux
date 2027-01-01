// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The accounts in a file that holds authenticator keys (docs/specs/SPEC_VAULT_AUTHENTICATOR_CODES_AND_PASSKEYS_2026_12_16.md
//! §3.1, §3.2): a picture with QR codes in it, a text file of `otpauth://` lines (also what Ente Auth exports, one per line or
//! comma separated), an Aegis backup and a 2FAS backup as plain JSON. A Google Authenticator export link is read wherever it
//! appears. A backup that is password protected is the person's to open in the Vault pane: the password is theirs to type.
//!
//! What comes back are accounts as [`code_import`] holds them (an issuer, an account name and a link kept in memory, or the
//! reason the account can't be added): the keys never go further than the caller, who answers with names only.

use serde_json::Value;
use zeroize::Zeroizing;

use super::code_import::{self, Parsed, MOST_ACCOUNTS, MOST_TEXT};
use super::{code_backup, qr_read, totp};

/// Why a password protected backup is not read here.
pub const PROTECTED: &str = "this backup is password protected: the person opens it in the Vault pane, where they type its password";

/// Listed for a code in a picture that could not be read.
const UNREAD_CODE: &str = "a QR code in the picture could not be read";
/// Listed for a text file that holds more than its links.
const OTHER_TEXT: &str = "the file has text besides its otpauth links, which was not read";
/// Why several bare keys are not read from one file: written together they would be taken for one.
const SEVERAL_LINES: &str = "that file has no otpauth link and more than one line or value: give one bare key in a file, or otpauth links";

/// The accounts in `bytes`, whichever of the formats above it is. A backup that is password protected is refused.
/// Whatever in the file is not read is listed as skipped, so a file that holds more than what was saved is not taken for spent.
pub fn read(bytes: &[u8]) -> Result<Vec<Parsed>, String> {
    if qr_read::looks_like_image(bytes) {
        let found = qr_read::read_all(bytes)?;
        let mut out = code_import::parse_texts(&found.texts)?;
        out.extend((0..found.unread).map(|_| Parsed::skipped("", "", UNREAD_CODE)));
        return Ok(out);
    }
    if bytes.len() > MOST_TEXT {
        return Err(format!("that file is over {} KB: add the keys in smaller files", MOST_TEXT / 1024));
    }
    let text = std::str::from_utf8(bytes).map_err(|_| "that file is neither a picture nor text AgentMux can read keys from".to_string())?;
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.starts_with('{') {
        return read_json(text, None);
    }
    let linked = text.to_ascii_lowercase().contains("otpauth");
    if !linked && (text.contains(',') || text.lines().filter(|l| !l.trim().is_empty()).count() > 1) {
        return Err(SEVERAL_LINES.to_string());
    }
    // Ente writes its links separated by commas as well as lines.
    let spaced = Zeroizing::new(text.replace(',', " "));
    let mut out = code_import::parse_texts(&[spaced.as_str()])?;
    if linked && spaced.split_whitespace().any(|w| !w.to_ascii_lowercase().starts_with("otpauth")) {
        out.push(Parsed::skipped("", "", OTHER_TEXT));
    }
    Ok(out)
}

/// The accounts in the texts the Vault pane read from what the person gave it: backups as JSON (opened with `password` when
/// they are protected), links, exports and pasted keys. A text with an `otpauth` link in it may separate them by commas.
pub fn read_texts(texts: &[String], password: Option<&str>) -> Result<Vec<Parsed>, String> {
    let (mut plain, mut backups) = (Vec::new(), Vec::new());
    for text in texts {
        let trimmed = text.trim_start_matches('\u{feff}').trim();
        if trimmed.len() > MOST_TEXT {
            return Err(format!("that is over {} KB: add the keys in smaller files", MOST_TEXT / 1024));
        }
        if trimmed.starts_with('{') {
            backups.push(trimmed);
        } else if trimmed.to_ascii_lowercase().contains("otpauth") {
            plain.push(trimmed.replace(',', " "));
        } else {
            plain.push(text.clone());
        }
    }
    let mut out = Vec::new();
    for backup in backups {
        out.extend(read_json(backup, password)?);
    }
    if !plain.is_empty() {
        out.extend(code_import::parse_texts(&plain)?);
    }
    if out.len() > MOST_ACCOUNTS {
        return Err(format!("at most {MOST_ACCOUNTS} accounts at once: add the rest in another batch"));
    }
    if out.is_empty() {
        return Err("no one-time code key was found in that".to_string());
    }
    Ok(out)
}

fn read_json(text: &str, password: Option<&str>) -> Result<Vec<Parsed>, String> {
    let json: Value = serde_json::from_str(text).map_err(|_| "that file looks like JSON but could not be read".to_string())?;
    if json.get("db").is_some() {
        return aegis(&json, password);
    }
    if json.get("services").is_some() || json.get("servicesEncrypted").is_some() {
        return twofas(&json, password);
    }
    Err("that is JSON, but not an Aegis or 2FAS backup".to_string())
}

fn text_of<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).map_or("", str::trim)
}

fn number(v: &Value, key: &str, default: u64) -> u64 {
    v.get(key).and_then(Value::as_u64).unwrap_or(default)
}

/// The link of one time-based account, with the key as the app wrote it (base32).
fn link(issuer: &str, account: &str, secret: &str, algo: &str, digits: u64, period: u64) -> Zeroizing<String> {
    let label = if issuer.is_empty() { account.to_string() } else { format!("{issuer}:{account}") };
    Zeroizing::new(format!(
        "otpauth://totp/{}?secret={}&issuer={}&algorithm={}&digits={digits}&period={period}",
        code_import::escape(&label),
        code_import::escape(&secret.split_whitespace().collect::<String>()),
        code_import::escape(issuer),
        code_import::escape(algo)
    ))
}

fn not_time_based(kind: &str) -> String {
    match kind.to_ascii_lowercase().as_str() {
        "hotp" => "counter-based codes (HOTP) are not supported".to_string(),
        "steam" => totp::STEAM.to_string(),
        other => format!("{other} codes are not supported"),
    }
}

/// An Aegis backup: `db.entries`, each with a type and `info` (secret, algo, digits, period). Encrypted, `db` is a string.
fn aegis(json: &Value, password: Option<&str>) -> Result<Vec<Parsed>, String> {
    let opened;
    let mut db = &json["db"];
    if db.is_string() {
        let password = password.ok_or_else(|| PROTECTED.to_string())?;
        opened = serde_json::from_str::<Value>(&code_backup::aegis(json, password)?).map_err(|_| code_backup::WRONG.to_string())?;
        db = &opened;
    }
    let entries = db.get("entries").and_then(Value::as_array).ok_or("that Aegis backup holds no entries")?;
    if entries.len() > MOST_ACCOUNTS {
        return Err(format!("at most {MOST_ACCOUNTS} accounts at once: add the rest in another file"));
    }
    let mut out = Vec::new();
    for e in entries {
        let (issuer, name) = (text_of(e, "issuer"), text_of(e, "name"));
        let kind = text_of(e, "type");
        if !kind.eq_ignore_ascii_case("totp") {
            out.push(Parsed::skipped(issuer, name, &not_time_based(kind)));
            continue;
        }
        let info = e.get("info").unwrap_or(&Value::Null);
        let algo = Some(text_of(info, "algo")).filter(|a| !a.is_empty()).unwrap_or("SHA1");
        out.push(Parsed::from_link(issuer, name, link(issuer, name, text_of(info, "secret"), algo, number(info, "digits", 6), number(info, "period", 30))));
    }
    finish(out)
}

/// A 2FAS backup: `services`, each with a `secret` and an `otp` object (account, issuer, digits, period, algorithm,
/// tokenType). Encrypted, the services are one string in `servicesEncrypted`.
fn twofas(json: &Value, password: Option<&str>) -> Result<Vec<Parsed>, String> {
    let opened;
    let mut found = json.get("services").and_then(Value::as_array).filter(|s| !s.is_empty());
    if found.is_none() && json.get("servicesEncrypted").is_some() {
        let password = password.ok_or_else(|| PROTECTED.to_string())?;
        opened = serde_json::from_str::<Value>(&code_backup::twofas(json, password)?).map_err(|_| code_backup::WRONG.to_string())?;
        found = opened.as_array().filter(|s| !s.is_empty());
    }
    let Some(services) = found else {
        return Err("that 2FAS backup holds no accounts".to_string());
    };
    if services.len() > MOST_ACCOUNTS {
        return Err(format!("at most {MOST_ACCOUNTS} accounts at once: add the rest in another file"));
    }
    let mut out = Vec::new();
    for s in services {
        let otp = s.get("otp").unwrap_or(&Value::Null);
        let issuer = Some(text_of(otp, "issuer")).filter(|i| !i.is_empty()).unwrap_or_else(|| text_of(s, "name"));
        let account = text_of(otp, "account");
        let kind = Some(text_of(otp, "tokenType")).filter(|k| !k.is_empty()).unwrap_or("TOTP");
        if !kind.eq_ignore_ascii_case("totp") {
            out.push(Parsed::skipped(issuer, account, &not_time_based(kind)));
            continue;
        }
        let algo = Some(text_of(otp, "algorithm")).filter(|a| !a.is_empty()).unwrap_or("SHA1");
        out.push(Parsed::from_link(issuer, account, link(issuer, account, text_of(s, "secret"), algo, number(otp, "digits", 6), number(otp, "period", 30))));
    }
    finish(out)
}

/// The same key twice in one file is one account.
fn finish(parsed: Vec<Parsed>) -> Result<Vec<Parsed>, String> {
    let mut out: Vec<Parsed> = Vec::new();
    for p in parsed {
        if p.skipped.is_empty() && out.iter().any(|o| o.skipped.is_empty() && *o.link == *p.link) {
            continue;
        }
        out.push(p);
    }
    if out.is_empty() {
        return Err("no one-time code key was found in that".to_string());
    }
    Ok(out)
}

#[cfg(test)]
#[path = "code_files_tests.rs"]
mod tests;
