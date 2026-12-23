// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! One-time codes from a login's `totp` part (RFC 6238), for the browser to type into a code field on the login's own site.
//!
//! The part holds either the bare base32 seed or an `otpauth://totp/...` link, whose `algorithm` (SHA1, SHA256, SHA512),
//! `digits` (6 to 8) and `period` (seconds) are kept; a bare seed is SHA1, 6 digits, 30 seconds, as authenticator apps read
//! it. The seed never leaves srv: [`code`] gives one code for one moment, made when it is asked for and never kept, and
//! the caller hands it to the browser, never to an agent.

use hmac::{Hmac, Mac};
use zeroize::Zeroizing;

/// The history action of a code typed into a page.
pub const TYPED: &str = "typed a one-time code";

/// The hash a code is made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algo {
    Sha1,
    Sha256,
    Sha512,
}

/// A seed and how its codes are made.
pub struct Totp {
    secret: Zeroizing<Vec<u8>>,
    algo: Algo,
    digits: u32,
    period: u64,
}

/// Why a Steam-style key is not taken: its codes are five letters from a different alphabet, which this does not make.
pub const STEAM: &str = "Steam-style codes are not supported";

const DEFAULT_DIGITS: u32 = 6;
const DEFAULT_PERIOD: u64 = 30;
const MAX_PERIOD: u64 = 300;

/// `bytes` in base32 (RFC 4648, no padding), the form a code key is kept in.
pub(super) fn base32_of(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::with_capacity(bytes.len().div_ceil(5) * 8);
    let (mut bits, mut have) = (0u32, 0u32);
    for byte in bytes {
        bits = ((bits << 8) | u32::from(*byte)) & 0xfff;
        have += 8;
        while have >= 5 {
            have -= 5;
            out.push(char::from(ALPHABET[((bits >> have) & 0x1f) as usize]));
        }
    }
    if have > 0 {
        out.push(char::from(ALPHABET[((bits << (5 - have)) & 0x1f) as usize]));
    }
    out
}

/// The seed's bytes from base32 (RFC 4648): upper or lower case, with spaces, dashes and padding ignored.
fn base32(text: &str) -> Result<Zeroizing<Vec<u8>>, String> {
    let mut out = Zeroizing::new(Vec::new());
    let (mut bits, mut have) = (0u32, 0u32);
    for c in text.chars().filter(|c| !c.is_whitespace() && *c != '-' && *c != '=') {
        let v = match c.to_ascii_uppercase() {
            c @ 'A'..='Z' => c as u32 - 'A' as u32,
            c @ '2'..='7' => c as u32 - '2' as u32 + 26,
            _ => return Err("the totp seed is not base32 (letters A to Z and digits 2 to 7)".to_string()),
        };
        bits = (bits << 5) | v;
        have += 5;
        if have >= 8 {
            have -= 8;
            out.push(((bits >> have) & 0xff) as u8);
        }
    }
    if out.is_empty() {
        return Err("the totp seed is empty".to_string());
    }
    Ok(out)
}

/// A link's query value with its `%XX` escapes decoded (an escape that is not two hex digits stays as written).
pub(super) fn unescaped(value: &str) -> Zeroizing<String> {
    let bytes = value.as_bytes();
    let mut out = Zeroizing::new(Vec::with_capacity(bytes.len()));
    let mut i = 0;
    while i < bytes.len() {
        let hex = bytes.get(i + 1..i + 3).and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match (bytes[i], hex) {
            (b'%', Some(b)) => {
                out.push(b);
                i += 3;
            }
            (b, _) => {
                out.push(b);
                i += 1;
            }
        }
    }
    Zeroizing::new(String::from_utf8_lossy(&out).into_owned())
}

impl Totp {
    /// The seed and settings in `part`: a bare base32 seed, or an `otpauth://totp/` link.
    pub fn parse(part: &str) -> Result<Totp, String> {
        let part = part.trim();
        let Some(rest) = part.strip_prefix("otpauth://") else {
            if part.to_ascii_lowercase().starts_with("steam://") {
                return Err(STEAM.to_string());
            }
            return Ok(Totp { secret: base32(part)?, algo: Algo::Sha1, digits: DEFAULT_DIGITS, period: DEFAULT_PERIOD });
        };
        // The kind ends at the first `/` or `?` (some exports write `otpauth://totp?secret=...` with no label).
        let (kind, after) = rest.split_at(rest.find(['/', '?']).unwrap_or(rest.len()));
        if !kind.eq_ignore_ascii_case("totp") {
            return Err("the totp part is an otpauth link that is not for time-based codes".to_string());
        }
        let query = after.split_once('?').map_or("", |(_, q)| q);
        let (mut secret, mut algo, mut digits, mut period) = (None, Algo::Sha1, DEFAULT_DIGITS, DEFAULT_PERIOD);
        for pair in query.split('&') {
            let Some((key, value)) = pair.split_once('=') else { continue };
            let value = unescaped(value);
            match key.to_ascii_lowercase().as_str() {
                "secret" => secret = Some(value),
                "encoder" if !value.is_empty() => return Err(STEAM.to_string()),
                "algorithm" => {
                    algo = match value.to_ascii_uppercase().as_str() {
                        "SHA1" => Algo::Sha1,
                        "SHA256" => Algo::Sha256,
                        "SHA512" => Algo::Sha512,
                        other => return Err(format!("the totp link names an algorithm that is not supported: {other}")),
                    }
                }
                "digits" => digits = value.parse().ok().filter(|d| (6..=8).contains(d)).ok_or("the totp link's digits are not 6, 7 or 8")?,
                "period" => period = value.parse().ok().filter(|p| (1..=MAX_PERIOD).contains(p)).ok_or("the totp link's period is not 1 to 300 seconds")?,
                _ => {}
            }
        }
        let secret = secret.ok_or("the totp link has no secret")?;
        Ok(Totp { secret: base32(&secret)?, algo, digits, period })
    }

