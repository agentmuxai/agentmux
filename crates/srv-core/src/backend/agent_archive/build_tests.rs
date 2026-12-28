// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::collections::HashMap;
use std::io::Cursor;

use serde_json::json;

use super::build::{build, build_in_pieces, Inputs, Options};
use super::definition::PortableDefinition;
use super::{ArchiveReader, Limits, SignatureState};
use crate::backend::agent_session::OUTPUT_FILE;
use crate::backend::storage::filestore::{FileMeta, FileOpts, FileStore};
use crate::backend::storage::store::Store;
use crate::backend::storage::AgentDefinition;

const KEY: &str = "ghp_a1B2c3D4e5F6g7H8i9J0";

fn put(fs: &FileStore, zone: &str, name: &str, body: &str) {
    let meta: FileMeta = HashMap::new();
    fs.make_file(zone, name, meta, FileOpts::default()).unwrap();
    fs.write_file(zone, name, body.as_bytes()).unwrap();
}

fn line(kind: &str, text: &str) -> String {
    json!({ "type": kind, "session_id": "s", "message": { "id": "m", "role": kind, "content": if kind == "user" { json!(text) } else { json!([{ "type": "text", "text": text }]) } } }).to_string()
}

fn signer(bytes: &[u8]) -> Option<([u8; 32], [u8; 64])> {
    let key = ed25519_dalek::SigningKey::from_bytes(&[9u8; 32]);
    Some((key.verifying_key().to_bytes(), ed25519_dalek::Signer::sign(&key, bytes).to_bytes()))
}

struct World {
    mstore: Store,
    id_store: Store,
    transcripts: FileStore,
    def: AgentDefinition,
    _dir: tempfile::TempDir,
}

fn world() -> World {
    world_with("tests the archive")
}

fn world_with(description: &str) -> World {
    let dir = tempfile::tempdir().unwrap();
    let mstore = Store::open_in_memory().unwrap();
    mstore.set_def_registry(std::sync::Arc::new(crate::registry::DefinitionStore::open(dir.path().join("definitions")).unwrap()));
    let id_store = Store::open_in_memory().unwrap();
    let mut def: AgentDefinition = serde_json::from_value(json!({
        "id": "agent-tester-1", "name": "Tester", "icon": "tools", "provider": "claude", "description": description, "created_at": 1,
        "working_directory": dir.path().to_string_lossy(),
        // None of these may reach the archive.
        "shell": "powershell", "provider_flags": "--dangerously-skip-permissions", "environment": "SECRET_MODE=1", "accounts": "[\"acct\"]",
    }))
    .unwrap();
    mstore.agent_def_insert(&mut def).unwrap();
    let transcripts = FileStore::open_in_memory().unwrap();
    World { mstore, id_store, transcripts, def, _dir: dir }
}

fn opts(history: bool, scrub_shape: bool) -> Options {
    Options { memory: true, history, scrub_shape, hand_over_to: None, app_version: "0.60.48".into(), instance_id: "inst".into(), host_hint: "niche".into() }
}

fn read_all(bytes: Vec<u8>) -> (ArchiveReader<Cursor<Vec<u8>>>, Vec<String>) {
    let mut r = ArchiveReader::open(Cursor::new(bytes), Limits::default()).unwrap();
    r.verify_all().unwrap();
    let paths = r.manifest().parts.iter().map(|p| p.path.clone()).collect();
    (r, paths)
}

