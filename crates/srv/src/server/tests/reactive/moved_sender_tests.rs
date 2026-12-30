// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A sender that moved to another computer, through the same steps a LAN request takes here.

use std::sync::Arc;

use agentmux_common::jekt_files::{bind_msgid, JektFile};
use agentmux_common::jekt_sign::{generate_lan_keypair, sign_lan_jekt};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::backend::storage::lan_peer_pin_installs::PinInstall;
use crate::server::lan_gate::test_support::peer_id;
use crate::server::reactive::deliver;
use crate::server::tests::test_state;

const WORDS: &str = "back at work";
const NOTES: &[u8] = b"notes from the other computer";

/// This computer after `name` was here: its definition and local signing key are still on file, and its LAN key is
/// pinned and bound to the paired install it now runs on.
struct Rig {
    state: AppState,
    name: &'static str,
    uid: String,
    lead: String,
    install: String,
    private: [u8; 32],
    public: [u8; 32],
    _shared: tempfile::TempDir,
}

fn define(state: &AppState, uid: &str, slug: &str, name: &str) {
    let mut def = test_agent_def(uid, name, "claude", "host", 1, "");
    def.slug = slug.to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
}

fn mark(state: &AppState, uid: &str, mark_state: &str) {
    let mark = Handover { state: mark_state.into(), to: "Annex".into(), at_ms: 1, manifest_hash: "h".into() };
    state.mstore.agent_handover_set(uid, Some(&mark)).unwrap();
}

/// A rig whose agent is defined here and carries no mark.
fn lived_here(name: &'static str) -> Rig {
    let state = test_state();
    let shared = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(crate::registry::DefinitionStore::open(shared.path().join("definitions")).unwrap()));
    let uid = format!("uid-{name}");
    define(&state, &uid, name, name);
    state.mstore.agent_jekt_key_ensure(name).unwrap();
    let (public, private) = generate_lan_keypair([11u8; 32]);
    state.mstore.lan_peer_pubkey_pin_get_or_set(name, &BASE64.encode(public)).unwrap();
    let install = peer_id(&state);
    let lead = format!("lead-of-{name}");
    state.reactive_handler.register_agent(&lead, &format!("block-{lead}"), None).unwrap();
    let rig = Rig { state, name, uid, lead, install, private, public, _shared: shared };
    rig.bind(&rig.install);
    rig.state.lan_discovery.seed_lan_pubkey_with_cert_for_test(name, public.to_vec(), None);
    rig
}

fn moved(name: &'static str) -> Rig {
    let rig = lived_here(name);
    mark(&rig.state, &rig.uid, Handover::MOVED);
    rig
}

impl Rig {
    fn bind(&self, install: &str) {
        let to = PinInstall { instance_id: install.to_string(), host_hint: "peer".into() };
        assert!(self.state.mstore.lan_pin_bind(self.name, &BASE64.encode(self.public), &to, agentmux_common::time::now_secs()).unwrap());
    }

    /// What the agent sends from its new computer: a LAN signature that holds, and a local signature made with the key
    /// it has there, which is not the one on file here.
    fn request(&self, msgid: &str) -> InjectionRequest {
        self.request_saying(msgid, WORDS)
    }

    fn request_saying(&self, msgid: &str, words: &str) -> InjectionRequest {
        let ts = agentmux_common::time::now_secs();
        InjectionRequest {
            target_agent: self.lead.clone(),
            message: words.into(),
            source_agent: Some(self.name.into()),
            request_id: Some(msgid.into()),
            ts_secs: Some(ts),
            lan_sig: sign_lan_jekt(&self.private, msgid, self.name, &self.lead, ts, words),
            jekt_sig: Some("made with another key".into()),
            delivery_tier: Some("lan".into()),
            lan_origin: LanOrigin::Install(self.install.clone()),
            ..Default::default()
        }
    }

    /// The two verdicts after the real admission steps: (LAN, local key).
    async fn admitted(&self, auth_via: ReactiveAuthVia, mut req: InjectionRequest) -> (Option<bool>, Option<bool>) {
        let claim = crate::server::reactive::admit(&self.state, auth_via, "", &mut req).await;
        assert!(claim.is_ok(), "admitted: {:?}", claim.err());
        (req.lan_verified, req.sig_verified)
    }

    async fn by_lan(&self, msgid: &str) -> (Option<bool>, Option<bool>) {
        self.admitted(ReactiveAuthVia::LanKey, self.request(msgid)).await
    }

