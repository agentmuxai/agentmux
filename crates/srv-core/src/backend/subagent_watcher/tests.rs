// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Tests for the whole `subagent_watcher` module tree. Kept as one file
//! (rather than split per-submodule) because most tests share fixture
//! helpers (`fixture_watcher`, `fixture_state`, `p`, `StubController`) that
//! cut across the lifecycle/query/scan/jsonl seams, and several tests
//! (e.g. the `reconcile_stale_subagents`/`scan_session_subagents`
//! end-to-end cases) deliberately exercise more than one of those layers at
//! once.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::parse::*;
use super::types::*;
use super::*;

fn fixture_watcher() -> SubagentWatcher {
    let mstore = Arc::new(crate::backend::storage::store::Store::open_in_memory().unwrap());
    // id_store/identity_store don't need to be genuinely separate stores for
    // these tests — none of them exercise real identity binding resolution
    // (that's covered by identity::resolver::inject's own test suite);
    // reusing `mstore` for all three mirrors the existing test-fixture
    // convention elsewhere (server/agent_handlers/mod.rs, server/tests.rs).
    SubagentWatcher::new(Arc::new(EventBus::new()), mstore.clone(), mstore.clone(), mstore)
}

/// Write a minimal terminated subagent JSONL file with an explicit mtime
/// (`UNIX_EPOCH + offset_secs`), so backfill-ordering tests don't depend
/// on real wall-clock write speed / filesystem timestamp resolution.
fn write_agent_file_with_mtime(path: &Path, offset_secs: u64) {
    use std::io::Write;
    let mut f = std::fs::File::create(path).unwrap();
    f.write_all(b"{\"type\":\"result\",\"result\":\"done\"}\n").unwrap();
    f.set_modified(std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(offset_secs))
        .unwrap();
}

fn fixture_state(parent_agent: &str, agent_id: &str, session_id: &str) -> SubagentState {
    SubagentState {
        heard: Default::default(),
        info: SubAgent {
            agent_id: agent_id.to_string(),
            slug: String::new(),
            jsonl_path: String::new(),
            parent_agent: parent_agent.to_string(),
            parent_block_id: String::new(),
            session_id: session_id.to_string(),
            spawned_at: 0,
            last_event_at: 0,
            status: SubAgentStatus::Active,
            event_count: 0,
            model: None,
            dispatch_id: solo_dispatch_id(agent_id),
            display_name: None,
            spawned_from_agent_id: None,
            tool_use_id: None,
        },
        file_offset: 0,
        events: Vec::new(),
    }
}

#[test]
fn unwatch_agent_prunes_only_matching_parent_subagents() {
    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        // Two sessions; session "s1" has subagents from two different
        // parents, session "s2" has a subagent from a third parent.
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        s1.subagents.insert("sub-a".to_string(), fixture_state("parent-1", "sub-a", "s1"));
        s1.subagents.insert("sub-b".to_string(), fixture_state("parent-2", "sub-b", "s1"));
        sessions.insert("s1".to_string(), s1);

        let mut s2 = SessionWatch { subagents: HashMap::new() };
        s2.subagents.insert("sub-c".to_string(), fixture_state("parent-1", "sub-c", "s2"));
        sessions.insert("s2".to_string(), s2);
    }

    watcher.unwatch_agent("parent-1", None);

    let sessions = watcher.sessions.lock().unwrap();
    // s1: parent-1's subagent gone, parent-2's remains.
    let s1 = sessions.get("s1").expect("s1 still has parent-2's subagent, should not be dropped");
    assert!(!s1.subagents.contains_key("sub-a"));
    assert!(s1.subagents.contains_key("sub-b"));
    // s2: its only subagent belonged to parent-1, so the whole session
    // entry is pruned (not left behind as an empty HashMap).
    assert!(!sessions.contains_key("s2"), "session left with zero subagents must be removed, not left empty");
}

#[test]
fn get_info_finds_a_subagent_by_id_without_scanning_the_full_list() {
    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        s1.subagents.insert("sub-a".to_string(), fixture_state("parent-1", "sub-a", "s1"));
        s1.subagents.insert("sub-b".to_string(), fixture_state("parent-1", "sub-b", "s1"));
        sessions.insert("s1".to_string(), s1);
    }

    let found = watcher.get_info("sub-b").expect("sub-b should be found");
    assert_eq!(found.agent_id, "sub-b");
    assert_eq!(found.parent_agent, "parent-1");

    assert!(watcher.get_info("never-spawned").is_none());
}

#[test]
fn set_display_name_updates_info_and_reports_found() {
    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        s1.subagents.insert("sub-a".to_string(), fixture_state("parent-1", "sub-a", "s1"));
        sessions.insert("s1".to_string(), s1);
    }

    assert!(watcher.set_display_name("sub-a", "Refactor shell module"));
    let info = watcher.get_info("sub-a").expect("sub-a should be found");
    assert_eq!(info.display_name.as_deref(), Some("Refactor shell module"));
}

/// A generated name that lands after the parent's description named the
/// subagent (a late sidecar) does not replace it.
#[test]
fn a_generated_name_never_replaces_one_already_set() {
    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.display_name = Some("Audit the session cookie".to_string());
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }
    assert!(watcher.set_display_name("sub-a", "Find cookie setters"));
    let info = watcher.get_info("sub-a").expect("sub-a should be found");
    assert_eq!(info.display_name.as_deref(), Some("Audit the session cookie"));
}

#[test]
fn set_display_name_on_unknown_agent_is_noop_and_reports_not_found() {
    let watcher = fixture_watcher();
    assert!(!watcher.set_display_name("never-spawned", "Some name"));
}

#[test]
fn read_task_prompt_extracts_plain_string_content_from_first_line() {
    // This and its two sibling tests below each need their own directory:
    // under parallel test execution one test's teardown removed the
    // directory another was still writing. Keying it on std::process::id()
    // (constant for the whole test binary) and then on now_millis() (two
    // tests can start in the same millisecond — seen 2026-09-24) both
    // collided; a tempdir is unique and removed when dropped.
    let dir = tempfile::tempdir().unwrap();
    let jsonl_path = dir.path().join("agent-prompt-string.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":\"Analyze the shell module\"}}\n\
         {\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"ok\"}]}}\n",
    )
    .unwrap();

    let prompt = read_task_prompt(jsonl_path.to_str().unwrap());
    assert_eq!(prompt.as_deref(), Some("Analyze the shell module"));
}

#[test]
fn read_task_prompt_extracts_joined_text_blocks_from_content_array() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl_path = dir.path().join("agent-prompt-array.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"user\",\"message\":{\"role\":\"user\",\"content\":[{\"type\":\"text\",\"text\":\"Part one\"},{\"type\":\"text\",\"text\":\"Part two\"}]}}\n",
    )
    .unwrap();

    let prompt = read_task_prompt(jsonl_path.to_str().unwrap());
    assert_eq!(prompt.as_deref(), Some("Part one\nPart two"));
}

#[test]
fn read_task_prompt_returns_none_when_first_line_is_not_a_user_record() {
    let dir = tempfile::tempdir().unwrap();
    let jsonl_path = dir.path().join("agent-prompt-none.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();

    assert!(read_task_prompt(jsonl_path.to_str().unwrap()).is_none());
}

#[test]
fn unwatch_agent_on_unknown_agent_is_noop() {
    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        s1.subagents.insert("sub-a".to_string(), fixture_state("parent-1", "sub-a", "s1"));
        sessions.insert("s1".to_string(), s1);
    }

    watcher.unwatch_agent("never-watched", None);

    let sessions = watcher.sessions.lock().unwrap();
    assert!(sessions.get("s1").unwrap().subagents.contains_key("sub-a"));
}

fn fixture_state_for_block(parent_block_id: &str, agent_id: &str, session_id: &str) -> SubagentState {
    let mut state = fixture_state("some-agent", agent_id, session_id);
    state.info.parent_block_id = parent_block_id.to_string();
    state
}

fn fixture_dispatch_state(dispatch_id: &str, parent_block_id: &str) -> DispatchState {
    DispatchState {
        info: AgentDispatch {
            dispatch_id: dispatch_id.to_string(),
            kind: DispatchKind::Workflow,
            parent_agent: "some-agent".to_string(),
            parent_block_id: parent_block_id.to_string(),
            session_id: "s1".to_string(),
            member_count: 1,
            members_done: 0,
            status: DispatchStatus::Running,
            last_event_at: 0,
            dispatch_name: None,
        },
        journal_offset: 0,
        journal_started: 0,
        journal_results: 0,
        member_files: 0,
        members_completed: 0,
    }
}

#[test]
fn prune_block_prunes_only_matching_parent_block_subagents() {
    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        s1.subagents.insert("sub-a".to_string(), fixture_state_for_block("block-1", "sub-a", "s1"));
        s1.subagents.insert("sub-b".to_string(), fixture_state_for_block("block-2", "sub-b", "s1"));
        sessions.insert("s1".to_string(), s1);

        let mut s2 = SessionWatch { subagents: HashMap::new() };
        s2.subagents.insert("sub-c".to_string(), fixture_state_for_block("block-1", "sub-c", "s2"));
        sessions.insert("s2".to_string(), s2);
    }

    let pruned = watcher.prune_block("block-1");
    assert!(pruned);

    let sessions = watcher.sessions.lock().unwrap();
    let s1 = sessions.get("s1").expect("s1 still has block-2's subagent, should not be dropped");
    assert!(!s1.subagents.contains_key("sub-a"));
    assert!(s1.subagents.contains_key("sub-b"));
    assert!(!sessions.contains_key("s2"), "session left with zero subagents must be removed, not left empty");
}

#[test]
fn prune_block_prunes_matching_dispatches_and_leaves_others() {
    let watcher = fixture_watcher();
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        dispatches.insert("wf_1".to_string(), fixture_dispatch_state("wf_1", "block-1"));
        dispatches.insert("wf_2".to_string(), fixture_dispatch_state("wf_2", "block-2"));
    }

    let pruned = watcher.prune_block("block-1");
    assert!(pruned);

    let dispatches = watcher.dispatches.lock().unwrap();
    assert!(!dispatches.contains_key("wf_1"));
    assert!(dispatches.contains_key("wf_2"));
}

#[test]
fn prune_block_prunes_matching_pending_activity_and_leaves_others() {
    let watcher = fixture_watcher();
    {
        let mut pending = watcher.pending_activity.lock().unwrap();
        pending.insert("wf_1".to_string(), PendingDispatchActivity::new("some-agent", "block-1", "s1"));
        pending.insert("wf_2".to_string(), PendingDispatchActivity::new("some-agent", "block-2", "s1"));
    }

    let pruned = watcher.prune_block("block-1");
    assert!(pruned);

    let pending = watcher.pending_activity.lock().unwrap();
    assert!(!pending.contains_key("wf_1"));
    assert!(pending.contains_key("wf_2"));
}

/// reagentx P2 (PR #2781, round 3): `backfill_generation` is keyed by
/// `parent_block_id` like every other per-block map `prune_block` already
/// cleans up above -- without pruning it too, every distinct block that
/// ever called `scan_session_subagents` would leak an entry for the life
/// of the srv process.
#[test]
fn prune_block_prunes_matching_backfill_generation_and_leaves_others() {
    let watcher = fixture_watcher();
    {
        let mut gens = watcher.backfill_generation.lock().unwrap();
        gens.insert("block-1".to_string(), 3);
        gens.insert("block-2".to_string(), 1);
    }

    watcher.prune_block("block-1");

    let gens = watcher.backfill_generation.lock().unwrap();
    assert!(!gens.contains_key("block-1"));
    assert!(gens.contains_key("block-2"));
}

#[test]
fn prune_block_on_unknown_block_is_noop_and_returns_false() {
    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        s1.subagents.insert("sub-a".to_string(), fixture_state_for_block("block-1", "sub-a", "s1"));
        sessions.insert("s1".to_string(), s1);
    }

    let pruned = watcher.prune_block("never-tracked");
    assert!(!pruned);

    let sessions = watcher.sessions.lock().unwrap();
    assert!(sessions.get("s1").unwrap().subagents.contains_key("sub-a"));
}

#[test]
fn unwatch_agent_also_prunes_matching_dispatches_and_pending_activity() {
    let watcher = fixture_watcher();
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        let mut d1 = fixture_dispatch_state("wf_1", "block-1");
        d1.info.parent_agent = "parent-1".to_string();
        dispatches.insert("wf_1".to_string(), d1);
        let mut d2 = fixture_dispatch_state("wf_2", "block-2");
        d2.info.parent_agent = "parent-2".to_string();
        dispatches.insert("wf_2".to_string(), d2);
    }
    {
        let mut pending = watcher.pending_activity.lock().unwrap();
        pending.insert("wf_1".to_string(), PendingDispatchActivity::new("parent-1", "block-1", "s1"));
        pending.insert("wf_2".to_string(), PendingDispatchActivity::new("parent-2", "block-2", "s1"));
    }

    watcher.unwatch_agent("parent-1", None);

    let dispatches = watcher.dispatches.lock().unwrap();
    assert!(!dispatches.contains_key("wf_1"));
    assert!(dispatches.contains_key("wf_2"));

    let pending = watcher.pending_activity.lock().unwrap();
    assert!(!pending.contains_key("wf_1"));
    assert!(pending.contains_key("wf_2"));
}

// ── session_belongs_to_block (docs/retro/retro-subagent-watcher-shared-dir-fanout-and-leak-2026-07-23.md) ──

#[test]
fn session_belongs_to_block_matches_only_the_blocks_own_persisted_session() {
    let watcher = fixture_watcher();
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(
        crate::backend::blockcontroller::core::META_SESSION_ID.to_string(),
        serde_json::Value::String("s1".to_string()),
    );
    let mut block = crate::backend::obj::Block {
        oid: "block-1".to_string(),
        meta,
        ..Default::default()
    };
    watcher.mstore.insert(&mut block).unwrap();

    assert!(watcher.session_belongs_to_block("block-1", "s1"));
    assert!(
        !watcher.session_belongs_to_block("block-1", "s2"),
        "a different session id must not match, even for a real block"
    );
}

#[test]
fn session_belongs_to_block_is_false_for_a_block_that_no_longer_exists() {
    let watcher = fixture_watcher();
    assert!(
        !watcher.session_belongs_to_block("closed-block", "s1"),
        "a closed/deleted block owns nothing — must reject, not fall through"
    );
}

#[test]
fn subagent_events_are_capped_at_max() {
    let mut state = fixture_state("parent-1", "sub-a", "s1");
    // Simulate what process_jsonl_change's push+trim loop does, without
    // going through real JSONL files.
    for i in 0..(MAX_SUBAGENT_EVENTS + 100) {
        state.info.event_count += 1;
        state.events.push(SubagentEvent {
            agent_id: "sub-a".to_string(),
            event_type: SubagentEventType::Text { content: i.to_string() },
            timestamp: i as u64,
        });
    }
    if state.events.len() > MAX_SUBAGENT_EVENTS {
        let excess = state.events.len() - MAX_SUBAGENT_EVENTS;
        state.events.drain(..excess);
    }

    assert_eq!(state.events.len(), MAX_SUBAGENT_EVENTS);
    // event_count kept the true cumulative total despite truncation.
    assert_eq!(state.info.event_count, MAX_SUBAGENT_EVENTS + 100);
    // Oldest events were dropped — the retained window is the newest ones.
    let SubagentEventType::Text { content } = &state.events[0].event_type else {
        panic!("expected Text event");
    };
    assert_eq!(content, "100"); // first 100 (0..100) were trimmed away
}

