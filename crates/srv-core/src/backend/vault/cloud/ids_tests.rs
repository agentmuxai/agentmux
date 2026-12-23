// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! Record ids of a cloud copy. Every value is invented.

use super::*;

const VAULT: &str = "vault-a";
/// One id of each kind this machine writes.
const IDS: [&str; 3] = ["e_0000000000000001", "g-0123456789abcdef0123456789abcdef", "a.machine.1"];

fn secret() -> IdSecret {
    IdSecret::derive(&[7u8; 32], VAULT)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[test]
fn the_secret_and_the_ids_are_what_another_client_would_make() {
    assert_eq!(hex(secret().bytes()), "aefbc258094b758dae9c3373cb0e1a9492a94ae0e698fdb2ad3ee3acba53ad07");
    assert_eq!(secret().outer("e_0000000000000001"), "r_7fcf28a0a7b0d27e805de2637414b46a");
    assert_eq!(secret().outer("a.machine.1"), "r_b93169f29f01f1256aa89f43cac6d555");
}

#[test]
fn every_kind_has_one_form_of_id_and_each_vault_its_own() {
    let outer: Vec<String> = IDS.iter().map(|id| secret().outer(id)).collect();
    for id in &outer {
        assert!(id.len() == 34 && id.starts_with("r_") && id[2..].bytes().all(|b| b.is_ascii_hexdigit()), "{id}");
    }
    assert_eq!(outer, IDS.iter().map(|id| secret().outer(id)).collect::<Vec<_>>(), "the same every time");
    for other in [IdSecret::derive(&[7u8; 32], "vault-b"), IdSecret::derive(&[8u8; 32], VAULT)] {
        assert!(IDS.iter().zip(&outer).all(|(id, mine)| other.outer(id) != *mine));
    }
    // A member given the bytes makes the same ids.
    assert_eq!(IdSecret::from_bytes(Zeroizing::new(*secret().bytes())).outer(IDS[0]), outer[0]);
}

#[test]
fn what_is_inside_comes_back_and_is_a_whole_number_of_steps() {
    let secret = secret();
    for body in [Vec::new(), vec![1u8; 150], vec![2u8; 600]] {
        let plain = inside(IDS[0], &body);
        assert_eq!(plain.len() % PAD_STEP, 0);
        assert_eq!(open_inside(&secret, &secret.outer(IDS[0]), &plain), Ok((IDS[0], body.as_slice())));
    }
    // A record with no body and a short one of another kind are the same length.
    assert_eq!(inside(IDS[0], &[]).len(), inside(IDS[1], &[3u8; 150]).len());
}

#[test]
fn a_record_under_another_record_s_id_is_refused() {
    let secret = secret();
    let plain = inside(IDS[0], b"body");
    assert_eq!(open_inside(&secret, &secret.outer(IDS[1]), &plain), Err(Refused::Contents));
    assert_eq!(open_inside(&IdSecret::derive(&[7u8; 32], "vault-b"), &secret.outer(IDS[0]), &plain), Err(Refused::Contents));
}

#[test]
fn bytes_that_are_not_as_they_are_written_are_refused() {
    let secret = secret();
    let outer = secret.outer(IDS[0]);
    let good = inside(IDS[0], b"body").to_vec();
    let mut padded_with_something = good.clone();
    *padded_with_something.last_mut().unwrap() = 1;
    let mut one_step_more = good.clone();
    one_step_more.resize(good.len() + PAD_STEP, 0);
    let mut short = good.clone();
    short.pop();
    let mut long_length = good.clone();
    long_length[0] = 0xff;
    for bad in [padded_with_something, one_step_more, short, long_length, Vec::new()] {
        assert_eq!(open_inside(&secret, &outer, &bad), Err(Refused::Contents), "{} bytes", bad.len());
    }
}
