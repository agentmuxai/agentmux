// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// `Agents move`, the source's side: who may ask, what is refused before anything is stopped, and the pieces the transfer is
// made of. The destination's operations are tested where they are (`remote_ops::move_ops_tests`).

use std::sync::Arc;

use super::*;
use crate::backend::storage::agents::test_agent_def;
use crate::server::app_api::agent_lifecycle::actor_of;
use crate::backend::storage::AgentDefinition;
use crate::registry::{AgentSeat, DefinitionStore};
use crate::server::tests::test_state;

fn seated_state() -> (AppState, tempfile::TempDir) {
    let state = test_state();
    let dir = tempfile::tempdir().unwrap();
    state.mstore.set_def_registry(Arc::new(DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    (state, dir)
}

fn agent(state: &AppState, name: &str) -> AgentDefinition {
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, name, "claude", "host", 1, "");
    state.mstore.agent_def_insert(&mut def).unwrap();
    state.mstore.agent_def_get(&id).unwrap().unwrap()
}

fn request(agent: Option<&str>, host: &str) -> MoveRequest {
    MoveRequest { agent: agent.map(str::to_string), host: host.to_string(), dry_run: false, resume: false, runtime: None }
}

async fn ask(state: &AppState, by: &AgentDefinition, req: MoveRequest) -> Result<Value, Refusal> {
    run(state, Some(&Caller::Agent { uid: by.id.clone() }), req).await
}

#[tokio::test]
async fn an_agent_does_not_move_itself_and_only_its_leader_may_move_it_and_nothing_is_marked() {
    let (state, _keep) = seated_state();
    let lead = agent(&state, "Mover-lead");
    let worker = agent(&state, "Mover-worker");
    let other = agent(&state, "Mover-other");
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();

    let own = ask(&state, &worker, request(None, "somewhere")).await.unwrap_err();
    assert_eq!(own.status, StatusCode::CONFLICT, "{}", own.message);
    assert!(own.message.contains("cannot move itself"), "{}", own.message);
    let stranger = ask(&state, &other, request(Some(&worker.slug), "somewhere")).await.unwrap_err();
    assert_eq!(stranger.status, StatusCode::FORBIDDEN, "{}", stranger.message);
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None, "nothing was stopped or marked");
}

#[tokio::test]
async fn a_computer_that_is_not_a_peer_is_refused_before_the_agent_is_stopped() {
    let (state, _keep) = seated_state();
    let lead = agent(&state, "Mover-lead2");
    let worker = agent(&state, "Mover-worker2");
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let e = ask(&state, &lead, request(Some(&worker.slug), "nowhere")).await.unwrap_err();
    assert_eq!(e.status, StatusCode::BAD_REQUEST, "{}", e.message);
    assert!(e.message.contains("no machine"), "{}", e.message);
    assert_eq!(ask(&state, &lead, request(Some(&worker.slug), "  ")).await.unwrap_err().status, StatusCode::BAD_REQUEST);
    assert_eq!(state.mstore.agent_handover_get(&worker.id).unwrap(), None);
}

#[test]
fn an_archive_is_sent_in_chunks_of_the_size_the_destination_expects() {
    assert_eq!(chunk_count(1), 1);
    assert_eq!(chunk_count(CHUNK_BYTES), 1);
    assert_eq!(chunk_count(CHUNK_BYTES + 1), 2);
    assert_eq!(chunk_count(CHUNK_BYTES * 3), 3);
}

#[test]
fn a_move_that_stopped_is_remembered_so_it_can_be_resumed() {
    let uid = uuid::Uuid::new_v4().to_string();
    assert!(read_journal(&uid).is_none());
    let journal = Journal { move_id: "m".into(), attempt: 2, host: "niche".into(), file: PathBuf::from("a.abf"), manifest_hash: "h".into(), dest_install: "i".into(), contents: vec!["memory: 1 files".into()], runtime: "native".into(), signed: None };
    write_journal(&uid, &journal).unwrap();
    let back = read_journal(&uid).unwrap();
    assert_eq!((back.move_id.as_str(), back.attempt, back.host.as_str()), ("m", 2, "niche"));
    std::fs::remove_file(journal_path(&uid)).unwrap();
}

