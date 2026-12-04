// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The balance of the DeepSeek account the DeepSeek Harness bills (`GET /user/balance`), and what it has gone down by
//! today.
//!
//! The balance is the whole account's: every agent and person on that key spends from it, so it is shown beside the
//! routes and next to each harness agent's own figure (`dsh_spend`), never in place of it. The key is read from the Vault
//! for each request and goes into one header; this module keeps the answer, which holds no key.
//!
//! "Spent today" is the sum of the falls between one reading and the next since the first reading of the UTC day. A rise
//! (a top-up or a grant) is not spend and adds nothing. A day that began while srv was stopped starts at srv's first
//! reading, which the figure says (`since`). A reading made with a different key is another account's: it starts the count
//! again, and the figure of a day that has ended is not shown as today's.

use std::sync::{Mutex, OnceLock};

use serde_json::{json, Value};

/// The start of the label of the Vault `api-key` entry that holds the account's key.
pub const KEY_LABEL: &str = "DeepSeek API key";
/// Where the balance is read.
pub const URL: &str = "https://api.deepseek.com/user/balance";

const DAY_MS: i64 = 86_400_000;

/// One currency's balance, in that currency's own units.
#[derive(Debug, Clone, PartialEq)]
pub struct Balance {
    pub currency: String,
    pub total: f64,
    pub granted: f64,
    pub topped_up: f64,
}

/// What one request answered.
#[derive(Debug, Clone, PartialEq)]
pub struct Reading {
    pub is_available: bool,
    pub balances: Vec<Balance>,
    pub at_ms: i64,
}

/// Reads the answer body. The amounts are strings in it.
pub fn parse(body: &str, at_ms: i64) -> Result<Reading, String> {
    let json: Value = serde_json::from_str(body).map_err(|_| "the balance answer was not JSON".to_string())?;
    let infos = json.get("balance_infos").and_then(Value::as_array).ok_or("the balance answer lists no balance_infos")?;
    let amount = |info: &Value, key: &str| info.get(key).and_then(|v| v.as_str().map(str::to_string).or_else(|| v.as_f64().map(|n| n.to_string()))).and_then(|s| s.trim().parse::<f64>().ok());
    let balances = infos
        .iter()
        .filter_map(|info| {
            Some(Balance {
                currency: info.get("currency")?.as_str()?.to_string(),
                total: amount(info, "total_balance")?,
                granted: amount(info, "granted_balance").unwrap_or(0.0),
                topped_up: amount(info, "topped_up_balance").unwrap_or(0.0),
            })
        })
        .collect::<Vec<_>>();
    if balances.is_empty() {
        return Err("the balance answer has no readable balance".to_string());
    }
    Ok(Reading { is_available: json.get("is_available").and_then(Value::as_bool).unwrap_or(true), balances, at_ms })
}

/// The latest reading, and the falls since the first of the UTC day.
#[derive(Debug, Default)]
struct Account {
    /// A digest of the key the readings were made with: it tells a replaced key from the same one, and is never shown.
    identity: String,
    last: Option<Reading>,
    day: i64,
    since_ms: i64,
    /// Currency → what the balance has fallen by since `since_ms`.
    spent: Vec<(String, f64)>,
}

fn account() -> &'static Mutex<Account> {
    static ACCOUNT: OnceLock<Mutex<Account>> = OnceLock::new();
    ACCOUNT.get_or_init(Default::default)
}

/// What tells one key from another without being the key: the first bytes of its SHA-256, in hex.
pub fn identity_of(key: &str) -> String {
    use sha2::{Digest, Sha256};
    hex::encode(&Sha256::digest(key.as_bytes())[..8])
}

/// Takes in a new reading made with the key whose [`identity_of`] is `identity`: the fall since the last one counts as
/// spend, a rise does not, and a new UTC day, or a different key, starts the count again.
pub fn observe(reading: Reading, identity: &str) {
    let mut acct = account().lock().unwrap();
    let day = reading.at_ms.div_euclid(DAY_MS);
    if acct.day != day || acct.last.is_none() || acct.identity != identity {
        acct.identity = identity.to_string();
        // The first reading of a day is its baseline: a fall since the one before it belongs to a day that was not watched.
        acct.day = day;
        acct.since_ms = reading.at_ms;
        acct.spent.clear();
        acct.last = None;
    }
    let falls: Vec<(String, f64)> = acct
        .last
        .iter()
        .flat_map(|prev| prev.balances.iter())
        .filter_map(|before| {
            let now = reading.balances.iter().find(|b| b.currency == before.currency)?;
            (before.total > now.total).then(|| (before.currency.clone(), before.total - now.total))
        })
        .collect();
    for (currency, fall) in falls {
        match acct.spent.iter_mut().find(|(c, _)| *c == currency) {
            Some((_, sum)) => *sum += fall,
            None => acct.spent.push((currency, fall)),
        }
    }
    acct.last = Some(reading);
}

/// The account as the listings show it: each currency's balance and what it has fallen by since `since`. `None` until a
/// reading has been made. What was counted on an earlier UTC day is not today's: until a reading of today, the spend is
/// shown as zero from now.
pub fn view() -> Option<Value> {
    view_at(agentmux_common::time::now_ms())
}

fn view_at(now_ms: i64) -> Option<Value> {
    let acct = account().lock().unwrap();
    let last = acct.last.as_ref()?;
    let counted_today = acct.day == now_ms.div_euclid(DAY_MS);
    let balances: Vec<Value> = last
        .balances
        .iter()
        .map(|b| {
            let spent = acct.spent.iter().find(|(c, _)| *c == b.currency && counted_today).map_or(0.0, |(_, s)| *s);
            json!({ "currency": b.currency, "balance": b.total, "granted": b.granted, "topped_up": b.topped_up, "spent_today": spent })
        })
        .collect();
    Some(json!({
        "is_available": last.is_available,
        "balances": balances,
        "read_at": last.at_ms,
        "since": if counted_today { acct.since_ms } else { now_ms },
        "note": "the whole account's balance, which every use of the key draws on; spent_today is how far it has fallen since `since`",
    }))
}

/// Forgets what was read (the key was removed, or a test starts clean).
pub fn forget() {
    *account().lock().unwrap() = Account::default();
}

/// Asks DeepSeek for the balance with `key`. The key is sent in one header and is in no error text.
pub async fn fetch(key: &str, now_ms: i64) -> Result<Reading, String> {
    let client = crate::http_client::client_with(|b| b.timeout(std::time::Duration::from_secs(10)));
    let response = client.get(URL).bearer_auth(key).send().await.map_err(|e| format!("the balance request failed: {}", crate::http_client::explain(&e)))?;
    let status = response.status();
    if !status.is_success() {
        return Err(match status.as_u16() {
            401 | 403 => "DeepSeek refused the key (the account's balance cannot be read)".to_string(),
            code => format!("DeepSeek answered {code} to the balance request"),
        });
    }
    let body = response.text().await.map_err(|_| "the balance answer could not be read".to_string())?;
    parse(&body, now_ms)
}

#[cfg(test)]
#[path = "dsh_balance_tests.rs"]
mod tests;