#[test]
fn an_agent_is_written_with_its_definition_memory_and_conversation_and_read_back() {
    let w = world();
    let id = w.def.id.clone();
    w.id_store.agent_native_memory_upsert(&id, "notes.md", "remember the plan", None, "", 17, 1).unwrap();
    put(&w.transcripts, &format!("agent:{id}:current"), OUTPUT_FILE, &format!("{}\n{}\n", line("user", "fix the build"), line("assistant", "on it")));
    put(&w.transcripts, &format!("agent:{id}:archive:100"), OUTPUT_FILE, &format!("{}\n", line("user", "an older session")));

    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: Some(&w.transcripts) };
    let (report, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(true, true), Limits::default(), Some(&signer)).unwrap();
    assert_eq!((report.memory_files, report.sessions), (1, 2), "{:?}", report.warnings);

    let (mut r, paths) = read_all(out.into_inner());
    for want in ["agent.json", "memory/notes.md", "history/current.jsonl", "history/archive-100.jsonl", "history/transcript.md"] {
        assert!(paths.iter().any(|p| p == want), "{want} in {paths:?}");
    }
    assert!(matches!(r.signature(), SignatureState::Valid { .. }));
    assert_eq!(r.manifest().agent.uid, id);

    let parsed = PortableDefinition::parse(&r.read_part_bytes("agent.json", 1 << 20).unwrap()).unwrap();
    assert_eq!(parsed.definition.uid, id);
    assert_eq!(parsed.definition.harness, "claude");
    assert!(parsed.dropped.is_empty(), "the writer only writes allowlisted keys: {:?}", parsed.dropped);
    let json = String::from_utf8(r.read_part_bytes("agent.json", 1 << 20).unwrap()).unwrap();
    for never in ["powershell", "dangerously", "SECRET_MODE", "acct"] {
        assert!(!json.contains(never), "{never} is not carried: {json}");
    }

    assert_eq!(r.read_part_bytes("memory/notes.md", 1 << 20).unwrap(), b"remember the plan");
    let md = String::from_utf8(r.read_part_bytes("history/transcript.md", 1 << 20).unwrap()).unwrap();
    assert!(md.contains("fix the build") && md.contains("on it") && md.contains("an older session"), "{md}");
    assert!(md.find("an older session").unwrap() < md.find("fix the build").unwrap(), "oldest first: {md}");
}

#[test]
fn a_value_srv_holds_secret_and_a_key_shape_are_withheld_from_every_part() {
    let w = world();
    let id = w.def.id.clone();
    let held = "archive-canary-5512-QwErTy";
    crate::backend::transcript::withhold::register(held);
    w.id_store.agent_native_memory_upsert(&id, "keys.md", &format!("token {KEY} and {held}"), None, "", 40, 1).unwrap();
    put(&w.transcripts, &format!("agent:{id}:current"), OUTPUT_FILE, &format!("{}\n", line("user", &format!("use {KEY} and {held}"))));
    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: Some(&w.transcripts) };

    let (_, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(true, true), Limits::default(), None).unwrap();
    let (mut r, paths) = read_all(out.into_inner());
    for path in &paths {
        let text = String::from_utf8_lossy(&r.read_part_bytes(path, 1 << 20).unwrap()).to_string();
        assert!(!text.contains(held) && !text.contains(KEY), "{path}: {text}");
    }

    // A move would not run the shape pass: the key shape stays, the held value still does not.
    let (_, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(true, false), Limits::default(), None).unwrap();
    let (mut r, _) = read_all(out.into_inner());
    let text = String::from_utf8_lossy(&r.read_part_bytes("history/current.jsonl", 1 << 20).unwrap()).to_string();
    assert!(text.contains(KEY) && !text.contains(held), "{text}");
}

#[test]
fn a_move_carries_paths_times_branches_and_links_byte_for_byte_and_still_withholds_a_held_value() {
    let w = world();
    let id = w.def.id.clone();
    let held = "archive-canary-9931-ZxCvBn";
    crate::backend::transcript::withhold::register(held);
    let text = "see C:/Users/someone/work/agentmux/crates/srv/src/server/app_api/agent_export.rs at 2026-12-21T10:00:00.000Z on mirin/dreams-groups-panel-2-with-a-long-name and [the spec](https://docs.agentmux.ai/internals/jekt-protocol/) id 3f2504e0-4f89-41d3-9a0c-0305e82c3301 tool_use_id toolu_01A2b3C4d5E6f7G8h9J0k1L2";
    w.id_store.agent_native_memory_upsert(&id, "notes.md", &format!("{text} {held}"), None, "", 40, 1).unwrap();
    put(&w.transcripts, &format!("agent:{id}:current"), OUTPUT_FILE, &format!("{}\n", line("user", &format!("{text} {held}"))));
    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: Some(&w.transcripts) };
    let (_, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(true, false), Limits::default(), None).unwrap();
    let (mut r, _) = read_all(out.into_inner());
    let memory = String::from_utf8(r.read_part_bytes("memory/notes.md", 1 << 20).unwrap()).unwrap();
    let history = String::from_utf8(r.read_part_bytes("history/current.jsonl", 1 << 20).unwrap()).unwrap();
    assert!(memory.contains(text) && history.contains(text), "a move carries the text as it is: {memory} / {history}");
    assert!(!memory.contains(held) && !history.contains(held), "a value AgentMux holds is still withheld");
    assert!(!memory.contains("[hidden text withheld"), "{memory}");
}

