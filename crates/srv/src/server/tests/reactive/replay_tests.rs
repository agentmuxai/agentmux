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
fn an_exact_repeat_of_a_signed_v2_envelope_is_delivered_once_even_after_a_restart() {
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

    // The same bytes again, inside the window: the envelope still checks out, and it is dropped.
    let mut again = arrived_envelope(&seed, &text);
    super::super::open_envelope(&mut again).unwrap();
    assert!(seen.reserve(&mut again, now + 5).is_some_and(|c| c.redelivery && !c.first));

    // After a restart, with only the store remembering it, the repeat is dropped the same way.
    let mut after = arrived_envelope(&seed, &text);
    super::super::open_envelope(&mut after).unwrap();
    assert!(after_restart(&store).reserve(&mut after, now + 10).is_some_and(|c| c.redelivery && !c.first));

    // Other words under its id are not that message: they fail, and are not dropped.
    let mut other = arrived_envelope(&seed, "other words");
    assert!(!seen.reserve(&mut other, now + 15).unwrap().redelivery);
    assert_eq!(other.lan_verified, Some(false));
}

// A message from the network that no signature proves (the copy a sender's own hold or outbox sends again after its restart)
// is delivered once.

/// The copy a sender sends: from `source` over `tier`, with no proof.
fn unproven(source: &str, target: &str, msgid: &str, tier: &str) -> InjectionRequest {
    InjectionRequest { sig_verified: None, delivery_tier: Some(tier.to_string()), ..signed(source, target, msgid) }
}

/// A process that delivered `req` at `at`, then ended: only the store remembers it.
fn delivered_then_restart(store: &Arc<Store>, mut req: InjectionRequest, at: i64) -> Seen {
    let mut before = after_restart(store);
    let claim = before.reserve(&mut req, at).unwrap();
    before.taken_at(&claim, at);
    after_restart(store)
}

#[test]
fn the_same_message_id_after_the_senders_restart_is_delivered_once() {
    for tier in ["lan", "wan"] {
        let store = store();
        let mut seen = delivered_then_restart(&store, unproven("agentx", "agenty", "m-1", tier), 1_000);
        // The sender's hold sends it again hours later, unsigned: dropped, and not failed or changed.
        let mut again = unproven("AgentX", "AgentY", "m-1", tier);
        let hours = 1_000 + 3 * 60 * 60;
        assert!(seen.reserve(&mut again, hours).is_some_and(|c| c.redelivery), "{tier}");
        assert_eq!((again.sig_verified, again.lan_verified), (None, None));
        // And again an hour later, still the same one.
        assert!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", tier), hours + 3_600).is_some_and(|c| c.redelivery), "{tier}");
    }
}

#[test]
fn the_same_process_drops_the_copy_too() {
    let mut seen = Seen::default();
    let claim = seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_000).unwrap();
    assert!(claim.first && !claim.redelivery);
    seen.taken_at(&claim, 1_000);
    assert!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_010).unwrap().redelivery);
}

#[test]
fn the_memory_ends_after_the_longest_a_sender_holds_a_message() {
    let store = store();
    let mut seen = delivered_then_restart(&store, unproven("agentx", "agenty", "m-1", "lan"), 1_000);
    let end = 1_000 + DELIVERED_MEMORY_SECS;
    assert!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), end - 1).unwrap().redelivery);
    assert!(!seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), end).unwrap().redelivery);
    assert!(DELIVERED_MEMORY_SECS > agentmux_common::jekt_windows::HELD_TTL_MS / 1000, "a hold's last attempt is still inside it");
}

/// Two copies that arrive together: the second is neither delivered nor dropped before it is known how the first ends.
#[test]
fn a_copy_of_a_message_on_its_way_waits_and_is_dropped_once_that_one_is_delivered() {
    for tier in ["lan", "wan"] {
        let mut seen = Seen::default();
        let first = seen.reserve(&mut unproven("agentx", "agenty", "m-1", tier), 1_000).unwrap();
        assert!(first.first && first.wait.is_none(), "{tier}");
        let second = seen.reserve(&mut unproven("AgentX", "AgentY", "m-1", tier), 1_001).unwrap();
        assert_eq!((second.first, second.redelivery, &second.wait), (false, false, &Some(Wait::Copy)), "{tier}");
        // The one that waits holds nothing: what becomes of it changes nothing.
        seen.release(&second);
        seen.taken_at(&second, 1_001);
        assert_eq!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", tier), 1_002).unwrap().wait, Some(Wait::Copy), "{tier}");
        seen.taken_at(&first, 1_003);
        let after = seen.reserve(&mut unproven("agentx", "agenty", "m-1", tier), 1_004).unwrap();
        assert!(after.redelivery && after.wait.is_none(), "{tier}");
    }
}