#[test]
fn parse_event_type_result_line_with_content() {
    let value: serde_json::Value =
        serde_json::from_str(r#"{"type":"result","result":"final answer"}"#).unwrap();
    let parsed = parse_event_type(&value);
    assert!(matches!(
        parsed,
        Some(SubagentEventType::Result { content }) if content == "final answer"
    ));
}

#[test]
fn parse_event_type_result_line_without_content_falls_back() {
    // Real Claude Code result events always populate `result`/`content`;
    // this fallback only exists for malformed/unexpected lines.
    let value: serde_json::Value = serde_json::from_str(r#"{"type":"result"}"#).unwrap();
    let parsed = parse_event_type(&value);
    assert!(matches!(
        parsed,
        Some(SubagentEventType::Result { content }) if content == "Subagent completed"
    ));
}

#[test]
fn process_jsonl_change_marks_completed_on_result_event() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-test-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-a.jsonl");
    std::fs::write(
        &jsonl_path,
        concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
            "{\"type\":\"result\",\"result\":\"final answer\"}\n",
        ),
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    {
        let sessions = watcher.sessions.lock().unwrap();
        let session = sessions.values().next().expect("session recorded");
        let state = session.subagents.get("sub-a").expect("subagent recorded");
        assert_eq!(state.info.status, SubAgentStatus::Completed);
        assert!(state.events.is_empty(), "a finished subagent's events are read back from its file");
    }
    {
        assert!(matches!(watcher.get_history("sub-a", 10).last().unwrap().event_type, SubagentEventType::Result { .. }));
    }
}

/// The subagent's parent-side tool_use_id comes from its `.meta.json`
/// sidecar, and is picked up on a later change when the sidecar lands after
/// the transcript (the CLI writes them separately).
#[test]
fn process_jsonl_change_reads_the_spawning_tool_use_id_from_the_sidecar() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-test-owner-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-o.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    let tool_use_id = |w: &SubagentWatcher| {
        let sessions = w.sessions.lock().unwrap();
        sessions.values().next().unwrap().subagents.get("sub-o").unwrap().info.tool_use_id.clone()
    };

    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    assert_eq!(tool_use_id(&watcher), None, "no sidecar yet");

    std::fs::write(
        dir.join("agent-sub-o.meta.json"),
        r#"{"agentType":"general-purpose","toolUseId":"toolu_spawn","spawnDepth":1}"#,
    )
    .unwrap();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    assert_eq!(tool_use_id(&watcher).as_deref(), Some("toolu_spawn"));
}

fn drain_event_names(rx: &mut tokio::sync::mpsc::Receiver<serde_json::Value>) -> Vec<String> {
    let mut names = Vec::new();
    while let Ok(msg) = rx.try_recv() {
        if let Some(name) = msg.pointer("/data/data/event").and_then(|v| v.as_str()) {
            names.push(name.to_string());
        }
    }
    names
}

/// codex P2 on #3963: a sidecar written after the transcript's LAST line
/// brings no new transcript events, so the id it fills in must still be
/// announced — otherwise Swarm keeps the subagent's background tasks at agent
/// level until some unrelated event reloads the list. Announced once, and not
/// as a re-sent `subagent:spawned` (the dock's sources add rows on that).
#[test]
fn a_late_sidecar_with_no_new_transcript_lines_announces_the_id_once() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-test-late-sidecar-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-l.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    let mut rx = watcher.event_bus.register_ws("test-conn", "test-tab").priority;

    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    let first = drain_event_names(&mut rx);
    assert!(!first.contains(&"subagent:updated".to_string()), "no id yet: {first:?}");

    std::fs::write(
        dir.join("agent-sub-l.meta.json"),
        r#"{"agentType":"general-purpose","toolUseId":"toolu_late","spawnDepth":1}"#,
    )
    .unwrap();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    assert_eq!(drain_event_names(&mut rx), vec!["subagent:updated".to_string()]);

    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    assert!(drain_event_names(&mut rx).is_empty(), "id already known — nothing to announce");
}

#[test]
fn process_jsonl_change_stays_active_without_result_event() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-test-active-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-b.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"still working\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    {
        let sessions = watcher.sessions.lock().unwrap();
        let session = sessions.values().next().expect("session recorded");
        let state = session.subagents.get("sub-b").expect("subagent recorded");
        assert_eq!(state.info.status, SubAgentStatus::Active);
    }
}

// ── AgentDispatch (SPEC_AGENT_DISPATCH_SUBAGENT_HIERARCHY_2026_07_17) ──

#[test]
fn process_jsonl_change_parses_spawned_from_agent_id_from_parent_uuid() {
    // Empirically null in every real transcript checked (SPEC §9.2), but
    // the field is captured defensively — verify it round-trips when
    // present so a future real occurrence isn't silently dropped.
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-parentuuid-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-child-a.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"parentUuid\":\"parent-turn-uuid-123\",\"agentId\":\"child-a\",\"type\":\"user\"}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    let sessions = watcher.sessions.lock().unwrap();
    let session = sessions.values().next().expect("session recorded");
    let state = session.subagents.get("child-a").expect("subagent recorded");
    assert_eq!(
        state.info.spawned_from_agent_id.as_deref(),
        Some("parent-turn-uuid-123")
    );
}

#[test]
fn process_jsonl_change_leaves_spawned_from_agent_id_none_when_parent_uuid_is_null() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-parentuuid-null-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-child-b.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"parentUuid\":null,\"agentId\":\"child-b\",\"type\":\"user\"}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    let sessions = watcher.sessions.lock().unwrap();
    let session = sessions.values().next().expect("session recorded");
    let state = session.subagents.get("child-b").expect("subagent recorded");
    assert_eq!(state.info.spawned_from_agent_id, None);
}

#[test]
fn list_dispatches_synthesizes_a_solo_dispatch_for_a_loose_subagent() {
    let (_dir_scratch, dir) = temp_scratch("amx-solo-dispatch-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-solo-a.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    let dispatches = watcher.list_dispatches();
    assert_eq!(dispatches.len(), 1, "one solo dispatch, synthesized on demand");
    let d = &dispatches[0];
    assert_eq!(d.dispatch_id, "solo:solo-a");
    assert_eq!(d.kind, DispatchKind::Solo);
    assert_eq!(d.member_count, 1);
    assert_eq!(d.members_done, 0, "still active, not yet completed");
    assert_eq!(d.status, DispatchStatus::Running);

    // The same dispatch_id is stamped on the member itself.
    let active = watcher.list_active();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].dispatch_id, "solo:solo-a");
}

#[test]
fn list_dispatches_marks_solo_dispatch_done_once_its_member_completes() {
    let (_dir_scratch, dir) = temp_scratch("amx-solo-dispatch-done-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-solo-b.jsonl");
    std::fs::write(&jsonl_path, "{\"type\":\"result\",\"result\":\"done\"}\n").unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    let dispatches = watcher.list_dispatches();
    assert_eq!(dispatches.len(), 1);
    assert_eq!(dispatches[0].members_done, 1);
    assert_eq!(dispatches[0].status, DispatchStatus::Completed);
}

#[test]
fn list_dispatches_includes_a_tracked_workflow_dispatch_from_its_journal() {
    let (_dir_scratch, dir) = temp_scratch("amx-workflow-dispatch-");
    let run_dir = dir.join("subagents").join("workflows").join("wf_xyz789");
    std::fs::create_dir_all(&run_dir).unwrap();
    let journal_path = run_dir.join("journal.jsonl");
    std::fs::write(
        &journal_path,
        concat!(
            "{\"type\":\"started\",\"agent_id\":\"m1\"}\n",
            "{\"type\":\"started\",\"agent_id\":\"m2\"}\n",
        ),
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_journal_change("parent-1", "block-1", &journal_path);

    let dispatches = watcher.list_dispatches();
    assert_eq!(dispatches.len(), 1);
    let d = &dispatches[0];
    assert_eq!(d.dispatch_id, "wf_xyz789");
    assert_eq!(d.kind, DispatchKind::Workflow);
    assert_eq!(d.member_count, 2);
    assert_eq!(d.members_done, 0);
    assert_eq!(d.status, DispatchStatus::Running);
}

#[test]
fn workflow_member_activity_is_buffered_not_broadcast_immediately() {
    // SPEC §7: a Workflow-kind member's new events are coalesced into
    // pending_activity, not broadcast per-member — the direct fix for
    // the crash-storm mechanism in
    // docs/retro/retro-subagent-backfill-storm-oom-2026-07-17.md.
    let (_dir_scratch, dir) = temp_scratch("amx-coalesce-");
    let run_dir = dir.join("subagents").join("workflows").join("wf_coalesce1");
    std::fs::create_dir_all(&run_dir).unwrap();
    let jsonl_path = run_dir.join("agent-member-a.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"working\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    {
        let pending = watcher.pending_activity.lock().unwrap();
        let buffered = pending.get("wf_coalesce1").expect("activity buffered for this dispatch");
        assert_eq!(buffered.members.len(), 1);
        assert_eq!(buffered.members[0].0, "member-a");
    }

    // Flushing drains the buffer.
    watcher.flush_pending_dispatch_activity();
    {
        let pending = watcher.pending_activity.lock().unwrap();
        assert!(pending.is_empty(), "flush must drain every dispatch's buffer");
    }
}

/// Issue: SPEC_SWARM_DISPATCH_NAMING_AND_ROW_MODEL_2026_07_19 Phase A —
/// a Workflow dispatch's `dispatch_id` is shared by every member, so
/// `naming_triggered` must claim it exactly once, on the first member's
/// live `is_new`, not once per member. `fixture_watcher()` has no
/// `self_ref` (built via bare `new()`), so `trigger_eager_naming` itself
/// no-ops after the gate — this test only exercises the synchronous
/// gating logic in `process_jsonl_change`, not the async Haiku call.
#[test]
fn process_jsonl_change_claims_naming_triggered_once_per_workflow_not_once_per_member() {
    let (_dir_scratch, dir) = temp_scratch("amx-naming-wf-");
    let run_dir = dir.join("subagents").join("workflows").join("wf_naming1");
    std::fs::create_dir_all(&run_dir).unwrap();

    let watcher = fixture_watcher();
    assert!(!watcher.naming_triggered_contains("wf_naming1"));

    for member in ["member-a", "member-b"] {
        let jsonl_path = run_dir.join(format!("agent-{member}.jsonl"));
        std::fs::write(
            &jsonl_path,
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
        )
        .unwrap();
        watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    }

    // Claimed after the FIRST member's live is_new — this is the
    // dedup key that keeps the eventual Haiku call to exactly one per
    // dispatch regardless of member count.
    assert!(watcher.naming_triggered_contains("wf_naming1"));
}

/// Issue: SPEC_SWARM_DISPATCH_NAMING_AND_ROW_MODEL_2026_07_19 Phase A —
/// the non-negotiable backfill guard: `live=false` (the exact value
/// `scan_subagents_dir`'s cold-backfill replay passes) must never claim
/// `naming_triggered`, even though `is_new` is still true for a file the
/// in-memory `sessions` map has never seen before (which is the whole
/// backfill mechanism). Without this, every srv restart / pane reopen
/// against a long-lived session would re-fire a Haiku call for every
/// dispatch replayed from history — the exact incident class in
/// docs/retro/retro-subagent-backfill-storm-oom-2026-07-17.md, just for
/// Haiku spend instead of WS broadcast volume.
#[test]
fn process_jsonl_change_never_claims_naming_triggered_during_backfill_replay() {
    let (_dir_scratch, dir) = temp_scratch("amx-naming-backfill-");
    let subagents_dir = dir.join("subagents");
    std::fs::create_dir_all(&subagents_dir).unwrap();
    let jsonl_path = subagents_dir.join("agent-replayed.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, false);

    assert!(
        !watcher.naming_triggered_contains("solo:replayed"),
        "backfill replay (live=false) must never claim naming_triggered"
    );
}

/// Issue: agentmuxai/agentmux#2829 — `select_unnamed_backlog`'s core
/// contract: unnamed solo subagents come back most-recently-active first,
/// an already-named one is excluded, an unnamed Workflow dispatch comes
/// back too (using a current member as its representative), and every
/// returned item's `dispatch_id` ends up claimed in `naming_triggered`
/// (same dedup structure the live eager path uses) so a later live spawn
/// of the same dispatch can't double-fire naming.
#[test]
fn select_unnamed_backlog_returns_unnamed_items_most_recent_first_and_claims_them() {
    let watcher = fixture_watcher();
    let block_id = format!("backlog-basic-{}", now_millis());
    let dispatch_id = "wf-backlog-1";

    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };

        let mut older = fixture_state_for_block(&block_id, "sub-older", "s1");
        older.info.last_event_at = 100;
        s1.subagents.insert("sub-older".to_string(), older);

        let mut newer = fixture_state_for_block(&block_id, "sub-newer", "s1");
        newer.info.last_event_at = 200;
        s1.subagents.insert("sub-newer".to_string(), newer);

        let mut already_named = fixture_state_for_block(&block_id, "sub-named", "s1");
        already_named.info.last_event_at = 300;
        already_named.info.display_name = Some("Already named".to_string());
        s1.subagents.insert("sub-named".to_string(), already_named);

        // A representative member for the Workflow dispatch below — its
        // own dispatch_id is the workflow's, not "solo:...", so it must
        // never be selected as a solo candidate itself.
        let mut wf_member = fixture_state_for_block(&block_id, "sub-wf-member", "s1");
        wf_member.info.dispatch_id = dispatch_id.to_string();
        wf_member.info.last_event_at = 250;
        s1.subagents.insert("sub-wf-member".to_string(), wf_member);

        sessions.insert("s1".to_string(), s1);
    }
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        let mut wf = fixture_dispatch_state(dispatch_id, &block_id);
        wf.info.last_event_at = 150;
        dispatches.insert(dispatch_id.to_string(), wf);
    }

    let selected = watcher.select_unnamed_backlog(10);

    assert_eq!(selected.len(), 3, "the already-named solo subagent must be excluded");

    let dispatch_ids: Vec<String> = selected.iter().map(|item| item.dispatch_id()).collect();
    assert_eq!(
        dispatch_ids,
        vec!["solo:sub-newer".to_string(), dispatch_id.to_string(), "solo:sub-older".to_string()],
        "must be sorted most-recently-active first (200, 150, 100), by dispatch"
    );

    match &selected[1] {
        BacklogNamingItem::Workflow { dispatch_id: got_id, representative_agent_id } => {
            assert_eq!(got_id, dispatch_id);
            assert_eq!(representative_agent_id, "sub-wf-member");
        }
        BacklogNamingItem::Solo { .. } => panic!("expected the Workflow item at this position"),
    }

    for id in ["solo:sub-newer", "solo:sub-older", dispatch_id] {
        assert!(watcher.naming_triggered_contains(id), "{id} must be claimed after selection");
    }
    assert!(
        !watcher.naming_triggered_contains("solo:sub-named"),
        "an already-named subagent was never a candidate, so it must never be claimed either"
    );
}