#[test]
fn history_off_leaves_the_conversation_out_and_an_agent_without_one_still_exports() {
    let w = world();
    let id = w.def.id.clone();
    put(&w.transcripts, &format!("agent:{id}:current"), OUTPUT_FILE, &format!("{}\n", line("user", "hello")));
    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: Some(&w.transcripts) };
    let (report, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(false, true), Limits::default(), None).unwrap();
    assert_eq!(report.sessions, 0);
    let (r, paths) = read_all(out.into_inner());
    assert_eq!(paths, ["agent.json"]);
    assert_eq!(r.signature(), &SignatureState::Unsigned);

    let bare = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: None };
    let (report, _) = build(Cursor::new(Vec::new()), &w.def, &bare, &opts(true, true), Limits::default(), None).unwrap();
    assert!(report.warnings.iter().any(|w| w.contains("no history store")), "{:?}", report.warnings);
}

#[test]
fn the_description_is_cleaned_like_memory_and_the_stored_seat_is_carried() {
    let held = "definition-canary-8841-PlMnBv";
    crate::backend::transcript::withhold::register(held);
    let w = world_with(&format!("uses {KEY} and {held} to deploy"));
    w.mstore
        .agent_seat_set(&w.def.id, Some(&crate::registry::AgentSeat { role: "worker".into(), area: Some("builds".into()), ..Default::default() }))
        .unwrap();
    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: None };
    for scrub_shape in [true, false] {
        let (_, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(false, scrub_shape), Limits::default(), None).unwrap();
        let (mut r, _) = read_all(out.into_inner());
        let json = String::from_utf8(r.read_part_bytes("agent.json", 1 << 20).unwrap()).unwrap();
        assert!(!json.contains(held), "a held value is withheld whatever scrub says: {json}");
        assert_eq!(json.contains(KEY), !scrub_shape, "{json}");
        let parsed = PortableDefinition::parse(json.as_bytes()).unwrap();
        let seat = parsed.definition.seat.expect("the seat in the shared record is carried, not the empty field of the local row");
        assert_eq!((seat.role.as_str(), seat.area.as_deref()), ("worker", Some("builds")));
    }
}

fn written_definition(w: &World) -> (PortableDefinition, String) {
    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: None };
    let (_, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(false, true), Limits::default(), Some(&signer)).unwrap();
    let (mut r, _) = read_all(out.into_inner());
    let bytes = r.read_part_bytes("agent.json", 1 << 20).unwrap();
    (PortableDefinition::parse(&bytes).unwrap().definition, String::from_utf8(bytes).unwrap())
}

#[test]
fn an_agent_on_the_computers_own_copy_says_so_in_its_file_and_one_on_agentmuxs_copy_writes_the_file_it_always_did() {
    use crate::backend::storage::agent_cli_source::AgentCliSource;
    let w = world();
    let (plain, text) = written_definition(&w);
    assert_eq!(plain.cli_source, None);
    assert!(!text.contains("cli_source"), "an agent on AgentMux's own copy adds no key: {text}");

    w.mstore.agent_cli_source_set(&w.def.id, AgentCliSource::System).unwrap();
    let (system, _) = written_definition(&w);
    assert_eq!(system.cli_source.as_deref(), Some("system"));
}

#[test]
fn a_template_is_not_written_as_the_agent_it_came_from() {
    let mut w = world();
    let mut template = w.def.clone();
    (template.id, template.name, template.slug, template.is_seeded) = ("tmpl-x".into(), "Template".into(), "template".into(), 1);
    w.mstore.agent_def_insert(&mut template).unwrap();
    w.def.parent_id = template.id.clone();
    assert_eq!(written_definition(&w).0.parent_id, "");
    w.def.parent_id = "agent-that-was-forked".to_string();
    assert_eq!(written_definition(&w).0.parent_id, "agent-that-was-forked");
}