/// The first copy failed: its claim is given back, and the next copy is delivered. Nothing is lost.
#[test]
fn a_copy_takes_the_place_of_one_that_failed() {
    let mut seen = Seen::default();
    let failed = seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_000).unwrap();
    assert_eq!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_001).unwrap().wait, Some(Wait::Copy));
    seen.release(&failed);
    let second = seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_002).unwrap();
    assert!(second.first && !second.redelivery && second.wait.is_none());
    // And a third waits for the second.
    assert_eq!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_003).unwrap().wait, Some(Wait::Copy));
}

/// However long it takes: a message whose files are still arriving is not forgotten while it is on its way.
#[test]
fn a_message_on_its_way_is_not_forgotten_after_the_window() {
    let mut seen = Seen::default();
    let slow = seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_000).unwrap();
    let late = 1_000 + 3 * WINDOW_SECS;
    assert_eq!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), late).unwrap().wait, Some(Wait::Copy));
    seen.taken_at(&slow, late);
    assert!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), late + 1).unwrap().redelivery);
}

/// A copy nobody can prove waits for the proven one on its way, as it is dropped after it. The proven one waits for nobody.
#[test]
fn an_unproven_copy_waits_for_the_proven_message_and_never_holds_it_up() {
    let mut seen = Seen::default();
    let forged = seen.reserve(&mut unproven("sevi", "opaz", "m-1", "lan"), 1_000).unwrap();
    let mut real = lan_signed("sevi", "opaz", "m-1");
    let proven = seen.reserve(&mut real, 1_001).unwrap();
    assert!(proven.first && proven.wait.is_none());
    assert_eq!(real.lan_verified, Some(true));
    seen.release(&forged);
    assert_eq!(seen.reserve(&mut unproven("sevi", "opaz", "m-1", "lan"), 1_002).unwrap().wait, Some(Wait::Copy), "the proven one is still on its way");
    seen.taken_at(&proven, 1_003);
    assert!(seen.reserve(&mut unproven("sevi", "opaz", "m-1", "lan"), 1_004).unwrap().redelivery);
}

/// A message whose agent is not here is passed on, and can come back here while the first waits for the answer to that: it goes on, or
/// each would wait for the other. Any other copy still waits.
#[test]
fn a_message_that_comes_back_while_it_is_being_passed_on_does_not_wait_for_itself() {
    let hopped = |hops: u8| InjectionRequest { forward_hops: hops, ..unproven("agentx", "agenty", "m-1", "lan") };
    let mut seen = Seen::default();
    let out = seen.reserve(&mut hopped(1), 1_000).unwrap();
    assert_eq!(seen.reserve(&mut hopped(2), 1_000).unwrap().wait, Some(Wait::Copy), "not passed on yet: it can't be that one come back");
    seen.passed_on(&out);
    assert_eq!(seen.reserve(&mut hopped(1), 1_001).unwrap().wait, Some(Wait::Copy), "the sender's own second copy");
    let back = seen.reserve(&mut hopped(2), 1_001).unwrap();
    assert!(back.first && back.wait.is_none());
    assert_eq!(seen.reserve(&mut hopped(2), 1_002).unwrap().wait, Some(Wait::Copy), "one that is on its way is enough");
    // The one that came back fails, and the first is still out.
    seen.release(&back);
    assert_eq!(seen.reserve(&mut hopped(1), 1_003).unwrap().wait, Some(Wait::Copy));
    seen.release(&out);
    assert!(seen.reserve(&mut hopped(1), 1_004).unwrap().first);
}

/// A record of what was delivered that can't be read: its table has none of the columns.
fn unreadable() -> Arc<Store> {
    let store = store();
    store.vault_run_sql_for_tests("CREATE TABLE db_jekt_seen (unrelated TEXT);");
    store
}