/// A dispatch_id already claimed in `naming_triggered` (e.g. a live spawn
/// of the same dispatch won the race first) must never be re-selected by
/// the backlog pass — this is what keeps a live claim and a backlog claim
/// from ever double-firing naming for the same dispatch.
#[test]
fn select_unnamed_backlog_excludes_items_already_in_naming_triggered() {
    let watcher = fixture_watcher();
    let block_id = format!("backlog-already-claimed-{}", now_millis());
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        s1.subagents.insert("sub-a".to_string(), fixture_state_for_block(&block_id, "sub-a", "s1"));
        sessions.insert("s1".to_string(), s1);
    }
    {
        let mut naming_triggered = watcher.naming_triggered.lock().unwrap();
        naming_triggered.insert("solo:sub-a".to_string());
    }

    let selected = watcher.select_unnamed_backlog(10);
    assert!(selected.is_empty(), "an already-claimed dispatch_id must never be re-selected");
}

/// Two calls with a limit smaller than the backlog must return disjoint
/// sets — proves the claim inside `select_unnamed_backlog` actually
/// prevents re-selection, which is what makes it safe to fire on every
/// Swarm-pane-open with no extra debounce (`resolve_unnamed_backlog`'s doc
/// comment).
#[test]
fn select_unnamed_backlog_two_calls_return_disjoint_sets_and_respect_limit() {
    let watcher = fixture_watcher();
    let block_id = format!("backlog-disjoint-{}", now_millis());
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        for (i, agent_id) in ["sub-1", "sub-2", "sub-3", "sub-4", "sub-5"].iter().enumerate() {
            let mut state = fixture_state_for_block(&block_id, agent_id, "s1");
            state.info.last_event_at = i as u64;
            s1.subagents.insert(agent_id.to_string(), state);
        }
        sessions.insert("s1".to_string(), s1);
    }

    let first = watcher.select_unnamed_backlog(3);
    assert_eq!(first.len(), 3, "capped at the given limit");

    let second = watcher.select_unnamed_backlog(3);
    assert_eq!(second.len(), 2, "only the 2 remaining unclaimed items are left");

    let first_ids: std::collections::HashSet<String> = first.iter().map(|i| i.dispatch_id()).collect();
    let second_ids: std::collections::HashSet<String> = second.iter().map(|i| i.dispatch_id()).collect();
    assert!(first_ids.is_disjoint(&second_ids), "the two calls must never select the same dispatch_id twice");
    assert_eq!(first_ids.len() + second_ids.len(), 5, "together, every candidate is eventually drained");
}

/// A Workflow dispatch with no currently-visible member (e.g. its member
/// file hasn't been picked up by the filesystem watcher yet — the same
/// lag `reconcile_stale_subagents_does_not_abandon_a_workflow_dispatch_when_a_member_is_not_yet_visible`
/// guards against) has no task prompt to name from — must be silently
/// skipped, not panic or produce an item with an empty representative.
#[test]
fn select_unnamed_backlog_skips_a_workflow_dispatch_with_no_visible_member() {
    let watcher = fixture_watcher();
    let block_id = format!("backlog-no-member-{}", now_millis());
    let dispatch_id = "wf-backlog-orphan";
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        dispatches.insert(dispatch_id.to_string(), fixture_dispatch_state(dispatch_id, &block_id));
    }
    // No matching member ever inserted into `sessions`.

    let selected = watcher.select_unnamed_backlog(10);
    assert!(selected.is_empty());
    assert!(
        !watcher.naming_triggered_contains(dispatch_id),
        "a skipped (never-selected) dispatch must not be claimed either — it should be retried on a later pass"
    );
}

fn p(s: &str) -> PathBuf {
    PathBuf::from(s.replace('/', std::path::MAIN_SEPARATOR_STR))
}

#[test]
fn workflow_id_from_nested_member_path() {
    let path = p("projects/ws/sess-1/subagents/workflows/wf_abc123/agent-a1.jsonl");
    assert_eq!(parse_workflow_id(&path), Some("wf_abc123".to_string()));
}

#[test]
fn workflow_id_from_journal_path() {
    let path = p("projects/ws/sess-1/subagents/workflows/wf_abc123/journal.jsonl");
    assert_eq!(parse_workflow_id(&path), Some("wf_abc123".to_string()));
}

#[test]
fn workflow_id_none_for_direct_subagent() {
    let path = p("projects/ws/subagents/agent-a1.jsonl");
    assert_eq!(parse_workflow_id(&path), None);
}

#[test]
fn workflow_id_none_for_stray_file_in_workflows_dir() {
    let path = p("projects/ws/subagents/workflows/agent-a1.jsonl");
    assert_eq!(parse_workflow_id(&path), None);
}

#[test]
fn session_id_flat_layout() {
    let path = p("projects/proj-enc/subagents/agent-a1.jsonl");
    assert_eq!(derive_session_id(&path), "proj-enc");
}

/// Removes its directory when dropped, including when a failed assertion unwinds out of the test.
/// Unlike a `remove_dir_all` after the assertions, which a panic skips. It does not create the
/// directory: tests that need it to start absent keep that.
struct ScratchGuard(std::path::PathBuf);

impl Drop for ScratchGuard {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).ok();
    }
}

/// A uniquely named path under the temp directory, removed when the guard drops.
fn temp_scratch(prefix: &str) -> (ScratchGuard, std::path::PathBuf) {
    let path = std::env::temp_dir().join(format!("{prefix}{}", now_millis()));
    (ScratchGuard(path.clone()), path)
}

/// A scratch directory under the home these tests have, removed when the returned guard drops, which
/// includes a failed assertion unwinding out of the test. A `remove_dir_all` placed after the
/// assertions never runs in that case, and left these directories behind in the home directory.
/// Tests that use one need to be under home: `nearest_existing_ancestor` floors there, and
/// `std::env::temp_dir()` is not reliably under it (plain /tmp on Linux CI runners).
fn home_scratch(prefix: &str) -> (tempfile::TempDir, std::path::PathBuf) {
    let home = agentmux_common::home::dir().expect("test requires a resolvable home dir");
    let dir = tempfile::Builder::new()
        .prefix(prefix)
        .tempdir_in(&home)
        .expect("create a scratch dir under the home directory");
    let path = dir.path().to_path_buf();
    (dir, path)
}

#[test]
fn a_home_scratch_dir_is_removed_even_when_the_test_that_made_it_fails() {
    let unwound = std::panic::catch_unwind(|| {
        let (_scratch, path) = home_scratch("amx-scratch-guard-test-");
        assert!(path.is_dir(), "the scratch dir exists while the test runs");
        // A failed assertion unwinds out of the test; carry the path out of it.
        std::panic::resume_unwind(Box::new(path));
    });
    let path = *unwound
        .expect_err("the closure always unwinds")
        .downcast::<std::path::PathBuf>()
        .expect("the closure unwinds with its scratch path");
    assert!(!path.exists(), "a failed test must not leave {} behind", path.display());
}

#[test]
fn nearest_existing_ancestor_finds_first_existing_parent() {
    // Must live under the home dir — nearest_existing_ancestor's floor
    // (see its doc comment) would otherwise reject the whole path before
    // ever reaching `dir`. std::env::temp_dir() is NOT reliably under
    // home (e.g. plain /tmp on Linux CI runners), so build the temp path
    // under the home itself.
    let (_dir_scratch, dir) = home_scratch("amx-ancestor-test-");
    std::fs::create_dir_all(&dir).unwrap();

    // dir exists; dir/a/b/c does not.
    let missing = dir.join("a").join("b").join("c");
    assert_eq!(nearest_existing_ancestor(&missing), Some(dir.clone()));
}

#[test]
fn nearest_existing_ancestor_returns_none_for_a_root_that_does_not_exist() {
    // A path with no ancestors at all (bare filename) has nothing to
    // walk up to — real callers always pass an absolute config dir, but
    // the function must not panic on this input.
    assert_eq!(nearest_existing_ancestor(Path::new("bare-name")), None);
}

/// Regression test for reagent's finding on PR #2008: without a floor,
/// a path whose entire ancestor chain up to and including the home
/// directory is missing would walk PAST home — risking a
/// `notify::Watcher::watch` recursive walk of an enormous, unrelated
/// tree. Must return None instead once the walk would have to cross the
/// home directory boundary.
#[test]
fn nearest_existing_ancestor_never_walks_above_the_home_directory() {
    let home = agentmux_common::home::dir().expect("test requires a resolvable home dir");
    // Every ancestor from `missing` up through (and including) `home`
    // is guaranteed nonexistent (home itself always exists, so nest deep enough that none of the
    // intermediate synthetic segments exist either).
    let missing = home
        .join("amx-never-created-1")
        .join("amx-never-created-2")
        .join("amx-never-created-3");
    // `home` itself exists, but it is no place for a recursive watch: it holds Desktop, Documents and
    // Downloads, which macOS asks the person about. The walk gives up there.
    assert_eq!(nearest_existing_ancestor(&missing), None);
}

#[test]
fn nearest_existing_ancestor_stops_short_of_a_folder_macos_protects() {
    if !cfg!(target_os = "macos") {
        return;
    }
    let home = agentmux_common::home::dir().expect("test requires a resolvable home dir");
    let missing = home.join("Documents").join("amx-never-created-1").join("amx-never-created-2");
    assert_eq!(nearest_existing_ancestor(&missing), None);
}

#[test]
fn only_a_folder_below_home_and_outside_the_protected_ones_may_be_created_and_watched() {
    let home = agentmux_common::home::dir().expect("test requires a resolvable home dir");
    assert!(safe_to_create_and_watch(&home.join(".config")));
    assert!(!safe_to_create_and_watch(&home));
    assert!(!safe_to_create_and_watch(Path::new("/")));
    if cfg!(target_os = "macos") {
        assert!(!safe_to_create_and_watch(&home.join("Documents").join("x")));
    }
}

/// Regression test for the observed bug: an agent without an explicit
/// per-account auth dir launches under the shared default auth
/// dir (`~/.agentmux/shared/providers/claude/`), not
/// `derive_claude_config_dir`'s `~/.config/claude-<agent_id>` guess.
/// `resolve_claude_config_dir` must prefer the block's real `cmd:env`
/// over that guess whenever it's actually set.
#[test]
fn resolve_claude_config_dir_prefers_cmd_env_over_the_legacy_guess() {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({ "CLAUDE_CONFIG_DIR": "/agentmux/shared/providers/claude" }),
    );

    let resolved = resolve_claude_config_dir(&meta, "some-agent", None).unwrap();
    assert_eq!(resolved, PathBuf::from("/agentmux/shared/providers/claude"));
}

#[test]
fn resolve_claude_config_dir_falls_back_to_the_legacy_guess_when_cmd_env_is_absent() {
    let meta = crate::backend::obj::MetaMapType::new();
    let resolved = resolve_claude_config_dir(&meta, "SomeAgent", None).unwrap();
    assert_eq!(resolved, derive_claude_config_dir("SomeAgent").unwrap());
}

#[test]
fn resolve_claude_config_dir_falls_back_when_cmd_env_lacks_the_key() {
    let mut meta = crate::backend::obj::MetaMapType::new();
    // cmd:env is present but doesn't carry CLAUDE_CONFIG_DIR (e.g. a
    // non-Claude provider, or a race before the key is written).
    meta.insert("cmd:env".to_string(), serde_json::json!({ "OTHER_VAR": "x" }));

    let resolved = resolve_claude_config_dir(&meta, "SomeAgent", None).unwrap();
    assert_eq!(resolved, derive_claude_config_dir("SomeAgent").unwrap());
}

// SPEC_SUBAGENT_WATCHER_IDENTITY_BOUND_CONFIG_DIR_2026_08_22.md: for an
// identity-bound agent, `cmd:env.CLAUDE_CONFIG_DIR` is a stale launch-time
// snapshot of the GENERIC shared-provider dir — the real, identity-bound
// dir (what `resolve_bound_oauth_config_dir` returns) must win whenever
// it's available, regardless of what `cmd:env` says.
#[test]
fn resolve_claude_config_dir_prefers_the_identity_bound_dir_over_stale_cmd_env() {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({ "CLAUDE_CONFIG_DIR": "/agentmux/shared/providers/claude" }),
    );

    let bound = PathBuf::from("/agentmux/shared/identities/acct-1/claude");
    let resolved = resolve_claude_config_dir(&meta, "some-agent", Some(bound.clone())).unwrap();
    assert_eq!(resolved, bound);
}

// A pane's `cmd:env` snapshot left by a build that kept its accounts under its own channel is no
// dir for this channel's agent: with nothing bound it resolves to nothing (the watch stays put),
// not to that dir and not to the legacy guess; the bound dir still wins over it.
#[test]
fn resolve_claude_config_dir_never_follows_a_snapshot_in_another_channels_identities() {
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(
        "cmd:env".to_string(),
        serde_json::json!({ "CLAUDE_CONFIG_DIR": "/h/.agentmux/channels/some-other-channel/identities/acct-9/claude" }),
    );
    let foreign = |dir: &Path| crate::identity::foreign_dir::is_other_channel_identity_dir(dir, "this-channel");
    assert_eq!(resolve_claude_config_dir_with(&meta, "some-agent", None, foreign), None);
    let shared = PathBuf::from("/h/.agentmux/shared/identities/acct-1/claude");
    assert_eq!(resolve_claude_config_dir_with(&meta, "some-agent", Some(shared.clone()), foreign), Some(shared));
}

#[tokio::test]
async fn watch_agent_falls_back_to_nearest_existing_ancestor_when_config_dir_is_missing() {
    // Regression test for the observed bug: watch_agent() is called from
    // the reactive-register handshake, which fires well before the CLI
    // process has created CLAUDE_CONFIG_DIR on disk. Watching a
    // nonexistent path used to fail outright with no retry, permanently
    // disabling subagent tracking for that agent's whole session.
    // Must live under the home dir — nearest_existing_ancestor's floor
    // would otherwise reject this path outright on platforms where
    // std::env::temp_dir() isn't under home (e.g. plain /tmp on Linux
    // CI runners).
    let (_root_scratch, root) = home_scratch("amx-watch-fallback-test-");
    std::fs::create_dir_all(&root).unwrap(); // ancestor exists...
    let config_dir = root.join("claude-testagent"); // ...but this does not.
    assert!(!config_dir.exists());

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("test-agent", "block-1", config_dir.clone());

    // watch_agent must have succeeded (registered itself) instead of
    // bailing out — the old behavior returned early on the failed
    // notify::watch() call, before ever reaching this point.
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 1);
}

// ── recheck_config_dir / recheck_all_watched_agents (2026-09-04) ──
//
// Root cause: watch_agent's config-dir resolution runs exactly once, at
// reactive-register time — before this agent's identity binding is
// necessarily committed to the DB. If that race is lost, the watcher
// permanently points at a stale/ambient directory for the rest of the
// pane's life, since nothing else ever calls watch_agent again. These
// tests cover recheck_config_dir, the repoint primitive called after an
// identity-bind RPC succeeds (see server/app_api/identity.rs).

