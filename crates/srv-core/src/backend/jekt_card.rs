// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! This install's Jekt identity card (draft part 2, section 2): the three members a person pins it by in a standalone `jekt`
//! (`jekt peer add`), and the fingerprint the person confirms on the other side.

use jekt_core::{canonical::canonicalize, keys};
use sha2::{Digest, Sha256};

/// An install's card and fingerprint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallCard {
    pub name: String,
    /// The install id (26 characters).
    pub instance: String,
    /// The install public key, unpadded base64url.
    pub key: String,
    /// The card as the RFC 8785 canonical JSON text that `jekt peer add` reads.
    pub json: String,
    /// `xxxxx-xxxxx-xxxxx-xxxxx-xxxxx`: what both sides read out and compare.
    pub fingerprint: String,
}

/// A card name from the host's label: 1 to 64 characters of `A-Z a-z 0-9 . _ -`, not starting with a dot.
fn card_name(host: &str) -> String {
    let name: String = host.chars().map(|c| if c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-') { c } else { '-' }).take(64).collect();
    let name = name.trim_start_matches('.');
    if name.is_empty() { "agentmux".to_string() } else { name.to_string() }
}

/// The card of the install whose public key is `public`, on the host `host`.
pub fn card_of(host: &str, public: &[u8; 32]) -> InstallCard {
    let (name, instance, key) = (card_name(host), keys::instance_id(public), keys::b64url(public));
    let value = serde_json::json!({ "name": name, "instance": instance, "key": key });
    let json = String::from_utf8(canonicalize(&value).expect("a card is three short strings")).expect("canonical JSON is UTF-8");
    InstallCard { name, instance, key, fingerprint: fingerprint_of(&json), json }
}

/// The SHA-256 of the card's canonical text, in lower-case base32: its first 25 characters in five groups of five.
fn fingerprint_of(json: &str) -> String {
    const ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";
    let (mut chars, mut buffer, mut bits) = (String::new(), 0u32, 0u32);
    for &byte in Sha256::digest(json.as_bytes()).iter() {
        buffer = (buffer << 8) | u32::from(byte);
        bits += 8;
        while bits >= 5 && chars.len() < 25 {
            bits -= 5;
            chars.push(ALPHABET[((buffer >> bits) & 31) as usize] as char);
        }
    }
    chars.as_bytes().chunks(5).map(|c| std::str::from_utf8(c).expect("ascii")).collect::<Vec<_>>().join("-")
}

#[cfg(test)]
mod tests {
    use super::*;

    // The first case of jekt's `vectors/fingerprint.json`.
    const KEY: &str = "7UkoxijRwsbq6QM4kFmVYSlZJzpcY_k2NsFGFKyHN9E";

    #[test]
    fn a_card_matches_the_published_vector() {
        let public: [u8; 32] = keys::b64url_decode(KEY).unwrap().try_into().unwrap();
        let card = card_of("alice-laptop", &public);
        assert_eq!(card.instance, "wyxim75c6m5p4ywv22ywilqwee");
        assert_eq!(card.json, r#"{"instance":"wyxim75c6m5p4ywv22ywilqwee","key":"7UkoxijRwsbq6QM4kFmVYSlZJzpcY_k2NsFGFKyHN9E","name":"alice-laptop"}"#);
        assert_eq!(card.fingerprint, "b72mf-fkvxv-5c3kx-fykvb-lfivt");
    }

    #[test]
    fn a_host_label_becomes_a_name_the_standalone_command_reads() {
        assert_eq!(card_name("Asaf's PC"), "Asaf-s-PC");
        assert_eq!(card_name(".hidden"), "hidden");
        assert_eq!(card_name(""), "agentmux");
        assert_eq!(card_name(&"a".repeat(80)).len(), 64);
    }
}