/// A store that can't be read says nothing: no message is new because of it, none is dropped, and none is changed.
#[test]
fn a_message_waits_while_the_record_of_what_was_delivered_cannot_be_read() {
    let store = unreadable();
    let mut seen = after_restart(&store);
    let messages = [signed("agentx", "agenty", "m-1"), lan_signed("agentx", "agenty", "m-1"), unproven("agentx", "agenty", "m-1", "lan"), unproven("agentx", "agenty", "m-1", "wan")];
    for message in &messages {
        let mut copy = message.clone();
        let claim = seen.reserve(&mut copy, 1_000).unwrap();
        assert!(matches!(claim.wait, Some(Wait::Store(_))) && !claim.first && !claim.redelivery, "{:?}", message.delivery_tier);
        assert_eq!((copy.sig_verified, copy.lan_verified), (message.sig_verified, message.lan_verified), "its proof is as it was");
    }
    assert!(seen.entries.is_empty(), "nothing was claimed");
    assert!(matches!(seen.delivered_before_restart(&("agentx".into(), "agenty".into(), "m-1".into()), 1_000), Err(Wait::Store(_))));

    // It can be read again: a message delivered before is a copy, and another is new.
    store.vault_run_sql_for_tests("DROP TABLE db_jekt_seen;");
    delivered_then_restart(&store, unproven("agentx", "agenty", "m-1", "lan"), 1_001);
    assert!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_002).unwrap().redelivery);
    assert!(seen.reserve(&mut unproven("agentx", "agenty", "m-2", "lan"), 1_002).unwrap().first);
}

/// A delivery that could not be written down is counted, for `App health`: a second copy of it after a restart would be delivered.
#[test]
fn a_delivery_that_cannot_be_written_down_is_counted() {
    let store = store();
    let mut seen = after_restart(&store);
    let claim = seen.reserve(&mut signed("agentx", "agenty", "m-1"), 1_000).unwrap();
    store.vault_run_sql_for_tests("DROP TABLE IF EXISTS db_jekt_seen; CREATE TABLE db_jekt_seen (unrelated TEXT);");
    let before = crate::backend::delivered_record::failed_writes();
    seen.taken_at(&claim, 1_001);
    seen.taken_over_relay("agentx", "agenty", "m-2", 1_002);
    assert!(crate::backend::delivered_record::failed_writes() >= before + 2);
}

/// A message waits for a bounded time, and then its sender is told `busy`: an answer that says nothing about the message, so a sender
/// keeps it. Never `delivered`.
#[tokio::test(start_paused = true)]
async fn a_message_that_waited_too_long_is_neither_delivered_nor_given_up() {
    for why in [Wait::Copy, Wait::Store("disk I/O error".into())] {
        let (req, began) = (unproven("agentx", "agenty", "m-1", "lan"), tokio::time::Instant::now());
        let mut patience = Patience::new();
        let answer = loop {
            if let Err(answer) = patience.again(&req, &why).await {
                break answer;
            }
        };
        assert!(began.elapsed() >= LONGEST_WAIT && began.elapsed() < LONGEST_WAIT + READ_AGAIN, "{why:?}");
        assert_eq!((answer["success"].as_bool(), answer["refused_reason"].as_str(), answer["request_id"].as_str()), (Some(false), Some("busy"), Some("m-1")), "{answer}");
        assert!(crate::backend::reactive::is_transient_delivery_error(answer["error"].as_str().unwrap()), "{answer}");
        assert!(!answer.to_string().contains("disk I/O"), "what is wrong on this machine is for its log: {answer}");
    }
    assert!(LONGEST_WAIT > crate::server::reactive::LAN_ENVELOPE_TIMEOUT, "a sender has stopped waiting by then");
}

#[test]
fn another_id_sender_target_or_a_message_with_no_id_is_a_new_message() {
    let store = store();
    let mut seen = delivered_then_restart(&store, unproven("agentx", "agenty", "m-1", "lan"), 1_000);
    for (source, target, msgid) in [("agentx", "agenty", "m-2"), ("agentz", "agenty", "m-1"), ("agentx", "agentz", "m-1")] {
        assert!(!seen.reserve(&mut unproven(source, target, msgid, "lan"), 1_100).unwrap().redelivery, "{source} {target} {msgid}");
    }
    assert!(seen.reserve(&mut unproven("agentx", "agenty", "", "lan"), 1_100).is_none());
}

