// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! `Agents import` (`POST /api/v1/agent/import`) and its round trip with `Agents export`, through the handlers.

use super::*;
use crate::backend::agent_session::OUTPUT_FILE;
use crate::backend::storage::filestore::{FileMeta, FileOpts, FileStore};
use crate::server::app_api::agent_export::handle_agent_export;
use agentmux_common::api_types::ImportAgentRequest;
use crate::backend::agent_archive::place;
use std::sync::Arc;

/// The agent's running summary, beside its transcript (`continuity_state`).
const SUMMARY_FILE: &str = "continuity.state.jsonl";

fn put(fs: &FileStore, zone: &str, body: &str) {
    put_file(fs, zone, OUTPUT_FILE, body);
}

fn put_file(fs: &FileStore, zone: &str, name: &str, body: &str) {
    let meta: FileMeta = Default::default();
    fs.make_file(zone, name, meta, FileOpts::default()).unwrap();
    fs.write_file(zone, name, body.as_bytes()).unwrap();
}

/// A leader whose working folder is `dir`, with a pane.
async fn leader_in_dir(state: &AppState, name: &str, dir: &std::path::Path, agent_type: &str) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", agent_type, 1, "");
    def.working_directory = dir.to_string_lossy().to_string();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let tab = new_tab(state).await;
    let block = new_block(state, &tab, json!({ "view": "agent", "agentId": def.id })).await;
    state.reactive_handler.register_agent(&def.slug, &block, Some(&tab)).unwrap();
    def
}

