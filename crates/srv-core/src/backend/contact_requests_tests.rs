// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::sync::LazyLock;

use ed25519_dalek::{Signer, SigningKey};
use jekt_core::cert;
use jekt_core::contact::{self, Contact, ContactType, Introduction, RECIPIENT};
use jekt_core::envelope::{self, Envelope, Kind, Recipient, Sender};
use jekt_core::seal::{seal_key_of, secret_of};
use jekt_core::{keys, Refusal};

use super::{is_contact_request, is_relay_address, receive, Lobby};
use crate::backend::jekt_v2::{self, Expect, Inbound, Outgoing, SealTo, Terms, PREFIX};
use crate::backend::reactive::{Handler, InjectionRequest};
use crate::backend::storage::contact_lobby::{Acceptance, Filing, NewInvitation, KEEP_SECS, MAX_NEW_SENDERS_PER_HOUR, MAX_WAITING};
use crate::backend::storage::store::Store;
use crate::backend::vault::seal;

const NOW: i64 = 1_790_000_000;
const HERE: &str = "abcdefghijklmnopqrstuvwxy2";

/// This machine's instance key, which a request is sealed to.
static INSTALL: LazyLock<SigningKey> = LazyLock::new(|| SigningKey::from_bytes(&[251; 32]));
static SECRET: LazyLock<[u8; 32]> = LazyLock::new(|| secret_of(&INSTALL));

fn introduction() -> Introduction {
    Introduction { name: "Dana".to_string(), intro: "We met at the meetup.".to_string(), seal_key: None }
}

/// Someone this machine has never heard of: an instance and one agent on it.
struct Stranger {
    instance: SigningKey,
    agent: SigningKey,
}

/// What a request is made with.
#[derive(Default)]
struct With<'a> {
    stamp_bits: Option<u32>,
    secret: Option<&'a str>,
}

impl Stranger {
    fn new(seed: u8) -> Stranger {
        Stranger { instance: SigningKey::from_bytes(&[seed; 32]), agent: SigningKey::from_bytes(&[seed.wrapping_add(100); 32]) }
    }

    fn instance_key(&self) -> String {
        keys::b64url(&self.instance.verifying_key().to_bytes())
    }

    fn envelope(&self, id: &str, created: i64) -> Envelope {
        let from = Sender {
            agent: "dana".to_string(),
            key: keys::key_id(&self.agent.verifying_key().to_bytes()),
            instance: keys::instance_id(&self.instance.verifying_key().to_bytes()),
        };
        let to = Recipient { agent: RECIPIENT.to_string(), instance: Some(HERE.to_string()) };
        let mut env = Envelope::new(id, from, to, created, Kind::Info, "");
        env.contact = Some(Contact { kind: ContactType::Request, instance_key: self.instance_key(), request: None, invite: None, stamp: None });
        env.crit = Some(vec!["contact".to_string()]);
        introduction().seal_into(&mut env, &seal_key_of(&INSTALL.verifying_key())).unwrap();
        env
    }

    /// The message as it arrives.
    fn request(&self, id: &str, now: i64, with: With<'_>) -> String {
        let mut env = self.envelope(id, now);
        if let Some(bits) = with.stamp_bits {
            let stamp = contact::make_stamp(HERE, &env.from.key, id, now, bits);
            env.contact.as_mut().unwrap().stamp = stamp;
        }
        if let Some(secret) = with.secret {
            let key = contact::invitation_key(&keys::b64url_decode(secret).unwrap()).unwrap();
            let proof = contact::invitation_proof(&key, &env.to_value());
            env.contact.as_mut().unwrap().invite = proof;
        }
        self.wire(&env)
    }

    fn wire(&self, env: &Envelope) -> String {
        let mut wire = envelope::sign(env, &self.agent).unwrap().to_value();
        wire["cert"] = cert::make_cert(&self.instance, &env.from.agent, &self.agent.verifying_key().to_bytes(), env.created).to_value();
        format!("{PREFIX}{wire}")
    }

    /// The message with `body` in the clear, signed again: what a sender that breaks the rules can put on the wire.
    fn wire_in_the_clear(&self, env: &Envelope, body: &str) -> String {
        let mut wire: serde_json::Value = serde_json::from_str(self.wire(env).strip_prefix(PREFIX).unwrap()).unwrap();
        wire["envelope"]["body"] = serde_json::json!({ "text": body });
        let signed = envelope::signed_bytes(&wire["envelope"]).unwrap();
        wire["sig"]["sig"] = serde_json::json!(keys::b64url(&self.agent.sign(&signed).to_bytes()));
        format!("{PREFIX}{wire}")
    }
}