    /// The answer of the files route to the same message with one file.
    async fn files_answer(&self, msgid: &str) -> String {
        let files = vec![JektFile { sha256: hex::encode(<sha2::Sha256 as sha2::Digest>::digest(NOTES)), name: "notes.txt".into(), size: NOTES.len() as u64 }];
        let mut req = self.request(&bind_msgid(msgid, &files));
        req.files = Some(files);
        let mut reader = NOTES;
        crate::server::jekt_files::receive(&self.state, ReactiveAuthVia::LanKey, "", req, &mut reader).await.to_string()
    }
}

const REFUSED: &str = "signature failed verification";

/// The lead runs here, and what it is given is kept.
fn lead_is_listening(rig: &mut Rig) -> Arc<std::sync::Mutex<Vec<String>>> {
    let given: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let sink = given.clone();
    let handler = Box::leak(Box::new(crate::backend::reactive::handler::ReactiveHandler::new()));
    handler.set_message_sender(Arc::new(move |_, message, _, _, _| {
        sink.lock().unwrap().push(message.to_string());
        Ok(crate::backend::reactive::types::SenderDelivery::Delivered)
    }));
    handler.register_agent(&rig.lead, &format!("block-{}", rig.lead), None).unwrap();
    rig.state.reactive_handler = handler;
    given
}

#[derive(Clone, Default)]
struct Log(Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl<'a> tracing_subscriber::fmt::MakeWriter<'a> for Log {
    type Writer = Log;
    fn make_writer(&'a self) -> Log {
        self.clone()
    }
}

/// A message its sender held was delivered, and the sender ended before it heard so. It sends the message again, signed afresh and with
/// the note that it was sent earlier: the agent has it once, the sender hears that it was delivered, and the log says so.
#[tokio::test]
async fn a_held_message_sent_again_by_a_sender_that_restarted_is_given_once() {
    let mut rig = moved("mvd-again");
    let given = lead_is_listening(&mut rig);
    let log = Log::default();
    let _guard = tracing::subscriber::set_default(tracing_subscriber::fmt().with_writer(log.clone()).with_ansi(false).finish());
    let first = deliver(&rig.state, ReactiveAuthVia::LanKey, "", rig.request("m-again")).await;
    assert_eq!((first["success"].as_bool(), first["duplicate"].as_bool()), (Some(true), None), "{first}");

    let note = crate::muxbus::delivery_status::notes::delayed_prefix(Some(0), 600_000);
    let again = deliver(&rig.state, ReactiveAuthVia::LanKey, "", rig.request_saying("m-again", &format!("{note}{WORDS}"))).await;
    assert_eq!((again["success"].as_bool(), again["duplicate"].as_bool()), (Some(true), Some(true)), "{again}");
    let given = given.lock().unwrap();
    assert_eq!(given.len(), 1, "{given:?}");
    assert!(given[0].contains("TRUST=lan-verified"), "{given:?}");
    let log = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(log.contains("was sent again: not delivered again") && log.contains("m-again"), "{log}");
}

/// Other words under the id of a delivered message are not that message: they still reach the agent.
#[tokio::test]
async fn other_words_under_the_same_id_still_reach_the_agent() {
    let mut rig = moved("mvd-other");
    let given = lead_is_listening(&mut rig);
    for words in [WORDS, "something else"] {
        let answer = deliver(&rig.state, ReactiveAuthVia::LanKey, "", rig.request_saying("m-other", words)).await;
        assert_eq!((answer["success"].as_bool(), answer["duplicate"].as_bool()), (Some(true), None), "{words}: {answer}");
    }
    let given = given.lock().unwrap();
    assert_eq!(given.len(), 2, "{given:?}");
    assert!(given[1].contains("something else"), "{given:?}");
}

/// The files of the first copy were cut off: the copy with all of them is delivered, and the one after that is not.
#[tokio::test]
async fn a_message_whose_files_were_cut_off_does_not_stand_for_the_whole_one() {
    let mut rig = moved("mvd-cut");
    let given = lead_is_listening(&mut rig);
    let store = crate::backend::attachments::init(rig.state.broker.clone(), rig.state.config_watcher.clone());
    // Bytes no other test sends: the store is the whole process's.
    let bytes: &[u8] = b"the files of a message whose first copy was cut off";
    let sha256 = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(bytes));
    let files = vec![JektFile { sha256: sha256.clone(), name: "notes.txt".into(), size: bytes.len() as u64 }];
    let copy = || InjectionRequest { files: Some(files.clone()), ..rig.request(&bind_msgid("m-cut", &files)) };
    for (arrives, duplicate, times) in [(&bytes[..10], None, 1), (bytes, None, 2), (bytes, Some(true), 2)] {
        let mut reader = arrives;
        let answer = crate::server::jekt_files::receive(&rig.state, ReactiveAuthVia::LanKey, "", copy(), &mut reader).await;
        assert_eq!((answer["success"].as_bool(), answer["duplicate"].as_bool()), (Some(true), duplicate), "{answer}");
        assert_eq!(given.lock().unwrap().len(), times, "{answer}");
        assert_eq!(store.store().find_blob(&sha256).is_some(), arrives.len() == bytes.len(), "{answer}");
    }
}

