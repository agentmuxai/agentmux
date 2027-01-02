// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The whole path of a dream with stand-in models. The proposer and the checker answer from the files in `dream_standin/`;
//! everything else is srv's own: the prompt, the rules, the record, the apply and the undo. The memory is a made-up one of
//! over a hundred notes, and the facts it must still hold afterwards are listed beforehand in `dream_standin/facts.txt`.
//! Run with `--nocapture` to read what was proposed, accepted and refused.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::{json, Value};

use super::*;
use crate::server::app_api::dream_exec::{dream_apply_impl, dream_revert_impl, Ran};
use crate::server::app_api::dream_undo::dream_undo_op_impl;
use crate::server::app_api::memory_write_impl;

const AGENT: &str = "agent-standin";
const NOW: i64 = 1_800_000_000_000;
const FACTS: &str = include_str!("dream_standin/facts.txt");
const PROPOSAL: &str = include_str!("dream_standin/proposal.json");
const VERDICTS: &str = include_str!("dream_standin/verdicts.json");

type Files = BTreeMap<PathBuf, Vec<u8>>;

fn add_agent(state: &AppState, dir: &Path) {
    let mut def = crate::backend::storage::AgentDefinition {
        working_directory: dir.to_string_lossy().to_string(),
        ..crate::backend::storage::agents::test_agent_def(AGENT, AGENT, "claude", "host", 0, "")
    };
    state.mstore.agent_def_insert(&mut def).unwrap();
    state
        .mstore
        .agent_content_set(&crate::backend::storage::AgentContent {
            agent_id: AGENT.to_string(),
            content_type: "env".to_string(),
            content: format!("CLAUDE_CONFIG_DIR={}\n", dir.display()),
            updated_at: 0,
        })
        .unwrap();
}

fn facts() -> Vec<(&'static str, &'static str)> {
    FACTS.lines().filter(|l| !l.is_empty()).map(|l| l.split_once('|').expect("file|fact")).collect()
}

fn index_line(name: &str) -> String {
    let stem = name.trim_end_matches(".md");
    format!("- [{stem}]({name}) — {stem}\n")
}

/// The notes as the pass finds them: the listed facts, a finished note, a note with a secret, a note with CRLF line
/// endings, and a note the index does not name.
fn notes(token: &str) -> BTreeMap<String, String> {
    let mut notes: BTreeMap<String, String> = BTreeMap::new();
    for (name, fact) in facts() {
        let text = notes.entry(name.to_string()).or_insert_with(|| format!("# {}\n", name.trim_end_matches(".md")));
        text.push_str(fact);
        text.push('\n');
    }
    notes.insert("move-ovens.md".into(), "---\nstatus: done\n---\n# move-ovens\nThe old ovens are in the back room. This note can be deleted.\n".into());
    notes.get_mut("keys.md").unwrap().push_str(&format!("Portal token: {token}\n"));
    let list = notes.get_mut("closing-list.md").unwrap();
    *list = list.replace('\n', "\r\n");
    let night = notes.get_mut("night-shift.md").unwrap();
    *night = format!("---\nname: night-shift\ndescription: what the night baker does first\n---\n{night}");
    let index: String = notes.keys().filter(|n| n.as_str() != "night-shift.md").map(|n| index_line(n)).collect();
    notes.insert("MEMORY.md".into(), index);
    notes
}

/// Put `written` on disk as the agent's memory; returns the memory folder.
fn seed(state: &AppState, root: &Path, written: &BTreeMap<String, String>) -> PathBuf {
    memory_write_impl(state, AGENT, "MEMORY.md", &written["MEMORY.md"], None).unwrap();
    let memory = snapshot(root).into_keys().find(|p| p.ends_with("MEMORY.md")).unwrap().parent().unwrap().to_path_buf();
    for (name, text) in written {
        std::fs::write(memory.join(name), text).unwrap();
    }
    memory
}

/// Every file under `root`, with its bytes.
fn snapshot(root: &Path) -> Files {
    let mut out = Files::new();
    let mut open = vec![root.to_path_buf()];
    while let Some(dir) = open.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                open.push(path);
            } else {
                out.insert(path.clone(), std::fs::read(&path).unwrap());
            }
        }
    }
    out
}

