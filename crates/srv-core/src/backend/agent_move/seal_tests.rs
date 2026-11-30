// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

const MANIFEST: &str = "9f2c1a0b7d6e5f4a3b2c1d0e9f8a7b6c5d4e3f2a1b0c9d8e7f6a5b4c3d2e1f00";
const CHUNK: usize = CHUNK_BYTES as usize;

fn binding(total: u64) -> MoveBinding {
    MoveBinding::new("move-0001", 1, MANIFEST, "install-source", "install-dest", total).unwrap()
}

fn other(move_id: &str, attempt: u32, manifest: &str, source: &str, dest: &str, total: u64) -> MoveBinding {
    MoveBinding::new(move_id, attempt, manifest, source, dest, total).unwrap()
}

fn plain(fill: u8, len: usize) -> Vec<u8> {
    vec![fill; len]
}

/// A stream of `total` chunks (all full but the last, which has `last` bytes), sealed.
fn stream(total: u64, last: usize) -> (ContentKey, Vec<Vec<u8>>, Vec<Vec<u8>>) {
    let key = ContentKey::generate().unwrap();
    let mut sealer = Sealer::new(ContentKey::from_bytes(*key.0), binding(total));
    let plains: Vec<Vec<u8>> = (0..total).map(|i| plain(i as u8 + 1, if i + 1 == total { last } else { CHUNK })).collect();
    let sealed = plains.iter().enumerate().map(|(i, p)| sealer.seal(i as u64, p).unwrap()).collect();
    (key, plains, sealed)
}

fn opener(key: &ContentKey, b: MoveBinding) -> Opener {
    Opener::new(ContentKey::from_bytes(*key.0), b)
}

#[test]
fn every_chunk_of_a_stream_opens_to_what_was_sealed_and_a_chunk_costs_only_its_tag() {
    let (key, plains, sealed) = stream(3, 1000);
    let open = opener(&key, binding(3));
    for (i, (p, s)) in plains.iter().zip(&sealed).enumerate() {
        assert_eq!(s.len(), p.len() + TAG_LEN);
        assert_eq!(&open.open(i as u64, s).unwrap(), p, "chunk {i}");
    }
}

#[test]
fn a_chunk_opens_only_in_its_own_move_attempt_manifest_installs_place_and_stream_length() {
    let (key, _plains, sealed) = stream(3, 1000);
    let ok = |b: MoveBinding, i: u64, bytes: &[u8]| opener(&key, b).open(i, bytes).is_ok();
    let zeros = "00".repeat(32);
    assert!(ok(binding(3), 0, &sealed[0]));
    // Another move, another attempt, another manifest, another source or destination.
    assert!(!ok(other("move-0002", 1, MANIFEST, "install-source", "install-dest", 3), 0, &sealed[0]));
    assert!(!ok(other("move-0001", 2, MANIFEST, "install-source", "install-dest", 3), 0, &sealed[0]));
    assert!(!ok(other("move-0001", 1, &zeros, "install-source", "install-dest", 3), 0, &sealed[0]));
    assert!(!ok(other("move-0001", 1, MANIFEST, "install-other", "install-dest", 3), 0, &sealed[0]));
    assert!(!ok(other("move-0001", 1, MANIFEST, "install-source", "install-other", 3), 0, &sealed[0]));
    // Another place: chunk 0 given as chunk 1, and the reverse.
    assert!(!ok(binding(3), 1, &sealed[0]));
    assert!(!ok(binding(3), 0, &sealed[1]));
    // Another length: the same bytes in a stream that is one chunk shorter or longer (a truncated or extended stream).
    assert!(!ok(binding(2), 0, &sealed[0]));
    assert!(!ok(binding(4), 0, &sealed[0]));
    // The last chunk is marked: it does not open as an inner chunk of a longer stream.
    assert!(!ok(binding(4), 2, &sealed[2]));
}

#[test]
fn a_changed_byte_a_cut_tag_or_another_key_does_not_open() {
    let (key, _plains, sealed) = stream(2, 500);
    let open = opener(&key, binding(2));
    let mut bad = sealed[0].clone();
    bad[10] ^= 1;
    assert_eq!(open.open(0, &bad), Err(SealError::Failed));
    let mut bad = sealed[1].clone();
    *bad.last_mut().unwrap() ^= 1;
    assert_eq!(open.open(1, &bad), Err(SealError::Failed));
    assert!(open.open(1, &sealed[1][..sealed[1].len() - 1]).is_err());
    assert!(open.open(1, &[]).is_err());
    assert_eq!(opener(&ContentKey::generate().unwrap(), binding(2)).open(0, &sealed[0]), Err(SealError::Failed));
}