#[test]
fn a_refused_or_failed_answer_is_an_error_that_says_why_and_a_done_one_is_its_result() {
    assert_eq!(done("h", "x", RemoteOpResult::done(json!({ "a": 1 }))).map_err(|r| r.message).unwrap(), json!({ "a": 1 }));
    let refused = done("h", "the offer", RemoteOpResult::refused("not_trusted")).unwrap_err();
    assert!(refused.message.contains("not_trusted") && refused.message.contains("the offer"), "{}", refused.message);
    let failed = done("h", "the commit", RemoteOpResult::failed("disk full")).unwrap_err();
    assert!(failed.message.contains("disk full"), "{}", failed.message);
}

#[tokio::test]
async fn an_agent_being_moved_is_not_moved_again_or_brought_back_meanwhile() {
    let (state, _keep) = seated_state();
    let lead = agent(&state, "Moving-lead");
    let worker = agent(&state, "Moving-worker");
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let claim = MoveClaim::take(&worker.id).ok().unwrap();
    assert!(move_in_flight(&worker.id));
    // A second move, or a resume, of the same agent is refused at once.
    let again = ask(&state, &lead, request(Some(&worker.slug), "somewhere")).await.unwrap_err();
    assert_eq!(again.status, StatusCode::CONFLICT, "{}", again.message);
    assert!(again.message.contains("being moved right now"), "{}", again.message);
    let mut resume = request(Some(&worker.slug), "somewhere");
    resume.resume = true;
    assert_eq!(ask(&state, &lead, resume).await.unwrap_err().status, StatusCode::CONFLICT);
    // Whoever asks where it stands is told how far it is, and why it waits.
    let stands = |state: AppState| async move {
        let asked = Json(serde_json::from_value(json!({ "agent": "Moving-worker" })).unwrap());
        let answer = super::super::agent_handover::handle_agent_move_status(State(state), None, asked).await;
        serde_json::from_slice::<Value>(&axum::body::to_bytes(answer.into_body(), usize::MAX).await.unwrap()).unwrap()
    };
    assert_eq!(stands(state.clone()).await["moving"]["stage"], "asking");
    progress::note(&worker.id, 1, 4, Duration::from_secs(100), std::time::Instant::now());
    let waiting = stands(state.clone()).await;
    assert_eq!(waiting["moving"]["percent"], 25, "{waiting}");
    assert!(waiting["note"].as_str().unwrap().contains("so the other computer can keep up"), "{waiting}");
    // And bring_back waits for it.
    let actor = actor_of(&state, Some(&Caller::Agent { uid: lead.id.clone() }), "bring_back").ok().unwrap();
    let req: crate::server::app_api::agent_handover::HandoverRequest = serde_json::from_value(json!({ "agent": worker.slug })).unwrap();
    let e = crate::server::app_api::agent_handover::bring_back(&state, &actor, &req).unwrap_err();
    assert_eq!(e.status, StatusCode::CONFLICT, "{}", e.message);
    drop(claim);
    assert!(!move_in_flight(&worker.id), "released when the move ends");
    assert_eq!(stands(state.clone()).await.get("moving"), None);
}