#[tokio::test]
async fn recheck_config_dir_is_a_noop_when_agent_is_not_watched() {
    let watcher = Arc::new(fixture_watcher());
    // Nothing registered at all — must not panic or create an entry.
    watcher.recheck_config_dir("never-watched", PathBuf::from("/some/dir"));
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 0);
}

#[tokio::test]
async fn recheck_config_dir_is_a_noop_when_the_directory_is_unchanged() {
    let (_root_scratch, root) = home_scratch("amx-recheck-noop-test-");
    std::fs::create_dir_all(&root).unwrap();

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("agent-1", "block-1", root.clone());
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 1);

    // Same directory the agent is already watching — must not tear down
    // and recreate the watch (which would be observable as a fresh entry
    // even though nothing actually changed).
    watcher.recheck_config_dir("agent-1", root.clone());
    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1);
    assert_eq!(watched[0].config_dir, root);
}

#[tokio::test]
async fn recheck_config_dir_repoints_the_watch_to_the_new_directory() {
    let (_root_scratch, root) = home_scratch("amx-recheck-repoint-test-");
    let old_dir = root.join("ambient");
    let new_dir = root.join("identity-bound");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("agent-1", "block-1", old_dir.clone());
    assert_eq!(watcher.watched_agents.lock().unwrap()[0].config_dir, old_dir);

    watcher.recheck_config_dir("agent-1", new_dir.clone());

    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1, "repoint must replace, not add to, the entry");
    assert_eq!(watched[0].config_dir, new_dir, "must now watch the corrected directory");
    assert!(watched[0].parent_block_ids.contains("block-1"));
}

#[tokio::test]
async fn recheck_config_dir_preserves_all_dependent_blocks_across_a_repoint() {
    let (_root_scratch, root) = home_scratch("amx-recheck-multiblock-test-");
    let old_dir = root.join("ambient");
    let new_dir = root.join("identity-bound");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();

    let watcher = Arc::new(fixture_watcher());
    // Two blocks sharing the same agent_id (e.g. two panes for one agent
    // identity) — watch_agent's own dedup path adds the second as a
    // dependent of the first's shared watcher.
    watcher.watch_agent("agent-1", "block-1", old_dir.clone());
    watcher.watch_agent("agent-1", "block-2", old_dir.clone());
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 1);
    assert_eq!(watcher.watched_agents.lock().unwrap()[0].parent_block_ids.len(), 2);

    watcher.recheck_config_dir("agent-1", new_dir.clone());

    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1);
    assert_eq!(watched[0].config_dir, new_dir);
    assert!(
        watched[0].parent_block_ids.contains("block-1") && watched[0].parent_block_ids.contains("block-2"),
        "repointing must not drop any of the agent's other dependent blocks: {:?}",
        watched[0].parent_block_ids,
    );
}

// Codex P3 on PR #2980: `primary_block_id` (the block whose id the live
// consumer loop actually filters/attributes events against) must be
// preserved EXACTLY across a repoint, never re-derived from the unordered
// `parent_block_ids` set — a `HashSet` has no defined iteration order, so
// picking "any" member could silently swap which pane's session
// subsequent filesystem events get checked against.
#[tokio::test]
async fn recheck_config_dir_preserves_the_exact_primary_block_id_not_an_arbitrary_set_member() {
    let (_root_scratch, root) = home_scratch("amx-recheck-primary-test-");
    let old_dir = root.join("ambient");
    let new_dir = root.join("identity-bound");
    std::fs::create_dir_all(&old_dir).unwrap();
    std::fs::create_dir_all(&new_dir).unwrap();

    let watcher = Arc::new(fixture_watcher());
    // "block-1" registers FIRST — it must stay the primary no matter how
    // many other blocks join afterward or what order a HashSet happens to
    // iterate them in.
    watcher.watch_agent("agent-1", "block-1", old_dir.clone());
    for i in 2..=6 {
        watcher.watch_agent("agent-1", &format!("block-{i}"), old_dir.clone());
    }
    assert_eq!(watcher.watched_agents.lock().unwrap()[0].primary_block_id, "block-1");

    watcher.recheck_config_dir("agent-1", new_dir.clone());

    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1);
    assert_eq!(
        watched[0].primary_block_id, "block-1",
        "the ORIGINAL primary block must survive a repoint unchanged, not be re-picked from the dependent set"
    );
    assert_eq!(watched[0].parent_block_ids.len(), 6, "every dependent block must still be tracked");
}

// Codex P2 on PR #2980: if the replacement watch fails to build (a
// transient resource/permission/filesystem error), the existing
// (stale-but-working) watch must be left in place rather than lost —
// losing it entirely would turn a transient error into a PERMANENT loss of
// Swarm tracking for that agent, since `recheck_all_watched_agents` has
// nothing left in `watched_agents` to find and retry.
#[tokio::test]
async fn recheck_config_dir_keeps_the_old_watch_when_the_replacement_fails_to_build() {
    let (_old_dir_scratch, old_dir) = home_scratch("amx-recheck-buildfail-test-");

    // `nearest_existing_ancestor` (this function's own doc comment) returns
    // `None` outright for any path that isn't under the home directory at
    // all — the only portable way to force that deterministically is a
    // path rooted on a drive letter that doesn't exist on this machine.
    // (`std::env::temp_dir()` does NOT work for this on Windows — it's
    // `%LOCALAPPDATA%\Temp`, itself under home, so it always has an
    // existing ancestor and `build_watch` would succeed for it.)
    let missing_drive = ('D'..='Z')
        .map(|d| format!("{d}:\\"))
        .find(|root| !Path::new(root).exists())
        .expect("test requires at least one unused drive letter");
    let unwatchable_dir = Path::new(&missing_drive).join(format!("amx-recheck-unreachable-{}", now_millis()));

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("agent-1", "block-1", old_dir.clone());
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 1);

    watcher.recheck_config_dir("agent-1", unwatchable_dir);

    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1, "a failed replacement must not remove the existing entry");
    assert_eq!(watched[0].config_dir, old_dir, "must still be watching the original (working) directory");
    assert!(watched[0].parent_block_ids.contains("block-1"));
}

// ── recheck_all_watched_agents scoping (ReAgent P1, round 2, PR #2980) ──
//
// This is called on EVERY agent_identity_link write anywhere in the app,
// with no scoping to the agent whose identity actually changed. Without a
// guard, it would iterate agents whose config_dir was never derived from
// identity resolution at all (the legacy `subagent.WatchAgent` RPC's
// `parent_block_id: ""` entry point, or any block that no longer exists)
// and silently repoint them via `resolve_claude_config_dir`'s last-resort
// `derive_claude_config_dir` guess — the same failure class `watch_agent`'s
// own (reverted) first-attempt self-check hit, one layer up.

#[tokio::test]
async fn recheck_all_watched_agents_skips_the_legacy_empty_block_id_entry_point() {
    let (_explicit_dir_scratch, explicit_dir) = home_scratch("amx-recheck-all-empty-block-test-");
    std::fs::create_dir_all(&explicit_dir).unwrap();

    let watcher = Arc::new(fixture_watcher());
    // Mirrors server/service/misc.rs's legacy manual RPC entry point.
    watcher.watch_agent("manual-agent", "", explicit_dir.clone());

    watcher.recheck_all_watched_agents();

    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1);
    assert_eq!(
        watched[0].config_dir, explicit_dir,
        "an empty-block_id entry must never be repointed by a blanket recheck"
    );
}

#[tokio::test]
async fn recheck_all_watched_agents_skips_an_agent_whose_block_no_longer_exists() {
    let (_explicit_dir_scratch, explicit_dir) = home_scratch("amx-recheck-all-no-block-test-");
    std::fs::create_dir_all(&explicit_dir).unwrap();

    let watcher = Arc::new(fixture_watcher());
    // "block-ghost" is never inserted into mstore — simulates a closed
    // pane, or any caller whose block_id doesn't correspond to a real row.
    watcher.watch_agent("agent-1", "block-ghost", explicit_dir.clone());

    watcher.recheck_all_watched_agents();

    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1);
    assert_eq!(
        watched[0].config_dir, explicit_dir,
        "an agent whose block no longer exists must never be repointed by a blanket recheck"
    );
}

#[tokio::test]
async fn recheck_config_dir_backfills_subagents_missed_while_watching_the_wrong_directory() {
    let (_root_scratch, root) = home_scratch("amx-recheck-backfill-test-");
    let old_dir = root.join("ambient");
    let new_dir = root.join("identity-bound");
    std::fs::create_dir_all(&old_dir).unwrap();
    let session_id = "missed-session";
    let subagents_dir = new_dir.join("projects").join("ws-enc").join(session_id).join("subagents");
    std::fs::create_dir_all(&subagents_dir).unwrap();
    std::fs::write(
        subagents_dir.join("agent-missed.jsonl"),
        "{\"type\":\"result\",\"result\":\"done\"}\n",
    )
    .unwrap();

    let watcher = Arc::new(fixture_watcher());
    // The block must persist the session id it's resuming, exactly as
    // handle_reactive_register reads it for its own (first-registration)
    // backfill call.
    let mut meta = crate::backend::obj::MetaMapType::new();
    meta.insert(
        crate::backend::blockcontroller::core::META_SESSION_ID.to_string(),
        serde_json::Value::String(session_id.to_string()),
    );
    let mut block = crate::backend::obj::Block { oid: "block-1".to_string(), meta, ..Default::default() };
    watcher.mstore.insert(&mut block).unwrap();

    watcher.watch_agent("agent-1", "block-1", old_dir.clone());
    assert_eq!(watcher.list_active().len(), 0, "nothing backfilled yet — watching the wrong dir");

    watcher.recheck_config_dir("agent-1", new_dir.clone());

    let active = watcher.list_active();
    assert_eq!(active.len(), 1, "repoint must backfill this block's own persisted session, same as a fresh reactive-register would");
    assert_eq!(active[0].agent_id, "missed");
    assert_eq!(active[0].session_id, session_id);
}

#[tokio::test]
async fn prune_block_also_tears_down_that_blocks_filesystem_watcher() {
    // Regression test for docs/retro/retro-subagent-watcher-shared-dir-
    // fanout-and-leak-2026-07-23.md Bug B: prune_block used to only clear
    // derived session/dispatch/pending-activity state, leaving the
    // underlying notify watcher (and its dedicated tokio task) running
    // forever for a closed block — which kept re-creating fresh
    // (mis-)attributed entries the next time another agent sharing its
    // watched directory wrote to its own subagent transcript.
    let (_root_scratch, root) = home_scratch("amx-prune-watch-test-");
    std::fs::create_dir_all(&root).unwrap();

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("agent-1", "block-1", root.join("claude-agent-1"));
    watcher.watch_agent("agent-2", "block-2", root.join("claude-agent-2"));
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 2);

    watcher.prune_block("block-1");

    let watched = watcher.watched_agents.lock().unwrap();
    assert_eq!(watched.len(), 1, "prune_block must tear down the closed block's own watcher");
    assert!(
        watched[0].parent_block_ids.contains("block-2"),
        "a different, still-open block's watcher must be untouched"
    );
    drop(watched);
}

#[tokio::test]
async fn prune_block_does_not_kill_a_watcher_still_depended_on_by_another_block() {
    // Regression test for reagent's P1 on the first version of this fix:
    // watch_agent dedupes by agent_id, so two blocks registering the SAME
    // agent_id share one WatchedAgent entry. Pruning the first-registered
    // block must not silently kill live tracking for the second, still-open
    // block sharing that agent identity — only pruning BOTH should tear
    // down the underlying watcher.
    let (_root_scratch, root) = home_scratch("amx-prune-shared-agent-test-");
    std::fs::create_dir_all(&root).unwrap();
    let config_dir = root.join("claude-shared-agent");

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("shared-agent", "block-1", config_dir.clone());
    watcher.watch_agent("shared-agent", "block-2", config_dir.clone());
    // Same agent_id dedupes to one entry, now depended on by both blocks.
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 1);

    watcher.prune_block("block-1");
    {
        let watched = watcher.watched_agents.lock().unwrap();
        assert_eq!(watched.len(), 1, "watcher must survive: block-2 still depends on it");
        assert!(!watched[0].parent_block_ids.contains("block-1"));
        assert!(watched[0].parent_block_ids.contains("block-2"));
    }

    watcher.prune_block("block-2");
    assert_eq!(
        watcher.watched_agents.lock().unwrap().len(),
        0,
        "once the last dependent block is pruned, the watcher must be torn down"
    );
}

#[tokio::test]
async fn unwatch_agent_does_not_kill_a_watcher_still_depended_on_by_another_block() {
    // Regression test for reagent's P1 on the second version of this fix:
    // unwatch_agent is the PRIMARY teardown path (called on every graceful
    // pane close via /agentmux/reactive/unregister — far more common than
    // prune_block's crash/API-delete backstop). It must respect the same
    // parent_block_ids dependency set prune_block/unwatch_block do, or two
    // blocks sharing one agent_id still kill each other's live tracking the
    // moment either one gracefully closes.
    let (_root_scratch, root) = home_scratch("amx-unwatch-agent-shared-test-");
    std::fs::create_dir_all(&root).unwrap();
    let config_dir = root.join("claude-shared-agent");

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("shared-agent", "block-1", config_dir.clone());
    watcher.watch_agent("shared-agent", "block-2", config_dir.clone());
    assert_eq!(watcher.watched_agents.lock().unwrap().len(), 1);

    // block-1's process disconnects gracefully.
    watcher.unwatch_agent("shared-agent", Some("block-1"));
    {
        let watched = watcher.watched_agents.lock().unwrap();
        assert_eq!(watched.len(), 1, "watcher must survive: block-2 still depends on it");
        assert!(!watched[0].parent_block_ids.contains("block-1"));
        assert!(watched[0].parent_block_ids.contains("block-2"));
    }

    // block-2's process disconnects too — now the watcher must go.
    watcher.unwatch_agent("shared-agent", Some("block-2"));
    assert_eq!(
        watcher.watched_agents.lock().unwrap().len(),
        0,
        "once the last dependent block is unwatched, the watcher must be torn down"
    );
}