#[test]
fn a_message_from_this_computer_is_never_dropped_for_its_id() {
    for tier in [None, Some("host"), Some("channel")] {
        let mut seen = Seen::default();
        let mut first = InjectionRequest { delivery_tier: tier.map(str::to_string), ..unproven("agentx", "agenty", "m-1", "lan") };
        assert!(seen.reserve(&mut first, 1_000).is_none(), "{tier:?}");
        assert!(seen.entries.is_empty());
    }
}

#[test]
fn a_message_the_relay_delivered_makes_its_late_copy_over_the_network_a_duplicate() {
    for tier in ["lan", "wan"] {
        let store = store();
        let mut before = after_restart(&store);
        before.taken_over_relay("AgentX", "agenty", "m-1", 1_000);
        // In this process, and after a restart, for as long as a sender holds a message.
        for mut seen in [before, after_restart(&store)] {
            let hours = 1_000 + 3 * 60 * 60;
            assert!(seen.reserve(&mut unproven("agentx", "AgentY", "m-1", tier), hours).is_some_and(|c| c.redelivery), "{tier}");
            assert!(!seen.reserve(&mut unproven("agentx", "agenty", "m-2", tier), hours).unwrap().redelivery, "another message");
            assert!(!seen.reserve(&mut unproven("agentz", "agenty", "m-1", tier), hours).unwrap().redelivery, "another sender");
            let end = 1_000 + DELIVERED_MEMORY_SECS;
            assert!(!seen.reserve(&mut unproven("agentx", "agenty", "m-1", tier), end).unwrap().redelivery, "the memory ends");
        }
    }
}

#[test]
fn a_message_the_relay_delivered_is_remembered_with_no_store_too() {
    let mut seen = Seen::default();
    seen.taken_over_relay("agentx", "agenty", "m-1", 1_000);
    assert!(seen.reserve(&mut unproven("agentx", "agenty", "m-1", "lan"), 1_010).unwrap().redelivery);
}

#[test]
fn a_relay_message_with_no_sender_or_id_makes_no_record() {
    let mut seen = Seen::default();
    seen.taken_over_relay("", "agenty", "m-1", 1_000);
    seen.taken_over_relay("agentx", "agenty", "", 1_000);
    assert!(seen.entries.is_empty());
}

#[test]
fn a_signed_message_delivered_over_the_network_also_makes_its_late_unsigned_copy_a_duplicate() {
    let store = store();
    let first = InjectionRequest { delivery_tier: Some("lan".to_string()), ..signed("agentx", "agenty", "m-1") };
    let mut seen = delivered_then_restart(&store, first, 1_000);
    // The signed record ends with the signature's window; the long one does not.
    let mut late = unproven("agentx", "agenty", "m-1", "lan");
    assert!(seen.reserve(&mut late, 1_000 + WINDOW_SECS + 1).unwrap().redelivery);
}

/// A LAN message from `source` signed afresh, as a sender's resend is.
fn lan_signed(source: &str, target: &str, msgid: &str) -> InjectionRequest {
    InjectionRequest { sig_verified: None, lan_verified: Some(true), delivery_tier: Some("lan".to_string()), ..signed(source, target, msgid) }
}

/// A sender that did not hear how a message ended sends it again, signed afresh, until its hold ends: the copy that comes after the
/// signature's window, and after a restart, is the message delivered before, and is not delivered again (not as verified, and not as
/// a failure).
#[test]
fn a_signed_copy_after_the_signature_window_is_the_message_delivered_before() {
    for tier in ["lan", "wan"] {
        let store = store();
        let first = InjectionRequest { delivery_tier: Some(tier.to_string()), ..lan_signed("sevi", "opaz", "m-1") };
        let mut seen = delivered_then_restart(&store, first, 1_000);
        let hours = 1_000 + 3 * 60 * 60;
        let mut copy = InjectionRequest { delivery_tier: Some(tier.to_string()), ..lan_signed("Sevi", "Opaz", "m-1") };
        assert!(seen.reserve(&mut copy, hours).is_some_and(|c| c.redelivery), "{tier}");
        assert_eq!(copy.lan_verified, Some(true), "the proof it came with is not changed: it is dropped, not delivered as a failure");
        // The same sender's next message is another message.
        let mut next = InjectionRequest { delivery_tier: Some(tier.to_string()), ..lan_signed("sevi", "opaz", "m-2") };
        assert!(seen.reserve(&mut next, hours).is_some_and(|c| c.first && !c.redelivery), "{tier}");
        // Past what a sender holds it, a copy is a new message.
        let mut old = InjectionRequest { delivery_tier: Some(tier.to_string()), ..lan_signed("sevi", "opaz", "m-1") };
        assert!(seen.reserve(&mut old, 1_000 + agentmux_common::jekt_windows::DELIVERED_MEMORY_SECS + 1).is_some_and(|c| c.first), "{tier}");
    }
}

