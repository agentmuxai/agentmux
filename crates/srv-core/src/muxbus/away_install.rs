// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: this install's signature on the requests only this computer may make to AgentMux Cloud (making an offer, showing
//! its key).
//!
//! The account's sign-in says which account is calling, not which of its computers, so an offer or a reveal also carries a signature
//! by this install's own key (the instance key the GitHub broker's signature uses), under a domain of its own: one made for the
//! broker, or for any other route, is no use here, and the reverse.
//!
//! What is signed is the request's meaning, not its bytes: the domain, the HTTP method in upper case, the path, the time (epoch
//! milliseconds, as sent in `x-amx-ts`) and the request's fields in order, each after the U+0001 separator. The fields are values
//! that are base64url, hex or an instance id, so none can hold the separator. It travels as `x-amx-instance`, `x-amx-ts` and
//! `x-amx-sig` (standard base64). The golden vector in the tests is the cloud's own, so a drift on either side fails a test.

use super::github_broker::sign;

/// The signature's domain separator.
pub const DOMAIN: &str = "amx-away-install-v1";
pub const OFFER_PATH: &str = "/api/remote/pairings/offer";
pub const REVEAL_PATH: &str = "/api/remote/pairings/reveal";
pub const CONFIRM_PATH: &str = "/api/remote/pairings/confirm";
const SEP: char = '\u{1}';

/// What the install signs for one request; `None` when a field holds the separator (which a field of the right form never does).
pub fn material(method: &str, path: &str, ts_ms: &str, fields: &[&str]) -> Option<String> {
    if fields.iter().any(|f| f.contains(SEP)) {
        return None;
    }
    let method = method.to_ascii_uppercase();
    let mut parts: Vec<&str> = vec![DOMAIN, &method, path, ts_ms];
    parts.extend_from_slice(fields);
    Some(parts.join(&SEP.to_string()))
}

/// The three headers for one request: this install's id, the time and the signature.
pub fn headers(instance_id: &str, seed: &[u8; 32], method: &str, path: &str, ts_ms: &str, fields: &[&str]) -> Option<[(&'static str, String); 3]> {
    let material = material(method, path, ts_ms, fields)?;
    Some([("x-amx-instance", instance_id.to_string()), ("x-amx-ts", ts_ms.to_string()), ("x-amx-sig", sign(seed, &material))])
}

#[cfg(test)]
mod tests {
    use super::*;

    // The vector is the cloud's: made by `crypto.sign` (node) over the same material, with a test key (a seed of 32 bytes of 0x07)
    // that is used nowhere.
    const SEED: [u8; 32] = [7; 32];
    const TS: &str = "1800000000000";
    const COMPUTER: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaa";
    const COMMIT: &str = "BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc";

    #[test]
    fn the_signature_matches_the_clouds_golden_vector() {
        let material = material("post", OFFER_PATH, TS, &[COMPUTER, COMMIT]).unwrap();
        assert_eq!(
            material,
            "amx-away-install-v1\u{1}POST\u{1}/api/remote/pairings/offer\u{1}1800000000000\u{1}aaaaaaaaaaaaaaaaaaaaaaaaaa\u{1}BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc"
        );
        assert_eq!(
            sign(&SEED, &material),
            "aTtxTs0CL4gkxZoZ2p+sHte7n1tZhb5pMPnQXJdT3Qvw9wrqwgem+mI2BO+wVTKOfcqoWPWk7gkeLRxe1pbSCw=="
        );
    }

    #[test]
    fn the_headers_carry_the_id_the_time_and_that_signature() {
        let h = headers(COMPUTER, &SEED, "POST", OFFER_PATH, TS, &[COMPUTER, COMMIT]).unwrap();
        assert_eq!(h[0], ("x-amx-instance", COMPUTER.to_string()));
        assert_eq!(h[1], ("x-amx-ts", TS.to_string()));
        assert_eq!(h[2].0, "x-amx-sig");
        assert_eq!(h[2].1, "aTtxTs0CL4gkxZoZ2p+sHte7n1tZhb5pMPnQXJdT3Qvw9wrqwgem+mI2BO+wVTKOfcqoWPWk7gkeLRxe1pbSCw==");
    }

    #[test]
    fn each_part_of_the_request_changes_what_is_signed() {
        let base = material("POST", OFFER_PATH, TS, &[COMPUTER, COMMIT]).unwrap();
        assert_ne!(base, material("POST", REVEAL_PATH, TS, &[COMPUTER, COMMIT]).unwrap());
        assert_ne!(base, material("POST", OFFER_PATH, "1800000000001", &[COMPUTER, COMMIT]).unwrap());
        assert_ne!(base, material("POST", OFFER_PATH, TS, &[COMPUTER, "x"]).unwrap());
        assert_ne!(base, material("POST", OFFER_PATH, TS, &[COMMIT, COMPUTER]).unwrap());
        // It is not the broker's: that signature starts with its own domain.
        assert!(!base.starts_with("amx-github-broker-v1"));
    }

    #[test]
    fn a_field_with_the_separator_is_not_signed() {
        assert!(material("POST", OFFER_PATH, TS, &["a\u{1}b", "c"]).is_none());
        assert!(headers(COMPUTER, &SEED, "POST", OFFER_PATH, TS, &["a\u{1}b"]).is_none());
    }
}