#[test]
fn a_resumed_move_is_never_returned_on_a_refusal_and_asks_the_same_attempt_again_where_it_is_committing() {
    // The resume branch reads the destination's state first: `committing` and `committed` ask the same attempt to commit
    // again instead of offering a new one (which the destination refuses for a move in either state).
    let src = include_str!("agent_move.rs");
    assert!(src.contains(r#"Some("committed" | "committing")"#), "committing is recovered with the same attempt");
    assert!(src.contains("&& !resumed"), "a refusal returns the agent only on a first attempt");
}

#[test]
fn a_first_move_is_refused_for_an_agent_that_is_already_handed_over() {
    // A stopped move is continued with resume or returned with bring_back; a new move would be refused at the destination
    // where the agent may already be placed, and would clear the mark.
    let src = include_str!("agent_move.rs");
    assert!(src.contains("this agent is already handed over"), "a handed-over agent is not moved again from scratch");
    assert!(src.contains("A journal left behind by a move that was brought back"), "a stale archive is removed, not orphaned");
}

#[test]
fn a_move_that_stopped_is_ended_at_the_destination_before_the_agent_is_brought_back() {
    let handover = include_str!("agent_handover.rs");
    assert!(handover.contains("release_kept_move"), "bring_back asks the destination first");
    let src = include_str!("agent_move.rs");
    assert!(src.contains("did not confirm the move ended"), "an unconfirmed end keeps the agent handed over");
    assert!(src.contains("did not answer where the move stands; nothing was changed"), "a resume that cannot read the destination's state changes nothing");
}

#[test]
fn a_resumed_move_refused_for_its_saved_route_says_to_resume() {
    // At the offer the agent is already handed over, so what is left to do after picking a model is the resume.
    let src = include_str!("agent_move.rs");
    assert!(src.contains(r#"route_to_copy(state, &target, "resume the move").map_err(stopped)"#), "the refusal at the offer names the resume");
}

#[test]
fn a_resume_goes_only_to_the_install_the_move_was_offered_to() {
    let src = include_str!("agent_move.rs");
    assert!(src.contains("dest_install: tell.dest_install.to_string()"), "the journal keeps the destination's install");
    assert!(src.contains("is not the computer this move was offered to"), "a resume against another install is refused before any question");
}

#[tokio::test]
async fn a_person_at_the_ui_moves_a_named_agent_through_its_leader_and_not_without_naming_one() {
    let (state, _keep) = seated_state();
    let lead = agent(&state, "Person-lead");
    let worker = agent(&state, "Person-worker");
    let alone = agent(&state, "Person-alone");
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    // No agent token: a person must name the agent.
    let none = run(&state, None, request(None, "somewhere")).await.unwrap_err();
    assert_eq!(none.status, StatusCode::BAD_REQUEST, "{}", none.message);
    // Named: the person is not refused as "not the leader"; the request goes on to the destination, which is not on the LAN here.
    let mut dry = request(Some(&worker.slug), "nowhere-on-this-lan");
    dry.dry_run = true;
    let refused = run(&state, None, dry).await.unwrap_err();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "an unknown computer, not a refusal of the person: {}", refused.message);
    assert!(!refused.message.contains("leader"), "{}", refused.message);
    // The agent acts through its leader; one with no leader acts through itself, and a person may move it (an agent may not move itself).
    let via_lead = crate::server::app_api::agent_lifecycle::acting(&state, None, "move", Some(&worker.slug)).ok().unwrap();
    assert_eq!((via_lead.uid(), via_lead.is_person()), (lead.id.as_str(), true));
    let via_self = crate::server::app_api::agent_lifecycle::acting(&state, None, "move", Some(&alone.slug)).ok().unwrap();
    assert_eq!((via_self.uid(), via_self.is_person()), (alone.id.as_str(), true));
    let mut dry = request(Some(&alone.slug), "nowhere-on-this-lan");
    dry.dry_run = true;
    let refused = run(&state, None, dry).await.unwrap_err();
    assert_eq!(refused.status, StatusCode::BAD_REQUEST, "a person may name an agent that has no leader: {}", refused.message);
    // An agent with a token is still the agent: it may not move itself.
    let own = ask(&state, &alone, request(Some(&alone.slug), "somewhere")).await.unwrap_err();
    assert_eq!(own.status, StatusCode::CONFLICT, "{}", own.message);
}

#[tokio::test]
async fn a_person_brings_back_an_agent_it_does_not_lead_and_an_agent_that_is_not_its_leader_may_not() {
    let (state, _keep) = seated_state();
    let other = agent(&state, "Person-other");
    let held = agent(&state, "Person-held");
    let mark = crate::registry::Handover { state: crate::registry::Handover::HANDED_OVER.to_string(), to: "a file".into(), at_ms: 1, manifest_hash: "h".into() };
    state.mstore.agent_handover_set(&held.id, Some(&mark)).unwrap();
    let req: crate::server::app_api::agent_handover::HandoverRequest = serde_json::from_value(json!({ "agent": held.slug })).unwrap();
    // Another agent that does not lead it is refused.
    let actor = crate::server::app_api::agent_lifecycle::actor_of(&state, Some(&Caller::Agent { uid: other.id.clone() }), "bring_back").ok().unwrap();
    assert_eq!(crate::server::app_api::agent_handover::bring_back(&state, &actor, &req).unwrap_err().status, StatusCode::FORBIDDEN);
    // A person is not.
    let person = crate::server::app_api::agent_lifecycle::acting(&state, None, "bring_back", Some(&held.slug)).ok().unwrap();
    let back = crate::server::app_api::agent_handover::bring_back(&state, &person, &req).ok().unwrap();
    assert_eq!(back["brought_back"], true);
}

fn lan_peer(instance_id: &str, host: &str, channel: &str, install: &str) -> crate::backend::lan::discovery::LanInstance {
    static NEXT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(1);
    let address = format!("192.0.2.{}", NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed));
    let mut p: crate::backend::lan::discovery::LanInstance = serde_json::from_value(json!({
        "instance_id": instance_id, "hostname": host, "version": "0.60.7", "channel": channel, "os": "windows",
        "address": address, "port": 29700, "auth_key": instance_id, "agents": [], "first_seen": 0, "last_seen": 0, "other_ttl_secs": 4500
    }))
    .unwrap();
    p.install = install.to_string();
    // Each install has its own key, which is what keeps two of one channel apart when the list is cut to one per instance.
    p.install_id = instance_id.to_string();
    p
}

#[test]
fn two_installs_of_one_channel_are_told_by_the_install_and_each_name_finds_exactly_one() {
    let peers = vec![
        lan_peer("a", "alpha", "stable", ""),
        lan_peer("b1", "beta", "stable", "windows-store"),
        lan_peer("b2", "beta", "stable", "windows-setup"),
        lan_peer("b3", "beta", "dev", ""),
        lan_peer("c", "gamma", "", ""),
    ];
    let hosts: Vec<String> = peers.iter().map(|p| send::host_for(p, &peers)).collect();
    assert_eq!(hosts, ["alpha/stable", "beta/stable/windows-store", "beta/stable/windows-setup", "beta/dev", "gamma"]);
    for (peer, host) in peers.iter().zip(&hosts) {
        assert_eq!(send::resolve_peer(&peers, host).unwrap().instance_id, peer.instance_id, "{host} names its own install, not a twin");
    }
}

#[test]
fn the_archive_is_written_under_the_folder_of_the_agent_the_guard_checked() {
    // For a person the leader only signs: the runtime guard and the folder the file is written to are the moved agent's.
    let src = include_str!("agent_export.rs");
    assert!(src.contains("let writer = if actor.is_person() { &target } else { &caller_def };"));
    assert!(src.contains("write_archive(state, &target, writer,"), "the folder and the guard are the same agent's");
}

/// The audit steps of the move `move_id` (`agent.move.<step>`), in order, and the error of the one named `step`.
fn trail(state: &AppState, move_id: &str) -> Vec<(String, Option<String>)> {
    state.reactive_handler.get_audit_log(usize::MAX).into_iter().filter(|e| e.event_kind == "action" && e.request_id == move_id).filter_map(|e| Some((e.outcome?, e.error_message))).collect()
}

#[tokio::test]
async fn a_move_that_stops_after_the_offer_ends_its_trail_with_the_reason_under_the_move_id() {
    let (state, _keep) = seated_state();
    let r = stopped_row(&state, "operator", "Roamer", "move-trail-1", unreachable("lan-b", "a chunk", "timed out"));
    assert!(r.message.contains("timed out") && r.message.contains("stays stopped here"), "{}", r.message);
    let rows = trail(&state, "move-trail-1");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, "agent.move.stopped");
    assert!(rows[0].1.as_deref().unwrap_or_default().contains("timed out"), "{rows:?}");
}

#[tokio::test]
async fn an_offer_the_destination_refuses_leaves_a_refused_row_and_any_other_answer_leaves_none() {
    let (state, _keep) = seated_state();
    refused_row(&state, "operator", "Roamer", "move-trail-2", "lan-b", &RemoteOpResult::refused("name_clash"));
    let rows = trail(&state, "move-trail-2");
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, "agent.move.refused");
    assert!(rows[0].1.as_deref().unwrap_or_default().contains("name_clash"), "{rows:?}");
    refused_row(&state, "operator", "Roamer", "move-trail-3", "lan-b", &RemoteOpResult::done(json!({ "status": "pending" })));
    refused_row(&state, "operator", "Roamer", "move-trail-3", "lan-b", &RemoteOpResult::failed("no route"));
    assert!(trail(&state, "move-trail-3").is_empty());
}