fn store() -> Store {
    let store = Store::open_in_memory().unwrap();
    store.apply_identity_schema_for_tests().unwrap();
    store
}

fn lobby(vault: &seal::Key, now: i64) -> Lobby<'_> {
    Lobby { open: true, instance: HERE, stamp_bits: 0, now, window_secs: 300, vault, secret: &SECRET }
}

fn take(store: &Store, message: &str, now: i64) -> Result<Filing, Refusal> {
    receive(store, message, &lobby(&seal::test_key(), now)).unwrap()
}

fn invite(store: &Store, expires_at: i64) -> (String, String) {
    let scope = vec!["front".to_string()];
    store.contact_invitation_create(&seal::test_key(), &NewInvitation { label: "for Dana", scope: &scope, ceiling: "coord", expires_at }).unwrap()
}

#[test]
fn a_request_is_filed_for_the_person() {
    let store = store();
    let dana = Stranger::new(1);
    let filed = take(&store, &dana.request("req-0000001", NOW, With::default()), NOW).unwrap();
    assert!(matches!(filed, Filing::Filed(_)));
    let waiting = store.contact_requests(NOW).unwrap();
    assert_eq!(waiting.len(), 1);
    assert_eq!(waiting[0].name, "Dana");
    assert_eq!(waiting[0].intro, "We met at the meetup.");
    assert_eq!(waiting[0].instance_key, dana.instance_key());
    assert_eq!(waiting[0].invitation, None);
}

#[test]
fn a_contact_request_is_never_a_message_to_an_agent() {
    let dana = Stranger::new(1);
    let message = dana.request("req-0000001", NOW, With::default());
    let public = dana.agent.verifying_key().to_bytes();
    // With the sender's key and without it, addressed as the transport says or not: nothing is shown.
    for key in [Some(&public[..]), None] {
        for target in [RECIPIENT, "front"] {
            let expect = Expect { msgid: "req-0000001", source: "dana", target, key, now: NOW, window_secs: 300, quote_tie: None, seal_secret: None };
            assert_eq!(jekt_v2::open(&message, &expect), Inbound::Refused(Refusal::UnknownRecipient), "{target}");
        }
    }
    // Nor does a `contact` member that breaks the rules get through as something else.
    let mut wire: serde_json::Value = serde_json::from_str(message.strip_prefix(PREFIX).unwrap()).unwrap();
    wire["envelope"]["contact"] = serde_json::json!("hello");
    let expect = Expect { msgid: "req-0000001", source: "dana", target: "front", key: None, now: NOW, window_secs: 300, quote_tie: None, seal_secret: None };
    assert_eq!(jekt_v2::open(&format!("{PREFIX}{wire}"), &expect), Inbound::Refused(Refusal::UnknownRecipient));
}

#[test]
fn a_closed_lobby_takes_nothing() {
    let store = store();
    let vault = seal::test_key();
    let message = Stranger::new(1).request("req-0000001", NOW, With::default());
    let closed = Lobby { open: false, ..lobby(&vault, NOW) };
    assert_eq!(receive(&store, &message, &closed).unwrap(), Err(Refusal::UnknownRecipient));
    assert!(store.contact_requests(NOW).unwrap().is_empty());
}

#[test]
fn a_request_over_the_size_bound_or_with_other_keys_is_refused() {
    let store = store();
    let dana = Stranger::new(1);
    let long = format!("{}{}", dana.request("req-0000001", NOW, With::default()), " ".repeat(contact::MAX_REQUEST_BYTES));
    assert_eq!(take(&store, &long, NOW), Err(Refusal::Malformed));
    let env = dana.envelope("req-0000002", NOW);
    let mut wire: serde_json::Value = serde_json::from_str(dana.wire(&env).strip_prefix(PREFIX).unwrap()).unwrap();
    wire.as_object_mut().unwrap().remove("cert");
    assert_eq!(take(&store, &format!("{PREFIX}{wire}"), NOW), Err(Refusal::NotCertified));
    assert!(store.contact_requests(NOW).unwrap().is_empty());
}