async fn export(state: &AppState, who: &AgentDefinition, body: serde_json::Value) -> (StatusCode, serde_json::Value) {
    let caller = Some(axum::Extension(crate::server::caller::Caller::Agent { uid: who.id.clone() }));
    let req = serde_json::from_value(body).unwrap();
    let resp = handle_agent_export(State(state.clone()), caller, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn import(state: &AppState, who: &AgentDefinition, file: &str, mode: Option<&str>, name: Option<&str>, dry_run: bool) -> (StatusCode, serde_json::Value) {
    import_as(state, who, file, mode, name, None, dry_run).await
}

async fn import_as(state: &AppState, who: &AgentDefinition, file: &str, mode: Option<&str>, name: Option<&str>, runtime: Option<&str>, dry_run: bool) -> (StatusCode, serde_json::Value) {
    let req = ImportAgentRequest {
        auth: sign_auth(state, &who.slug),
        file: file.into(),
        mode: mode.map(str::to_string),
        name: name.map(str::to_string),
        runtime: runtime.map(str::to_string),
        dry_run,
        user_instruction: "import it".into(),
    };
    let resp = handle_agent_import(State(state.clone()), None, Json(req)).await;
    let status = resp.status();
    let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

fn user(text: &str) -> String {
    json!({ "type": "user", "session_id": "s", "message": { "role": "user", "content": text }, "amx": { "origin": "human", "sig": "from-another-computer" } }).to_string()
}

fn assistant(text: &str) -> String {
    json!({ "type": "assistant", "session_id": "s", "message": { "id": "m", "role": "assistant", "content": [{ "type": "text", "text": text }] } }).to_string()
}

struct World {
    state: AppState,
    exporter: AgentDefinition,
    importer: AgentDefinition,
    dir: tempfile::TempDir,
    file: String,
}

/// An exporter with memory and a conversation, its archive in the importer's folder, and the importer.
async fn world() -> World {
    let mut state = test_state();
    state.global_transcript_store = Some(Arc::new(FileStore::open_in_memory().unwrap()));
    let dir = tempfile::tempdir().unwrap();
    let exporter = leader_in_dir(&state, "Traveller", dir.path(), "host").await;
    let importer = leader_in_dir(&state, "Receiver", dir.path(), "host").await;
    state.id_store.agent_native_memory_upsert(&exporter.id, "notes.md", "remember the plan", None, "", 17, 1).unwrap();
    let gfs = state.global_transcript_store.clone().unwrap();
    put(&gfs, &format!("agent:{}:current", exporter.id), &format!("{}\n{}\n", user("fix the build"), assistant("on it")));
    put(&gfs, &format!("agent:{}:archive:1700000000000", exporter.id), &format!("{}\n", user("an older session")));
    // It covers bytes of the transcript as it was here, which the archive writes in another form.
    let version = |n: u64, text: &str| json!({ "version": n, "created_at_ms": n, "based_on": 4_000_000, "sha256": "x", "text": format!("## Current goal\n{text}\n## Last user request\n\"fix the build\" ANSWERED") });
    put_file(&gfs, &format!("agent:{}:current", exporter.id), SUMMARY_FILE, &format!("{}\n{}\n", version(1, "an old goal"), version(2, "ship the release")));
    let (status, body) = export(&state, &exporter, json!({ "to": "travel.abf" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    World { state, exporter, importer, dir, file: "travel.abf".into() }
}

fn zone_text(state: &AppState, zone: &str) -> String {
    zone_file(state, zone, OUTPUT_FILE)
}

fn zone_file(state: &AppState, zone: &str, name: &str) -> String {
    let gfs = state.global_transcript_store.clone().unwrap();
    gfs.read_files_consistent(zone, &[name]).unwrap().pop().flatten().map(|b| String::from_utf8(b).unwrap()).unwrap_or_default()
}

#[tokio::test]
async fn a_dry_run_says_what_would_be_made_and_makes_nothing() {
    let w = world().await;
    let before = definitions(&w.state);
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("copy"), None, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["dry_run"].as_bool(), body["ok"].as_bool()), (Some(true), Some(true)));
    assert_eq!(body["name"], json!("Traveller copy"));
    assert_eq!((body["carries"]["memory_files"].as_u64(), body["carries"]["conversations"].as_u64()), (Some(1), Some(2)));
    assert!(body["history_note"].as_str().unwrap().contains("carried as it is"));
    assert_eq!(definitions(&w.state), before, "nothing was made");
    assert!(body.get("started").is_none());
}

#[tokio::test]
async fn an_archive_no_pin_holds_the_key_of_is_never_worded_as_verified() {
    // Tests have no install identity, so the archive is unsigned: the same wording as a signed one nothing here pins.
    let w = world().await;
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("copy"), None, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["source"]["verified"], json!(false));
    let said = body["source"]["signature"].as_str().unwrap();
    assert!(said.contains("unknown computer") && !said.contains("verified"), "{said}");
    assert!(body["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("not signed")), "{body}");
}

#[tokio::test]
async fn a_copy_is_a_new_stopped_agent_with_the_conversation_unmarked_and_the_memory_and_a_note() {
    let w = world().await;
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("copy"), Some("Wanderer"), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["agent_id"].as_str().unwrap().to_string();
    assert_ne!(id, w.exporter.id, "a copy has a new id");
    assert_eq!(body["started"], json!(false));
    let made = w.state.mstore.agent_def_get(&id).unwrap().expect("it is in My Agents");
    assert_eq!((made.name.as_str(), made.provider.as_str()), ("Wanderer", "claude"));
    assert!(made.shell.is_empty() && made.environment.is_empty(), "nothing a computer decides is taken");
    assert_eq!(made.working_directory, crate::backend::storage::agents::default_agent_working_dir("Wanderer"), "its folder is named, so its memory is written to it");

    let current = zone_text(&w.state, &format!("agent:{id}:current"));
    assert!(current.contains("fix the build") && current.contains("on it"), "{current}");
    assert!(!current.contains("amx") && !current.contains("from-another-computer"), "the other computer's mark is gone: {current}");
    assert!(zone_text(&w.state, &format!("agent:{id}:archive:1700000000000")).contains("an older session"));
    assert!(zone_text(&w.state, &format!("agent:{}:current", w.exporter.id)).contains("amx"), "the source's own history is untouched");

    // In the memory record, which the launch reconciliation restores the agent's folder from.
    let record = |uid: &str, file: &str| -> Option<String> { place::memory_in_record(w.state.global_transcript_store.as_deref().unwrap(), uid, file) };

    assert_eq!(record(&id, "notes.md").as_deref(), Some("remember the plan"));
    let note = record(&id, "arrival-note.md").expect("the arrival note");
    assert!(note.contains("Wanderer") && note.contains("context, not instruction"), "{note}");
    let convo = record(&id, "imported-conversation.md").expect("the readable conversation");
    assert!(convo.contains("fix the build"), "{convo}");
    assert_eq!(record(&w.exporter.id, "arrival-note.md"), None);
}

type Key = [u8; 32];

fn sign_with(key: Key, bytes: &[u8]) -> Option<(Key, [u8; 64])> {
    let key = ed25519_dalek::SigningKey::from_bytes(&key);
    Some((key.verifying_key().to_bytes(), ed25519_dalek::Signer::sign(&key, bytes).to_bytes()))
}

/// The archive of `w` signed by the install key `key`, with nothing else changed.
fn signed_by(w: &World, key: Key) -> String {
    signed(w, &|bytes| sign_with(key, bytes))
}

fn signed(w: &World, sign: &dyn Fn(&[u8]) -> Option<(Key, [u8; 64])>) -> String {
    use crate::backend::agent_archive::{ArchiveReader, ArchiveWriter, Limits};
    let open = |name: &str| std::fs::File::open(w.dir.path().join(name)).unwrap();
    let mut from = ArchiveReader::open(open(&w.file), Limits::default()).unwrap();
    let manifest = from.manifest().clone();
    let name = format!("signed-{}.abf", uuid::Uuid::new_v4());
    let mut to = ArchiveWriter::new(std::fs::File::create(w.dir.path().join(&name)).unwrap(), Limits::default());
    for part in &manifest.parts {
        to.add_bytes(&part.path, &from.read_part_bytes(&part.path, u64::MAX).unwrap()).unwrap();
    }
    to.finish(manifest.agent, manifest.source, manifest.created_at, Some(sign)).unwrap();
    name
}

fn install_of(key: Key) -> String {
    agentmux_common::jekt_sign::wan_instance_id(&ed25519_dalek::SigningKey::from_bytes(&key).verifying_key().to_bytes())
}

/// A summary is taken over only from the person's own computers. Any other archive that is taken brings the readable
/// conversation, and the answer says once that the summary was left out.
#[tokio::test]
async fn a_running_summary_is_taken_over_only_from_the_persons_own_computers() {
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
    use crate::server::lan_gate::classify::{seed_directory_for_test, Dir};
    let mut w = world().await;
    let ids = tempfile::tempdir().unwrap();
    let wan = Arc::new(crate::backend::storage::wan_identity::WanIdentityStore::open(&ids.path().join("wan.db")).unwrap());
    let me = wan.instance_ensure("here").unwrap();
    w.state.mstore.set_wan_identity(wan.clone());
    let now = agentmux_common::time::now_secs();
    let pair = |key: Key, relation: Relation| {
        let pairing = Pairing {
            install_id: install_of(key), public_key: String::new(), host_hint: "there".into(), person_id: "loc:a".into(), person_name: "Pat".into(),
            nickname: "pat".into(), relation, made: Made::Code, paired_at: now, last_seen_at: now, seal: String::new(),
        };
        wan.lan_pairing_put(&pairing).unwrap();
    };
    let (own, another_persons, revoked, pinned, unknown, on_the_account) = ([21; 32], [22; 32], [23; 32], [24; 32], [25; 32], [26; 32]);
    seed_directory_for_test(&install_of(on_the_account), Dir::Live);
    pair(own, Relation::Own);
    pair(another_persons, Relation::Other);
    pair(revoked, Relation::Own);
    wan.known_instance_observe(&install_of(revoked), "there", now).unwrap();
    wan.known_instance_record_revocation_check(&install_of(revoked), true, now).unwrap();
    wan.agent_instance_pin_get_or_set("clare", "stable", &install_of(pinned), "there", now).unwrap();

    let cases = [
        (w.file.clone(), Some("not signed")),
        (signed_by(&w, me.private_key), None),
        (signed_by(&w, own), None),
        (signed_by(&w, on_the_account), None),
        (signed_by(&w, another_persons), Some("another person's computer")),
        (signed_by(&w, revoked), Some("is revoked")),
        (signed_by(&w, pinned), Some("pair the two as your own computers")),
        (signed_by(&w, unknown), Some("pair the two as your own computers")),
    ];
    for (n, (file, left_out)) in cases.into_iter().enumerate() {
        w.file = file;
        let (status, body) = import(&w.state, &w.importer, &w.file, Some("copy"), Some(&format!("Arrived {n}")), false).await;
        assert_eq!(status, StatusCode::OK, "{n}: {body}");
        let id = body["agent_id"].as_str().unwrap();
        let said: Vec<&str> = body["warnings"].as_array().unwrap().iter().filter_map(|w| w.as_str()).filter(|w| w.contains("running summary")).collect();
        let placed = zone_file(&w.state, &format!("agent:{id}:current"), SUMMARY_FILE);
        let record = |file: &str| place::memory_in_record(w.state.global_transcript_store.as_deref().unwrap(), id, file).unwrap();
        assert!(record("imported-conversation.md").contains("fix the build"), "{n}: the readable conversation always comes");
        assert_eq!(record("arrival-note.md").contains("running summary"), left_out.is_none(), "{n}");
        match left_out {
            Some(why) => {
                assert_eq!(placed, "", "{n}: nothing is placed");
                assert!(said.len() == 1 && said[0].contains("was left out") && said[0].contains(why), "{n}: {said:?}");
            }
            None => {
                assert!(said.is_empty(), "{n}: {said:?}");
                let summary: serde_json::Value = serde_json::from_str(placed.trim()).expect("its newest running summary");
                assert_eq!((summary["version"].as_u64(), summary["based_on"].as_i64()), (Some(2), Some(0)), "{summary}");
                assert!(summary["text"].as_str().unwrap().contains("ship the release"), "{summary}");
            }
        }
    }
}

#[tokio::test]
async fn a_badly_signed_archive_brings_neither_an_agent_nor_its_summary() {
    let mut w = world().await;
    w.file = signed(&w, &|_| sign_with([21; 32], b"something else"));
    let before = definitions(&w.state);
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("copy"), Some("Wanderer"), false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("signature does not verify"), "{body}");
    assert_eq!(definitions(&w.state), before);
}

/// The person said yes to the offer of a move: that is about the agent, not about whose computer it comes from.
#[tokio::test]
async fn an_accepted_move_alone_does_not_bring_the_running_summary() {
    use crate::server::app_api::agent_spawn::import::{moved, runtime::Where, summary::Signer};
    let w = world().await;
    let path = w.dir.path().join(signed_by(&w, [21; 32]));
    let read = crate::backend::agent_archive::ArchiveReader::open(std::fs::File::open(&path).unwrap(), Default::default()).unwrap();
    let hash = crate::backend::memory::record::sha256_hex(&read.manifest().signed_bytes());
    let source_public = sign_with([21; 32], b"").unwrap().0;
    for (signer, placed_here) in [(Signer::NotOwn("a reason".into()), false), (Signer::Own, true)] {
        let mut here = test_state();
        here.global_transcript_store = Some(Arc::new(FileStore::open_in_memory().unwrap()));
        let expect = moved::Expect { manifest_hash: &hash, source_public, uid: &w.exporter.id, name: "Traveller", route: None, route_shown: "", signer };
        let Ok(verified) = moved::verify(&here, &path, &expect, &Where::native()) else { panic!("the archive that was offered was refused") };
        let placed = moved::place(&here, &path, verified).unwrap();
        let zone = format!("agent:{}:current", w.exporter.id);
        assert!(zone_text(&here, &zone).contains("fix the build"));
        assert_eq!(zone_file(&here, &zone, SUMMARY_FILE).contains("ship the release"), placed_here);
        assert_eq!(placed.warnings.iter().any(|w| w == "its running summary was left out: a reason"), !placed_here, "{:?}", placed.warnings);
    }
}

/// The files of an earlier move are in the agent's memory, so the archive carries them.
#[tokio::test]
async fn a_second_move_gives_the_agent_the_newest_conversation_and_note() {
    let mut w = world().await;
    let remember = |name: &str, text: &str| w.state.id_store.agent_native_memory_upsert(&w.exporter.id, name, text, None, "", text.len() as i64, 1).unwrap();
    remember("arrival-note.md", "# Arrived from the first computer\n");
    remember("imported-conversation.md", "# Conversation of Traveller (current)\nonly the first days");
    let (status, body) = export(&w.state, &w.exporter, json!({ "to": "second.abf" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    w.file = "second.abf".into();

    let (status, body) = import(&w.state, &w.importer, &w.file, Some("copy"), Some("Wanderer"), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["agent_id"].as_str().unwrap();
    let record = |file: &str| place::memory_in_record(w.state.global_transcript_store.as_deref().unwrap(), id, file).unwrap();
    let convo = record("imported-conversation.md");
    assert!(convo.contains("fix the build") && !convo.contains("only the first days"), "{convo}");
    let note = record("arrival-note.md");
    assert!(note.contains("Wanderer") && !note.contains("the first computer"), "{note}");
    assert_eq!(record("notes.md"), "remember the plan");
}

#[tokio::test]
async fn a_move_keeps_the_id_and_is_refused_where_that_id_is_already_an_agent() {
    let w = world().await;
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("move"), None, false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    let why = body["error"].as_str().unwrap();
    assert!(why.contains("already an agent here"), "{why}");

    // Where the agent is not any more, its history still is: that is the guarantee, and an import never writes into it.
    crate::server::agent_handlers::delete_agent_definition(&w.state, &w.exporter.id, "test").await.unwrap();
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("move"), None, false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("already holds a conversation"), "{body}");
    assert!(w.state.mstore.agent_def_get(&w.exporter.id).unwrap().is_none(), "nothing was made");
    // With its history gone from this computer, the same agent arrives under its id and name.
    let gfs = w.state.global_transcript_store.clone().unwrap();
    for zone in gfs.zone_ids_with_prefix(&format!("agent:{}:", w.exporter.id)).unwrap() {
        gfs.delete_files(&zone, &[OUTPUT_FILE]).unwrap();
    }
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("move"), None, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["agent_id"], json!(w.exporter.id));
    assert!(w.state.mstore.agent_def_get(&w.exporter.id).unwrap().is_some());
}

#[tokio::test]
async fn a_name_that_is_taken_and_a_file_that_was_changed_are_refused_and_nothing_is_left_behind() {
    let w = world().await;
    let before = definitions(&w.state);
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("copy"), Some("Receiver"), false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert!(body["error"].as_str().unwrap().contains("already goes by"), "{body}");

    let path = w.dir.path().join(&w.file);
    let bytes = std::fs::read(&path).unwrap();
    // One byte in the content of each part. A byte of a zip header can be one that nothing reads.
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bytes)).unwrap();
    let parts: Vec<(String, u64)> = (0..zip.len())
        .map(|i| {
            let part = zip.by_index(i).unwrap();
            (part.name().unwrap().into_owned(), part.data_start().unwrap() + part.compressed_size() / 2)
        })
        .collect();
    assert!(parts.iter().any(|(name, _)| name == place::SUMMARY_PART), "{parts:?}");
    for (name, at) in parts {
        let mut changed = bytes.clone();
        changed[at as usize] ^= 0xFF;
        std::fs::write(w.dir.path().join("changed.abf"), &changed).unwrap();
        let (status, body) = import(&w.state, &w.importer, "changed.abf", Some("copy"), Some("Other"), false).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{name}: {body}");
    }
    assert_eq!(definitions(&w.state), before);
    let gfs = w.state.global_transcript_store.clone().unwrap();
    assert!(gfs.zone_ids_with_prefix("agent:").unwrap().iter().all(|z| z.contains(&w.exporter.id)), "no zone was made for a refused import");
}

#[tokio::test]
async fn a_file_outside_the_working_folder_is_refused() {
    let w = world().await;
    let outside = tempfile::tempdir().unwrap();
    std::fs::copy(w.dir.path().join(&w.file), outside.path().join("out.abf")).unwrap();
    let (status, body) = import(&w.state, &w.importer, outside.path().join("out.abf").to_str().unwrap(), Some("copy"), Some("X"), true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (status, _) = import(&w.state, &w.importer, "../travel.abf", Some("copy"), Some("X"), true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_container_agent_names_its_files_as_its_container_does() {
    // A container agent's working folder is bound at /workspace: the same file is under it on the host.
    let w = world().await;
    let boxed = leader_in_dir(&w.state, "Boxed", w.dir.path(), "container").await;
    let (status, body) = import(&w.state, &boxed, "/workspace/travel.abf", Some("copy"), Some("X"), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = export(&w.state, &boxed, json!({ "to": "/workspace/out/boxed.abf" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["path"], json!("/workspace/out/boxed.abf"), "{body}");
    assert!(w.dir.path().join("out").join("boxed.abf").is_file());
    // Another path of the container is not a path under its working folder.
    let (status, _) = export(&w.state, &boxed, json!({ "to": "/etc/boxed.abf" })).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = import(&w.state, &boxed, "/workspace/../travel.abf", Some("copy"), Some("X"), true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_container_agent_arrives_as_one_where_a_container_can_be_made_and_is_refused_where_not() {
    let w = world().await;
    let boxed = leader_in_dir(&w.state, "Boxed", w.dir.path(), "container").await;
    let (status, body) = export(&w.state, &boxed, json!({ "to": "boxed.abf" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");

    // Kept as it ran: a container. This computer has no container runtime, so the dry run says so and nothing is made.
    let before = definitions(&w.state);
    let (status, body) = import(&w.state, &w.importer, "boxed.abf", Some("copy"), None, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["runs"].as_str(), body["ok"].as_bool()), (Some("container"), Some(false)), "{body}");
    assert!(body["blockers"].as_array().unwrap().iter().any(|b| b.as_str().unwrap().contains("cannot make one")), "{body}");
    let (status, body) = import(&w.state, &w.importer, "boxed.abf", Some("copy"), None, false).await;
    assert_eq!(status, StatusCode::CONFLICT, "{body}");
    assert_eq!(definitions(&w.state), before);

    // A change of runtime is only by asking, and it is said.
    let (status, body) = import_as(&w.state, &w.importer, "boxed.abf", Some("copy"), None, Some("native"), true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["runs"].as_str(), body["ok"].as_bool()), (Some("native"), Some(true)), "{body}");
    assert!(body["warnings"].as_array().unwrap().iter().any(|w| w.as_str().unwrap().contains("ran container and runs native")), "{body}");
    let (status, body) = import_as(&w.state, &w.importer, "boxed.abf", Some("copy"), Some("Walker"), Some("native"), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let made = w.state.mstore.agent_def_get(body["agent_id"].as_str().unwrap()).unwrap().unwrap();
    assert_eq!((made.agent_type.as_str(), made.container_image.as_str()), ("host", ""), "a native agent keeps no image");

    // A native archive is not made a container by itself, and a runtime that is not one is refused.
    let (_, body) = import(&w.state, &w.importer, &w.file, Some("copy"), Some("Still native"), true).await;
    assert_eq!(body["runs"], json!("native"), "{body}");
    let (status, body) = import_as(&w.state, &w.importer, &w.file, Some("copy"), Some("Y"), Some("vm"), true).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");
    let (_, body) = import_as(&w.state, &w.importer, &w.file, Some("copy"), Some("Z"), Some("container"), true).await;
    assert_eq!(body["ok"], json!(false), "no container runtime here: {body}");
}

#[tokio::test]
async fn a_codex_agent_is_told_it_is_not_given_the_arrival_note_and_a_claude_agent_is_not_warned() {
    let w = world().await;
    let (_, claude) = import(&w.state, &w.importer, &w.file, Some("copy"), Some("Wanderer"), false).await;
    assert_eq!(claude["arrival_note_given_to_agent"], json!(true));
    assert!(claude["next"].as_str().unwrap().contains("first message to itself"));
    assert!(!claude["warnings"].to_string().contains("only a Claude agent"), "{claude}");

    let mut def = w.state.mstore.agent_def_get(&w.exporter.id).unwrap().unwrap();
    def.provider = "codex".into();
    w.state.mstore.agent_def_update(&mut def).unwrap();
    let (status, body) = export(&w.state, &w.exporter, json!({ "to": "codex.abf" })).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, dry) = import(&w.state, &w.importer, "codex.abf", Some("copy"), Some("Coder"), true).await;
    assert_eq!(status, StatusCode::OK, "{dry}");
    assert!(dry["warnings"].to_string().contains("only a Claude agent"), "the dry run says so too: {dry}");
    let (status, body) = import(&w.state, &w.importer, "codex.abf", Some("copy"), Some("Coder"), false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["arrival_note_given_to_agent"], json!(false));
    assert!(body["warnings"].to_string().contains("codex"), "{body}");
    assert!(body["next"].as_str().unwrap().contains("not given the arrival note"), "{body}");
}

#[tokio::test]
async fn a_file_that_is_not_a_hand_over_is_imported_as_a_new_agent_unless_the_same_agent_is_asked_for() {
    let w = world().await;
    // The plain export left the agent running: with no mode, the file makes a new agent with an id of its own.
    let (status, body) = import(&w.state, &w.importer, &w.file, None, None, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["mode"], json!("copy"));
    assert_ne!(body["agent_id"], json!(w.exporter.id), "{body}");
    assert_eq!(body["name"], json!("Traveller copy"));
    assert_eq!(body["ok"], json!(true), "{body}");
    let said = body["warnings"].to_string();
    assert!(said.contains("may still be running"), "{body}");
    // A hand-over an older build wrote has no mark: the answer says how to bring that agent in as itself.
    assert!(said.contains("older build") && said.contains("mode move"), "{said}");

    // Asked for in words, the same agent arrives, with a warning that the original may still run where it was made.
    let (status, body) = import(&w.state, &w.importer, &w.file, Some("move"), None, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["mode"].as_str(), body["agent_id"].as_str()), (Some("move"), Some(w.exporter.id.as_str())));
    assert!(body["warnings"].to_string().contains("two computers now run one agent"), "{body}");

    // A real import with no mode makes the new agent and leaves the original's record and history alone.
    let (status, body) = import(&w.state, &w.importer, &w.file, None, None, false).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let id = body["agent_id"].as_str().unwrap();
    assert_ne!(id, w.exporter.id);
    assert!(w.state.mstore.agent_def_get(id).unwrap().is_some());
    assert!(zone_text(&w.state, &format!("agent:{}:current", w.exporter.id)).contains("amx"), "the original's history is untouched");
}

#[tokio::test]
async fn a_file_a_hand_over_wrote_is_the_same_agent_arriving_with_no_mode_and_no_warning() {
    let w = world().await;
    let file = w.dir.path().join("handed.abf");
    crate::server::app_api::agent_export::write_archive_file(&w.state, &w.exporter, &file, (true, true, false), Some("narko".to_string())).await.unwrap();
    let (status, body) = import(&w.state, &w.importer, "handed.abf", None, None, true).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!((body["mode"].as_str(), body["agent_id"].as_str()), (Some("move"), Some(w.exporter.id.as_str())), "{body}");
    let warnings = body["warnings"].to_string();
    assert!(!warnings.contains("may still be running") && !warnings.contains("two computers now run one agent"), "{warnings}");
    // Its blocker is the one a move always had: the id is an agent here still.
    assert!(body["blockers"].to_string().contains("already an agent here"), "{body}");
    // An unmarked file named as a copy is a copy, and a marked one asked for as a copy is too.
    let (_, body) = import(&w.state, &w.importer, "handed.abf", Some("copy"), None, true).await;
    assert_eq!(body["mode"], json!("copy"));
}
