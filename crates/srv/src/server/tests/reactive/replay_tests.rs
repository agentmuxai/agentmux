// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn signed(source: &str, target: &str, msgid: &str) -> InjectionRequest {
    InjectionRequest {
        source_agent: Some(source.to_string()),
        target_agent: target.to_string(),
        request_id: Some(msgid.to_string()),
        message: "hello".to_string(),
        sig_verified: Some(true),
        ..Default::default()
    }
}

fn store() -> Arc<Store> {
    Arc::new(Store::open_in_memory().unwrap())
}

/// A process with an empty memory and the store of the one before it.
fn after_restart(store: &Arc<Store>) -> Seen {
    Seen { store: Some(Arc::clone(store)), ..Default::default() }
}

/// A message delivered here by a process that then restarted: its key is in the store only.
fn delivered_before_restart(store: &Arc<Store>, source: &str, target: &str, msgid: &str, at: i64) {
    let mut before = after_restart(store);
    let claim = before.reserve(&mut signed(source, target, msgid), at).unwrap();
    before.taken_at(&claim, at);
}

#[test]
fn a_message_delivered_before_a_restart_fails_after_it() {
    let store = store();
    delivered_before_restart(&store, "agentx", "agenty", "m-1", 1_000);
    let mut seen = after_restart(&store);
    let mut copy = signed("AgentX", "AgentY", "m-1");
    assert!(!seen.reserve(&mut copy, 1_300).unwrap().first);
    assert_eq!(copy.sig_verified, Some(false));
    // Every kind of verified verdict fails, not only the host's.
    let mut lan = InjectionRequest { sig_verified: None, lan_verified: Some(true), ..signed("agentx", "agenty", "m-1") };
    seen.reserve(&mut lan, 1_301);
    assert_eq!(lan.lan_verified, Some(false));
}

#[test]
fn a_message_made_before_a_restart_and_not_delivered_before_it_is_delivered_after_it() {
    // A message the relay held, or one in flight while AgentMux restarted, was signed before the start and is still fresh.
    let store = store();
    delivered_before_restart(&store, "agentx", "agenty", "other", 1_000);
    let mut seen = after_restart(&store);
    let mut held = InjectionRequest { ts_secs: Some(900), ..signed("agentx", "agenty", "m-1") };
    assert!(seen.reserve(&mut held, 1_300).unwrap().first);
    assert_eq!(held.sig_verified, Some(true));
}

#[test]
fn a_message_that_was_released_before_a_restart_is_not_remembered() {
    let store = store();
    let mut before = after_restart(&store);
    let claim = before.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    before.release(&claim);
    let mut copy = signed("agentx", "agenty", "m-1");
    assert!(after_restart(&store).reserve(&mut copy, 1_001).unwrap().first);
    assert_eq!(copy.sig_verified, Some(true));
}

#[test]
fn the_stored_entry_ends_after_the_window() {
    let store = store();
    delivered_before_restart(&store, "agentx", "agenty", "m-1", 1_000);
    let mut copy = signed("agentx", "agenty", "m-1");
    assert!(after_restart(&store).reserve(&mut copy, 1_000 + WINDOW_SECS + 1).unwrap().first);
    assert_eq!(copy.sig_verified, Some(true));
}

#[test]
fn another_message_id_sender_or_target_is_a_different_message_after_a_restart() {
    let store = store();
    delivered_before_restart(&store, "agentx", "agenty", "m-1", 1_000);
    let mut seen = after_restart(&store);
    for mut other in [signed("agentx", "agenty", "m-2"), signed("korp", "agenty", "m-1"), signed("agentx", "korp", "m-1")] {
        assert!(seen.reserve(&mut other, 1_001).unwrap().first);
        assert_eq!(other.sig_verified, Some(true));
    }
}

#[test]
fn an_unsigned_message_is_not_looked_up_after_a_restart() {
    let store = store();
    delivered_before_restart(&store, "agentx", "agenty", "m-1", 1_000);
    let mut unsigned = InjectionRequest { sig_verified: None, ..signed("agentx", "agenty", "m-1") };
    assert!(after_restart(&store).reserve(&mut unsigned, 1_001).is_none());
    assert_eq!(unsigned.sig_verified, None);
}