#[test]
fn a_long_conversation_goes_in_parts_of_whole_lines_that_together_are_all_of_it() {
    let w = world();
    let id = w.def.id.clone();
    let lines: Vec<String> = (0..40).map(|i| line(if i % 2 == 0 { "user" } else { "assistant" }, &format!("message number {i}"))).collect();
    let body = lines.join("\n") + "\n";
    put(&w.transcripts, &format!("agent:{id}:current"), OUTPUT_FILE, &body);
    put(&w.transcripts, &format!("agent:{id}:archive:100"), OUTPUT_FILE, &format!("{}\n", line("user", "an older session")));

    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: Some(&w.transcripts) };
    let (report, out) = build_in_pieces(Cursor::new(Vec::new()), &w.def, &inputs, &opts(true, false), Limits::default(), None, 500).unwrap();
    assert_eq!(report.sessions, 2, "{:?}", report.warnings);
    assert!(report.warnings.iter().all(|w| !w.contains("left out") && !w.contains("newest")), "nothing is cut: {:?}", report.warnings);

    let (mut r, paths) = read_all(out.into_inner());
    assert!(!paths.iter().any(|p| p == "history/current.jsonl"), "{paths:?}");
    assert!(paths.iter().any(|p| p == "history/archive-100.jsonl"), "a short one stays whole: {paths:?}");
    let mut parts: Vec<String> = paths.iter().filter(|p| p.starts_with("history/current.part-")).cloned().collect();
    parts.sort();
    assert!(parts.len() > 3, "{parts:?}");
    let mut joined = Vec::new();
    for part in &parts {
        let bytes = r.read_part_bytes(part, 1 << 20).unwrap();
        assert!(bytes.ends_with(b"\n"), "a part ends at a line: {part}");
        joined.extend(bytes);
    }
    assert_eq!(String::from_utf8(joined).unwrap(), body, "the parts together are the whole conversation");
    let md = String::from_utf8(r.read_part_bytes("history/transcript.md", 1 << 20).unwrap()).unwrap();
    assert!(md.contains("message number 39"), "{md}");
}

#[test]
fn only_a_hand_over_writes_the_mark_and_the_signature_covers_it() {
    let w = world();
    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: Some(&w.transcripts) };
    let build_with = |hand_over_to: Option<&str>| {
        let o = Options { hand_over_to: hand_over_to.map(str::to_string), ..opts(false, false) };
        let (_, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &o, Limits::default(), Some(&signer)).unwrap();
        out.into_inner()
    };
    let (plain, plain_paths) = read_all(build_with(None));
    assert!(!plain.manifest().was_handed_over() && !plain_paths.iter().any(|p| p == "handover.json"), "{plain_paths:?}");
    assert!(matches!(plain.signature(), SignatureState::Valid { .. }));

    let (mut handed, paths) = read_all(build_with(Some("niche")));
    assert!(handed.manifest().was_handed_over() && paths.iter().any(|p| p == "handover.json"), "{paths:?}");
    assert!(matches!(handed.signature(), SignatureState::Valid { .. }));
    let mark: serde_json::Value = serde_json::from_slice(&handed.read_part_bytes("handover.json", 1 << 16).unwrap()).unwrap();
    assert_eq!(mark["to"], "niche");
    // The mark is in what the signature covers: taking it out of the manifest changes the signed bytes.
    let mut without = handed.manifest().clone();
    without.parts.retain(|p| p.path != "handover.json");
    assert_ne!(without.signed_bytes(), handed.manifest().signed_bytes());
}

#[test]
fn an_agents_own_instructions_travel_and_what_does_not_is_named() {
    let w = world();
    let id = w.def.id.clone();
    w.mstore
        .agent_content_set(&crate::backend::storage::store::AgentContent { agent_id: id.clone(), content_type: "agentmd".into(), content: "always use pnpm".into(), updated_at: 1 })
        .unwrap();
    w.mstore.agent_bundles_set(&id, &["b1".to_string()]).unwrap();
    let inputs = Inputs { mstore: &w.mstore, id_store: &w.id_store, transcripts: None };

    let (report, out) = build(Cursor::new(Vec::new()), &w.def, &inputs, &opts(false, false), Limits::default(), None).unwrap();

    let (mut r, _) = read_all(out.into_inner());
    let parsed = PortableDefinition::parse(&r.read_part_bytes("agent.json", 1 << 20).unwrap()).unwrap();
    assert_eq!(parsed.definition.agentmd.as_deref(), Some("always use pnpm"));
    assert!(parsed.dropped.is_empty(), "{:?}", parsed.dropped);
    assert!(report.warnings.iter().any(|w| w.contains("1 picked instruction set")), "{:?}", report.warnings);
    // The file says so too, for the computer it arrives on.
    assert_eq!(parsed.definition.left_out.and_then(|left| left.words()).as_deref(), Some("1 picked instruction set"));
}