#[test]
fn a_name_and_introduction_travel_sealed_to_this_install() {
    let store = store();
    let (_, secret) = invite(&store, NOW + 3600);
    let dana = Stranger::new(1);
    let request = dana.request("req-0000001", NOW, With { secret: Some(&secret), ..With::default() });
    assert!(!request.contains("Dana") && !request.contains("meetup"), "a carrier reads neither");
    // In the open, or sealed to a key that is not this install's, nothing is filed and no invitation is used.
    let plain = dana.wire_in_the_clear(&dana.envelope("req-0000002", NOW), "Dana");
    assert_eq!(take(&store, &plain, NOW), Err(Refusal::Malformed));
    let vault = seal::test_key();
    let elsewhere = secret_of(&SigningKey::from_bytes(&[9; 32]));
    let other = Lobby { secret: &elsewhere, ..lobby(&vault, NOW) };
    assert_eq!(receive(&store, &request, &other).unwrap(), Err(Refusal::Malformed));
    assert!(store.contact_requests(NOW).unwrap().is_empty());
    assert!(matches!(take(&store, &request, NOW), Ok(Filing::Filed(_))));
    assert!(store.contact_requests(NOW).unwrap()[0].invitation.is_some());
}

#[test]
fn without_the_stamp_asked_for_nothing_is_filed() {
    let store = store();
    let vault = seal::test_key();
    let dana = Stranger::new(1);
    let asking = Lobby { stamp_bits: 8, ..lobby(&vault, NOW) };
    let bare = dana.request("req-0000001", NOW, With::default());
    assert_eq!(receive(&store, &bare, &asking).unwrap(), Err(Refusal::NotPermitted));
    let stamped = dana.request("req-0000002", NOW, With { stamp_bits: Some(8), ..With::default() });
    assert!(matches!(receive(&store, &stamped, &asking).unwrap(), Ok(Filing::Filed(_))));
}

#[test]
fn an_invitation_is_used_once() {
    let store = store();
    let vault = seal::test_key();
    let (id, secret) = invite(&store, NOW + 3600);
    let asking = Lobby { stamp_bits: 8, ..lobby(&vault, NOW) };
    let first = Stranger::new(1).request("req-0000001", NOW, With { secret: Some(&secret), ..With::default() });
    assert!(matches!(receive(&store, &first, &asking).unwrap(), Ok(Filing::Filed(_))));
    assert_eq!(store.contact_requests(NOW).unwrap()[0].invitation.as_deref(), Some(id.as_str()));
    // A second holder of the secret is a stranger like any other.
    let second = Stranger::new(2).request("req-0000002", NOW, With { secret: Some(&secret), ..With::default() });
    assert_eq!(receive(&store, &second, &asking).unwrap(), Err(Refusal::NotPermitted));
}

#[test]
fn an_expired_or_revoked_invitation_proves_nothing() {
    let store = store();
    let (_, expired) = invite(&store, NOW);
    let (revoked_id, revoked) = invite(&store, NOW + 3600);
    assert!(store.contact_invitation_revoke(&revoked_id, NOW).unwrap());
    for (n, secret) in [expired, revoked].iter().enumerate() {
        let message = Stranger::new(n as u8 + 1).request("req-0000001", NOW, With { secret: Some(secret), ..With::default() });
        assert!(matches!(take(&store, &message, NOW), Ok(Filing::Filed(_))));
    }
    assert!(store.contact_requests(NOW).unwrap().iter().all(|r| r.invitation.is_none()));
}

#[test]
fn past_five_wrong_proofs_a_sender_s_proofs_are_not_looked_at() {
    let store = store();
    let (_, secret) = invite(&store, NOW + 3600);
    let wrong = keys::b64url(&[9; 16]);
    let dana = Stranger::new(1);
    for n in 0..5 {
        let message = dana.request(&format!("req-000000{n}"), NOW, With { secret: Some(&wrong), ..With::default() });
        take(&store, &message, NOW).unwrap();
    }
    // The five that are waiting are set aside, so that the sender's own limit is not what stops the sixth.
    for request in store.contact_requests(NOW).unwrap() {
        store.contact_ignore(request.id).unwrap();
    }
    let right = dana.request("req-0000009", NOW, With { secret: Some(&secret), ..With::default() });
    take(&store, &right, NOW).unwrap();
    assert_eq!(store.contact_requests(NOW).unwrap()[0].invitation, None);
    // And the invitation is still there for someone else.
    let other = Stranger::new(2).request("req-0000001", NOW, With { secret: Some(&secret), ..With::default() });
    take(&store, &other, NOW).unwrap();
    assert!(store.contact_requests(NOW).unwrap()[0].invitation.is_some());
}