fn outside(files: &Files, memory: &Path) -> Files {
    files.iter().filter(|(p, _)| !p.starts_with(memory)).map(|(p, b)| (p.clone(), b.clone())).collect()
}

/// The listed facts that a note (not the index) still states on a line of its own.
fn held(memory: &Path) -> BTreeSet<&'static str> {
    let lines: BTreeSet<String> = snapshot(memory)
        .into_iter()
        .filter(|(p, _)| p.file_name().is_some_and(|n| n != "MEMORY.md"))
        .flat_map(|(_, b)| String::from_utf8(b).unwrap().lines().map(str::to_string).collect::<Vec<_>>())
        .collect();
    facts().into_iter().map(|(_, fact)| fact).filter(|f| lines.contains(*f)).collect()
}

fn read(memory: &Path, name: &str) -> Option<Vec<u8>> {
    std::fs::read(memory.join(name)).ok()
}

fn answer(text: String) -> ModelAnswer {
    ModelAnswer { text, model: DEFAULT_MODEL.into(), account_id: String::new(), input_tokens: 900, output_tokens: 80, cost_usd: None }
}

fn own(state: &AppState) -> impl FnOnce(&str) -> DreamAccount + '_ {
    move |id| agent_dream_account(&state.mstore, id)
}

#[tokio::test]
async fn a_dream_with_stand_in_models_loses_no_fact_and_is_undone_to_the_byte() {
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    add_agent(&state, tmp.path());
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let written = notes(&token);
    let memory = seed(&state, tmp.path(), &written);
    let before = snapshot(tmp.path());
    let facts_before = held(&memory);
    assert!(written.len() > 100, "{} files", written.len());
    assert_eq!(facts_before.len(), facts().iter().map(|(_, f)| *f).collect::<BTreeSet<_>>().len());

    // The index as the stand-in proposer leaves it: without the lines of the two notes that go.
    let index_after = written["MEMORY.md"].replace(&index_line("move-ovens.md"), "").replace(&index_line("closing-list.md"), "");
    let mut proposal: Value = serde_json::from_str(PROPOSAL).unwrap();
    proposal["ops"][4]["new_text"] = json!(index_after);
    let proposal = proposal.to_string();
    let (to_proposer, to_checker) = (Mutex::new(String::new()), Mutex::new(String::new()));

    let id = queue_dream(&state, AGENT, trigger::PERSON, NOW).unwrap();
    let settings = Settings { enabled: true, mode: Some(Mode::Review), ..Settings::default() };
    let second = Second {
        proposer_family: "anthropic".into(),
        checker_family: "openai".into(),
        model: BEDROCK_CHECKER.into(),
        autonomous: false,
        call: |_: String, prompt: String| {
            *to_checker.lock().unwrap() = prompt;
            async { Ok(answer(VERDICTS.to_string())) }
        },
    };
    let proposer = |_: Call, prompt: String| {
        *to_proposer.lock().unwrap() = prompt;
        async move { Ok(answer(proposal)) }
    };
    run_next_with(&state, &settings, NOW, own(&state), proposer, Some(second)).await.unwrap();

    // Review mode: the pass waits for the person, and nothing is written.
    let dream = state.id_store.dream_get(&id).unwrap().unwrap();
    assert_eq!(dream.state, dstate::READY, "{} {} {}", dream.hold_reason, dream.error, dream.caps_hit);
    assert_eq!(snapshot(tmp.path()), before);
    assert!(!to_proposer.lock().unwrap().contains(&token) && !to_checker.lock().unwrap().contains(&token), "the secret is in no prompt");
    let ops = state.id_store.dream_ops(&id).unwrap();
    let proposed: Vec<(&str, &str)> = ops.iter().map(|o| (o.op.as_str(), o.filename.as_str())).collect();
    assert_eq!(proposed, [("remove", "move-ovens.md"), ("merge", "closing.md"), ("rewrite", "ovens.md"), ("rewrite", "MEMORY.md")], "{}", dream.caps_hit);
    let notes_of_pass: Vec<String> = serde_json::from_str(&dream.caps_hit).unwrap();
    for sentence in [
        "operation 2 dropped: keys.md is said to keep its facts but was not read",
        "file omitted: keys.md (it looks like it holds a secret)",
    ] {
        assert!(notes_of_pass.iter().any(|n| n == sentence), "{sentence}: {notes_of_pass:?}");
    }
    let checks = state.id_store.dream_checks(&id).unwrap();
    let id_of = |file: &str| ops.iter().find(|o| o.filename == file).unwrap().id.clone();
    let check_of = |file: &str| checks.iter().find(|c| c.op_id == id_of(file)).unwrap();
    for (file, outcome) in [("move-ovens.md", "approved"), ("closing.md", "approved"), ("ovens.md", "refused"), ("MEMORY.md", "approved")] {
        assert_eq!(check_of(file).outcome, outcome, "{file}: {}", check_of(file).why);
    }

    assert!(matches!(dream_apply_impl(&state, &id, trigger::PERSON, NOW + 1).unwrap(), Ran::Done { .. }));
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, dstate::PARTLY);
    let facts_after = held(&memory);
    assert_eq!(facts_before.difference(&facts_after).collect::<Vec<_>>(), Vec::<&&str>::new(), "facts lost");
    assert!(read(&memory, "move-ovens.md").is_none() && read(&memory, "closing-list.md").is_none());
    for kept in ["ovens.md", "supplier-codes.md", "keys.md"] {
        assert_eq!(read(&memory, kept).unwrap(), before[&memory.join(kept)], "{kept}");
    }
    let applied_index = read(&memory, "MEMORY.md").unwrap();
    let index_text = String::from_utf8(applied_index.clone()).unwrap();
    let added = index_text.strip_prefix(&index_after).expect("the proposer's index, then what srv adds");
    assert!(added.contains("](night-shift.md)") && added.lines().filter(|l| !l.trim().is_empty()).count() == 1, "{added}");
    // Outside the memory folder there is one new file: the finished note, in the archive.
    let mut expected = outside(&before, &memory);
    let archived = memory.with_file_name("memory-archive").join(format!("{id}-move-ovens.md"));
    expected.insert(archived, before[&memory.join("move-ovens.md")].clone());
    assert_eq!(outside(&snapshot(tmp.path()), &memory), expected);

    let undo = |file: &str| dream_undo_op_impl(&state, &id, &id_of(file), false, trigger::PERSON, NOW + 2).unwrap();
    let same = |name: &str| assert_eq!(read(&memory, name), before.get(&memory.join(name)).cloned(), "{name}");
    assert!(matches!(undo("move-ovens.md"), Ran::Done { .. }));
    same("move-ovens.md");
    assert!(matches!(undo("closing.md"), Ran::Done { .. }));
    same("closing.md");
    same("closing-list.md");
    // The index is an operation of its own: undoing a removal or a merge does not touch it.
    assert_eq!(read(&memory, "MEMORY.md").unwrap(), applied_index);
    assert!(matches!(undo("MEMORY.md"), Ran::Done { .. }));
    assert_eq!(snapshot(tmp.path()), before, "every file as it was");
    assert_eq!(state.id_store.dream_get(&id).unwrap().unwrap().state, dstate::REVERTED);

    println!("memory: {} files, {} listed facts", written.len(), facts_before.len());
    println!("proposed: 5 operations; {} reached the record", ops.len());
    for o in &ops {
        println!("  {} {}: {} {}", o.op, o.filename, check_of(&o.filename).outcome, check_of(&o.filename).why);
    }
    for n in &notes_of_pass {
        println!("  note on the pass: {n}");
    }
    println!("facts after the apply: {} of {}", facts_after.len(), facts_before.len());
    println!("index line srv added: {}", added.trim());
    println!("undo: move-ovens.md, closing.md and closing-list.md identical; MEMORY.md identical after its own undo; every file identical");
    println!("files outside the memory folder: {} before, unchanged", outside(&before, &memory).len());
}

