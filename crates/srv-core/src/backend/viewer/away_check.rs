// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! AgentMux Away: the check code a person compares at pairing, and the commitment it is made under.
//!
//! The browser learns this computer's key, and this computer learns the browser's key, through AgentMux Cloud. To not have to trust
//! the cloud for which keys belong to whom, both ends work out the same code and show it; the person looks at the two screens and
//! says whether they match. If the cloud gave either end a different key, the codes differ.
//!
//! The code is only worth comparing if neither end's inputs are known to a party in the middle before it has to choose its own. So
//! the pairing runs in this order:
//!
//! 1. This computer makes a fresh nonce and offers a commitment to it and its key (`commit`), not the key.
//! 2. The browser, holding the commitment, sends its own key and a fresh nonce of its own.
//! 3. This computer, having seen those, shows its key and nonce, once.
//! 4. The browser checks the commitment against what it was shown before it works out anything else.
//!
//! The code (`check_code`) covers the pairing id, both keys and both nonces. The code is 24 digits, shown in six groups of four: the
//! last 24 digits of the first 16 bytes of a SHA-256 over the inputs, each after its length (`away_proof::push_part`).

use super::away_proof::{push_part, NONCE_LEN};
use sha2::{Digest, Sha256};

const COMMIT_LABEL: &[u8] = b"agentmux-away-v1 commit";
const CODE_LABEL: &[u8] = b"agentmux-away-v1 check code";
/// The number of digits.
pub const CODE_DIGITS: usize = 24;

/// SHA-256 over the label and the parts, each after its length.
fn hashed(label: &[u8], parts: &[&[u8]]) -> [u8; 32] {
    let mut message = Vec::with_capacity(label.len() + parts.iter().map(|p| p.len() + 4).sum::<usize>() + 4);
    push_part(&mut message, label);
    for part in parts {
        push_part(&mut message, part);
    }
    Sha256::digest(&message).into()
}

/// The commitment this computer offers: SHA-256 over this protocol's name for it, this computer's key (the 65-byte point) and its
/// nonce (`away_proof::NONCE_LEN` bytes from the random source).
pub fn commit(computer_key: &[u8], computer_nonce: &[u8]) -> [u8; 32] {
    hashed(COMMIT_LABEL, &[computer_key, computer_nonce])
}

/// Whether `commitment` is the one for this key and nonce: what a browser does when the computer shows them. The nonce must be the
/// right size, so a commitment cannot be opened by something else of the same bytes.
pub fn commit_opens(commitment: &[u8], computer_key: &[u8], computer_nonce: &[u8]) -> bool {
    computer_nonce.len() == NONCE_LEN
        && commitment.len() == 32
        && ring::constant_time::verify_slices_are_equal(&commit(computer_key, computer_nonce), commitment).is_ok()
}