#[test]
fn the_invitation_s_secret_and_key_are_not_stored_in_the_clear() {
    let store = store();
    let (_, secret) = invite(&store, NOW + 3600);
    let secret = keys::b64url_decode(&secret).unwrap();
    let key = contact::invitation_key(&secret).unwrap();
    let conn = store.hold_for_tests();
    let row: Vec<u8> = conn.query_row("SELECT sealed FROM db_contact_invitation", [], |r| r.get(0)).unwrap();
    for plain in [&secret[..], &key[..]] {
        assert!(!row.windows(plain.len()).any(|w| w == plain));
    }
}

#[test]
fn a_copy_is_not_filed_again_even_after_the_person_set_it_aside() {
    let store = store();
    let message = Stranger::new(1).request("req-0000001", NOW, With::default());
    let Ok(Filing::Filed(id)) = take(&store, &message, NOW) else { panic!("filed") };
    assert_eq!(take(&store, &message, NOW), Ok(Filing::Copy));
    assert!(store.contact_ignore(id).unwrap());
    assert_eq!(take(&store, &message, NOW), Ok(Filing::Copy));
    assert!(store.contact_requests(NOW).unwrap().is_empty());
}

#[test]
fn a_blocked_sender_is_dropped_and_what_waited_goes() {
    let store = store();
    let dana = Stranger::new(1);
    take(&store, &dana.request("req-0000001", NOW, With::default()), NOW).unwrap();
    store.contact_block(&dana.instance_key(), NOW).unwrap();
    assert!(store.contact_requests(NOW).unwrap().is_empty());
    assert_eq!(take(&store, &dana.request("req-0000002", NOW, With::default()), NOW), Ok(Filing::Blocked));
    assert!(store.contact_unblock(&dana.instance_key()).unwrap());
    assert!(matches!(take(&store, &dana.request("req-0000003", NOW, With::default()), NOW), Ok(Filing::Filed(_))));
}

#[test]
fn a_sender_has_at_most_five_waiting() {
    let store = store();
    let dana = Stranger::new(1);
    for n in 0..5 {
        assert!(matches!(take(&store, &dana.request(&format!("req-000000{n}"), NOW, With::default()), NOW), Ok(Filing::Filed(_))));
    }
    assert_eq!(take(&store, &dana.request("req-0000005", NOW, With::default()), NOW), Ok(Filing::Limit));
}

#[test]
fn twenty_new_senders_an_hour_and_an_invited_one_still_gets_in() {
    let store = store();
    let (_, secret) = invite(&store, NOW + 7200);
    for n in 0..MAX_NEW_SENDERS_PER_HOUR as u8 {
        assert!(matches!(take(&store, &Stranger::new(n + 1).request("req-0000001", NOW, With::default()), NOW), Ok(Filing::Filed(_))));
    }
    assert_eq!(take(&store, &Stranger::new(50).request("req-0000001", NOW, With::default()), NOW), Ok(Filing::Limit));
    let invited = Stranger::new(51).request("req-0000001", NOW, With { secret: Some(&secret), ..With::default() });
    assert!(matches!(take(&store, &invited, NOW), Ok(Filing::Filed(_))));
    // A sender heard from already is not new, and an hour later new ones are taken again.
    assert!(matches!(take(&store, &Stranger::new(1).request("req-0000002", NOW, With::default()), NOW), Ok(Filing::Filed(_))));
    let later = NOW + 3600;
    assert!(matches!(take(&store, &Stranger::new(50).request("req-0000002", later, With::default()), later), Ok(Filing::Filed(_))));
}

#[test]
fn a_full_lobby_drops_the_oldest_that_proved_no_invitation() {
    let store = store();
    let (invitation, secret) = invite(&store, NOW + KEEP_SECS);
    let first = Stranger::new(200).request("req-0000001", NOW, With { secret: Some(&secret), ..With::default() });
    take(&store, &first, NOW).unwrap();
    // Forty senders, twenty an hour, five each: with the invited one, one more than the lobby holds.
    for seed in 1..=40u8 {
        let now = NOW + 1 + i64::from((seed - 1) / 20) * 3600;
        let who = Stranger::new(seed);
        for n in 0..5 {
            assert!(matches!(take(&store, &who.request(&format!("req-000000{n}"), now, With::default()), now), Ok(Filing::Filed(_))));
        }
    }
    let now = NOW + 1 + 3600;
    let waiting = store.contact_requests(now).unwrap();
    assert_eq!(waiting.len() as i64, MAX_WAITING);
    assert_eq!(waiting[0].invitation.as_deref(), Some(invitation.as_str()), "the invited one is kept, and first");
    let oldest = Stranger::new(1).instance_key();
    assert_eq!(waiting.iter().filter(|r| r.instance_key == oldest).count(), 4);
}