/// The same within the one process, with no restart between.
#[test]
fn a_signed_copy_is_dropped_in_the_same_process_too() {
    let mut seen = Seen::default();
    let claim = seen.reserve(&mut lan_signed("sevi", "opaz", "m-1"), 1_000).unwrap();
    seen.taken_at(&claim, 1_000);
    let mut copy = lan_signed("sevi", "opaz", "m-1");
    // Within the window too: it is dropped, and nothing about it fails.
    assert!(seen.reserve(&mut copy, 1_100).is_some_and(|c| c.redelivery && !c.first));
    assert_eq!(copy.lan_verified, Some(true));
    // After it, a fresh signature is the message again: dropped, as one proof it carries.
    let mut later = lan_signed("sevi", "opaz", "m-1");
    let late = seen.reserve(&mut later, 1_000 + WINDOW_SECS + 1);
    assert!(late.is_some_and(|c| c.redelivery));
    assert_eq!(later.lan_verified, Some(true));
}

/// A sender that restarted before it heard the answer sends the message again a minute later, signed afresh, and with the note in front
/// that it was sent earlier. Its agent has it: it is dropped, here and after a restart of this machine.
#[test]
fn a_proven_message_sent_again_a_minute_later_is_not_shown_twice() {
    for tier in ["lan", "wan"] {
        let copy = |text: String| InjectionRequest { delivery_tier: Some(tier.to_string()), message: text, ..lan_signed("sevi", "opaz", "m-1") };
        let store = store();
        let mut seen = after_restart(&store);
        let claim = seen.reserve(&mut copy("the words".into()), 1_000).unwrap();
        seen.taken_at(&claim, 1_000);
        let note = crate::muxbus::delivery_status::notes::delayed_prefix(Some(0), 600_000);
        assert!(!note.is_empty());
        for mut seen in [seen, after_restart(&store)] {
            for text in ["the words".to_string(), format!("{note}the words")] {
                let mut again = copy(text);
                assert!(seen.reserve(&mut again, 1_099).is_some_and(|c| c.redelivery && !c.first && c.wait.is_none()), "{tier}");
                assert_eq!(again.lan_verified, Some(true), "{tier}: nothing about it fails");
            }
        }
    }
}

/// Delivered without some of its files, a message sent again with them is let in: within the window, after it, and after a restart. Once:
/// the copy after that is dropped, also when the second lacked files too.
#[test]
fn a_message_that_came_without_some_of_its_files_is_let_in_once_more() {
    for second_in_part in [false, true] {
        for later in [1_010, 1_000 + WINDOW_SECS + 1] {
            let store = store();
            let mut seen = after_restart(&store);
            let first = Claim { in_part: true, ..seen.reserve(&mut lan_signed("sevi", "opaz", "m-1"), 1_000).unwrap() };
            seen.taken_at(&first, 1_000);
            assert!(after_restart(&store).reserve(&mut lan_signed("sevi", "opaz", "m-1"), later).unwrap().first, "after a restart");
            let mut again = lan_signed("sevi", "opaz", "m-1");
            let claim = seen.reserve(&mut again, later).unwrap();
            assert!(claim.first && !claim.redelivery && claim.wait.is_none());
            assert_eq!(again.lan_verified, Some(true));
            seen.taken_at(&Claim { in_part: second_in_part, ..claim }, later);
            assert!(seen.reserve(&mut lan_signed("sevi", "opaz", "m-1"), later + 10).unwrap().redelivery);
        }
    }
}