    /// Seed bytes and settings given directly (the RFC's test vectors).
    #[cfg(test)]
    fn raw(secret: &[u8], algo: Algo, digits: u32, period: u64) -> Totp {
        Totp { secret: Zeroizing::new(secret.to_vec()), algo, digits, period }
    }

    /// HMAC of `message` under the seed.
    fn mac(&self, message: &[u8]) -> Result<Zeroizing<Vec<u8>>, String> {
        macro_rules! hmac_of {
            ($hash:ty) => {{
                let mut m = <Hmac<$hash> as Mac>::new_from_slice(self.secret.as_slice()).map_err(|_| "the totp seed can't be used as a key".to_string())?;
                m.update(message);
                m.finalize().into_bytes().to_vec()
            }};
        }
        let out = match self.algo {
            Algo::Sha1 => hmac_of!(sha1::Sha1),
            Algo::Sha256 => hmac_of!(sha2::Sha256),
            Algo::Sha512 => hmac_of!(sha2::Sha512),
        };
        Ok(Zeroizing::new(out))
    }

    /// The code for the time step that holds `unix_secs`.
    pub fn code_at(&self, unix_secs: u64) -> Result<Zeroizing<String>, String> {
        let counter = unix_secs / self.period;
        let hash = self.mac(&counter.to_be_bytes())?;
        let offset = (*hash.last().ok_or("the totp hash was empty")? & 0x0f) as usize;
        let chunk = hash.get(offset..offset + 4).ok_or("the totp hash was too short")?;
        let bin = (u32::from(chunk[0] & 0x7f) << 24) | (u32::from(chunk[1]) << 16) | (u32::from(chunk[2]) << 8) | u32::from(chunk[3]);
        let code = bin % 10u32.pow(self.digits);
        Ok(Zeroizing::new(format!("{code:0width$}", width = self.digits as usize)))
    }

    /// Whether `other` makes the same codes: the same seed, hash, digits and period.
    pub fn same_key(&self, other: &Totp) -> bool {
        self.secret.as_slice() == other.secret.as_slice() && self.algo == other.algo && self.digits == other.digits && self.period == other.period
    }

    /// The length of a time step, in seconds.
    pub fn period(&self) -> u64 {
        self.period
    }

    /// Seconds left in the time step that holds `unix_secs`.
    pub fn seconds_left(&self, unix_secs: u64) -> u64 {
        self.period - unix_secs % self.period
    }
}

/// The code `part` gives at `unix_secs`.
pub fn code(part: &str, unix_secs: u64) -> Result<Zeroizing<String>, String> {
    Totp::parse(part)?.code_at(unix_secs)
}

/// A code with fewer seconds than this left in its step is not given to a command: it would be refused by the time the
/// command has sent it.
pub const MIN_SECONDS_LEFT: u64 = 3;

/// How long to wait for the next step, in ms, when a code made at `unix_ms` would have under [`MIN_SECONDS_LEFT`] seconds
/// left; `None` when it has enough. A step shorter than the minimum is used as it is: waiting would never help.
pub fn wait_for_next_step(period: u64, unix_ms: u64) -> Option<u64> {
    if period <= MIN_SECONDS_LEFT {
        return None;
    }
    let left_ms = period * 1000 - unix_ms % (period * 1000);
    (left_ms < MIN_SECONDS_LEFT * 1000).then_some(left_ms + 200)
}

/// The code `part` gives now, for a command: made when the command starts, after waiting for the next step when this one is
/// nearly over. Blocks for at most [`MIN_SECONDS_LEFT`] seconds, so call it from a blocking task.
pub fn code_for_command(part: &str) -> Result<Zeroizing<String>, String> {
    let seed = Totp::parse(part)?;
    let now_ms = agentmux_common::time::now_ms() as u64;
    if let Some(wait) = wait_for_next_step(seed.period(), now_ms) {
        std::thread::sleep(std::time::Duration::from_millis(wait));
    }
    seed.code_at(agentmux_common::time::now_ms() as u64 / 1000)
}

#[cfg(test)]
#[path = "totp_tests.rs"]
mod tests;