#[tokio::test]
async fn live_fs_event_is_not_misattributed_to_a_block_that_does_not_own_the_session() {
    // End-to-end regression test for docs/retro/retro-subagent-watcher-
    // shared-dir-fanout-and-leak-2026-07-23.md Bug A: two blocks share
    // one config_dir (the common case — every agent without a
    // per-account auth dir resolves to the same default provider
    // path), so both watchers see the same raw filesystem event. Only
    // the block that actually owns the session (via its own persisted
    // agent:sessionid meta) may record the subagent; the other must
    // drop the event, not misattribute it to itself.
    let (_config_dir_scratch, config_dir) = home_scratch("amx-shared-dir-fanout-test-");
    let session_id = "owned-session";
    let subagents_dir = config_dir.join("projects").join("ws-enc").join(session_id).join("subagents");
    std::fs::create_dir_all(&subagents_dir).unwrap();

    let watcher = Arc::new(fixture_watcher());

    let mut owner_block = crate::backend::obj::Block {
        oid: "block-owner".to_string(),
        meta: {
            let mut m = crate::backend::obj::MetaMapType::new();
            m.insert(
                crate::backend::blockcontroller::core::META_SESSION_ID.to_string(),
                serde_json::Value::String(session_id.to_string()),
            );
            m
        },
        ..Default::default()
    };
    watcher.mstore.insert(&mut owner_block).unwrap();

    let mut other_block = crate::backend::obj::Block {
        oid: "block-other".to_string(),
        meta: {
            let mut m = crate::backend::obj::MetaMapType::new();
            m.insert(
                crate::backend::blockcontroller::core::META_SESSION_ID.to_string(),
                serde_json::Value::String("some-other-session".to_string()),
            );
            m
        },
        ..Default::default()
    };
    watcher.mstore.insert(&mut other_block).unwrap();

    // Both watch the SAME shared config_dir — simulating two agents
    // without a per-account auth dir.
    watcher.watch_agent("agent-owner", "block-owner", config_dir.clone());
    watcher.watch_agent("agent-other", "block-other", config_dir.clone());

    std::fs::write(
        subagents_dir.join("agent-x.jsonl"),
        "{\"type\":\"result\",\"result\":\"done\"}\n",
    )
    .unwrap();

    // Debounce is 200ms; give the watcher's async task ample margin to
    // observe the write and process it.
    tokio::time::sleep(Duration::from_millis(800)).await;

    let active = watcher.list_active();
    assert_eq!(active.len(), 1, "the subagent must be recorded exactly once");
    assert_eq!(
        active[0].parent_block_id, "block-owner",
        "must be attributed to the block that actually owns the session, never the other block sharing its watched directory"
    );
}

#[tokio::test]
async fn live_fs_event_with_empty_block_id_bypasses_the_ownership_check() {
    // Regression test for reagent's P1 on the first version of this fix:
    // the legacy/manual `subagent.WatchAgent` RPC entry point
    // (server/service/misc.rs) deliberately passes block_id="" for callers
    // with no pane to scope events to. No block has oid "", so the new
    // session-ownership gate must not apply to it — otherwise every live
    // event from that path is silently dropped.
    let (_config_dir_scratch, config_dir) = home_scratch("amx-empty-block-id-test-");
    let subagents_dir = config_dir.join("projects").join("ws-enc").join("some-session").join("subagents");
    std::fs::create_dir_all(&subagents_dir).unwrap();

    let watcher = Arc::new(fixture_watcher());
    watcher.watch_agent("manual-agent", "", config_dir.clone());

    std::fs::write(
        subagents_dir.join("agent-x.jsonl"),
        "{\"type\":\"result\",\"result\":\"done\"}\n",
    )
    .unwrap();

    tokio::time::sleep(Duration::from_millis(800)).await;

    let active = watcher.list_active();
    assert_eq!(active.len(), 1, "an empty block_id must not cause every live event to be dropped");
    assert_eq!(active[0].parent_block_id, "");
}

/// Regression test for the observed flood: reopening a pane for an
/// agent identity that has spawned subagents across many past sessions
/// (in this project) must only backfill the ONE session being resumed,
/// not every session the identity has ever run.
#[test]
fn scan_session_subagents_only_backfills_the_named_session() {
    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-session-test-");
    let target_session = "target-session-uuid";
    let other_session = "other-session-uuid";

    let target_dir = config_dir
        .join("projects")
        .join("ws-enc")
        .join(target_session)
        .join("subagents");
    let other_dir = config_dir
        .join("projects")
        .join("ws-enc")
        .join(other_session)
        .join("subagents");
    std::fs::create_dir_all(&target_dir).unwrap();
    std::fs::create_dir_all(&other_dir).unwrap();

    std::fs::write(
        target_dir.join("agent-wanted.jsonl"),
        "{\"type\":\"result\",\"result\":\"done\"}\n",
    )
    .unwrap();
    std::fs::write(
        other_dir.join("agent-unwanted.jsonl"),
        "{\"type\":\"result\",\"result\":\"done\"}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.scan_session_subagents("parent-1", "block-1", &config_dir, target_session);

    let active = watcher.list_active();
    assert_eq!(active.len(), 1, "only the target session's subagent should be backfilled");
    assert_eq!(active[0].agent_id, "wanted");
    assert_eq!(active[0].session_id, target_session);
}

#[test]
fn scan_session_subagents_is_a_noop_for_an_unknown_session_id() {
    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-session-unknown-test-");
    let existing_dir = config_dir
        .join("projects")
        .join("ws-enc")
        .join("some-other-session")
        .join("subagents");
    std::fs::create_dir_all(&existing_dir).unwrap();
    std::fs::write(
        existing_dir.join("agent-a.jsonl"),
        "{\"type\":\"result\",\"result\":\"done\"}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.scan_session_subagents("parent-1", "block-1", &config_dir, "never-existed");

    assert!(watcher.list_active().is_empty(), "unknown session id must not fall back to scanning everything");
}

// ── subagent:backfill_status (docs/retro/retro-activity-dock-flicker-survives-debounce-fix-2026-08-24.md) ──

/// `scan_session_subagents` must publish "started" then "done", in that
/// order, regardless of whether the target session directory is actually
/// found -- the whole point is to bracket the pane's own backfill attempt,
/// not to report whether anything was backfilled.
#[test]
fn scan_session_subagents_publishes_started_then_done_when_session_is_found() {
    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-backfill-status-found-");
    let target_session = "target-session-uuid";
    let target_dir = config_dir.join("projects").join("ws-enc").join(target_session).join("subagents");
    std::fs::create_dir_all(&target_dir).unwrap();
    std::fs::write(
        target_dir.join("agent-wanted.jsonl"),
        "{\"type\":\"result\",\"result\":\"done\"}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    let broker = Arc::new(crate::backend::mps::Broker::new());
    watcher.set_broker(broker.clone());
    watcher.scan_session_subagents("parent-1", "block-status-found", &config_dir, target_session);

    let history = broker.read_event_history(
        crate::backend::mps::EVENT_SUBAGENT_BACKFILL_STATUS,
        "block:block-status-found",
        10,
    );
    let statuses: Vec<Option<&str>> = history
        .iter()
        .map(|e| e.data.as_ref().and_then(|d| d.get("status")).and_then(|v| v.as_str()))
        .collect();
    assert_eq!(statuses, vec![Some("started"), Some("done")], "got: {statuses:?}");
}

/// The other half: even when the session directory is never found at all
/// (the existing `..._is_a_noop_for_an_unknown_session_id` case above),
/// "done" must still fire -- a pane whose backfill attempt found nothing
/// must not be left permanently gated as "still backfilling."
#[test]
fn scan_session_subagents_publishes_started_then_done_when_session_is_not_found() {
    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-backfill-status-notfound-");
    std::fs::create_dir_all(config_dir.join("projects")).unwrap();

    let watcher = fixture_watcher();
    let broker = Arc::new(crate::backend::mps::Broker::new());
    watcher.set_broker(broker.clone());
    watcher.scan_session_subagents("parent-1", "block-status-notfound", &config_dir, "never-existed");

    let history = broker.read_event_history(
        crate::backend::mps::EVENT_SUBAGENT_BACKFILL_STATUS,
        "block:block-status-notfound",
        10,
    );
    let statuses: Vec<Option<&str>> = history
        .iter()
        .map(|e| e.data.as_ref().and_then(|d| d.get("status")).and_then(|v| v.as_str()))
        .collect();
    assert_eq!(statuses, vec![Some("started"), Some("done")], "got: {statuses:?}");
}

/// A `SubagentWatcher` built via bare `fixture_watcher()` (no `set_broker`
/// call) must not panic -- every existing test in this file already
/// exercises this implicitly, but this pins the "no broker wired" no-op
/// posture explicitly, matching `self_ref`'s established convention.
#[test]
fn scan_session_subagents_does_not_panic_without_a_broker_wired() {
    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-backfill-status-nobroker-");
    std::fs::create_dir_all(config_dir.join("projects")).unwrap();

    let watcher = fixture_watcher();
    watcher.scan_session_subagents("parent-1", "block-1", &config_dir, "never-existed");
}

/// reagentx P2 (PR #2781, round 2): two overlapping `scan_session_subagents`
/// calls for the same `parent_block_id` (a block re-registered under a new
/// `agent_id` while an earlier scan for it is still in flight, see
/// `server/reactive.rs`'s caller comment) must not let the OLDER call's
/// "done" fire after a NEWER call has already started -- that would
/// prematurely clear the gate while the newer scan is still running. Tests
/// `is_backfill_generation_current` directly rather than fabricating real
/// thread-level concurrency in a synchronous unit test: the two
/// end-to-end tests above already prove the ordinary (non-overlapping)
/// single-caller path publishes "started" then "done" correctly.
#[test]
fn is_backfill_generation_current_returns_false_once_superseded() {
    let watcher = fixture_watcher();
    watcher.backfill_generation.lock().unwrap().insert("block-1".to_string(), 1);
    assert!(watcher.is_backfill_generation_current("block-1", 1));

    // A newer, overlapping call bumps the generation before generation 1's
    // own scan has finished.
    watcher.backfill_generation.lock().unwrap().insert("block-1".to_string(), 2);
    assert!(
        !watcher.is_backfill_generation_current("block-1", 1),
        "generation 1 must now be considered superseded"
    );
    assert!(watcher.is_backfill_generation_current("block-1", 2));
}

// ── scan_subagents_dir backfill cap (docs/retro/retro-subagent-backfill-storm-oom-2026-07-17.md) ──
//
// A long-lived pane's subagents/ directory accumulates forever; without a
// cap, every cold backfill (pane reopen, srv restart) replays the WHOLE
// history — a live incident hit 1,000+ replayed files across three
// back-to-back srv crash-restarts in under 10 seconds. These tests lock
// in the fix: the cap applies regardless of corpus size, and it always
// keeps the most RECENT files, not an arbitrary subset.

#[test]
fn scan_subagents_dir_caps_cold_backfill_to_the_most_recent_files() {
    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-backfill-cap-test-");
    let session_id = "backfill-cap-session";
    let subagents_dir = config_dir
        .join("projects")
        .join("ws-enc")
        .join(session_id)
        .join("subagents");
    std::fs::create_dir_all(&subagents_dir).unwrap();

    // One more file than the cap, mtimes strictly increasing by index —
    // "newest BACKFILL_MAX_FILES" is unambiguous regardless of directory
    // enumeration order.
    let total = BACKFILL_MAX_FILES + 1;
    for i in 0..total {
        let path = subagents_dir.join(format!("agent-id{i:04}.jsonl"));
        write_agent_file_with_mtime(&path, i as u64);
    }

    let watcher = fixture_watcher();
    watcher.scan_session_subagents("parent-1", "block-1", &config_dir, session_id);

    let active = watcher.list_active();
    assert_eq!(
        active.len(),
        BACKFILL_MAX_FILES,
        "cold backfill must not replay more than the cap regardless of corpus size"
    );
    assert!(
        !active.iter().any(|a| a.agent_id == "id0000"),
        "the single oldest file must be the one dropped"
    );
    assert!(
        active
            .iter()
            .any(|a| a.agent_id == format!("id{:04}", total - 1)),
        "the newest file must always survive the cap"
    );
}

#[test]
fn scan_subagents_dir_processes_workflow_journal_even_beyond_the_member_cap() {
    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-backfill-journal-test-");
    let session_id = "backfill-journal-session";
    let run_dir = config_dir
        .join("projects")
        .join("ws-enc")
        .join(session_id)
        .join("subagents")
        .join("workflows")
        .join("wf_test-run");
    std::fs::create_dir_all(&run_dir).unwrap();

    // More member files than the cap — the cap must still apply here...
    let total = BACKFILL_MAX_FILES + 5;
    for i in 0..total {
        let path = run_dir.join(format!("agent-id{i:04}.jsonl"));
        write_agent_file_with_mtime(&path, i as u64);
    }
    // ...but the run's journal (one small file, not one per member) is
    // always processed regardless — it drives `workflow:updated`/run
    // status, which must stay accurate even when membership is capped.
    std::fs::write(
        run_dir.join("journal.jsonl"),
        "{\"type\":\"started\",\"agent_id\":\"id0000\"}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.scan_session_subagents("parent-1", "block-1", &config_dir, session_id);

    assert_eq!(
        watcher.list_active().len(),
        BACKFILL_MAX_FILES,
        "member files are still capped inside a workflow run"
    );
    let dispatches = watcher.list_dispatches();
    assert_eq!(dispatches.len(), 1, "the run's journal must still be processed");
    assert_eq!(dispatches[0].dispatch_id, "wf_test-run");
}

// ── reconcile_stale_subagents ─────────────────────────────────────────
//
// A stub `Controller` so these tests can control what
// `get_block_controller_status` reports without spinning up a real
// subprocess. `CONTROLLER_REGISTRY` is process-global (shared across
// every test in this binary) — each test below registers its stub
// under a unique, per-test block id (never a literal shared with any
// other test) so parallel test execution can't cross-contaminate.

struct StubController {
    block_id: String,
    turn_active: bool,
    shellprocstatus: &'static str,
}

impl crate::backend::blockcontroller::Controller for StubController {
    fn start(&self, _: crate::backend::obj::MetaMapType, _: Option<serde_json::Value>, _: bool) -> Result<(), String> {
        Ok(())
    }
    fn stop(&self, _: bool, _: &str) -> Result<(), String> {
        Ok(())
    }
    fn get_runtime_status(&self) -> crate::backend::blockcontroller::BlockControllerRuntimeStatus {
        crate::backend::blockcontroller::BlockControllerRuntimeStatus {
            blockid: self.block_id.clone(),
            turn_active: self.turn_active,
            shellprocstatus: self.shellprocstatus.to_string(),
            ..Default::default()
        }
    }
    fn send_input(&self, _: crate::backend::blockcontroller::BlockInputUnion, _: Option<u64>) -> Result<(), String> {
        Ok(())
    }
    fn controller_type(&self) -> &str {
        "stub"
    }
    fn block_id(&self) -> &str {
        &self.block_id
    }
    fn as_any(&self) -> &dyn std::any::Any {
        self
    }
}

fn register_stub_controller(block_id: &str, turn_active: bool) {
    register_stub_controller_as(block_id, turn_active, crate::backend::blockcontroller::STATUS_RUNNING);
}

fn register_stub_controller_as(block_id: &str, turn_active: bool, shellprocstatus: &'static str) {
    crate::backend::blockcontroller::register_controller(
        block_id,
        Arc::new(StubController { block_id: block_id.to_string(), turn_active, shellprocstatus }),
    );
}

#[test]
fn reconcile_stale_subagents_keeps_a_background_subagent_active_while_its_process_lives() {
    let block_id = format!("recon-bg-{}", now_millis());
    register_stub_controller(&block_id, false);
    let dir = tempfile::tempdir().unwrap();
    let subagents = dir.path().join("s1").join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    std::fs::write(subagents.join("agent-sub-a.meta.json"), r#"{"toolUseId":"toolu_bg"}"#).unwrap();
    std::fs::write(
        dir.path().join("s1.jsonl"),
        r#"{"type":"user","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"toolu_bg","content":"launched"}]},"toolUseResult":{"status":"async_launched"}}"#,
    )
    .unwrap();

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        state.info.jsonl_path = subagents.join("agent-sub-a.jsonl").to_string_lossy().into_owned();
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Active);
}

#[test]
fn reconcile_stale_subagents_downgrades_active_to_abandoned_when_parent_turn_is_confirmed_idle() {
    let block_id = format!("recon-idle-{}", now_millis());
    register_stub_controller(&block_id, false);

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Abandoned);
}

#[test]
fn reconcile_stale_subagents_leaves_active_alone_when_parent_turn_is_active() {
    let block_id = format!("recon-active-{}", now_millis());
    register_stub_controller(&block_id, true);

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Active, "a genuinely active parent turn must never be reconciled away");
}

#[test]
fn reconcile_stale_subagents_leaves_active_alone_when_no_controller_is_registered() {
    // No register_stub_controller call — block id is guaranteed unique
    // (per-test suffix) so get_block_controller_status returns None. The
    // public entry point's synchronous behavior is unchanged by the
    // None-retry fix: it queues a bounded retry (`retry_reconcile_once`)
    // rather than leaving the entry untouched forever, but that retry
    // itself silently no-ops here because `fixture_watcher()` is built via
    // bare `new()` (no `self_ref` to upgrade to a real `Arc` — see
    // `retry_reconcile_once`'s doc comment, same "untracked -> safe no-op"
    // convention `trigger_eager_naming` uses). So immediately after this
    // call, nothing has changed yet — covered directly (not via a real
    // spawned retry) by the `_impl(..., retries_remaining: 0)` tests below.
    let block_id = format!("recon-unregistered-{}", now_millis());

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Active);
}

#[test]
fn reconcile_stale_subagents_impl_with_retry_exhausted_leaves_active_alone_when_no_controller_is_registered() {
    // The bounded-retry fix's terminal case: a call with `retries_remaining:
    // 0` (as the real tokio::spawn'd retry chain eventually reaches) and
    // the controller STILL unregistered must give up, not chain into
    // another retry or panic. See
    // SPEC_SWARM_DISPATCH_ATTRIBUTION_AND_LIFECYCLE_2026_08_19.md §3.2.
    let block_id = format!("recon-unregistered-exhausted-{}", now_millis());

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 0);

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Active, "unregistered + retries exhausted must still not guess");
}

