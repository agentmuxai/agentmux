// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: the check code a person compares at pairing.
//!
//! The browser learns this computer's key, and this computer learns the browser's key, through AgentMux Cloud. To not have to trust
//! the cloud for which keys belong to whom, both ends work out the same code from the pairing's id, this computer's key and the
//! browser's key thumbprint, and show it; the person looks at the two screens and says whether they match. If the cloud gave either
//! end a different key, the codes differ.
//!
//! The code is 24 digits (about 80 bits), shown in six groups of four. It has to be that long: a party that can change both keys can
//! look for a pair of keys of its own that make the two codes agree, and that search costs about the square root of the number of
//! codes, so a code of ten digits is found in seconds and one of 24 digits is not found in the time a pairing code lives.

use super::away_proof::push_part;
use sha2::{Digest, Sha256};

const LABEL: &[u8] = b"agentmux-away-v1 check";
/// The number of digits.
pub const CODE_DIGITS: usize = 24;

/// The check code for a pairing: SHA-256 over the label, the pairing's id, this computer's key (the 65-byte point) and the
/// browser's key thumbprint (the 43 characters of RFC 7638), each after its length (four bytes, big-endian; `away_proof::push_part`);
/// the first 16 bytes as a number, its last 24 digits, in six groups of four.
pub fn check_code(pairing_id: &str, computer_key: &[u8], browser_jkt: &str) -> String {
    let mut message = Vec::with_capacity(LABEL.len() + pairing_id.len() + computer_key.len() + browser_jkt.len() + 16);
    for part in [LABEL, pairing_id.as_bytes(), computer_key, browser_jkt.as_bytes()] {
        push_part(&mut message, part);
    }
    let digest = Sha256::digest(&message);
    let mut first = [0u8; 16];
    first.copy_from_slice(&digest[..16]);
    let digits = format!("{:024}", u128::from_be_bytes(first) % 10u128.pow(CODE_DIGITS as u32));
    digits.as_bytes().chunks(4).map(|g| std::str::from_utf8(g).unwrap_or("")).collect::<Vec<_>>().join(" ")
}

/// Whether what a person or a panel gives back is this code, spaces and dashes aside.
pub fn same_code(given: &str, code: &str) -> bool {
    let digits = |s: &str| s.chars().filter(|c| c.is_ascii_digit()).collect::<String>();
    let (a, b) = (digits(given), digits(code));
    a.len() == CODE_DIGITS && ring::constant_time::verify_slices_are_equal(a.as_bytes(), b.as_bytes()).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    const KEY: [u8; 65] = [4u8; 65];

    #[test]
    fn the_code_is_24_digits_in_six_groups_and_is_the_same_for_the_same_inputs() {
        let code = check_code("pairing-1", &KEY, "jkt-1");
        assert_eq!(code.len(), 24 + 5);
        assert!(code.split(' ').all(|g| g.len() == 4 && g.bytes().all(|b| b.is_ascii_digit())), "{code}");
        assert_eq!(code, check_code("pairing-1", &KEY, "jkt-1"));
    }

    #[test]
    fn a_different_pairing_computer_key_or_browser_key_gives_a_different_code() {
        let code = check_code("pairing-1", &KEY, "jkt-1");
        assert_ne!(code, check_code("pairing-2", &KEY, "jkt-1"));
        assert_ne!(code, check_code("pairing-1", &[5u8; 65], "jkt-1"));
        assert_ne!(code, check_code("pairing-1", &KEY, "jkt-2"));
    }

    #[test]
    fn moving_bytes_between_the_inputs_changes_the_code() {
        // With a zero byte between the inputs these two would be the same code.
        assert_ne!(check_code("a", &KEY, "b\u{0}c"), check_code("a\u{0}b", &KEY, "c"));
    }

    #[test]
    fn a_code_given_back_matches_with_or_without_the_spaces_and_not_otherwise() {
        let code = check_code("pairing-1", &KEY, "jkt-1");
        assert!(same_code(&code, &code));
        assert!(same_code(&code.replace(' ', ""), &code));
        assert!(same_code(&code.replace(' ', "-"), &code));
        assert!(!same_code(&check_code("pairing-1", &KEY, "jkt-2"), &code));
        assert!(!same_code("", &code));
        assert!(!same_code(&code[..code.len() - 1], &code));
    }
}
