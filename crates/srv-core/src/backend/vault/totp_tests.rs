// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

/// RFC 6238 appendix B: the seed is the ASCII digits repeated to the hash's block of key bytes, and the codes are 8 digits.
const TIMES: [u64; 6] = [59, 1_111_111_109, 1_111_111_111, 1_234_567_890, 2_000_000_000, 20_000_000_000];
const SHA1: [&str; 6] = ["94287082", "07081804", "14050471", "89005924", "69279037", "65353130"];
const SHA256: [&str; 6] = ["46119246", "68084774", "67062674", "91819424", "90698825", "77737706"];
const SHA512: [&str; 6] = ["90693936", "25091201", "99943326", "93441116", "38618901", "47863826"];

fn seed(len: usize) -> Vec<u8> {
    "1234567890".bytes().cycle().take(len).collect()
}

#[test]
fn the_codes_match_the_rfc_6238_test_vectors_for_every_hash() {
    for (algo, len, want) in [(Algo::Sha1, 20, SHA1), (Algo::Sha256, 32, SHA256), (Algo::Sha512, 64, SHA512)] {
        let t = Totp::raw(&seed(len), algo, 8, 30);
        for (at, code) in TIMES.iter().zip(want) {
            assert_eq!(t.code_at(*at).unwrap().as_str(), code, "{algo:?} at {at}");
        }
    }
}

#[test]
fn six_digits_are_the_last_six_of_the_eight_and_keep_their_leading_zeros() {
    let t = Totp::raw(&seed(20), Algo::Sha1, 6, 30);
    assert_eq!(t.code_at(59).unwrap().as_str(), "287082");
    assert_eq!(t.code_at(1_111_111_109).unwrap().as_str(), "081804", "07081804 keeps its zero");
}

#[test]
fn a_bare_base32_seed_is_sha1_six_digits_thirty_seconds_and_reads_like_an_authenticator_app() {
    // "12345678901234567890" in base32, in the groups an app shows it in and in lower case.
    for text in ["GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", "gezd gnbv gy3t qojq gezd gnbv gy3t qojq", "GEZDGNBV-GY3TQOJQ-GEZDGNBV-GY3TQOJQ=="] {
        assert_eq!(code(text, 59).unwrap().as_str(), "287082", "{text}");
    }
    assert_eq!(code("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 59 + 30).unwrap().as_str(), code("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 89).unwrap().as_str());
    assert_ne!(code("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 59).unwrap().as_str(), code("GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ", 89).unwrap().as_str(), "the next step is another code");
}

#[test]
fn an_otpauth_link_keeps_its_algorithm_digits_and_period() {
    // The 64-byte seed of the RFC's SHA-512 vectors, in base32.
    let seed32 = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQGEZDGNA=";
    let link = format!("otpauth://totp/Example:me@example.test?secret={seed32}&issuer=Example&algorithm=SHA512&digits=8&period=30");
    assert_eq!(code(&link, 59).unwrap().as_str(), "90693936");
    let t = Totp::parse("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=60").unwrap();
    assert_eq!(t.code_at(0).unwrap().as_str(), t.code_at(59).unwrap().as_str(), "one code for the sixty seconds");
    assert_ne!(t.code_at(0).unwrap().as_str(), t.code_at(60).unwrap().as_str());
    assert_eq!((t.seconds_left(0), t.seconds_left(59), t.seconds_left(60)), (60, 1, 60));
}

#[test]
fn an_otpauth_links_escaped_values_are_decoded() {
    let plain = code("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&algorithm=SHA256&digits=8", 59).unwrap();
    let escaped = code("otpauth://totp/x?secret=GEZDGNBV%47Y3TQOJQ%20GEZDGNBVGY3TQOJQ%3D&algorithm=SHA%32%35%36&digits=%38", 59).unwrap();
    assert_eq!(escaped.as_str(), plain.as_str(), "%XX in the seed, the algorithm and the digits");
    assert!(Totp::parse("otpauth://totp/x?secret=GEZDGNBV%4&digits=8").is_err(), "an escape that is cut short stays as written and is not base32");
}

#[test]
fn a_part_that_is_not_a_usable_seed_is_refused_without_saying_the_part() {
    for bad in ["", "   ", "not base32 !", "otpauth://hotp/x?secret=GEZDGNBV&counter=1", "otpauth://totp/x?issuer=Example", "otpauth://totp/x?secret=GEZDGNBV&digits=4", "otpauth://totp/x?secret=GEZDGNBV&digits=9", "otpauth://totp/x?secret=GEZDGNBV&period=0", "otpauth://totp/x?secret=GEZDGNBV&algorithm=MD5"] {
        let err = code(bad, 59).unwrap_err();
        assert!(!err.contains("GEZDGNBV") && !err.contains("not base32 !"), "{bad:?}: {err}");
    }
}

#[test]
fn a_code_with_under_three_seconds_left_waits_for_the_next_step() {
    // 30 s step: at 28.5 s into it, 1.5 s are left, so wait for the step to end (plus a margin).
    assert_eq!(wait_for_next_step(30, 28_500), Some(1_700));
    assert_eq!(wait_for_next_step(30, 26_999), None, "3.001 s left is enough");
    assert_eq!(wait_for_next_step(30, 27_001), Some(2_999 + 200));
    assert_eq!(wait_for_next_step(30, 60_000), None, "a fresh step");
    assert_eq!(wait_for_next_step(300, 298_000), Some(2_200), "a long step counts the same");
    assert_eq!(wait_for_next_step(3, 2_900), None, "a step of three seconds or less is used as it is");
}

#[test]
fn a_command_gets_a_code_that_is_not_the_seed() {
    let code = code_for_command("otpauth://totp/x?secret=GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ&period=300").unwrap();
    assert!(code.len() == 6 && code.chars().all(|c| c.is_ascii_digit()), "{code:?}");
    assert!(code_for_command("not base32 !").is_err());
}

#[test]
fn a_link_with_no_label_is_read_and_a_steam_key_is_refused_with_its_reason() {
    assert!(Totp::parse("otpauth://totp?secret=JBSWY3DP&digits=6").is_ok(), "some exports write a link with no label");
    for steam in ["steam://JBSWY3DPEHPK3PXP", "otpauth://totp/Steam:me?secret=JBSWY3DPEHPK3PXP&encoder=steam"] {
        assert_eq!(Totp::parse(steam).err().as_deref(), Some(STEAM), "{steam}");
    }
}