#[test]
fn reconcile_stale_subagents_impl_retries_again_when_controller_is_still_unregistered_but_budget_remains() {
    // 2026-09-02 fix: a `None` read with retries_remaining > 0 must queue
    // ANOTHER retry (decrementing the budget), not give up on the first
    // unregistered read the way the old allow_retry:bool version did.
    // Confirmed by checking the entry is untouched (still Active, not yet
    // reconciled) after a call that still has retries left — the real
    // assertion that matters (does it eventually give up vs. loop forever)
    // is covered by the exhausted-vs-registers-before-retry tests either
    // side of this one; this test isolates the "still retrying, not done
    // yet" middle state.
    let block_id = format!("recon-unregistered-midbudget-{}", now_millis());

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    // fixture_watcher() has no self_ref, so the queued retry silently
    // no-ops (same convention as the exhausted-case test above) — this
    // call itself must not touch the entry regardless of retry budget.
    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 3);

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Active, "still unregistered with budget remaining must not reconcile yet");
}

#[test]
fn reconcile_stale_subagents_impl_reconciles_normally_once_the_controller_registers_before_the_retry() {
    // The success path the retry exists for: controller was unregistered
    // on the first attempt, but has since registered (confirmed idle) by
    // the time the retry runs — reconciliation should proceed exactly as
    // if it had been confirmed idle from the start.
    let block_id = format!("recon-registers-before-retry-{}", now_millis());
    register_stub_controller(&block_id, false);

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 0);

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Abandoned);
}

#[test]
fn reconcile_stale_subagents_never_downgrades_an_already_completed_subagent() {
    let block_id = format!("recon-completed-{}", now_millis());
    register_stub_controller(&block_id, false);

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut state = fixture_state("parent-1", "sub-a", "s1");
        state.info.parent_block_id = block_id.clone();
        state.info.status = SubAgentStatus::Completed;
        s1.subagents.insert("sub-a".to_string(), state);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Completed, "a subagent that genuinely finished must stay Completed, not be downgraded");
}

#[test]
fn reconcile_stale_subagents_never_touches_a_sibling_blocks_subagent_in_the_same_session() {
    // Two blocks can both have subagents recorded under the same
    // session_id (the watcher dedupes purely by agent_id — see
    // watch_agent's doc comment). reconcile_stale_subagents only has a
    // confirmed-idle read for the ONE block it was called with; a
    // sibling block sharing that session_id could still be genuinely
    // active, so its subagent must be left alone. Reagent P1 on #2131.
    let idle_block = format!("recon-sibling-idle-{}", now_millis());
    let active_block = format!("recon-sibling-active-{}", now_millis());
    register_stub_controller(&idle_block, false);
    register_stub_controller(&active_block, true);

    let watcher = fixture_watcher();
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut owned = fixture_state("parent-1", "sub-owned", "s1");
        owned.info.parent_block_id = idle_block.clone();
        let mut sibling = fixture_state("parent-2", "sub-sibling", "s1");
        sibling.info.parent_block_id = active_block.clone();
        s1.subagents.insert("sub-owned".to_string(), owned);
        s1.subagents.insert("sub-sibling".to_string(), sibling);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&idle_block, "s1");

    let owned_info = watcher.get_info("sub-owned").expect("sub-owned should still exist");
    assert_eq!(owned_info.status, SubAgentStatus::Abandoned, "this block's own subagent should still be reconciled");
    let sibling_info = watcher.get_info("sub-sibling").expect("sub-sibling should still exist");
    assert_eq!(sibling_info.status, SubAgentStatus::Active, "a sibling block's subagent must never be reconciled by an unrelated block's idle read");
}

#[test]
fn reconcile_stale_subagents_marks_workflow_dispatch_abandoned_when_all_members_done_and_one_abandoned() {
    // SPEC_SWARM_DISPATCH_ATTRIBUTION_AND_LIFECYCLE_2026_08_19.md §3.2's
    // aggregation rule: a Workflow-kind AgentDispatch's own status must
    // become Abandoned (not stay ambiguously Running/Completed) once every
    // member is Completed|Abandoned and at least one is genuinely Abandoned.
    let block_id = format!("recon-wf-abandon-{}", now_millis());
    register_stub_controller(&block_id, false);
    let dispatch_id = "wf-recon-1";

    let watcher = fixture_watcher();
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        dispatches.insert(dispatch_id.to_string(), fixture_dispatch_state(dispatch_id, &block_id));
    }
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut done_member = fixture_state_for_block(&block_id, "sub-done", "s1");
        done_member.info.dispatch_id = dispatch_id.to_string();
        done_member.info.status = SubAgentStatus::Completed;
        let mut still_active_member = fixture_state_for_block(&block_id, "sub-active", "s1");
        still_active_member.info.dispatch_id = dispatch_id.to_string();
        // Left Active — reconcile_stale_subagents will flip this one to
        // Abandoned, which is what should trigger the dispatch-level
        // aggregation (one member done+one already-completed = "all done,
        // at least one abandoned").
        s1.subagents.insert("sub-done".to_string(), done_member);
        s1.subagents.insert("sub-active".to_string(), still_active_member);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let dispatches = watcher.list_dispatches();
    let d = dispatches.iter().find(|d| d.dispatch_id == dispatch_id).expect("dispatch should still exist");
    assert_eq!(d.status, DispatchStatus::Abandoned);
}

/// reagent P2 on PR #2677: a member whose JSONL file hasn't been picked up
/// by the filesystem watcher yet (async notify/debounce lag) is invisible
/// to `member_statuses_by_dispatch`, so the abandonment aggregation must
/// not trust `all_done` when it has fewer statuses than the dispatch's own
/// authoritative `member_count` — otherwise a dispatch could be marked
/// Abandoned based on an incomplete member set.
#[test]
fn reconcile_stale_subagents_does_not_abandon_a_workflow_dispatch_when_a_member_is_not_yet_visible() {
    let block_id = format!("recon-wf-missing-member-{}", now_millis());
    register_stub_controller(&block_id, false);
    let dispatch_id = "wf-recon-missing";

    let watcher = fixture_watcher();
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        let mut state = fixture_dispatch_state(dispatch_id, &block_id);
        // The dispatch itself believes it has 2 members (e.g. from journal
        // `started` records already read) — only 1 is visible below.
        state.info.member_count = 2;
        dispatches.insert(dispatch_id.to_string(), state);
    }
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut only_visible_member = fixture_state_for_block(&block_id, "sub-a", "s1");
        only_visible_member.info.dispatch_id = dispatch_id.to_string();
        // Left Active — reconcile flips it to Abandoned, which alone would
        // satisfy "all done, at least one abandoned" if the second,
        // not-yet-visible member weren't cross-checked against member_count.
        s1.subagents.insert("sub-a".to_string(), only_visible_member);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let dispatches = watcher.list_dispatches();
    let d = dispatches.iter().find(|d| d.dispatch_id == dispatch_id).expect("dispatch should still exist");
    assert_eq!(
        d.status,
        DispatchStatus::Running,
        "must not abandon a dispatch whose member set is incomplete relative to its own member_count"
    );
}

#[test]
fn reconcile_stale_subagents_does_not_touch_workflow_dispatch_status_when_parent_turn_is_active() {
    let block_id = format!("recon-wf-active-{}", now_millis());
    register_stub_controller(&block_id, true);
    let dispatch_id = "wf-recon-2";

    let watcher = fixture_watcher();
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        dispatches.insert(dispatch_id.to_string(), fixture_dispatch_state(dispatch_id, &block_id));
    }
    {
        let mut sessions = watcher.sessions.lock().unwrap();
        let mut s1 = SessionWatch { subagents: HashMap::new() };
        let mut member = fixture_state_for_block(&block_id, "sub-a", "s1");
        member.info.dispatch_id = dispatch_id.to_string();
        s1.subagents.insert("sub-a".to_string(), member);
        sessions.insert("s1".to_string(), s1);
    }

    watcher.reconcile_stale_subagents(&block_id, "s1");

    let dispatches = watcher.list_dispatches();
    let d = dispatches.iter().find(|d| d.dispatch_id == dispatch_id).expect("dispatch should still exist");
    assert_eq!(d.status, DispatchStatus::Running, "a genuinely active parent turn must never abandon the dispatch");
}

/// SPEC_SUBAGENT_LIVE_RECONCILIATION_AND_RETIRE_2026_07_20 §7 Open
/// Question 1: does live reconciliation racing a subagent's own
/// (not-yet-read) `Result` line permanently strand it at `Abandoned`?
/// No — `process_jsonl_change`'s completion check overwrites `status`
/// unconditionally on seeing `Result`, regardless of what it was before,
/// so a late-arriving completion always wins.
#[test]
fn reconcile_stale_subagents_then_late_result_line_ends_completed_not_stuck_abandoned() {
    let block_id = format!("recon-late-result-{}", now_millis());
    register_stub_controller(&block_id, false);

    let (_dir_scratch, dir) = temp_scratch("amx-recon-late-result-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-a.jsonl");
    // Turn ends before the subagent's own Result line has been written —
    // only an assistant message is on disk so far.
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"working\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, true);
    let info = watcher.get_info("sub-a").expect("sub-a should be tracked");
    assert_eq!(info.status, SubAgentStatus::Active);

    // `derive_session_id` returns "unknown" for a flat (non-`subagents/`-
    // nested) test path — matches this file's other flat-layout tests.
    watcher.reconcile_stale_subagents(&block_id, "unknown");
    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Abandoned);

    // The Result line lands moments later (fs-watcher debounce, or the
    // subagent process finishing its write just after the parent's own
    // turn-end fired) — appended, not rewritten, so file_offset tracking
    // from the first process_jsonl_change call stays valid.
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&jsonl_path).unwrap();
        f.write_all(b"{\"type\":\"result\",\"result\":\"done\"}\n").unwrap();
    }
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, true);

    let info = watcher.get_info("sub-a").expect("sub-a should still exist");
    assert_eq!(info.status, SubAgentStatus::Completed, "a late-arriving Result line must win over an earlier Abandoned reconciliation, not be stuck behind it");
}

/// Dispatch-level counterpart (codex P2 on PR #2677): a Workflow dispatch
/// manually forced into `Abandoned` must NOT be stuck there once new member
/// evidence (a completing member) genuinely lands — `refresh_dispatch_info`
/// (triggered by that new evidence, via `update_dispatch_membership`) must
/// recompute, unlike the read-only `list_dispatches()` path which must NOT.
/// Recomputing immediately after fresh evidence yields `Running`, not
/// `Completed` (the 60s quiet window hasn't elapsed) — same lazy-completion
/// behavior a normal, never-abandoned dispatch already has; the point of
/// this test is only that it's no longer PERMANENTLY stuck at `Abandoned`.
#[test]
fn dispatch_marked_abandoned_is_not_stuck_once_new_member_evidence_lands() {
    let (_dir_scratch, dir) = temp_scratch("amx-dispatch-late-evidence-");
    let run_dir = dir.join("subagents").join("workflows").join("wf_late1");
    std::fs::create_dir_all(&run_dir).unwrap();
    let jsonl_path = run_dir.join("agent-member-a.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"working\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    // Force the dispatch into Abandoned, simulating a completed reconcile pass.
    {
        let mut dispatches = watcher.dispatches.lock().unwrap();
        let state = dispatches.get_mut("wf_late1").expect("dispatch should be tracked");
        state.info.status = DispatchStatus::Abandoned;
    }
    let abandoned = watcher.list_dispatches();
    let d = abandoned.iter().find(|d| d.dispatch_id == "wf_late1").unwrap();
    assert_eq!(d.status, DispatchStatus::Abandoned, "read-only list_dispatches() must never clobber Abandoned");

    // New member evidence lands: the member's own Result line.
    {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().append(true).open(&jsonl_path).unwrap();
        f.write_all(b"{\"type\":\"result\",\"result\":\"done\"}\n").unwrap();
    }
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);

    let dispatches = watcher.list_dispatches();
    let d = dispatches.iter().find(|d| d.dispatch_id == "wf_late1").unwrap();
    assert_ne!(d.status, DispatchStatus::Abandoned, "new member evidence must be allowed to move the dispatch off Abandoned, not leave it permanently stuck");
}