#[tokio::test]
async fn a_dry_run_history_note_counts_the_reserve_and_memory_files_against_the_ceiling() {
    use crate::backend::agent_archive::build::HISTORY_RESERVE_BYTES;
    use crate::backend::agent_archive::Limits;
    use crate::backend::agent_session::OUTPUT_FILE;
    use crate::backend::storage::filestore::{FileMeta, FileOpts, FileStore};

    let (mut state, _keep) = seated_state();
    state.global_transcript_store = Some(Arc::new(FileStore::open_in_memory().unwrap()));
    let gfs = state.global_transcript_store.clone().unwrap();
    let worker = agent(&state, "History-worker");
    let zone = format!("agent:{}:current", worker.id);
    gfs.make_file(&zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    gfs.write_file(&zone, OUTPUT_FILE, &vec![b'x'; 3 << 20]).unwrap();

    // With a ceiling of the 64 MiB reserve plus 2 MiB, the 3 MiB conversation does not all fit even though it is
    // well under the nominal ceiling.
    let limits = Limits { max_total_bytes: HISTORY_RESERVE_BYTES + (2 << 20), ..Limits::default() };
    let note = history_facts_with_limits(&state, &worker, limits)["note"].as_str().unwrap().to_string();
    assert!(note.contains("room for about 2 MiB") && note.contains("newest part would be carried"), "{note}");
    assert!(!note.contains("all of it would be carried"), "{note}");

    // Memory files are written before history and count against the same room: with 4 MiB of ceiling and 2 MiB of
    // memory, the 3 MiB conversation has only about 2 MiB of room left.
    let body = "m".repeat(2 << 20);
    state.id_store.agent_native_memory_upsert(&worker.id, "notes.md", &body, None, "", (2 << 20) as i64, 1).unwrap();
    let limits = Limits { max_total_bytes: HISTORY_RESERVE_BYTES + (4 << 20), ..Limits::default() };
    let note = history_facts_with_limits(&state, &worker, limits)["note"].as_str().unwrap().to_string();
    assert!(note.contains("room for about 2 MiB") && note.contains("newest part would be carried"), "{note}");
    assert!(!note.contains("all of it would be carried"), "{note}");

    // The builder writes the mirrored content, not the original on-disk size: a large recorded file size does not
    // shrink the room when the content itself is small.
    let other = agent(&state, "History-worker-2");
    let zone = format!("agent:{}:current", other.id);
    gfs.make_file(&zone, OUTPUT_FILE, FileMeta::default(), FileOpts::default()).unwrap();
    gfs.write_file(&zone, OUTPUT_FILE, &vec![b'y'; 3 << 20]).unwrap();
    state.id_store.agent_native_memory_upsert(&other.id, "huge.md", "small", None, "", (2 << 30) as i64, 1).unwrap();
    let limits = Limits { max_total_bytes: HISTORY_RESERVE_BYTES + (4 << 20), ..Limits::default() };
    let note = history_facts_with_limits(&state, &other, limits)["note"].as_str().unwrap().to_string();
    assert!(note.contains("all of it would be carried"), "{note}");
}

fn keep_a_move(state: &AppState, journals: &Path, archives: &Path, who: &AgentDefinition, name: &str, mark: Option<&str>) -> PathBuf {
    std::fs::create_dir_all(journals).unwrap();
    std::fs::create_dir_all(archives).unwrap();
    let file = archives.join(name);
    std::fs::write(&file, b"archive").unwrap();
    let journal = Journal { move_id: "m".into(), attempt: 1, host: "niche".into(), file: file.clone(), manifest_hash: "h".into(), dest_install: "i".into(), contents: vec![], runtime: "native".into(), signed: None };
    std::fs::write(journals.join(format!("{}.json", who.id)), serde_json::to_vec(&journal).unwrap()).unwrap();
    if let Some(hash) = mark {
        let mark = crate::registry::Handover { state: Handover::HANDED_OVER.to_string(), to: "niche".into(), at_ms: 1, manifest_hash: hash.into() };
        state.mstore.agent_handover_set(&who.id, Some(&mark)).unwrap();
    }
    file
}

#[tokio::test]
async fn at_a_start_only_the_archives_of_moves_still_waiting_for_a_resume_are_kept() {
    let (state, _keep) = seated_state();
    let data = tempfile::tempdir().unwrap();
    let (journals, archives) = (data.path().join("move-journals"), data.path().join("move-archives"));
    let waiting = agent(&state, "Sweep-waiting");
    let brought_back = agent(&state, "Sweep-back");
    let other_move = agent(&state, "Sweep-other");

    let kept = keep_a_move(&state, &journals, &archives, &waiting, "waiting.abf", Some("h"));
    let gone = keep_a_move(&state, &journals, &archives, &brought_back, "back.abf", None);
    let replaced = keep_a_move(&state, &journals, &archives, &other_move, "other.abf", Some("another-manifest"));
    let orphan = archives.join("orphan.abf");
    std::fs::write(&orphan, b"archive").unwrap();
    std::fs::write(journals.join("notes.txt"), b"not a journal").unwrap();

    assert_eq!(sweep_in(&state.mstore, &journals, &archives, &|| false), 5, "three archives and two journals");
    assert!(kept.is_file() && journals.join(format!("{}.json", waiting.id)).is_file(), "a move waiting for a resume keeps both");
    for removed in [&gone, &replaced, &orphan] {
        assert!(!removed.exists(), "{removed:?}");
    }
    assert!(!journals.join(format!("{}.json", brought_back.id)).exists() && !journals.join(format!("{}.json", other_move.id)).exists());
    assert!(journals.join("notes.txt").is_file(), "what is not a journal is left alone");
    // A second start finds nothing more to remove.
    assert_eq!(sweep_in(&state.mstore, &journals, &archives, &|| false), 0);
}

#[tokio::test]
async fn a_start_where_the_shared_definitions_did_not_open_removes_nothing() {
    // No definition store attached, as after a failed open: no hand-over mark can be read, so no move is known to be over.
    let state = test_state();
    let data = tempfile::tempdir().unwrap();
    let (journals, archives) = (data.path().join("move-journals"), data.path().join("move-archives"));
    let waiting = agent(&state, "Sweep-unopened");
    let file = keep_a_move(&state, &journals, &archives, &waiting, "unopened.abf", None);
    let unlisted = archives.join("unlisted.abf");
    std::fs::write(&unlisted, b"archive").unwrap();

    assert_eq!(sweep_in(&state.mstore, &journals, &archives, &|| false), 0);
    assert!(file.is_file() && journals.join(format!("{}.json", waiting.id)).is_file(), "the stopped move can still be resumed");
    assert!(unlisted.is_file(), "an archive is not judged without the definitions either");
}

#[tokio::test]
async fn a_journal_that_cannot_be_read_keeps_the_archives_no_journal_names() {
    let (state, _keep) = seated_state();
    let data = tempfile::tempdir().unwrap();
    let (journals, archives) = (data.path().join("move-journals"), data.path().join("move-archives"));
    std::fs::create_dir_all(&journals).unwrap();
    std::fs::create_dir_all(&archives).unwrap();
    std::fs::write(journals.join("half.json"), b"{\"file\":").unwrap();
    // It may be the one that journal names.
    let unlisted = archives.join("unlisted.abf");
    std::fs::write(&unlisted, b"archive").unwrap();

    assert_eq!(sweep_in(&state.mstore, &journals, &archives, &|| false), 0);
    assert!(unlisted.is_file());
}

#[tokio::test]
async fn a_start_with_no_folders_has_nothing_to_remove() {
    let (state, _keep) = seated_state();
    let data = tempfile::tempdir().unwrap();
    assert_eq!(sweep_in(&state.mstore, &data.path().join("move-journals"), &data.path().join("move-archives"), &|| false), 0);
}

#[tokio::test]
async fn a_journal_stays_while_its_agent_is_still_handed_over_even_when_its_archive_file_is_gone() {
    let (state, _keep) = seated_state();
    let data = tempfile::tempdir().unwrap();
    let (journals, archives) = (data.path().join("move-journals"), data.path().join("move-archives"));
    let waiting = agent(&state, "Sweep-lost-file");
    let file = keep_a_move(&state, &journals, &archives, &waiting, "lost.abf", Some("h"));
    std::fs::remove_file(&file).unwrap();
    sweep_in(&state.mstore, &journals, &archives, &|| false);
    assert!(journals.join(format!("{}.json", waiting.id)).is_file(), "bring_back still has the journal that makes it ask the destination");
}

#[tokio::test]
async fn the_archive_of_a_move_that_ends_during_a_sweep_is_not_listed_for_removal() {
    let (state, _keep) = seated_state();
    let data = tempfile::tempdir().unwrap();
    let (journals, archives) = (data.path().join("move-journals"), data.path().join("move-archives"));
    let ending = agent(&state, "Sweep-ending");
    let file = keep_a_move(&state, &journals, &archives, &ending, "ending.abf", None);
    let claim = MoveClaim::take(&ending.id).ok().expect("the move is in flight");
    // The move was in flight when its journal was read and has ended by the sweep's last look (`false`): its archive is not
    // among the files listed for removal.
    sweep_in(&state.mstore, &journals, &archives, &|| false);
    drop(claim);
    assert!(file.is_file() && journals.join(format!("{}.json", ending.id)).is_file(), "an agent whose move is in flight keeps both");
}

#[tokio::test]
async fn nothing_is_removed_while_a_move_runs() {
    let (state, _keep) = seated_state();
    let data = tempfile::tempdir().unwrap();
    let (journals, archives) = (data.path().join("move-journals"), data.path().join("move-archives"));
    let gone = agent(&state, "Sweep-busy");
    let file = keep_a_move(&state, &journals, &archives, &gone, "busy.abf", None);
    assert_eq!(sweep_in(&state.mstore, &journals, &archives, &|| true), 0);
    assert!(file.is_file() && journals.join(format!("{}.json", gone.id)).is_file());
}

#[tokio::test]
async fn a_journal_written_by_another_version_finds_its_archive_in_this_versions_folder_and_is_kept() {
    let (state, _keep) = seated_state();
    let data = tempfile::tempdir().unwrap();
    let (journals, archives) = (data.path().join("move-journals"), data.path().join("move-archives"));
    let waiting = agent(&state, "Sweep-upgraded");
    let carried = keep_a_move(&state, &journals, &archives, &waiting, "carried.abf", Some("h"));
    // The journal was written under the older version's data folder, which the upgrade did not keep.
    let old_file = data.path().join("versions").join("0.60.91").join("data").join("move-archives").join("carried.abf");
    let mut journal: serde_json::Value = serde_json::from_slice(&std::fs::read(journals.join(format!("{}.json", waiting.id))).unwrap()).unwrap();
    journal["file"] = serde_json::json!(old_file);
    std::fs::write(journals.join(format!("{}.json", waiting.id)), serde_json::to_vec(&journal).unwrap()).unwrap();
    assert_eq!(read_journal_at(&journals.join(format!("{}.json", waiting.id)), &archives).unwrap().file, carried);
    sweep_in(&state.mstore, &journals, &archives, &|| false);
    assert!(carried.is_file(), "the carried archive of a move still waiting stays");
}

#[tokio::test]
async fn a_hand_over_to_a_computer_with_no_journal_is_not_brought_back_without_force() {
    let (state, _keep) = seated_state();
    let lead = agent(&state, "Lost-lead");
    let worker = agent(&state, "Lost-worker");
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let mark = crate::registry::Handover { state: Handover::HANDED_OVER.to_string(), to: "chamber".into(), at_ms: 1, manifest_hash: "h".into() };
    state.mstore.agent_handover_set(&worker.id, Some(&mark)).unwrap();
    assert!(read_journal(&worker.id).is_none());
    let actor = actor_of(&state, Some(&Caller::Agent { uid: lead.id.clone() }), "bring_back").ok().unwrap();
    let req = |force: bool| -> crate::server::app_api::agent_handover::HandoverRequest { serde_json::from_value(json!({ "agent": worker.slug, "force": force })).unwrap() };
    let refused = release_kept_move(&state, &actor, &req(false)).await.unwrap_err();
    assert_eq!(refused.status, StatusCode::CONFLICT, "{}", refused.message);
    assert!(refused.message.contains("chamber") && refused.message.contains("force"), "{}", refused.message);
    // With force, or for a hand-over to a file, there is nothing to ask and it goes on.
    let ok = release_kept_move(&state, &actor, &req(true)).await;
    assert!(ok.is_ok(), "{ok:?}");
    let to_file = crate::registry::Handover { to: "a file".into(), ..mark };
    state.mstore.agent_handover_set(&worker.id, Some(&to_file)).unwrap();
    let ok = release_kept_move(&state, &actor, &req(false)).await;
    assert!(ok.is_ok(), "{ok:?}");
}

#[tokio::test]
async fn the_audit_names_the_person_for_what_they_did_with_the_leader_as_through() {
    let (state, _keep) = seated_state();
    let lead = agent(&state, "Audit-lead");
    let worker = agent(&state, "Audit-worker");
    state.mstore.agent_seat_set(&worker.id, Some(&AgentSeat { role: "worker".into(), lead: Some(lead.id.clone()), ..AgentSeat::default() })).unwrap();
    let mark = crate::registry::Handover { state: crate::registry::Handover::HANDED_OVER.to_string(), to: "a file".into(), at_ms: 1, manifest_hash: "h".into() };
    state.mstore.agent_handover_set(&worker.id, Some(&mark)).unwrap();
    let req: crate::server::app_api::agent_handover::HandoverRequest = serde_json::from_value(json!({ "agent": worker.slug })).unwrap();
    let answered = crate::server::app_api::agent_handover::handle_agent_bring_back(State(state.clone()), None, Json(req)).await;
    assert_eq!(answered.status(), StatusCode::OK);
    let mut dry = request(Some(&worker.slug), "nowhere-on-this-lan");
    dry.dry_run = true;
    run(&state, None, dry).await.unwrap_err();
    let rows: Vec<_> = state.reactive_handler.get_audit_log(usize::MAX).into_iter().filter(|e| e.target_agent == worker.slug).collect();
    assert_eq!(rows.len(), 2, "{rows:?}");
    for row in rows {
        assert_eq!(row.source_agent.as_deref(), Some("you"), "{row:?}");
        assert!(row.reason.as_deref().unwrap_or("").starts_with(&format!("the person, through {} ", lead.slug)), "{row:?}");
    }
}

#[test]
fn every_export_warning_reaches_the_person_who_decides_and_the_answer() {
    let cut = "memory file notes.md could not be read and was left out: access denied";
    let contents = contents_of(&json!({ "memory_files": 1, "sessions": 1, "warnings": [cut] }));
    assert!(contents.iter().any(|line| line.contains("notes.md")), "the offer names it: {contents:?}");

    let answer = warnings_of(&contents, &json!({ "warnings": ["one session was opened read-only"] }));
    assert_eq!(answer, vec![json!(cut), json!("one session was opened read-only")]);

    let many: Vec<String> = (0..25).map(|i| format!("memory file {i}.md was cut")).collect();
    let contents = contents_of(&json!({ "warnings": many }));
    assert_eq!(contents.last().map(String::as_str), Some("note: and 5 more things were cut or left out"));
}

#[tokio::test]
async fn a_move_goes_on_when_its_caller_stops_waiting() {
    let (done, finished) = tokio::sync::oneshot::channel();
    let work = async move {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        let _ = done.send(());
        Ok(json!({}))
    };
    assert!(tokio::time::timeout(std::time::Duration::from_millis(5), to_completion(work)).await.is_err());
    tokio::time::timeout(std::time::Duration::from_secs(5), finished).await.expect("still running").expect("it finished");
}

/// An agent with no provider of its own runs on its bundle's: the offer names that harness, in itself and in the model route,
/// so the destination keeps the route.
#[tokio::test]
async fn the_offer_names_the_harness_an_agent_without_its_own_provider_runs_on() {
    let (state, _dir) = seated_state();
    state
        .id_store
        .bundle_upsert(&crate::backend::storage::store::Bundle {
            id: "b-offer".into(),
            name: "b-offer".into(),
            description: String::new(),
            is_blank: false,
            is_global: false,
            provider: "claude".into(),
            model: String::new(),
            instructions: String::new(),
            instructions_by_provider: "{}".into(),
            context_files: "[]".into(),
            mcp_servers: "[]".into(),
            skills: "[]".into(),
            sort_order: 0,
            created_at: 0,
            updated_at: 0,
            is_system: false,
        })
        .unwrap();
    let id = uuid::Uuid::new_v4().to_string();
    let mut def = test_agent_def(&id, "Bundled", "", "host", 1, "");
    def.memory_id = "b-offer".into();
    state.mstore.agent_def_insert(&mut def).unwrap();
    let def = state.mstore.agent_def_get(&id).unwrap().unwrap();
    assert!(def.provider.is_empty(), "the agent has no provider of its own: {:?}", def.provider);
    let saved = crate::backend::model_gateway::launch::set_choice(&state.mstore, &id, "claude", "openrouter", "deepseek/deepseek-v4.1-flash-1017").unwrap();

    let (harness, route) = offered_harness(&state, &def, crate::backend::model_gateway::launch::choice_of(&state.mstore, &id));
    assert_eq!(harness, "claude");
    let route = route.expect("the picked route is offered");
    assert_eq!((route.harness, route.route, route.model), ("claude".to_string(), saved.route, saved.model));
}

#[path = "agent_move_two_computers_tests.rs"]
mod two_computers;
