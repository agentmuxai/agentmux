// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The pairing code (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md` section 4.1 and 4.2): six digits that
//! are a function of both installs' keys and both nonces, and nothing else. A code is never sent and never stored; each
//! machine works it out and a person compares the two.

use sha2::{Digest, Sha256};

const DOMAIN: &str = "agentmux-pair-v1";
const COMMIT_DOMAIN: &str = "agentmux-pair-commit-v1";

/// A nonce: 128 bits.
pub type Nonce = [u8; 16];

/// One install in the code: its id and its public key.
#[derive(Clone, Copy, Debug)]
pub struct Party<'a> {
    pub id: &'a str,
    pub key: &'a [u8; 32],
}

/// A fresh nonce from the system's random source.
pub fn fresh_nonce() -> Nonce {
    ring::rand::generate::<Nonce>(&ring::rand::SystemRandom::new()).expect("the system random source failed").expose()
}

/// The commitment to `nonce` that goes in the first message, before the other side's nonce is known (lower-case hex).
pub fn commitment(nonce: &Nonce) -> String {
    let mut h = Sha256::new();
    h.update(COMMIT_DOMAIN.as_bytes());
    h.update(nonce);
    hex::encode(h.finalize())
}

/// Whether `nonce` is the one `commit` was made of.
pub fn opens(commit: &str, nonce: &Nonce) -> bool {
    commitment(nonce) == commit.to_ascii_lowercase()
}

/// The six digits, for the initiator `a` and the responder `b` with their nonces `na` and `nb`. The two installs are put in byte order of
/// their ids, so the same inputs give the same code on both machines whichever one is "this" one; a different key, nonce or order of the
/// nonces gives another.
pub fn code(a: Party<'_>, b: Party<'_>, na: &Nonce, nb: &Nonce) -> String {
    let (first, second) = if a.id.as_bytes() <= b.id.as_bytes() { (a, b) } else { (b, a) };
    let mut h = Sha256::new();
    h.update(DOMAIN.as_bytes());
    for p in [first, second] {
        h.update((p.id.len() as u32).to_be_bytes());
        h.update(p.id.as_bytes());
        h.update(p.key);
    }
    h.update(na);
    h.update(nb);
    let digest = h.finalize();
    let n = u64::from_be_bytes(digest[..8].try_into().expect("eight bytes"));
    format!("{:06}", n % 1_000_000)
}

/// What the asked machine sends with its answer: a MAC, keyed by the code, over the session and the two installs. The asking machine, which
/// has the same code, checks it before it takes the answer, so an answer cannot be made by a machine that did not take part in the exchange
/// that made the code (a relayed or injected one). It is not proof that a person typed the code: that is the asked person's own check.
pub fn proof(code: &str, sid: &str, one: &str, other: &str) -> String {
    use hmac::{Hmac, Mac};
    let (first, second) = if one.as_bytes() <= other.as_bytes() { (one, other) } else { (other, one) };
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(code.as_bytes()).expect("a MAC takes a key of any length");
    mac.update(format!("agentmux-pair-proof-v1\n{sid}\n{first}\n{second}").as_bytes());
    hex::encode(mac.finalize().into_bytes())
}

/// Whether `given` is the proof for this session, installs and code, compared without stopping at the first different byte.
pub fn proof_ok(code: &str, sid: &str, one: &str, other: &str, given: &str) -> bool {
    let want = proof(code, sid, one, other);
    let (want, given) = (want.as_bytes(), given.as_bytes());
    let mut diff = (want.len() != given.len()) as u8;
    for (i, w) in want.iter().enumerate() {
        diff |= given.get(i).copied().unwrap_or(0) ^ w;
    }
    diff == 0 && !given.is_empty()
}

/// Whether `typed` (what the person typed, spaces and dashes allowed) is `code`, without stopping at the first different digit.
pub fn matches(code: &str, typed: &str) -> bool {
    let typed: Vec<u8> = typed.bytes().filter(u8::is_ascii_digit).collect();
    let code = code.as_bytes();
    let mut diff = (typed.len() != code.len()) as u8;
    for (i, c) in code.iter().enumerate() {
        diff |= typed.get(i).copied().unwrap_or(0) ^ c;
    }
    diff == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    const KA: [u8; 32] = [1; 32];
    const KB: [u8; 32] = [2; 32];
    static NA: std::sync::LazyLock<Nonce> = std::sync::LazyLock::new(fresh_nonce);
    static NB: std::sync::LazyLock<Nonce> = std::sync::LazyLock::new(fresh_nonce);

    fn a() -> Party<'static> {
        Party { id: "amx-aaaa", key: &KA }
    }
    fn b() -> Party<'static> {
        Party { id: "amx-bbbb", key: &KB }
    }

    #[test]
    fn two_installs_compute_the_same_six_digits_from_the_same_inputs() {
        let one = code(a(), b(), &NA, &NB);
        assert_eq!(one.len(), 6);
        assert!(one.bytes().all(|c| c.is_ascii_digit()));
        assert_eq!(one, code(b(), a(), &NA, &NB), "which side asks does not change the code");
    }

    #[test]
    fn a_different_key_nonce_or_order_gives_another_code() {
        let base = code(a(), b(), &NA, &NB);
        let other_key = [9; 32];
        assert_ne!(base, code(a(), Party { id: "amx-bbbb", key: &other_key }, &NA, &NB));
        assert_ne!(base, code(a(), b(), &fresh_nonce(), &NB));
        assert_ne!(base, code(a(), b(), &NA, &fresh_nonce()));
        assert_ne!(base, code(a(), b(), &NB, &NA), "the nonces are not interchangeable");
    }

    #[test]
    fn a_machine_between_two_others_makes_two_different_codes() {
        // The middle machine presents its own key to each side: A sees (A, M), B sees (M, B).
        let middle_key = [8; 32];
        let m = Party { id: "amx-mmmm", key: &middle_key };
        assert_ne!(code(a(), m, &NA, &NB), code(m, b(), &NA, &NB));
    }

    #[test]
    fn a_commitment_opens_only_to_its_own_nonce() {
        let commit = commitment(&NA);
        assert!(opens(&commit, &NA));
        assert!(opens(&commit.to_ascii_uppercase(), &NA));
        assert!(!opens(&commit, &NB));
        assert!(!opens("", &NA));
    }

    #[test]
    fn a_proof_holds_only_for_its_code_session_and_installs() {
        let p = proof("123456", "s1", "amx-a", "amx-b");
        assert!(proof_ok("123456", "s1", "amx-a", "amx-b", &p));
        assert!(proof_ok("123456", "s1", "amx-b", "amx-a", &p), "either side makes and checks the same one");
        assert!(!proof_ok("123457", "s1", "amx-a", "amx-b", &p));
        assert!(!proof_ok("123456", "s2", "amx-a", "amx-b", &p));
        assert!(!proof_ok("123456", "s1", "amx-a", "amx-c", &p));
        assert!(!proof_ok("123456", "s1", "amx-a", "amx-b", ""));
        assert!(!proof_ok("123456", "s1", "amx-a", "amx-b", &p[..p.len() - 1]));
    }

    #[test]
    fn what_is_typed_is_compared_as_digits() {
        assert!(matches("012345", "012 345"));
        assert!(matches("012345", "012-345"));
        assert!(!matches("012345", "012346"));
        assert!(!matches("012345", "01234"));
        assert!(!matches("012345", "0123456"));
        assert!(!matches("012345", ""));
    }
}