#[tokio::test]
async fn a_moved_agent_is_judged_by_its_lan_proof() {
    let rig = moved("mvd-moved");
    assert_eq!(rig.by_lan("m-moved").await, (Some(true), None));
    let answer = rig.files_answer("m-moved-files").await;
    assert!(!answer.contains(REFUSED), "{answer}");
}

#[tokio::test]
async fn an_agent_on_its_way_counts_as_gone() {
    let rig = lived_here("mvd-leaving");
    mark(&rig.state, &rig.uid, Handover::HANDED_OVER);
    assert_eq!(rig.by_lan("m-leaving").await, (Some(true), None));
}

/// The agent is deleted and this database still holds a key for its name, as another channel of this computer does: it
/// shares the agent's definitions and keeps keys of its own. A delete run here takes the key with it, and with no key
/// there is no local verdict to drop.
fn deleted_elsewhere(rig: &Rig) {
    assert!(rig.state.mstore.agent_def_delete(&rig.uid).unwrap());
    rig.state.mstore.agent_jekt_key_ensure(rig.name).unwrap();
}

#[tokio::test]
async fn a_moved_agent_whose_old_copy_was_deleted_is_still_recognised() {
    let rig = moved("mvd-deleted");
    deleted_elsewhere(&rig);
    assert_eq!(rig.by_lan("m-deleted").await, (Some(true), None));
}

#[tokio::test]
async fn deleting_an_agent_that_never_moved_changes_nothing() {
    let rig = lived_here("mvd-removed");
    deleted_elsewhere(&rig);
    assert_eq!(rig.by_lan("m-removed").await, (Some(true), Some(false)));
}

#[tokio::test]
async fn an_unsigned_lan_message_in_the_name_of_a_deleted_agent_fails_the_host_check_alone() {
    let rig = lived_here("mvd-unsigned");
    deleted_elsewhere(&rig);
    let req = InjectionRequest { lan_sig: None, jekt_sig: None, ..rig.request("m-unsigned") };
    assert_eq!(rig.admitted(ReactiveAuthVia::LanKey, req).await, (None, Some(false)));
}

/// Deleted from another channel on this computer: this channel keeps its row, and the mark is on the kept record.
fn deleted_in_another_channel(rig: &Rig) {
    rig.state.mstore.agent_retired_keep_again(&rig.uid).unwrap();
}

#[tokio::test]
async fn a_moved_agent_deleted_from_another_channel_is_still_recognised() {
    let rig = moved("mvd-elsewhere");
    deleted_in_another_channel(&rig);
    assert_eq!(rig.by_lan("m-elsewhere").await, (Some(true), None));
}

#[tokio::test]
async fn an_agent_that_never_moved_deleted_from_another_channel_keeps_the_local_verdict() {
    let rig = lived_here("mvd-stayed");
    deleted_in_another_channel(&rig);
    assert_eq!(rig.by_lan("m-stayed").await, (Some(true), Some(false)));
}

#[tokio::test]
async fn a_name_that_still_lives_here_keeps_the_local_verdict() {
    let rig = lived_here("mvd-home");
    assert_eq!(rig.by_lan("m-home").await, (Some(true), Some(false)));
    let answer = rig.files_answer("m-home-files").await;
    assert!(answer.contains(REFUSED), "{answer}");

    mark(&rig.state, &rig.uid, Handover::RETIRED);
    assert_eq!(rig.by_lan("m-home-retired").await, (Some(true), Some(false)), "retired went nowhere");
}

#[tokio::test]
async fn a_second_agent_of_the_name_keeps_the_local_verdict() {
    let rig = moved("mvd-twin");
    define(&rig.state, "uid-mvd-twin-2", "mvd-twin-2", "Mvd Twin");
    assert_eq!(rig.by_lan("m-twin").await, (Some(true), Some(false)));
}