#[test]
fn a_signed_message_counts_once_and_fails_the_second_time() {
    let mut seen = Seen::default();
    let mut first = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut first, 1_000).unwrap().first);
    assert_eq!(first.sig_verified, Some(true));

    let mut again = signed("AgentX", "AgentY", "m-1");
    assert!(!seen.reserve(&mut again, 1_100).unwrap().first);
    assert_eq!(again.sig_verified, Some(false));
}

#[test]
fn two_copies_arriving_together_cannot_both_pass() {
    // Reserving is the check: the second copy fails before the first is delivered.
    let mut seen = Seen::default();
    let mut first = signed("agentx", "agenty", "m-1");
    let mut second = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut first, 1_000).unwrap().first);
    assert!(!seen.reserve(&mut second, 1_000).unwrap().first);
    assert_eq!(second.sig_verified, Some(false));
}

#[test]
fn a_released_reservation_lets_the_message_through_again() {
    let mut seen = Seen::default();
    let mut forwarded = signed("agentx", "agenty", "m-1");
    let key = seen.reserve(&mut forwarded, 1_000).unwrap();
    seen.release(&key);
    let mut back = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut back, 1_001).unwrap().first);
    assert_eq!(back.sig_verified, Some(true));
}

#[test]
fn a_later_copy_delivered_keeps_the_entry_when_the_first_fails() {
    // The first copy is still on a slow path when a second is delivered here
    // (unverified); the first then fails. A third copy still fails.
    let mut seen = Seen::default();
    let first = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    let second = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_001).unwrap();
    seen.taken(&second);
    seen.release(&first);
    let mut third = signed("agentx", "agenty", "m-1");
    assert!(!seen.reserve(&mut third, 1_002).unwrap().first);
    assert_eq!(third.sig_verified, Some(false));
}

#[test]
fn only_the_first_copy_releases_the_entry() {
    let mut seen = Seen::default();
    let _first = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    let second = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_001).unwrap();
    seen.release(&second);
    let mut third = signed("agentx", "agenty", "m-1");
    seen.reserve(&mut third, 1_002);
    assert_eq!(third.sig_verified, Some(false));
}

#[test]
fn a_taken_first_copy_is_never_released() {
    let mut seen = Seen::default();
    let first = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    seen.taken(&first);
    seen.release(&first);
    let mut again = signed("agentx", "agenty", "m-1");
    seen.reserve(&mut again, 1_001);
    assert_eq!(again.sig_verified, Some(false));
}

#[test]
fn every_verified_verdict_fails_and_others_are_left_alone() {
    let mut seen = Seen::default();
    let mut first = signed("agentx", "agenty", "m-1");
    first.lan_verified = Some(true);
    seen.reserve(&mut first, 1_000);

    let mut again = signed("agentx", "agenty", "m-1");
    again.lan_verified = Some(true);
    seen.reserve(&mut again, 1_001);
    assert_eq!(again.sig_verified, Some(false));
    assert_eq!(again.lan_verified, Some(false));
    assert_eq!(again.channel_verified, None);
}

#[test]
fn another_message_id_sender_or_target_is_a_different_message() {
    let mut seen = Seen::default();
    seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000);
    for mut other in [signed("agentx", "agenty", "m-2"), signed("korp", "agenty", "m-1"), signed("agentx", "korp", "m-1")] {
        assert!(seen.reserve(&mut other, 1_001).unwrap().first);
        assert_eq!(other.sig_verified, Some(true));
    }
}

#[test]
fn unsigned_messages_are_ignored() {
    let mut seen = Seen::default();
    let mut unsigned = signed("agentx", "agenty", "m-1");
    unsigned.sig_verified = None;
    assert!(seen.reserve(&mut unsigned, 1_000).is_none());
    assert!(seen.entries.is_empty());
    assert_eq!(unsigned.sig_verified, None);
}

#[test]
fn a_signed_message_without_an_id_or_sender_fails() {
    // It can't be counted, so each copy would pass again (#5346).
    let mut seen = Seen::default();
    let mut no_id = signed("agentx", "agenty", "");
    no_id.jekt_sig = Some("sig".to_string());
    no_id.lan_verified = Some(true);
    assert!(seen.reserve(&mut no_id, 1_000).is_none());
    assert_eq!(no_id.sig_verified, Some(false));
    assert_eq!(no_id.lan_verified, Some(false));
    let mut no_source = signed("", "agenty", "m-1");
    no_source.channel_sig_v2 = Some("sig".to_string());
    seen.reserve(&mut no_source, 1_000);
    assert_eq!(no_source.sig_verified, Some(false));
    assert!(seen.entries.is_empty());
}