/// A proven message that is being passed on and comes back here does not wait for its own answer.
#[test]
fn a_proven_message_that_comes_back_while_it_is_passed_on_does_not_wait_for_itself() {
    let hopped = |hops| InjectionRequest { forward_hops: hops, ..lan_signed("sevi", "opaz", "m-1") };
    let mut seen = Seen::default();
    let out = seen.reserve(&mut hopped(1), 1_000).unwrap();
    assert_eq!(seen.reserve(&mut hopped(2), 1_000).unwrap().wait, Some(Wait::Copy), "not passed on yet: it can't be that one come back");
    seen.passed_on(&out);
    assert_eq!(seen.reserve(&mut hopped(1), 1_001).unwrap().wait, Some(Wait::Copy), "the sender's own second copy");
    assert!(seen.reserve(&mut hopped(2), 1_001).unwrap().wait.is_none(), "it may be that one come back");
}

/// Two proven copies at the same moment: the second waits for how the first ends. Delivered, it is dropped; failed, it takes its place.
#[test]
fn a_proven_copy_waits_for_the_proven_message_on_its_way() {
    for delivered in [true, false] {
        let mut seen = Seen::default();
        let first = seen.reserve(&mut lan_signed("sevi", "opaz", "m-1"), 1_000).unwrap();
        let mut second = lan_signed("sevi", "opaz", "m-1");
        assert_eq!(seen.reserve(&mut second, 1_000).unwrap().wait, Some(Wait::Copy));
        assert_eq!(second.lan_verified, Some(true), "one that waits is as it was");
        // Other words under its id do not wait for it: they fail at once, as they do after it.
        let mut other = InjectionRequest { message: "other words".into(), ..lan_signed("sevi", "opaz", "m-1") };
        assert!(seen.reserve(&mut other, 1_000).is_some_and(|c| c.wait.is_none() && !c.redelivery && !c.first));
        assert_eq!(other.lan_verified, Some(false));
        if delivered {
            seen.taken_at(&first, 1_001);
            assert!(seen.reserve(&mut second, 1_002).unwrap().redelivery);
        } else {
            seen.release(&first);
            assert!(seen.reserve(&mut second, 1_002).is_some_and(|c| c.first && c.wait.is_none()));
        }
        assert_eq!(second.lan_verified, Some(true));
    }
}

/// The id is the sender's to choose: other words under the id of a message delivered before are another message, delivered as it is (the
/// lead's record of a message that waits on the person sees two under one id), not dropped as that one. The same words stay a copy.
#[test]
fn other_words_under_the_id_of_a_delivered_message_are_another_message() {
    for tier in ["lan", "wan"] {
        let with = |words: &str| InjectionRequest { delivery_tier: Some(tier.to_string()), message: words.to_string(), ..lan_signed("sevi", "opaz", "m-1") };
        let store = store();
        let mut seen = delivered_then_restart(&store, with("the first words"), 1_000);
        let later = 1_000 + WINDOW_SECS + 1;
        assert!(seen.reserve(&mut with("the first words"), later).is_some_and(|c| c.redelivery), "{tier}: the same words are a copy");
        let other = seen.reserve(&mut with("other words"), later).unwrap();
        assert!(other.first && !other.redelivery, "{tier}: other words are delivered");
        // Once delivered, the other words are remembered under the id too, apart from the first.
        seen.taken_at(&other, later);
        assert!(seen.reserve(&mut with("other words"), later + WINDOW_SECS + 1).is_some_and(|c| c.redelivery), "{tier}");
        assert!(seen.reserve(&mut with("the first words"), later + WINDOW_SECS + 1).is_some_and(|c| c.redelivery), "{tier}");
        // In the same process, with no restart between.
        let mut same = Seen::default();
        let claim = same.reserve(&mut with("the first words"), 1_000).unwrap();
        same.taken_at(&claim, 1_000);
        let other = same.reserve(&mut with("other words"), later).unwrap();
        assert!(other.first && !other.redelivery, "{tier}");
        same.taken_at(&other, later);
        let after = later + WINDOW_SECS + 1;
        assert!(same.reserve(&mut with("the first words"), after).is_some_and(|c| c.redelivery), "{tier}");
        assert!(same.reserve(&mut with("other words"), after).is_some_and(|c| c.redelivery), "{tier}");
    }
}