#[test]
fn a_request_waits_fourteen_days() {
    let store = store();
    take(&store, &Stranger::new(1).request("req-0000001", NOW, With::default()), NOW).unwrap();
    assert_eq!(store.contact_requests(NOW + KEEP_SECS - 1).unwrap().len(), 1);
    assert!(store.contact_requests(NOW + KEEP_SECS).unwrap().is_empty());
}

fn accept(store: &Store, request_id: i64, name: &str, expires_at: Option<i64>) -> Option<crate::backend::storage::contact_lobby::Contact> {
    let scope = vec!["front".to_string()];
    let agents = vec!["AgentY".to_string(), "Front Desk".to_string()];
    store.contact_accept(&Acceptance { request_id, name, scope: &scope, ceiling: "coord", expires_at, agent_names: &agents }, NOW).unwrap()
}

fn filed(store: &Store, who: &Stranger, id: &str) -> i64 {
    match take(store, &who.request(id, NOW, With::default()), NOW) {
        Ok(Filing::Filed(row)) => row,
        other => panic!("not filed: {other:?}"),
    }
}

#[test]
fn accepting_makes_a_contact_of_the_instance_and_clears_what_waited_from_it() {
    let store = store();
    let dana = Stranger::new(1);
    let first = filed(&store, &dana, "req-0000001");
    filed(&store, &dana, "req-0000002");
    let contact = accept(&store, first, " Dana ", None).unwrap();
    assert_eq!((contact.name.as_str(), contact.instance_key.clone()), ("Dana", dana.instance_key()));
    // What an answer needs is kept with the contact: which request, and which agent of theirs.
    assert_eq!((contact.request.as_str(), contact.agent.as_str(), contact.seal_key.as_deref()), ("req-0000001", "dana", None));
    assert!(store.contact_requests(NOW).unwrap().is_empty());
    assert_eq!(store.contacts(NOW).unwrap(), vec![contact]);
    assert_eq!(accept(&store, first, "Dana", None), None, "it is not waiting any more");
}

#[test]
fn a_second_contact_of_the_same_name_gets_its_instance_s_short_id() {
    let store = store();
    let first = filed(&store, &Stranger::new(1), "req-0000001");
    accept(&store, first, "Dana", None).unwrap();
    let second = filed(&store, &Stranger::new(2), "req-0000001");
    let contact = accept(&store, second, "dana", None).unwrap();
    assert_eq!(contact.name, format!("dana ({})", &contact.instance[..6]));
}

#[test]
fn a_stranger_is_never_saved_under_an_agent_s_name() {
    let store = store();
    let chosen = ["AgentY", "agenty", "  AGENTY  ", "Agent\u{200C}Y", "\u{200B}AgentY\u{FEFF}", "front   desk", "Front\u{00A0}Desk"];
    for (seed, name) in (1u8..).zip(chosen) {
        let row = filed(&store, &Stranger::new(seed), "req-0000001");
        let contact = accept(&store, row, name, None).unwrap();
        assert_eq!(contact.name, format!("{} ({})", name.trim(), &contact.instance[..6]), "{name:?}");
    }
    let row = filed(&store, &Stranger::new(20), "req-0000001");
    assert_eq!(accept(&store, row, "Agent Yu", None).unwrap().name, "Agent Yu");
}

#[test]
fn a_contact_ends_when_it_expires_is_revoked_or_is_blocked() {
    let store = store();
    let expiring = filed(&store, &Stranger::new(1), "req-0000001");
    accept(&store, expiring, "A", Some(NOW + 10)).unwrap();
    let revoked = Stranger::new(2);
    let row = filed(&store, &revoked, "req-0000001");
    accept(&store, row, "B", None).unwrap();
    let blocked = Stranger::new(3);
    let row = filed(&store, &blocked, "req-0000001");
    accept(&store, row, "C", None).unwrap();
    assert_eq!(store.contacts(NOW).unwrap().len(), 3);
    assert!(store.contact_revoke(&revoked.instance_key()).unwrap());
    store.contact_block(&blocked.instance_key(), NOW).unwrap();
    assert!(store.contacts(NOW + 10).unwrap().is_empty());
    assert_eq!(store.contact_blocked().unwrap(), vec![(blocked.instance_key(), NOW)]);
}