#[test]
fn a_key_never_seals_two_contents_at_one_index_and_a_resume_resends_identical_bytes() {
    let key = ContentKey::generate().unwrap();
    let mut sealer = Sealer::new(key, binding(2));
    let first = sealer.seal(0, &plain(1, CHUNK)).unwrap();
    assert_eq!(sealer.seal(0, &plain(1, CHUNK)).unwrap(), first, "the same content seals to the same bytes");
    assert_eq!(sealer.seal(0, &plain(2, CHUNK)), Err(SealError::DifferentContent { index: 0 }));
    // Another index is its own nonce.
    assert!(sealer.seal(1, &plain(2, 10)).is_ok());
}

#[test]
fn the_size_of_each_chunk_follows_from_its_place_and_an_index_outside_the_stream_is_refused() {
    let mut sealer = Sealer::new(ContentKey::generate().unwrap(), binding(2));
    assert!(matches!(sealer.seal(0, &plain(1, CHUNK - 1)), Err(SealError::BadSize { index: 0, .. })), "an inner chunk is a full chunk");
    assert!(matches!(sealer.seal(1, &[]), Err(SealError::BadSize { index: 1, .. })), "the last chunk is not empty");
    assert!(matches!(sealer.seal(1, &plain(1, CHUNK + 1)), Err(SealError::BadSize { index: 1, .. })));
    assert_eq!(sealer.seal(2, &plain(1, 10)), Err(SealError::IndexOutOfRange { index: 2, total: 2 }));
    assert!(sealer.seal(1, &plain(1, CHUNK)).is_ok(), "a last chunk may be a full one");
}

#[test]
fn a_binding_needs_every_field_and_no_separator() {
    assert!(MoveBinding::new("", 1, MANIFEST, "a", "b", 1).is_err());
    assert!(MoveBinding::new("m", 1, "", "a", "b", 1).is_err());
    assert!(MoveBinding::new("m", 1, MANIFEST, "", "b", 1).is_err());
    assert!(MoveBinding::new("m", 1, MANIFEST, "a", "", 1).is_err());
    assert!(MoveBinding::new("m", 1, MANIFEST, "a", "b", 0).is_err());
    assert!(MoveBinding::new("m\u{1}x", 1, MANIFEST, "a", "b", 1).is_err(), "a field cannot smuggle in a separator");
}

#[test]
fn the_wire_carries_no_plaintext() {
    let key = ContentKey::generate().unwrap();
    let mut sealer = Sealer::new(key, binding(1));
    let mut body = b"CANARY-a-secret-someone-pasted-into-the-conversation".to_vec();
    body.resize(4000, b' ');
    let sealed = sealer.seal(0, &body).unwrap();
    assert!(!sealed.windows(6).any(|w| w == b"CANARY"));
}

fn destination(seed: u8) -> (Recipient, [u8; 32], [u8; 32]) {
    let (public, seed) = agentmux_common::jekt_sign::generate_wan_keypair([seed; 32]);
    (recipient(&public, jekt_seal::box_public(&seed).unwrap()), public, seed)
}

#[test]
fn the_content_key_opens_only_for_the_destination_install_and_this_move_attempt() {
    let key = ContentKey::generate().unwrap();
    let (to, public, seed) = destination(1);
    let sealed = key.seal_to(&binding(3), &to).unwrap();
    let opened = ContentKey::open_sealed(&sealed, &binding(3), &public, &seed).unwrap();
    assert_eq!(*opened.0, *key.0);

    // Another install, another attempt, another move, another manifest.
    let (_, other_public, other_seed) = destination(2);
    assert!(ContentKey::open_sealed(&sealed, &binding(3), &other_public, &other_seed).is_err());
    assert!(ContentKey::open_sealed(&sealed, &other("move-0001", 2, MANIFEST, "install-source", "install-dest", 3), &public, &seed).is_err());
    assert!(ContentKey::open_sealed(&sealed, &other("move-0009", 1, MANIFEST, "install-source", "install-dest", 3), &public, &seed).is_err());
    assert!(ContentKey::open_sealed(&sealed, &other("move-0001", 1, &"11".repeat(32), "install-source", "install-dest", 3), &public, &seed).is_err());
}

#[test]
fn a_stream_travels_end_to_end_under_a_key_sealed_to_the_destination() {
    let (to, public, seed) = destination(3);
    let key = ContentKey::generate().unwrap();
    let sealed_key = key.seal_to(&binding(2), &to).unwrap();
    let mut sealer = Sealer::new(key, binding(2));
    let wire: Vec<Vec<u8>> = vec![sealer.seal(0, &plain(5, CHUNK)).unwrap(), sealer.seal(1, &plain(6, 77)).unwrap()];

    let opener = Opener::new(ContentKey::open_sealed(&sealed_key, &binding(2), &public, &seed).unwrap(), binding(2));
    assert_eq!(opener.open(0, &wire[0]).unwrap(), plain(5, CHUNK));
    assert_eq!(opener.open(1, &wire[1]).unwrap(), plain(6, 77));
}