#[tokio::test]
async fn a_running_agent_of_the_name_keeps_the_local_verdict() {
    let rig = moved("mvd-running");
    rig.state.reactive_handler.register_agent(rig.name, "block-mvd-running", None).unwrap();
    assert_eq!(rig.by_lan("m-running").await, (Some(true), Some(false)));
}

#[tokio::test]
async fn an_agent_of_the_name_running_in_another_channel_keeps_the_local_verdict() {
    let rig = moved("mvd-channel");
    let dir = tempfile::tempdir().unwrap();
    let mut req = rig.request("m-channel");
    req.lan_verified = Some(true);
    req.sig_verified = Some(false);
    settle_in(&rig.state, ReactiveAuthVia::LanKey, &mut req, Some(dir.path()));
    assert_eq!(req.sig_verified, None, "nothing registered: gone");

    agent_registry::write_shared(dir.path(), rig.name, "http://127.0.0.1:9001", "block-elsewhere", "another");
    req.sig_verified = Some(false);
    settle_in(&rig.state, ReactiveAuthVia::LanKey, &mut req, Some(dir.path()));
    assert_eq!(req.sig_verified, Some(false));
}

#[tokio::test]
async fn saying_lan_on_the_local_route_changes_nothing() {
    let rig = moved("mvd-claimed");
    let (_, local) = rig.admitted(ReactiveAuthVia::FullAuthKey, rig.request("m-claimed")).await;
    assert_eq!(local, Some(false));
}

#[tokio::test]
async fn only_the_install_the_key_is_bound_to_is_taken() {
    let rig = lived_here("mvd-elsewhere");
    mark(&rig.state, &rig.uid, Handover::MOVED);
    let mut req = rig.request("m-elsewhere");
    req.lan_origin = LanOrigin::NoEnvelope;
    let mut unproven = req.clone();
    unproven.lan_verified = Some(true);
    unproven.sig_verified = Some(false);
    settle_in(&rig.state, ReactiveAuthVia::LanKey, &mut unproven, None);
    assert_eq!(unproven.sig_verified, Some(false), "no install proved");

    req.lan_origin = LanOrigin::Install("some-other-install".into());
    req.lan_verified = Some(true);
    req.sig_verified = Some(false);
    settle_in(&rig.state, ReactiveAuthVia::LanKey, &mut req, None);
    assert_eq!(req.sig_verified, Some(false), "not the install the key is bound to");
}

#[tokio::test]
async fn a_lan_signature_that_fails_changes_nothing() {
    let rig = moved("mvd-forged");
    let mut req = rig.request("m-forged");
    req.message = "other words than the signed ones".into();
    let (lan, local) = rig.admitted(ReactiveAuthVia::LanKey, req).await;
    assert_eq!((lan, local), (Some(false), Some(false)));
}

/// A message with files that was delivered here, sent again later by a sender whose signature holds: its files are read to the end and
/// none is stored, so the sender hears that it was delivered and stops sending them.
#[tokio::test]
async fn a_proven_second_copy_with_files_is_read_to_the_end_and_stores_nothing() {
    let rig = moved("mvd-twice");
    let store = crate::backend::attachments::init(rig.state.broker.clone(), rig.state.config_watcher.clone());
    // Bytes no other test sends: the store is the whole process's.
    let bytes: &[u8] = b"the files of a message that was delivered before";
    let sha256 = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(bytes));
    let files = vec![JektFile { sha256: sha256.clone(), name: "notes.txt".into(), size: bytes.len() as u64 }];
    let copy = InjectionRequest { files: Some(files.clone()), ..rig.request(&bind_msgid("m-twice", &files)) };

    // The first was delivered three hours ago, past the window of its signature.
    let mut first = InjectionRequest { lan_verified: Some(true), ..copy.clone() };
    crate::server::reactive::replay::reserve(&mut first, agentmux_common::time::now_secs() - 3 * 60 * 60).delivered();

    let mut reader = bytes;
    let answer = crate::server::jekt_files::receive(&rig.state, ReactiveAuthVia::LanKey, "", copy, &mut reader).await;
    assert_eq!((answer["success"].as_bool(), answer["duplicate"].as_bool()), (Some(true), Some(true)), "{answer}");
    assert!(reader.is_empty(), "{} bytes left unread", reader.len());
    assert!(store.store().find_blob(&sha256).is_none(), "nothing is stored");
}