#[test]
fn an_entry_ends_after_the_window() {
    let mut seen = Seen::default();
    seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000);
    let mut later = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut later, 1_000 + WINDOW_SECS + 1).unwrap().first);
    assert_eq!(later.sig_verified, Some(true));
}

#[test]
fn a_full_memory_of_live_entries_fails_a_new_message_and_evicts_none() {
    let mut seen = Seen::default();
    for i in 0..MAX_ENTRIES {
        seen.reserve(&mut signed("agentx", "agenty", &format!("m-{i}")), 1_000);
    }
    let mut new = signed("agentx", "agenty", "m-new");
    assert!(seen.reserve(&mut new, 1_001).is_none());
    assert_eq!(new.sig_verified, Some(false));
    assert_eq!(seen.entries.len(), MAX_ENTRIES);
    let mut oldest = signed("agentx", "agenty", "m-0");
    seen.reserve(&mut oldest, 1_001);
    assert_eq!(oldest.sig_verified, Some(false), "still counted");
}

#[test]
fn the_memory_stays_bounded() {
    let mut seen = Seen::default();
    for i in 0..(MAX_ENTRIES + 10) {
        seen.reserve(&mut signed("agentx", "agenty", &format!("m-{i}")), 1_000 + i as i64);
    }
    assert!(seen.entries.len() <= MAX_ENTRIES);
    let mut newest = signed("agentx", "agenty", &format!("m-{}", MAX_ENTRIES + 9));
    assert!(!seen.reserve(&mut newest, 1_000 + MAX_ENTRIES as i64 + 9).unwrap().first);
}

/// A LAN jekt from `agentx` to `agenty` whose text is a Jekt v2 envelope signed with `seed`, the transport's signature already
/// found good for the key `seed` makes: what `open_envelope` and `reserve` are handed for a message that came in.
fn arrived_envelope(seed: &[u8; 32], text: &str) -> InjectionRequest {
    InjectionRequest {
        source_agent: Some("agentx".to_string()),
        target_agent: "agenty".to_string(),
        request_id: Some("v2-replay-1".to_string()),
        message: text.to_string(),
        delivery_tier: Some("lan".to_string()),
        lan_verified: Some(true),
        lan_sig: Some("transport-signature".to_string()),
        lan_signer_key: Some(ed25519_dalek::SigningKey::from_bytes(seed).verifying_key().to_bytes().to_vec()),
        ..Default::default()
    }
}

#[test]
fn an_exact_repeat_of_a_signed_v2_envelope_is_delivered_once_and_refused_after_that_even_after_a_restart() {
    let now = agentmux_common::time::now_secs();
    let seed = [3u8; 32];
    let outgoing = crate::backend::jekt_v2::Outgoing {
        msgid: "v2-replay-1",
        source: "agentx",
        target: "agenty",
        instance_id: "abcdefghijklmnopqrstuvwxyz",
        created: now,
        text: "the words",
        priority: None,
        terms: crate::backend::jekt_v2::Terms { reply: Some("none"), ..Default::default() },
        in_reply_to: None,
    };
    let text = crate::backend::jekt_v2::wrap(&outgoing, &seed).unwrap();
    let store = store();
    let mut seen = after_restart(&store);

    // The first copy opens as the envelope and is delivered.
    let mut first = arrived_envelope(&seed, &text);
    super::super::open_envelope(&mut first).unwrap();
    assert_eq!((first.message.as_str(), first.v2.is_some()), ("the words", true));
    let claim = seen.reserve(&mut first, now).expect("a signed message is counted");
    assert!(claim.first && first.lan_verified == Some(true), "the first copy keeps its verdict");
    seen.taken_at(&claim, now);

    // The same bytes again, inside the window: the envelope still checks out, and delivery refuses it.
    let mut again = arrived_envelope(&seed, &text);
    super::super::open_envelope(&mut again).unwrap();
    assert!(!seen.reserve(&mut again, now + 5).unwrap().first);
    assert_eq!(again.lan_verified, Some(false), "a repeat is counted as failed, not delivered as verified");

    // After a restart, with only the store remembering it, the repeat is refused the same way.
    let mut after = arrived_envelope(&seed, &text);
    super::super::open_envelope(&mut after).unwrap();
    assert!(!after_restart(&store).reserve(&mut after, now + 10).unwrap().first);
    assert_eq!(after.lan_verified, Some(false));
}