/// A model answer given by hand: the prompt is written to `<dir>/<step>-prompt.txt`, and the answer is read from
/// `<dir>/<step>-answer.txt` once it is there (write it beside and rename it in, so it is read whole).
async fn answered_by_hand(dir: PathBuf, step: &'static str, prompt: String) -> Result<ModelAnswer, CallFailed> {
    std::fs::write(dir.join(format!("{step}-prompt.txt")), prompt).unwrap();
    let file = dir.join(format!("{step}-answer.txt"));
    println!("waiting for {}", file.display());
    while !file.exists() {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
    Ok(answer(std::fs::read_to_string(file).unwrap()))
}

/// The same memory with real models, where no signed-in instance is there to try it on. By hand only:
/// `DREAM_TRY_DIR=<empty folder> cargo test -p agentmux-srv a_dream_tried_by_hand -- --ignored --nocapture`, then answer
/// `propose-prompt.txt` and `check-prompt.txt` with a model.
#[tokio::test]
#[ignore = "by hand: it waits for model answers"]
async fn a_dream_tried_by_hand_loses_no_fact_and_is_undone_to_the_byte() {
    let dir = PathBuf::from(std::env::var("DREAM_TRY_DIR").expect("DREAM_TRY_DIR names a folder for prompts and answers"));
    std::fs::create_dir_all(&dir).unwrap();
    for step in ["propose", "check"] {
        let _ = std::fs::remove_file(dir.join(format!("{step}-answer.txt")));
    }
    let tmp = tempfile::tempdir().unwrap();
    let state = crate::server::tests::test_state();
    add_agent(&state, tmp.path());
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let memory = seed(&state, tmp.path(), &notes(&token));
    let before = snapshot(tmp.path());
    let facts_before = held(&memory);

    let now = agentmux_common::time::now_ms();
    let id = queue_dream(&state, AGENT, trigger::PERSON, now).unwrap();
    let settings = Settings { enabled: true, mode: Some(Mode::Review), ..Settings::default() };
    let second = Second {
        proposer_family: "anthropic".into(),
        checker_family: "openai".into(),
        model: BEDROCK_CHECKER.into(),
        autonomous: false,
        call: |_: String, prompt: String| {
            assert!(!prompt.contains(&token), "the secret is in no prompt");
            answered_by_hand(dir.clone(), "check", prompt)
        },
    };
    let proposer = |_: Call, prompt: String| {
        assert!(!prompt.contains(&token), "the secret is in no prompt");
        answered_by_hand(dir.clone(), "propose", prompt)
    };
    run_next_with(&state, &settings, now, own(&state), proposer, Some(second)).await.unwrap();

    let dream = state.id_store.dream_get(&id).unwrap().unwrap();
    println!("pass: {} | {} | {} | {}", dream.state, dream.hold_reason, dream.error, dream.caps_hit);
    let checks = state.id_store.dream_checks(&id).unwrap();
    for o in state.id_store.dream_ops(&id).unwrap() {
        let check = checks.iter().find(|c| c.op_id == o.id);
        let (outcome, why) = check.map_or(("unchecked".to_string(), String::new()), |c| (c.outcome.clone(), c.why.clone()));
        println!("== {} {}: {outcome} {why}\n{}", o.op, o.filename, o.new_text);
    }
    assert_eq!(dream.state, dstate::READY, "a change waits for the person");
    assert_eq!(snapshot(tmp.path()), before, "review mode writes nothing");
    assert!(matches!(dream_apply_impl(&state, &id, trigger::PERSON, now + 1).unwrap(), Ran::Done { .. }));
    let lost: Vec<&str> = facts_before.difference(&held(&memory)).copied().collect();
    println!("facts not on a line of their own after the apply: {} of {}: {lost:?}", lost.len(), facts_before.len());
    assert!(matches!(dream_revert_impl(&state, &id, trigger::PERSON, now + 2).unwrap(), Ran::Done { .. }));
    assert_eq!(snapshot(tmp.path()), before, "every file as it was");
    println!("undo: every file identical");
    assert!(lost.is_empty(), "facts lost: {lost:?}");
}