/// A sender's own hold sends a message again with the note that it was sent earlier in front of its words (`peer_hold::late_message`): the
/// words are the same, so the late resend is a copy of the message delivered, never a second delivery.
#[test]
fn a_late_resend_with_the_delay_note_in_front_is_a_copy_of_the_message_delivered() {
    let with = |words: String| InjectionRequest { delivery_tier: Some("lan".to_string()), message: words, ..lan_signed("sevi", "opaz", "m-1") };
    let store = store();
    let mut seen = delivered_then_restart(&store, with("the words as written".to_string()), 1_000);
    let (sent_ms, now_ms) = (1_000_000, 1_000_000 + 3 * 60 * 60 * 1000);
    let note = crate::muxbus::delivery_status::notes::delayed_prefix(Some(sent_ms), now_ms);
    assert!(note.starts_with("(sent "), "{note}");
    let later = 1_000 + WINDOW_SECS + 1;
    assert!(seen.reserve(&mut with(format!("{note}the words as written")), later).is_some_and(|c| c.redelivery), "the note is not part of the words");
    assert!(seen.reserve(&mut with(format!("{note}other words")), later).is_some_and(|c| c.first && !c.redelivery), "other words are still other words");
}

/// A delivery recorded before the words were kept cannot say what was said: it stays a record of the id alone until it ends.
#[test]
fn a_record_made_before_the_words_were_kept_still_drops_a_copy_under_its_id() {
    let store = store();
    store.jekt_seen_record("^sevi", "opaz", "m-1", 1_000 + agentmux_common::jekt_windows::DELIVERED_MEMORY_SECS, 1_000).unwrap();
    let mut seen = after_restart(&store);
    let mut copy = InjectionRequest { message: "any words".to_string(), ..lan_signed("sevi", "opaz", "m-1") };
    assert!(seen.reserve(&mut copy, 1_000 + WINDOW_SECS + 1).is_some_and(|c| c.redelivery));
}

/// A copy nobody could prove, delivered under an id, does not make the real signed message a copy of it.
#[test]
fn an_unproven_delivery_never_makes_a_later_signed_message_a_copy() {
    let store = store();
    let mut seen = delivered_then_restart(&store, unproven("sevi", "opaz", "m-1", "lan"), 1_000);
    let mut real = lan_signed("sevi", "opaz", "m-1");
    let claim = seen.reserve(&mut real, 1_000 + WINDOW_SECS + 1).unwrap();
    assert!(claim.first && !claim.redelivery);
    assert_eq!(real.lan_verified, Some(true));
}

/// A host message (an agent of this computer) is never kept for as long: only a network message is.
#[test]
fn a_signed_host_message_is_not_dropped_for_its_id_after_the_window() {
    let store = store();
    let mut seen = delivered_then_restart(&store, signed("agentx", "agenty", "m-1"), 1_000);
    let mut again = signed("agentx", "agenty", "m-1");
    assert!(seen.reserve(&mut again, 1_000 + WINDOW_SECS + 1).unwrap().first);
}

#[test]
fn a_copy_nobody_could_prove_never_changes_what_a_proven_message_is() {
    // A forged copy delivered under the same id leaves the real, signed message as it is: the two are kept apart.
    let store = store();
    let mut seen = delivered_then_restart(&store, unproven("agentx", "agenty", "m-1", "lan"), 1_000);
    let mut real = InjectionRequest { delivery_tier: Some("lan".to_string()), ..signed("agentx", "agenty", "m-1") };
    let claim = seen.reserve(&mut real, 1_001).unwrap();
    assert!(claim.first && !claim.redelivery);
    assert_eq!(real.sig_verified, Some(true));
}

#[test]
fn a_full_memory_claims_nothing_for_an_unproven_message_and_fails_nothing() {
    let mut seen = Seen::default();
    for i in 0..MAX_ENTRIES {
        seen.reserve(&mut signed("agentx", "agenty", &format!("m-{i}")), 1_000);
    }
    let mut new = unproven("agentx", "agenty", "m-new", "lan");
    assert!(seen.reserve(&mut new, 1_001).is_none());
    assert_eq!(new.sig_verified, None);
    assert_eq!(seen.entries.len(), MAX_ENTRIES);
}

#[test]
fn the_answer_to_a_copy_is_delivered_and_names_its_id() {
    let answer = crate::server::reactive::already_delivered(&unproven("agentx", "agenty", "m-1", "lan"));
    assert_eq!((answer["success"].as_bool(), answer["request_id"].as_str(), answer["duplicate"].as_bool()), (Some(true), Some("m-1"), Some(true)));
}