/// End-to-end: a subagent JSONL with no terminal `result` line, backfilled
/// via a real `scan_session_subagents` call while the parent's turn is
/// confirmed idle, comes out `Abandoned` — not `Active` forever. This is
/// the exact user-reported symptom (SPEC_SUBAGENT_LIFECYCLE_RECONCILIATION_2026_07_12.md).
#[test]
fn scan_session_subagents_reconciles_an_unterminated_file_to_abandoned_when_parent_turn_is_idle() {
    let block_id = format!("recon-scan-{}", now_millis());
    register_stub_controller(&block_id, false);

    let (_config_dir_scratch, config_dir) = temp_scratch("amx-scan-reconcile-test-");
    let session_id = "target-session-uuid";
    let target_dir = config_dir
        .join("projects")
        .join("ws-enc")
        .join(session_id)
        .join("subagents");
    std::fs::create_dir_all(&target_dir).unwrap();
    // No "type":"result" line — this subagent never got a terminal event,
    // simulating a crash/kill/interrupted-by-restart.
    std::fs::write(
        target_dir.join("agent-crashed.jsonl"),
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"working...\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.scan_session_subagents("parent-1", &block_id, &config_dir, session_id);

    let active = watcher.list_active();
    assert_eq!(active.len(), 1);
    assert_eq!(active[0].agent_id, "crashed");
    assert_eq!(active[0].status, SubAgentStatus::Abandoned);
}

#[test]
fn session_id_nested_workflow_layout() {
    let path = p("projects/ws/sess-uuid/subagents/workflows/wf_x/agent-a1.jsonl");
    assert_eq!(derive_session_id(&path), "sess-uuid");
}

#[test]
fn journal_counts_incremental() {
    let (_dir_scratch, dir) = temp_scratch("amx-journal-test-");
    std::fs::create_dir_all(&dir).unwrap();
    let journal = dir.join("journal.jsonl");

    std::fs::write(
        &journal,
        "{\"type\":\"started\",\"agentId\":\"a1\"}\n{\"type\":\"result\",\"agentId\":\"a1\",\"result\":{}}\n",
    )
    .unwrap();
    let (started, results, offset) = read_journal_counts(&journal, 0).unwrap();
    assert_eq!((started, results), (1, 1));

    // Append two more records; re-read from the saved offset.
    let mut existing = std::fs::read(&journal).unwrap();
    existing.extend_from_slice(
        b"{\"type\":\"started\",\"agentId\":\"a2\"}\n{\"type\":\"started\",\"agentId\":\"a3\"}\n",
    );
    std::fs::write(&journal, existing).unwrap();
    let (started2, results2, _) = read_journal_counts(&journal, offset).unwrap();
    assert_eq!((started2, results2), (2, 0));
}

/// Regression test for a race where the journal writer has flushed a
/// record's bytes but not yet its trailing `\n` (mid-`write!` on a
/// concurrently-appended file). The unterminated line must be neither
/// counted nor consumed — `new_offset` should sit exactly at its start —
/// so the next read picks it up whole once the newline lands, instead of
/// silently losing the record.
#[test]
fn journal_counts_skips_unterminated_trailing_line() {
    let (_dir_scratch, dir) = temp_scratch("amx-journal-test-partial-");
    std::fs::create_dir_all(&dir).unwrap();
    let journal = dir.join("journal.jsonl");

    // One complete record, then a partial record with no trailing newline.
    let first_line = "{\"type\":\"started\",\"agentId\":\"a1\"}\n";
    let partial_line = "{\"type\":\"started\",\"agentId\":\"a2";
    std::fs::write(&journal, format!("{first_line}{partial_line}")).unwrap();

    let (started, results, offset) = read_journal_counts(&journal, 0).unwrap();
    assert_eq!((started, results), (1, 0), "partial trailing line must not be counted");
    assert_eq!(
        offset, first_line.len() as u64,
        "offset must stop at the start of the partial line, not past it"
    );

    // The writer finishes the line; a re-read from the same offset must
    // now see the complete record rather than a truncated/corrupted one.
    let mut existing = std::fs::read(&journal).unwrap();
    existing.extend_from_slice(b"\"}\n");
    std::fs::write(&journal, existing).unwrap();
    let (started2, results2, _) = read_journal_counts(&journal, offset).unwrap();
    assert_eq!((started2, results2), (1, 0), "completed line must be picked up whole, not dropped");
}

// ── backfill replay must not assert false-Active state ───────────────
//
// docs/reports/REPORT_AGENT_PANE_LOAD_RENDER_ARCHITECTURE_2026_08_27.md §2:
// a cold backfill replayed ~200 historical spawns straight into the live
// `Active` set, and `reconcile_stale_subagents` then retracted all 200 a few
// hundred ms later — while the pane was still loading. For that window
// `subagent.ListActive` (the RPC the Activity Dock's rows are built from)
// genuinely returned rows the backend was about to disown, which is what the
// dock rendered as rows appearing and vanishing on every reopen.
//
// These cover the insert-time decision only. The reconcile pass keeps its own
// tests above; it remains the authority whenever the insert can't decide.

/// Writes a single-line transcript with no `result` event — i.e. the file
/// alone gives no reason to think the subagent finished.
fn write_unfinished_transcript(dir: &std::path::Path, agent_id: &str) -> std::path::PathBuf {
    std::fs::create_dir_all(dir).unwrap();
    let p = dir.join(format!("agent-{agent_id}.jsonl"));
    std::fs::write(
        &p,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"working\"}]}}\n",
    )
    .unwrap();
    p
}

#[test]
fn backfill_replay_is_born_abandoned_when_the_parent_turn_is_confirmed_idle() {
    let block_id = format!("backfill-idle-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_dir_scratch, dir) = temp_scratch("amx-backfill-idle-");
    let jsonl_path = write_unfinished_transcript(&dir, "sub-replay");

    let watcher = fixture_watcher();
    // live: false — this is a cold-backfill replay, not a real spawn.
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, false);

    let info = watcher.get_info("sub-replay").expect("subagent recorded");
    assert_eq!(
        info.status,
        SubAgentStatus::Abandoned,
        "a replayed spawn under a confirmed-idle parent must never enter the Active set"
    );
}

#[test]
fn live_spawn_stays_active_even_when_the_parent_turn_reads_idle() {
    // The turn_active flag can lag a genuine spawn, so `live` must win — this
    // is the regression that would break real-time subagent rows.
    let block_id = format!("backfill-live-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_dir_scratch, dir) = temp_scratch("amx-backfill-live-");
    let jsonl_path = write_unfinished_transcript(&dir, "sub-live");

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, true);

    let info = watcher.get_info("sub-live").expect("subagent recorded");
    assert_eq!(info.status, SubAgentStatus::Active);
}

#[test]
fn backfill_replay_stays_active_when_the_parent_turn_is_running() {
    // A live turn can legitimately own still-running subagents whose files are
    // already on disk, so the replay must not disown them. Same predicate
    // `reconcile_stale_subagents` uses, applied earlier.
    let block_id = format!("backfill-busy-{}", now_millis());
    register_stub_controller(&block_id, true);
    let (_dir_scratch, dir) = temp_scratch("amx-backfill-busy-");
    let jsonl_path = write_unfinished_transcript(&dir, "sub-busy");

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, false);

    let info = watcher.get_info("sub-busy").expect("subagent recorded");
    assert_eq!(info.status, SubAgentStatus::Active);
}

#[test]
fn backfill_replay_stays_active_when_no_controller_is_registered() {
    // Unknown, not idle: `scan_session_subagents` can run before the
    // controller registers. Falling back to today's behaviour keeps
    // `reconcile_stale_subagents`'s retry path as the authority rather than
    // guessing Abandoned from absence of information.
    let block_id = format!("backfill-unknown-{}", now_millis());
    let (_dir_scratch, dir) = temp_scratch("amx-backfill-unknown-");
    let jsonl_path = write_unfinished_transcript(&dir, "sub-unknown");

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, false);

    let info = watcher.get_info("sub-unknown").expect("subagent recorded");
    assert_eq!(info.status, SubAgentStatus::Active);
}

#[test]
fn a_finished_replayed_transcript_is_completed_not_abandoned() {
    // The file's own `result` event outranks the turn-idle inference — a
    // subagent that demonstrably finished its work is Completed, and must not
    // be relabelled as abandoned just because it arrived via backfill.
    let block_id = format!("backfill-done-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_dir_scratch, dir) = temp_scratch("amx-backfill-done-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-done.jsonl");
    std::fs::write(
        &jsonl_path,
        concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
            "{\"type\":\"result\",\"result\":\"final answer\"}\n",
        ),
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, false);

    let info = watcher.get_info("sub-done").expect("subagent recorded");
    assert_eq!(info.status, SubAgentStatus::Completed);
}

#[test]
fn a_racing_live_observation_promotes_a_replay_abandoned_entry_back_to_active() {
    // codex P1 on PR #2837. A backfill scan and the filesystem watcher can
    // race on a newly-created transcript: the scan reads the lagging
    // turn_active == false and inserts Abandoned, then the live call arrives.
    // Without the promotion, or_insert_with is skipped (entry exists),
    // ordinary events never revive a status, and reconcile only downgrades
    // Active -> Abandoned — so a genuinely running subagent would read as
    // abandoned until a result line happened to show up.
    let block_id = format!("backfill-race-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_dir_scratch, dir) = temp_scratch("amx-backfill-race-");
    let jsonl_path = write_unfinished_transcript(&dir, "sub-race");

    let watcher = fixture_watcher();

    // 1. Backfill replay wins the race and marks it abandoned.
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, false);
    assert_eq!(
        watcher.get_info("sub-race").expect("recorded").status,
        SubAgentStatus::Abandoned,
        "precondition: the replay inserted it as abandoned"
    );

    // 2. The watcher then observes real activity on the same file.
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"working\"}]}}\n\
         {\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"still here\"}]}}\n",
    )
    .unwrap();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, true);

    assert_eq!(
        watcher.get_info("sub-race").expect("recorded").status,
        SubAgentStatus::Active,
        "a live observation must outrank the replay's inference"
    );
}

#[test]
fn a_line_read_after_the_parents_process_ended_does_not_revive_a_subagent() {
    let block_id = format!("late-line-{}", now_millis());
    register_stub_controller_as(&block_id, false, crate::backend::blockcontroller::STATUS_DONE);
    let (_dir_scratch, dir) = temp_scratch("amx-late-line-");
    let jsonl_path = write_unfinished_transcript(&dir, "sub-late");

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, false);
    assert_eq!(watcher.get_info("sub-late").expect("recorded").status, SubAgentStatus::Abandoned);

    // The process's last line, seen by the file watcher after the process was gone.
    let mut lines = std::fs::read_to_string(&jsonl_path).unwrap();
    lines.push_str("{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"last\"}]}}\n");
    std::fs::write(&jsonl_path, lines).unwrap();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, true);

    assert_eq!(watcher.get_info("sub-late").expect("recorded").status, SubAgentStatus::Abandoned);
}

#[test]
fn a_live_observation_does_not_resurrect_a_completed_subagent() {
    // The promotion is scoped to Abandoned (an inference). Completed is
    // established by the transcript's own result line and must stick, or a
    // trailing live write would flip a finished subagent back to running.
    let block_id = format!("backfill-done-race-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_dir_scratch, dir) = temp_scratch("amx-backfill-done-race-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-fin.jsonl");
    std::fs::write(
        &jsonl_path,
        concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
            "{\"type\":\"result\",\"result\":\"done\"}\n",
        ),
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, false);
    assert_eq!(
        watcher.get_info("sub-fin").expect("recorded").status,
        SubAgentStatus::Completed
    );

    // A trailing live append must not undo that.
    std::fs::write(
        &jsonl_path,
        concat!(
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
            "{\"type\":\"result\",\"result\":\"done\"}\n",
            "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"trailing\"}]}}\n",
        ),
    )
    .unwrap();
    watcher.process_jsonl_change("parent-1", &block_id, &jsonl_path, true);

    assert_eq!(
        watcher.get_info("sub-fin").expect("recorded").status,
        SubAgentStatus::Completed,
        "Completed is observed from the transcript and must not be promoted"
    );
}

// ── parse_event_timestamp ────────────────────────────────────────────────
// docs/retro/retro-activitydock-appears-on-agent-pane-load-2026-09-02.md:
// Claude Code writes `timestamp` as an ISO-8601 STRING, but this was read
// with a bare `as_u64()` (which returns None for a string) and silently
// fell back to `now_millis()`. Every replayed historical subagent therefore
// reported `last_event_at ≈ now`, which becomes the dock row's `endedAt`,
// which kept it inside `RETENTION_MS.stopped` — so long-dead subagents
// rendered as dock rows on every pane (re)open and vanished ~3.4s later.
// Confirmed live: 19 of Lzop's subagents all reported spawned_at ==
// last_event_at == pane-open time, from a transcript dated two months
// earlier.

#[test]
fn parse_event_timestamp_reads_an_iso8601_string_as_real_epoch_millis() {
    // The exact shape observed in a real subagent JSONL.
    let v = serde_json::json!("2026-07-03T08:09:20.743Z");
    let got = parse_event_timestamp(&v).expect("an ISO-8601 string must parse");
    assert_eq!(got, 1783066160743, "must be the transcript's real time, not now");
}

#[test]
fn parse_event_timestamp_still_accepts_numeric_epoch_millis() {
    let v = serde_json::json!(1783066160743u64);
    assert_eq!(parse_event_timestamp(&v), Some(1783066160743));
}

#[test]
fn parse_event_timestamp_returns_none_for_unparseable_values_so_the_caller_can_fall_back() {
    assert_eq!(parse_event_timestamp(&serde_json::json!("not-a-date")), None);
    assert_eq!(parse_event_timestamp(&serde_json::json!(null)), None);
    assert_eq!(parse_event_timestamp(&serde_json::json!({})), None);
}

#[test]
fn parse_event_timestamp_does_not_return_now_for_a_historical_string() {
    // The actual regression guard: whatever this returns, it must NOT be
    // "roughly now" for a two-month-old transcript timestamp. This is the
    // property the dock's retention filter depends on.
    let v = serde_json::json!("2026-07-03T08:09:20.743Z");
    let got = parse_event_timestamp(&v).expect("must parse");
    let now = now_millis();
    assert!(
        now.saturating_sub(got) > 24 * 60 * 60 * 1000,
        "a historical timestamp must read as historical (got {got}, now {now})"
    );
}

/// After a pane close the parent's controller leaves the registry for good,
/// so reconciling must stop at once instead of retrying ~15s of "controller
/// not yet registered" (seen after every mid-turn close in a live test).
#[test]
fn parent_block_closed_is_true_for_a_deleted_or_closing_block_only() {
    let watcher = fixture_watcher();

    // Never existed / deleted → closed.
    assert!(watcher.parent_block_closed(&format!("gone-{}", now_millis())));

    // Exists and not closing → keep the bounded retry (a reopen whose
    // controller simply hasn't registered yet).
    let mut block = crate::backend::obj::Block {
        oid: format!("live-{}", now_millis()),
        parentoref: String::new(),
        version: 1,
        runtimeopts: None,
        stickers: None,
        meta: crate::backend::obj::MetaMapType::new(),
        subblockids: None,
    };
    watcher.mstore.insert(&mut block).unwrap();
    assert!(!watcher.parent_block_closed(&block.oid));

    // Exists but mid-close → closed.
    crate::backend::blockcontroller::mark_closing(&block.oid);
    let closing = watcher.parent_block_closed(&block.oid);
    crate::backend::blockcontroller::unmark_closing(&block.oid);
    assert!(closing);
}

/// A subagent is named by the parent's own description of its task (the Agent
/// tool's `description`, in its sidecar), with no model call.
#[test]
fn a_subagent_is_named_by_the_parents_description() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-test-described-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-d.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();
    std::fs::write(
        dir.join("agent-sub-d.meta.json"),
        r#"{"agentType":"Explore","description":"Research pane color system","toolUseId":"toolu_d","spawnDepth":1}"#,
    )
    .unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    let sessions = watcher.sessions.lock().unwrap();
    let info = &sessions.values().next().unwrap().subagents.get("sub-d").unwrap().info;
    assert_eq!(info.display_name.as_deref(), Some("Research pane color system"));
}