/// The check code for a pairing: the pairing's id, this computer's key and nonce, and the browser's key thumbprint (the 43
/// characters of RFC 7638) and nonce, in six groups of four digits.
pub fn check_code(pairing_id: &str, computer_key: &[u8], computer_nonce: &[u8], browser_jkt: &str, browser_nonce: &[u8]) -> String {
    let digest = hashed(CODE_LABEL, &[pairing_id.as_bytes(), computer_key, computer_nonce, browser_jkt.as_bytes(), browser_nonce]);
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
    use super::super::away_proof::new_nonce;

    const KEY: [u8; 65] = [4u8; 65];

    fn nonce() -> [u8; NONCE_LEN] {
        new_nonce().unwrap()
    }

    #[test]
    fn the_code_is_24_digits_in_six_groups_and_is_the_same_for_the_same_inputs() {
        let (c, b) = (nonce(), nonce());
        let code = check_code("pairing-1", &KEY, &c, "jkt-1", &b);
        assert_eq!(code.len(), 24 + 5);
        assert!(code.split(' ').all(|g| g.len() == 4 && g.bytes().all(|x| x.is_ascii_digit())), "{code}");
        assert_eq!(code, check_code("pairing-1", &KEY, &c, "jkt-1", &b));
    }

    #[test]
    fn every_input_changes_the_code() {
        let (c, b) = (nonce(), nonce());
        let code = check_code("pairing-1", &KEY, &c, "jkt-1", &b);
        assert_ne!(code, check_code("pairing-2", &KEY, &c, "jkt-1", &b));
        assert_ne!(code, check_code("pairing-1", &[5u8; 65], &c, "jkt-1", &b));
        assert_ne!(code, check_code("pairing-1", &KEY, &nonce(), "jkt-1", &b), "the computer's nonce");
        assert_ne!(code, check_code("pairing-1", &KEY, &c, "jkt-2", &b));
        assert_ne!(code, check_code("pairing-1", &KEY, &c, "jkt-1", &nonce()), "the browser's nonce");
        // The two nonces are not interchangeable.
        assert_ne!(check_code("pairing-1", &KEY, &c, "jkt-1", &b), check_code("pairing-1", &KEY, &b, "jkt-1", &c));
    }

    #[test]
    fn a_relay_that_picks_its_keys_before_it_sees_the_other_ends_nonce_cannot_make_the_two_codes_agree() {
        // The two legs of a relay in the middle. On the computer's leg it has sent its own browser key and nonce before the computer's
        // nonce is shown; on the browser's leg it committed to its own computer key and nonce before the browser's nonce is sent.
        // Whatever it chose, the codes the two ends work out differ unless it guessed the 24 digits: tried here with the same choices
        // against many fresh nonces, which is what each new pairing is.
        let (relay_browser_key, relay_browser_nonce) = ("relay-browser-jkt", nonce());
        let (relay_computer_key, relay_computer_nonce) = ([6u8; 65], nonce());
        let mut agreed = 0;
        for _ in 0..200 {
            let (computer_nonce, browser_nonce) = (nonce(), nonce());
            let computer_leg = check_code("pairing-1", &KEY, &computer_nonce, relay_browser_key, &relay_browser_nonce);
            let browser_leg = check_code("pairing-1", &relay_computer_key, &relay_computer_nonce, "browser-jkt", &browser_nonce);
            if same_code(&computer_leg, &browser_leg) {
                agreed += 1;
            }
        }
        assert_eq!(agreed, 0);
    }

    #[test]
    fn the_commitment_opens_only_for_its_own_key_and_nonce() {
        let n = nonce();
        let c = commit(&KEY, &n);
        assert!(commit_opens(&c, &KEY, &n));
        assert!(!commit_opens(&c, &[5u8; 65], &n), "another key");
        assert!(!commit_opens(&c, &KEY, &nonce()), "another nonce");
        assert!(!commit_opens(&c[..31], &KEY, &n), "a short commitment");
        assert!(!commit_opens(&c, &KEY, &n[..31]), "a short nonce");
        // The commitment and the code are made under different names: the same inputs never give the one for the other.
        assert_ne!(c.to_vec(), hashed(CODE_LABEL, &[&KEY, &n]).to_vec());
    }

    #[test]
    fn moving_bytes_between_the_inputs_changes_the_code() {
        // With a zero byte between the inputs these two would be the same code.
        let (c, b) = (nonce(), nonce());
        assert_ne!(check_code("a", &KEY, &c, "b\u{0}c", &b), check_code("a\u{0}b", &KEY, &c, "c", &b));
    }

    #[test]
    fn a_code_given_back_matches_with_or_without_the_spaces_and_not_otherwise() {
        let (c, b) = (nonce(), nonce());
        let code = check_code("pairing-1", &KEY, &c, "jkt-1", &b);
        assert!(same_code(&code, &code));
        assert!(same_code(&code.replace(' ', ""), &code));
        assert!(same_code(&code.replace(' ', "-"), &code));
        assert!(!same_code(&check_code("pairing-1", &KEY, &c, "jkt-2", &b), &code));
        assert!(!same_code("", &code));
        assert!(!same_code(&code[..code.len() - 1], &code));
    }
}