#[test]
fn a_contact_needs_a_name_an_agent_and_a_ceiling_of_info_or_coord() {
    let store = store();
    let row = filed(&store, &Stranger::new(1), "req-0000001");
    let scope = vec!["front".to_string()];
    for choice in [
        Acceptance { request_id: row, name: "  ", scope: &scope, ceiling: "coord", expires_at: None, agent_names: &[] },
        Acceptance { request_id: row, name: "Dana", scope: &[], ceiling: "coord", expires_at: None, agent_names: &[] },
        Acceptance { request_id: row, name: "Dana", scope: &scope, ceiling: "sensitive", expires_at: None, agent_names: &[] },
    ] {
        assert!(store.contact_accept(&choice, NOW).is_err());
    }
    assert_eq!(store.contact_requests(NOW).unwrap().len(), 1);
}

/// The ways a request could be put to delivery: as it travels, the version 1 way (no mark), and with words around it.
fn carried(request: &str) -> [String; 4] {
    let bare = request.strip_prefix(PREFIX).unwrap();
    [request.to_string(), bare.to_string(), format!("  {bare}"), format!("{request} please read")]
}

#[tokio::test]
async fn delivery_refuses_a_contact_request_however_it_is_carried() {
    let sent = std::sync::Arc::new(std::sync::Mutex::new(Vec::<Vec<u8>>::new()));
    let seen = sent.clone();
    let mut handler = Handler::new();
    handler.set_input_sender(std::sync::Arc::new(move |_block: &str, data: &[u8]| {
        seen.lock().unwrap().push(data.to_vec());
        Ok(())
    }));
    handler.register_agent_with_nonce("claude", "block1", None, 0, Some("front")).unwrap();
    let request = Stranger::new(1).request("req-0000001", NOW, With::default());
    for message in carried(&request) {
        assert!(is_contact_request(&message), "{message}");
        let answer = handler.inject_message(InjectionRequest { target_agent: "front".to_string(), message, ..Default::default() });
        assert!(!answer.success);
        assert_eq!(answer.error.as_deref(), Some("unknown_recipient"));
    }
    assert!(sent.lock().unwrap().is_empty(), "nothing was written to the agent");
    // An ordinary message to the same agent is delivered, so the refusals above are about what they carried.
    let answer = handler.inject_message(InjectionRequest { target_agent: "front".to_string(), message: "hello".to_string(), ..Default::default() });
    assert!(answer.success, "{:?}", answer.error);
}

#[test]
fn only_the_relay_s_own_addresses_are_sent_to() {
    assert!(is_relay_address(&keys::b64url(&[7; 16])));
    for other in ["", "http://127.0.0.1/", "127.0.0.1:8080", "https://x.example/", "file:///etc/passwd", r"\\.\pipe\x", "/tmp/x", "aaaaaaaaaaaaaaaaaaaaa.", "aaaaaaaaaaaaaaaaaaaaaaa"] {
        assert!(!is_relay_address(other), "{other}");
    }
}

#[test]
fn an_ordinary_message_is_not_taken_for_a_request() {
    for text in ["hello", "{\"a\":1}", "amx-jekt-v2:{}", "the field is \"contact\"", "{\"envelope\":{\"body\":{\"text\":\"contact\"}}}", "{ not json"] {
        assert!(!is_contact_request(text), "{text}");
    }
}

#[test]
fn a_request_sealed_inside_an_ordinary_message_is_refused_when_it_is_opened() {
    let request = Stranger::new(1).request("req-0000001", NOW, With::default());
    let sender = [7u8; 32];
    let recipient = [11u8; 32];
    let public = |seed: &[u8; 32]| SigningKey::from_bytes(seed).verifying_key().to_bytes();
    let out = Outgoing { msgid: "1796000000000-42-0", source: "beeb", target: "front", instance_id: HERE, created: NOW, text: &request, priority: None, terms: Terms::default(), in_reply_to: None };
    let wire = jekt_v2::wrap_sealed(&out, &sender, Some(&SealTo { instance: HERE.to_string(), public: public(&recipient) })).unwrap();
    assert!(jekt_v2::is_sealed(&wire));
    let secret = jekt_v2::seal_secret_of(&recipient);
    let sender_public = public(&sender);
    for key in [Some(&sender_public[..]), None] {
        let expect = Expect { msgid: "1796000000000-42-0", source: "beeb", target: "front", key, now: NOW + 5, window_secs: 600, quote_tie: None, seal_secret: Some(&secret) };
        assert_eq!(jekt_v2::open(&wire, &expect), Inbound::Refused(Refusal::UnknownRecipient));
    }
}