/// A sidecar written after the transcript names the subagent when it lands, and
/// the name is announced once, as `subagent:named`, next to the id's own update.
#[test]
fn a_late_sidecar_names_the_subagent_and_announces_it_once() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-test-late-name-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-n.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();

    let watcher = fixture_watcher();
    let mut rx = watcher.event_bus.register_ws("test-conn", "test-tab").priority;

    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    let _ = drain_event_names(&mut rx);

    std::fs::write(
        dir.join("agent-sub-n.meta.json"),
        r#"{"agentType":"general-purpose","description":"Build PR 2: widget colors","toolUseId":"toolu_n","spawnDepth":1}"#,
    )
    .unwrap();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    assert_eq!(
        drain_event_names(&mut rx),
        vec!["subagent:updated".to_string(), "subagent:named".to_string()]
    );
    {
        let sessions = watcher.sessions.lock().unwrap();
        let info = &sessions.values().next().unwrap().subagents.get("sub-n").unwrap().info;
        assert_eq!(info.display_name.as_deref(), Some("Build PR 2: widget colors"));
    }

    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    assert!(drain_event_names(&mut rx).is_empty(), "name already known — nothing to announce");
}

/// A workflow member's sidecar has no description: it stays unnamed until Haiku
/// names it on demand.
#[test]
fn a_workflow_member_without_a_description_stays_unnamed() {
    let (_dir_scratch, dir) = temp_scratch("amx-subagent-test-wf-member-");
    std::fs::create_dir_all(&dir).unwrap();
    let jsonl_path = dir.join("agent-sub-w.jsonl");
    std::fs::write(
        &jsonl_path,
        "{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"text\",\"text\":\"hi\"}]}}\n",
    )
    .unwrap();
    std::fs::write(dir.join("agent-sub-w.meta.json"), r#"{"agentType":"workflow-subagent","spawnDepth":1}"#).unwrap();

    let watcher = fixture_watcher();
    watcher.process_jsonl_change("parent-1", "block-1", &jsonl_path, true);
    let sessions = watcher.sessions.lock().unwrap();
    let info = &sessions.values().next().unwrap().subagents.get("sub-w").unwrap().info;
    assert_eq!(info.display_name, None);
}

#[test]
fn a_description_becomes_a_one_line_capped_name() {
    use super::completion::display_name_from_description as name;
    assert_eq!(name("  Research   pane\ncolor system "), Some("Research pane color system".to_string()));
    assert_eq!(name("   "), None);
    let long = "word ".repeat(40);
    let capped = name(&long).unwrap();
    assert!(capped.chars().count() <= 80, "{capped}");
    assert!(capped.ends_with('…'));
}

// ── reconcile_stale_subagents_impl: what each member resolves to, and what is announced ──
//
// Written against the one-piece function before it was split into steps, so the same
// scenarios pin the behaviour on both sides of the split.

/// `<root>/<session>.jsonl` holding one `tool_result` line per `(tool_use_id, is_error)`, and
/// the `<root>/<session>/subagents` directory. Returns that directory.
fn reconcile_layout(root: &Path, session: &str, results: &[(&str, bool)]) -> std::path::PathBuf {
    let mut parent = String::new();
    for (id, is_error) in results {
        parent.push_str(&format!(
            "{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"{id}\",\"is_error\":{is_error}}}]}}}}\n"
        ));
    }
    std::fs::write(root.join(format!("{session}.jsonl")), parent).unwrap();
    let subagents = root.join(session).join("subagents");
    std::fs::create_dir_all(&subagents).unwrap();
    subagents
}

/// An `Active` member of `block_id` whose transcript lives in `dir`, with a sidecar naming
/// `tool_use_id` when one is given.
fn reconcile_member(block_id: &str, dir: &Path, agent_id: &str, tool_use_id: Option<&str>) -> SubagentState {
    let jsonl = dir.join(format!("agent-{agent_id}.jsonl"));
    std::fs::create_dir_all(dir).unwrap();
    std::fs::write(&jsonl, "{\"type\":\"assistant\",\"message\":{\"content\":[]}}\n").unwrap();
    if let Some(id) = tool_use_id {
        std::fs::write(dir.join(format!("agent-{agent_id}.meta.json")), format!("{{\"toolUseId\":\"{id}\"}}")).unwrap();
    }
    let mut state = fixture_state_for_block(block_id, agent_id, "s1");
    state.info.jsonl_path = jsonl.to_string_lossy().into_owned();
    state.info.event_count = 7;
    state
}

fn drain_events(rx: &mut tokio::sync::mpsc::Receiver<serde_json::Value>) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while let Ok(msg) = rx.try_recv() {
        if let Some(name) = msg.pointer("/data/data/event").and_then(|v| v.as_str()) {
            out.push((name.to_string(), msg.to_string()));
        }
    }
    out
}

fn insert_members(watcher: &SubagentWatcher, members: Vec<SubagentState>) {
    let mut sessions = watcher.sessions.lock().unwrap();
    let mut s1 = SessionWatch { subagents: HashMap::new() };
    for m in members {
        s1.subagents.insert(m.info.agent_id.clone(), m);
    }
    sessions.insert("s1".to_string(), s1);
}

#[test]
fn reconcile_resolves_each_member_from_the_parents_tool_results_and_announces_both_outcomes() {
    let block_id = format!("recon-mixed-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_scratch, root) = temp_scratch("amx-recon-mixed-");
    std::fs::create_dir_all(&root).unwrap();
    let dir = reconcile_layout(&root, "sess", &[("toolu_ok", false), ("toolu_err", true)]);

    let watcher = fixture_watcher();
    let mut rx = watcher.event_bus.register_ws("test-conn", "test-tab").priority;
    let mut flat = fixture_state_for_block(&block_id, "sub-flat", "s1");
    flat.info.jsonl_path = String::new();
    insert_members(
        &watcher,
        vec![
            reconcile_member(&block_id, &dir, "sub-ok", Some("toolu_ok")),
            reconcile_member(&block_id, &dir, "sub-err", Some("toolu_err")),
            reconcile_member(&block_id, &dir, "sub-cut", Some("toolu_never_returned")),
            reconcile_member(&block_id, &dir, "sub-nosidecar", None),
            flat,
        ],
    );

    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 0);

    let status = |id: &str| watcher.get_info(id).unwrap().status;
    assert_eq!(status("sub-ok"), SubAgentStatus::Completed);
    assert_eq!(status("sub-err"), SubAgentStatus::Completed, "an errored result still returned");
    assert_eq!(status("sub-cut"), SubAgentStatus::Abandoned);
    assert_eq!(status("sub-nosidecar"), SubAgentStatus::Abandoned);
    assert_eq!(status("sub-flat"), SubAgentStatus::Abandoned, "no `subagents` ancestor: the historical inference");

    let events = drain_events(&mut rx);
    let completed: Vec<&String> = events.iter().filter(|(n, _)| n == "subagent:completed").map(|(_, m)| m).collect();
    assert_eq!(completed.len(), 2, "one completed event per resolved member: {events:?}");
    assert!(completed.iter().any(|m| m.contains("sub-ok")) && completed.iter().any(|m| m.contains("sub-err")));
    assert!(completed.iter().all(|m| m.contains(&block_id) && m.contains("\"totalEvents\":7")), "{completed:?}");
    let abandoned: Vec<&String> = events.iter().filter(|(n, _)| n == "subagent:abandoned").map(|(_, m)| m).collect();
    assert_eq!(abandoned.len(), 1, "the abandoned ones go out in one batch: {events:?}");
    for id in ["sub-cut", "sub-nosidecar", "sub-flat"] {
        assert!(abandoned[0].contains(id), "{id} missing from {}", abandoned[0]);
    }
    assert!(!abandoned[0].contains("sub-ok") && !abandoned[0].contains("sub-err"));
}

#[test]
fn reconcile_resolves_a_workflow_member_through_its_deeper_layout() {
    let block_id = format!("recon-wf-deep-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_scratch, root) = temp_scratch("amx-recon-wf-deep-");
    std::fs::create_dir_all(&root).unwrap();
    let dir = reconcile_layout(&root, "sess", &[("toolu_wf", false)]);
    let wf_dir = dir.join("workflows").join("run-1");

    let watcher = fixture_watcher();
    insert_members(&watcher, vec![reconcile_member(&block_id, &wf_dir, "wf-member", Some("toolu_wf"))]);

    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 0);

    assert_eq!(watcher.get_info("wf-member").unwrap().status, SubAgentStatus::Completed);
}

#[test]
fn reconcile_abandons_a_workflow_dispatch_counting_the_members_it_just_completed() {
    // Two members: one resolves Completed, one Abandoned. If the completed member's status
    // were not counted, the dispatch would see 1 of 2 members and be left alone.
    let block_id = format!("recon-wf-count-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_scratch, root) = temp_scratch("amx-recon-wf-count-");
    std::fs::create_dir_all(&root).unwrap();
    let dir = reconcile_layout(&root, "sess", &[("toolu_a", false)]);
    let dispatch_id = "wf-recon-count";

    let watcher = fixture_watcher();
    let mut rx = watcher.event_bus.register_ws("test-conn", "test-tab").priority;
    {
        let mut state = fixture_dispatch_state(dispatch_id, &block_id);
        state.info.member_count = 2;
        watcher.dispatches.lock().unwrap().insert(dispatch_id.to_string(), state);
    }
    let mut a = reconcile_member(&block_id, &dir, "wf-a", Some("toolu_a"));
    a.info.dispatch_id = dispatch_id.to_string();
    let mut b = reconcile_member(&block_id, &dir, "wf-b", Some("toolu_missing"));
    b.info.dispatch_id = dispatch_id.to_string();
    insert_members(&watcher, vec![a, b]);

    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 0);

    let d = watcher.list_dispatches().into_iter().find(|d| d.dispatch_id == dispatch_id).unwrap();
    assert_eq!(d.status, DispatchStatus::Abandoned);
    let names: Vec<String> = drain_events(&mut rx).into_iter().map(|(n, _)| n).collect();
    assert_eq!(names.iter().filter(|n| *n == "dispatch:updated").count(), 1, "{names:?}");

    // A second pass finds nothing Active and the dispatch already Abandoned: no second update.
    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 0);
    let names: Vec<String> = drain_events(&mut rx).into_iter().map(|(n, _)| n).collect();
    assert!(!names.contains(&"dispatch:updated".to_string()), "{names:?}");
}

#[test]
fn reconcile_leaves_a_workflow_dispatch_running_when_every_member_returned() {
    let block_id = format!("recon-wf-allok-{}", now_millis());
    register_stub_controller(&block_id, false);
    let (_scratch, root) = temp_scratch("amx-recon-wf-allok-");
    std::fs::create_dir_all(&root).unwrap();
    let dir = reconcile_layout(&root, "sess", &[("toolu_a", false), ("toolu_b", false)]);
    let dispatch_id = "wf-recon-allok";

    let watcher = fixture_watcher();
    let mut rx = watcher.event_bus.register_ws("test-conn", "test-tab").priority;
    {
        let mut state = fixture_dispatch_state(dispatch_id, &block_id);
        state.info.member_count = 2;
        watcher.dispatches.lock().unwrap().insert(dispatch_id.to_string(), state);
    }
    let mut a = reconcile_member(&block_id, &dir, "wf-a", Some("toolu_a"));
    a.info.dispatch_id = dispatch_id.to_string();
    let mut b = reconcile_member(&block_id, &dir, "wf-b", Some("toolu_b"));
    b.info.dispatch_id = dispatch_id.to_string();
    insert_members(&watcher, vec![a, b]);

    watcher.reconcile_stale_subagents_impl(&block_id, "s1", 0);

    assert_eq!(watcher.get_info("wf-a").unwrap().status, SubAgentStatus::Completed);
    assert_eq!(watcher.get_info("wf-b").unwrap().status, SubAgentStatus::Completed);
    let d = watcher.list_dispatches().into_iter().find(|d| d.dispatch_id == dispatch_id).unwrap();
    assert_eq!(d.status, DispatchStatus::Running, "nothing was abandoned");
    let names: Vec<String> = drain_events(&mut rx).into_iter().map(|(n, _)| n).collect();
    assert!(!names.contains(&"dispatch:updated".to_string()), "{names:?}");
    assert!(!names.contains(&"subagent:abandoned".to_string()), "{names:?}");
}

#[test]
fn reconcile_with_an_idle_parent_and_no_such_session_does_nothing() {
    let block_id = format!("recon-no-session-{}", now_millis());
    register_stub_controller(&block_id, false);
    let watcher = fixture_watcher();
    let mut rx = watcher.event_bus.register_ws("test-conn", "test-tab").priority;

    watcher.reconcile_stale_subagents_impl(&block_id, "no-such-session", 0);

    assert!(drain_events(&mut rx).is_empty());
}

// An agent with its own model server runs in a private config dir, whatever account is bound: that is where its
// helpers' files are.
#[test]
fn an_own_server_agent_is_watched_in_its_private_dir_not_the_accounts() {
    let mstore = crate::backend::storage::store::Store::open_in_memory().unwrap();
    let mut def = crate::backend::storage::store::AgentDefinition {
        slug: "lolly".to_string(),
        ..crate::backend::storage::agents::test_agent_def("def-1", "Lolly", "claude", "", 0, "")
    };
    mstore.agent_def_insert(&mut def).unwrap();
    mstore
        .instance_create(&crate::backend::storage::agents::test_agent_instance("inst-1", "def-1", "block-1", 0))
        .unwrap();
    // The pane's record, which names its agent: what the folder's name is found through.
    let mut block = crate::backend::obj::Block {
        oid: "block-1".to_string(),
        parentoref: String::new(),
        version: 0,
        runtimeopts: None,
        stickers: None,
        meta: [("agentId".to_string(), serde_json::json!("def-1"))].into_iter().collect(),
        subblockids: None,
    };
    mstore.insert(&mut block).unwrap();

    let meta = |env: serde_json::Value| -> crate::backend::obj::MetaMapType { [("cmd:env".to_string(), env)].into_iter().collect() };
    let bound = PathBuf::from("/h/shared/providers/claude");
    let resolve = |env| resolve_run_config_dir(&mstore, "block-1", &meta(env), "agent-1", Some(bound.clone())).unwrap();

    let dir = resolve(serde_json::json!({ "ANTHROPIC_BASE_URL": "http://127.0.0.1:4000" }));
    assert_eq!(dir.parent().and_then(|p| p.file_name()), Some("claude-endpoint".as_ref()), "{dir:?}");
    assert!(dir.file_name().unwrap().to_string_lossy().starts_with("lolly-"), "{dir:?}");

    // Any other agent: the account's dir. Anthropic's own address is no server of its own.
    assert_eq!(resolve(serde_json::json!({})), bound);
    assert_eq!(resolve(serde_json::json!({ "ANTHROPIC_BASE_URL": "https://api.anthropic.com" })), bound);
}
