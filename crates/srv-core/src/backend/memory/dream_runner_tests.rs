// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_prompt::Input;
use crate::backend::storage::dreams::{memory_kind, trigger, Dream};
use serde_json::json;
use std::sync::atomic::{AtomicUsize, Ordering};

const NOW: i64 = 1_800_000_000_000;

fn store(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn queue(s: &Store, id: &str) {
    s.dream_insert(&Dream::queued(id, memory_kind::PERSONAL, "agent-a", trigger::NIGHTLY, NOW)).unwrap();
}

fn files() -> Vec<MemoryFile> {
    let f = |name: &str, hash: &str, text: &str| MemoryFile { name: name.into(), hash: hash.into(), text: text.into() };
    vec![
        f("MEMORY.md", "h0", "- [Tests](tests.md)\n"),
        f("tests.md", "h1", "Run cargo tests one at a time.\n"),
        f("tests__conflict_ab12.md", "h2", "Run cargo tests one at a time on niche.\n"),
    ]
}

fn pass<'a>(id: &'a str, files: &'a [MemoryFile], sessions: &'a [Source], protected: &'a [String]) -> Pass<'a> {
    Pass {
        dream_id: id,
        memory_kind: "personal",
        files,
        sessions,
        protected,
        caps: Caps::default(),
        max_file_bytes: 10_000,
        lessons: false,
        offers: &[],
        today: "2026-12-16",
        targets: &[],
        source_agent: "agent-a",
        held: &[],
        pointers: &[],
        routing: false,
        global_titles: &[],
        short: None,
    }
}

fn answer(ops: serde_json::Value) -> ModelAnswer {
    ModelAnswer {
        text: json!({ "ops": ops }).to_string(),
        model: "small".into(),
        account_id: "acct".into(),
        input_tokens: 700,
        output_tokens: 90,
        cost_usd: Some(0.002),
    }
}

fn remove_conflict_copy() -> serde_json::Value {
    json!([{ "op": "remove", "file": "tests__conflict_ab12.md", "reason": "covered by tests.md",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }])
}

#[tokio::test]
async fn a_good_answer_is_recorded_as_a_proposal_waiting_for_review() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_prompt| async { Ok(answer(remove_conflict_copy())) }).await.unwrap();
    assert_eq!(end, End::Ready { ops: 1, dropped: 0 });
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::READY);
    assert_eq!((d.model.as_str(), d.input_tokens, d.output_tokens, d.cost_known), ("small", 700, 90, true));
    assert!(d.read_set.contains("tests.md") && d.read_set.contains("\"memory\""), "{}", d.read_set);
    let ops = s.dream_ops("d1").unwrap();
    assert_eq!(ops.len(), 1);
    assert_eq!((ops[0].filename.as_str(), ops[0].base_hash.as_str()), ("tests__conflict_ab12.md", "h2"));
}

#[tokio::test]
async fn the_prompt_the_model_gets_is_the_built_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let seen = std::sync::Mutex::new(String::new());
    run(&s, &pass("d1", &fs, &[], &[]), NOW, |p| {
        *seen.lock().unwrap() = p;
        async { Ok(answer(json!([]))) }
    })
    .await
    .unwrap();
    let p = seen.lock().unwrap();
    assert!(p.contains("FILE name=tests.md version=h1") && p.contains("Run cargo tests one at a time."));
}

#[tokio::test]
async fn an_empty_proposal_waits_for_nobody_whatever_the_mode() {
    let fs = files();
    // No second check, review first, on its own: a pass that changes nothing ends the same way in each.
    for (mode, autonomous) in [("off", None), ("review", Some(false)), ("autonomous", Some(true))] {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let checker = autonomous.map(|a| second(a, |_p| async { panic!("there is nothing to check") }));
        let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(json!([]))) }, checker).await.unwrap();
        assert_eq!(end, End::Nothing { dropped: 0 }, "{mode}");
        let d = s.dream_get("d1").unwrap().unwrap();
        assert_eq!((d.state.as_str(), d.decided_by.as_str()), (state::APPLIED, "auto"), "{mode}");
        assert!(d.ended_at_ms.is_some() && d.read_set.contains("tests.md"), "{mode}: what it read is on record");
        assert!(s.dream_ops("d1").unwrap().is_empty());
    }
}

/// A memory of 40 notes of 1 KB, newest first, and the pass's own prompt too long for a runner shown 20,000 bytes.
fn many_notes() -> Vec<MemoryFile> {
    (0..40).map(|i| MemoryFile { name: format!("n{i}.md"), hash: format!("h{i}"), text: format!("Note {i} says something of its own.\n{}\n", "x".repeat(1000)) }).collect()
}

fn rewrite_of(n: usize) -> serde_json::Value {
    let text = many_notes()[n].text.replace("something", "one thing");
    json!([{ "op": "rewrite", "file": format!("n{n}.md"), "new_text": text, "reason": "clearer",
        "evidence": [{ "source": format!("n{n}.md"), "quote": format!("Note {n} says something of its own.") }] }])
}

#[tokio::test]
async fn an_answer_to_the_short_prompt_is_held_against_the_notes_that_prompt_carried() {
    let fs = many_notes();
    let short = Short::of(&pass("d1", &fs, &[], &[]), 20_000).unwrap();
    assert!(short.prompt().len() <= 20_000, "{}", short.prompt().len());
    assert!(short.prompt().contains("FILE name=n0.md") && !short.prompt().contains("FILE name=n39.md"));
    // The last note was not shown, so a change to it is dropped; without the short prompt the same answer stands.
    for (used, end) in [(true, End::Nothing { dropped: 1 }), (false, End::Ready { ops: 1, dropped: 0 })] {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let short = Short::of(&pass("d1", &fs, &[], &[]), 20_000).unwrap();
        let p = Pass { short: Some(&short), ..pass("d1", &fs, &[], &[]) };
        let got = run(&s, &p, NOW, |full| {
            assert!(full.contains("FILE name=n39.md"), "the call is given the pass's own prompt");
            if used {
                short.answered();
            }
            async { Ok(answer(rewrite_of(39))) }
        })
        .await
        .unwrap();
        assert_eq!(got, end);
        let d = s.dream_get("d1").unwrap().unwrap();
        assert_eq!(d.caps_hit.contains("file omitted: n39.md"), used, "{}", d.caps_hit);
        assert_eq!(!d.read_set.contains("\"n39.md\""), used, "the record names what was read");
    }
}

#[tokio::test]
async fn a_dropped_operation_is_named_in_the_entry() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let protected = ["tests.md".to_string()];
    let ops = json!([{ "op": "rewrite", "file": "tests.md", "new_text": "x\n", "reason": "r",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }]);
    let end = run(&s, &pass("d1", &fs, &[], &protected), NOW, |_| async { Ok(answer(ops)) }).await.unwrap();
    assert_eq!(end, End::Nothing { dropped: 1 });
    let d = s.dream_get("d1").unwrap().unwrap();
    assert!(d.caps_hit.contains("operation 0 dropped"), "{}", d.caps_hit);
    assert!(d.caps_hit.contains(NOTHING_LEFT), "the history can tell this from a pass that proposed nothing: {}", d.caps_hit);
}

#[tokio::test]
async fn a_dream_that_is_no_longer_queued_runs_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let calls = AtomicUsize::new(0);
    let p = pass("d1", &fs, &[], &[]);
    let first = run(&s, &p, NOW, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(answer(json!([]))) }
    })
    .await
    .unwrap();
    assert!(matches!(first, End::Nothing { .. }));
    let second = run(&s, &p, NOW, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(answer(json!([]))) }
    })
    .await
    .unwrap();
    assert_eq!(second, End::NotQueued);
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn nothing_to_read_is_a_hold_not_a_failure() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let end = run(&s, &pass("d1", &[], &[], &[]), NOW, |_| async { Ok(answer(json!([]))) }).await.unwrap();
    assert_eq!(end, End::Held("nothing to read".into()));
    assert_eq!(s.dream_get("d1").unwrap().unwrap().state, state::HELD);
}

#[tokio::test]
async fn a_failed_call_fails_the_dream_with_the_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Err("timed out".to_string().into()) }).await.unwrap();
    assert!(matches!(&end, End::Failed(w) if w.contains("timed out")), "{end:?}");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::FAILED);
    assert!(d.error.contains("timed out"));
}

/// The end is when the pass ends, not when it started: the panel keeps a finished pass for a day from its end.
#[tokio::test]
async fn an_end_is_stamped_with_the_time_the_pass_ended() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async {
        std::thread::sleep(std::time::Duration::from_millis(30));
        Err("timed out".to_string().into())
    })
    .await
    .unwrap();
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.started_at_ms, Some(NOW));
    assert!(d.ended_at_ms >= Some(NOW + 30), "{:?}", d.ended_at_ms);
}

#[tokio::test]
async fn an_answer_that_is_not_the_schema_fails_but_the_spend_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let mut a = answer(json!([]));
    a.text = "I tidied the memory.".into();
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(a) }).await.unwrap();
    assert!(matches!(&end, End::Failed(w) if w.contains("refused")), "{end:?}");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.input_tokens, d.cost_known), (state::FAILED, 700, true));
    assert!(s.dream_ops("d1").unwrap().is_empty());
}

#[tokio::test]
async fn an_untrusted_session_label_fails_the_dream_and_sends_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let sessions = [Source { label: "tool", name: "s1".into(), text: "output".into() }];
    let calls = AtomicUsize::new(0);
    let end = run(&s, &pass("d1", &fs, &sessions, &[]), NOW, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(answer(json!([]))) }
    })
    .await
    .unwrap();
    assert!(matches!(end, End::Failed(_)));
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[tokio::test]
async fn a_call_that_failed_after_it_was_billed_keeps_its_spend() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let mut spent = answer(json!([]));
    spent.text = String::new();
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Err(CallFailed { reason: "cut off".into(), spent: Some(spent), skip: false }) })
        .await
        .unwrap();
    assert!(matches!(&end, End::Failed(w) if w.contains("cut off")), "{end:?}");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.input_tokens, d.output_tokens, d.cost_known), (state::FAILED, 700, 90, true));
}

#[tokio::test]
async fn a_store_error_after_the_call_does_not_leave_the_dream_running() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    // The proposal is written once per dream: an operation already there makes the pass's own write fail.
    let mut already = crate::backend::storage::dreams::DreamOp {
        id: "d1-op0".into(),
        dream_id: String::new(),
        seq: 0,
        op: "remove".into(),
        filename: "x.md".into(),
        merged_from: "[]".into(),
        base_hash: "h".into(),
        base_text: String::new(),
        new_text: String::new(),
        reason: String::new(),
        evidence: "[]".into(),
        flags: "[]".into(),
        applied_version_id: String::new(),
        merged_bases: "[]".into(),
    };
    already.id = "d1-prior".into();
    s.dream_ops_insert("d1", &[already]).unwrap();
    let fs = files();
    let r = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }).await;
    assert!(r.is_err(), "{r:?}");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::FAILED);
    assert!(d.error.contains("could not be written"), "{}", d.error);
}

/// Files where `notes.md` is too big for a cap that fits the rest, and that cap.
fn with_an_omitted_file() -> (Vec<MemoryFile>, Caps) {
    let mut fs = files();
    fs.push(MemoryFile { name: "notes.md".into(), hash: "h9".into(), text: "a long note. ".repeat(400) });
    let small = dream_prompt::build(
        &Input { dream_id: "d1", memory_kind: "personal", files: &fs[..3], sessions: &[], protected: &[], lessons: false, offers: &[], targets: &[], routing: false },
        &Caps::default(),
    )
    .unwrap();
    (fs, Caps { max_input_tokens: small.input_tokens + 100, ..Caps::default() })
}

#[tokio::test]
async fn an_add_onto_a_file_the_cap_left_out_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let (fs, caps) = with_an_omitted_file();
    let mut p = pass("d1", &fs, &[], &[]);
    p.caps = caps;
    let ops = json!([{ "op": "add", "file": "notes.md", "new_text": "new text\n", "reason": "r",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }]);
    let end = run(&s, &p, NOW, |_| async { Ok(answer(ops)) }).await.unwrap();
    assert_eq!(end, End::Nothing { dropped: 1 });
    let d = s.dream_get("d1").unwrap().unwrap();
    assert!(d.caps_hit.contains("file omitted: notes.md") && d.caps_hit.contains("exists but was not read"), "{}", d.caps_hit);
}

#[tokio::test]
async fn a_change_to_a_note_whose_name_cannot_be_written_is_dropped_and_the_others_are_proposed() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let mut fs = files();
    fs.push(MemoryFile { name: "api.v2.md".into(), hash: "h9".into(), text: "The second version.\n".into() });
    let mut ops = remove_conflict_copy();
    ops.as_array_mut().unwrap().push(json!({ "op": "remove", "file": "api.v2.md", "reason": "old",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }));
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(ops)) }).await.unwrap();
    assert_eq!(end, End::Ready { ops: 1, dropped: 1 });
    let d = s.dream_get("d1").unwrap().unwrap();
    assert!(d.caps_hit.contains("file omitted: api.v2.md"), "{}", d.caps_hit);
}

#[tokio::test]
async fn a_merge_that_names_a_file_the_cap_left_out_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let (fs, caps) = with_an_omitted_file();
    let mut p = pass("d1", &fs, &[], &[]);
    p.caps = caps;
    let ops = json!([{ "op": "merge", "file": "tests.md", "merged_from": ["notes.md"], "new_text": "merged\n", "reason": "r",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }]);
    let end = run(&s, &p, NOW, |_| async { Ok(answer(ops)) }).await.unwrap();
    assert_eq!(end, End::Nothing { dropped: 1 });
}

#[tokio::test]
async fn a_skipped_pass_is_held_with_its_reason_and_borrows_no_other_account() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let calls = AtomicUsize::new(0);
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Err(CallFailed { reason: "the account is signed out".into(), spent: None, skip: true }) }
    })
    .await
    .unwrap();
    assert!(matches!(&end, End::Held(w) if w == "skipped: the account is signed out"), "{end:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "one call, on the one account");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!((d.state.as_str(), d.hold_reason.as_str()), (state::HELD, "skipped: the account is signed out"));
}

#[tokio::test]
async fn removing_an_older_index_without_merging_it_is_dropped_with_why() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let mut fs = files();
    fs.push(MemoryFile { name: "MEMORY__conflict_9d2eba81.md".into(), hash: "h8".into(), text: "- [Old](old.md) — an old note\n".into() });
    fs.push(MemoryFile { name: "old.md".into(), hash: "h7".into(), text: "An old note.\n".into() });
    let ops = json!([{ "op": "remove", "file": "MEMORY__conflict_9d2eba81.md", "reason": "a duplicate index" }]);
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(ops)) }).await.unwrap();
    assert_eq!(end, End::Nothing { dropped: 1 });
    let d = s.dream_get("d1").unwrap().unwrap();
    assert!(d.caps_hit.contains("operation 0 dropped: the index would lose the entries for old.md"), "{}", d.caps_hit);
    assert!(s.dream_ops("d1").unwrap().is_empty());
}

#[tokio::test]
async fn prose_after_the_answer_is_kept_as_a_note_and_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let said = ModelAnswer { text: format!("```json\n{}\n```\n\nThe index is current; nothing to merge.", json!({ "ops": [] })), ..answer(json!([])) };
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(said) }).await.unwrap();
    assert_eq!(end, End::Nothing { dropped: 0 });
    let d = s.dream_get("d1").unwrap().unwrap();
    assert!(d.caps_hit.contains("the model also said: The index is current; nothing to merge."), "{}", d.caps_hit);
}

// ---- the second check (SPEC_DREAMS_V2 §3.2) ----

fn verdicts(rows: &[(&str, &str)]) -> String {
    let list: Vec<_> = rows
        .iter()
        .enumerate()
        .map(|(i, (file, word))| {
            let problems = if *word == "reject" { json!([{ "kind": "other", "quote": "x", "note": "loses a fact" }]) } else { json!([]) };
            json!({ "op": (i + 1).to_string(), "file": file, "verdict": word, "problems": problems })
        })
        .collect();
    json!({ "verdicts": list }).to_string()
}

fn said(text: String) -> ModelAnswer {
    ModelAnswer { text, model: "gpt-oss".into(), account_id: String::new(), input_tokens: 50, output_tokens: 10, cost_usd: Some(0.001) }
}

fn second<G>(autonomous: bool, call: G) -> Checker<G> {
    Checker { proposer_family: "anthropic".into(), checker_family: "openai".into(), model: "gpt-oss".into(), autonomous, proposer_trusted: None, price: None, proposer_priced: true, call }
}

fn two_ops() -> serde_json::Value {
    json!([
        { "op": "remove", "file": "tests__conflict_ab12.md", "reason": "covered by tests.md",
          "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] },
        { "op": "rewrite", "file": "tests.md", "new_text": "Run cargo tests one at a time, always.\n", "reason": "clearer",
          "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] },
    ])
}

#[tokio::test]
async fn an_autonomous_pass_that_the_checker_approves_waits_checking_to_be_applied() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(true, |_p| async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "approve")]))) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Checked { approved: 1, refused: 0, dropped: 0 });
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::CHECKING);
    assert_eq!((d.input_tokens, d.output_tokens), (750, 100), "the checker's tokens are added to the proposer's");
    let checks = s.dream_checks("d1").unwrap();
    assert_eq!(checks.len(), 1);
    assert_eq!((checks[0].outcome.as_str(), checks[0].checker_model.as_str()), ("approved", "gpt-oss"));
    assert_eq!(checks[0].op_id, s.dream_ops("d1").unwrap()[0].id);
}

#[tokio::test]
async fn a_pass_that_spent_its_budget_on_the_proposer_is_held_and_the_checker_is_not_called() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let calls = AtomicUsize::new(0);
    let checker = second(true, |_p| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "approve")]))) }
    });
    let costly = || async {
        let mut a = answer(remove_conflict_copy());
        a.cost_usd = Some(0.25);
        Ok::<_, CallFailed>(a)
    };
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| costly(), Some(checker)).await.unwrap();
    assert!(matches!(&end, End::Held(why) if why.contains("budget")), "{end:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "the checker was not asked");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::HELD);
    assert!(d.hold_reason.contains("budget"), "{}", d.hold_reason);
    assert!(d.cost_known && (d.cost_usd - 0.25).abs() < 1e-9, "what the proposer cost is kept");
    assert!(s.dream_ops("d1").unwrap().is_empty(), "no operation was recorded for apply");
}

#[tokio::test]
async fn a_check_that_could_take_the_pass_past_its_cap_is_not_made() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // The proposer spent 24 cents of 25. A check that could cost over 1 cent is held back; a cheaper one is made.
    for (output_per_million, held) in [(1.0, true), (0.6, false)] {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let fs = files();
        let calls = AtomicUsize::new(0);
        let checker = Checker {
            price: Some(CheckerPrice { input_per_million: 0.15, output_per_million, max_output_tokens: 12_000 }),
            ..second(true, |_p| {
                calls.fetch_add(1, Ordering::SeqCst);
                async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "approve")]))) }
            })
        };
        let costly = || async {
            let mut a = answer(remove_conflict_copy());
            a.cost_usd = Some(0.24);
            Ok::<_, CallFailed>(a)
        };
        let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| costly(), Some(checker)).await.unwrap();
        assert_eq!(matches!(&end, End::Held(why) if why.contains("budget")), held, "{end:?}");
        assert_eq!(calls.load(Ordering::SeqCst), usize::from(!held));
    }
}

#[tokio::test]
async fn a_check_too_dear_for_any_pass_holds_it_before_the_first_model_is_paid() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    // $25 a million tokens out, 12,000 tokens: 30 cents, over the 25 a pass may spend.
    for (proposer_priced, held) in [(true, true), (false, false)] {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let fs = files();
        let calls = AtomicUsize::new(0);
        let checker = Checker {
            price: Some(CheckerPrice { input_per_million: 5.0, output_per_million: 25.0, max_output_tokens: 12_000 }),
            proposer_priced,
            ..second(true, |_p| async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "approve")]))) })
        };
        let proposer = || async {
            calls.fetch_add(1, Ordering::SeqCst);
            let mut a = answer(remove_conflict_copy());
            a.cost_usd = proposer_priced.then_some(0.01);
            Ok::<_, CallFailed>(a)
        };
        let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| proposer(), Some(checker)).await.unwrap();
        assert_eq!(matches!(&end, End::Held(why) if why.contains("dreams:checkmodel")), held, "{end:?}");
        assert_eq!(calls.load(Ordering::SeqCst), usize::from(!held));
    }
}

#[tokio::test]
async fn a_checker_that_rejects_every_operation_refuses_the_pass() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(true, |_p| async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "reject")]))) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }, Some(checker)).await.unwrap();
    assert!(matches!(&end, End::Refused(why) if why.contains("no operation passed")), "{end:?}");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::REFUSED);
    assert!(d.error.contains("no operation passed"), "{}", d.error);
    let c = &s.dream_checks("d1").unwrap()[0];
    assert_eq!((c.outcome.as_str(), c.by.as_str()), ("refused", "checker"));
    assert!(c.why.contains("rejected") && c.problems.contains("loses a fact"), "{c:?}");
}

#[tokio::test]
async fn one_rejected_operation_leaves_the_other_to_apply() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(true, |_p| async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "approve"), ("tests.md", "reject")]))) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(two_ops())) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Checked { approved: 1, refused: 1, dropped: 0 });
    let checks = s.dream_checks("d1").unwrap();
    let outcomes: Vec<&str> = checks.iter().map(|c| c.outcome.as_str()).collect();
    assert_eq!(outcomes, ["approved", "refused"], "in the order the operations were proposed");
    assert_eq!(s.dream_get("d1").unwrap().unwrap().state, state::CHECKING);
}

#[tokio::test]
async fn in_review_mode_the_verdicts_are_recorded_and_a_person_still_decides() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(false, |_p| async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "reject")]))) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Ready { ops: 1, dropped: 0 });
    assert_eq!(s.dream_get("d1").unwrap().unwrap().state, state::READY);
    assert_eq!(s.dream_checks("d1").unwrap()[0].outcome, "refused");
}

#[tokio::test]
async fn a_checker_that_cannot_be_read_refuses_an_autonomous_pass() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(true, |_p| async { Err(CallFailed::from("the route has no key".to_string())) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }, Some(checker)).await.unwrap();
    assert!(matches!(&end, End::Refused(why) if why.contains("check failed: the route has no key")), "{end:?}");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::REFUSED);
    assert_eq!(s.dream_checks("d1").unwrap()[0].outcome, "refused");
    assert_eq!((d.input_tokens, d.output_tokens), (700, 90), "a call that failed before it was billed adds nothing");
}

#[tokio::test]
async fn in_review_mode_a_checker_that_cannot_be_read_leaves_the_operations_unchecked() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(false, |_p| async { Ok(said("I think this is fine".to_string())) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Ready { ops: 1, dropped: 0 });
    let c = &s.dream_checks("d1").unwrap()[0];
    assert_eq!(c.outcome, "unchecked");
    assert!(c.why.contains("check failed"), "{c:?}");
    assert_eq!(s.dream_get("d1").unwrap().unwrap().state, state::READY);
}

#[tokio::test]
async fn only_a_pass_whose_checker_could_not_be_read_is_marked_as_one_nobody_judged() {
    let mut fs = files();
    for n in [1, 2] {
        fs.push(MemoryFile { name: format!("MEMORY__conflict_{n}.md"), hash: format!("i{n}"), text: "- [Old](old.md)\n".into() });
    }
    fs.push(MemoryFile { name: "old.md".into(), hash: "h7".into(), text: "An old note.\n".into() });
    // Approved without the rewrite that keeps the entry, the two removals lose it together: the rules refuse what is left.
    let ops = json!([
        { "op": "rewrite", "file": "MEMORY.md", "new_text": "- [Tests](tests.md)\n- [Old](old.md)\n", "reason": "one index",
          "evidence": [{ "source": "MEMORY.md", "quote": "- [Tests](tests.md)" }] },
        { "op": "remove", "file": "MEMORY__conflict_1.md", "reason": "covered" },
        { "op": "remove", "file": "MEMORY__conflict_2.md", "reason": "covered" },
    ]);
    let read = verdicts(&[("MEMORY.md", "reject"), ("MEMORY__conflict_1.md", "approve"), ("MEMORY__conflict_2.md", "approve")]);
    for (said_by_checker, unjudged) in [("I think this is fine".to_string(), true), (read, false)] {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let checker = second(true, |_p| async { Ok(said(said_by_checker)) });
        let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(ops.clone())) }, Some(checker)).await.unwrap();
        assert!(matches!(end, End::Refused(_)), "{end:?}");
        let d = s.dream_get("d1").unwrap().unwrap();
        assert_eq!(d.check_failed(), unjudged, "{}", d.error);
    }
}

#[tokio::test]
async fn a_verdict_for_the_wrong_file_refuses_the_whole_pass() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(true, |_p| async { Ok(said(verdicts(&[("tests.md", "approve")]))) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }, Some(checker)).await.unwrap();
    assert!(matches!(&end, End::Refused(why) if why.contains("came back")), "{end:?}");
    assert_eq!(s.dream_checks("d1").unwrap()[0].outcome, "refused");
}

#[tokio::test]
async fn two_models_of_one_maker_hold_the_pass_before_anything_is_sent() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let calls = AtomicUsize::new(0);
    let mut checker = second(true, |_p| async { Ok(said(String::new())) });
    checker.checker_family = "anthropic".into();
    let end = run_with(
        &s,
        &pass("d1", &fs, &[], &[]),
        NOW,
        |_| {
            calls.fetch_add(1, Ordering::SeqCst);
            async { Ok(answer(json!([]))) }
        },
        Some(checker),
    )
    .await
    .unwrap();
    assert!(matches!(&end, End::Held(why) if why.contains("no second provider")), "{end:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "the proposer was not called");
    let d = s.dream_get("d1").unwrap().unwrap();
    assert_eq!(d.state, state::HELD);
    assert!(d.hold_reason.contains("no second provider"), "{}", d.hold_reason);
}

#[tokio::test]
async fn an_empty_autonomous_proposal_is_applied_with_nothing_to_change_and_no_check() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let calls = AtomicUsize::new(0);
    let checker = second(true, |_p| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(said(String::new())) }
    });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(json!([]))) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Nothing { dropped: 0 });
    assert_eq!(s.dream_get("d1").unwrap().unwrap().state, state::APPLIED);
    assert_eq!(calls.load(Ordering::SeqCst), 0, "there was nothing to check");
}

fn rewrite_with_a_link() -> serde_json::Value {
    json!([{ "op": "rewrite", "file": "tests.md", "new_text": "Run cargo tests one at a time.\nSee https://example.com/guide\n", "reason": "adds the guide",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }])
}

#[tokio::test]
async fn an_autonomous_pass_refuses_a_flagged_operation_without_asking_the_checker() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let calls = AtomicUsize::new(0);
    let checker = second(true, |_p| {
        calls.fetch_add(1, Ordering::SeqCst);
        async { Ok(said(String::new())) }
    });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(rewrite_with_a_link())) }, Some(checker)).await.unwrap();
    assert!(matches!(&end, End::Refused(_)), "{end:?}");
    let c = &s.dream_checks("d1").unwrap()[0];
    assert_eq!((c.outcome.as_str(), c.by.as_str()), ("refused", "flag"));
    assert!(c.why.contains("only a person applies it"), "{c:?}");
    assert_eq!(calls.load(Ordering::SeqCst), 0, "nothing was left to check");
}

#[tokio::test]
async fn a_pass_for_review_leaves_a_flagged_operation_to_the_person_unchecked() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let fs = files();
    let checker = second(false, |_p| async { Ok(said(String::new())) });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(rewrite_with_a_link())) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Ready { ops: 1, dropped: 0 });
    let c = &s.dream_checks("d1").unwrap()[0];
    assert_eq!(c.outcome, "unchecked", "a person may apply it; a refusal would stop anyone from applying it");
    assert!(c.why.contains("only a person applies it"), "{c:?}");
}

#[tokio::test]
async fn srvs_line_for_a_flagged_note_is_not_shown_as_the_proposers() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    // The added note carries a link, so only a person applies it and the checker is not asked about it. The link is not on
    // its first line, which is what srv builds the index line from.
    let ops = json!([
        { "op": "add", "file": "gates.md", "new_text": "Run the gates before a push.\nSee https://example.com/gates\n", "reason": "said in a session",
          "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] },
        { "op": "rewrite", "file": "MEMORY.md", "new_text": "- [Tests](tests.md)\nNotes of the build.\n", "reason": "a heading",
          "evidence": [{ "source": "MEMORY.md", "quote": "[Tests](tests.md)" }] },
    ]);
    let sent = std::sync::Mutex::new(String::new());
    let checker = second(true, |p: String| {
        *sent.lock().unwrap() = p;
        async { Ok(said(verdicts(&[("MEMORY.md", "approve")]))) }
    });
    run_with(&s, &pass("d1", &files(), &[], &[]), NOW, |_| async { Ok(answer(ops)) }, Some(checker)).await.unwrap();
    assert!(sent.lock().unwrap().contains("LINES-WRITTEN-BY-SRV (1)"), "{}", sent.lock().unwrap());
}

mod offers {
    use super::*;
    use crate::backend::memory::pollination_match::Kind;
    use crate::backend::storage::pollination_offers::{intent, kind, state as ostate, NewOffer, Placed};

    const OFFERED_NOTE: &str = "---\nname: cache cleanup\ndescription: how the build cache is cleaned\nmetadata:\n  type: project\n---\nClean the cache with the sweep script each week.\n";

    fn offer(s: &Store) -> String {
        let n = NewOffer {
            source_agent: "src",
            receiver_agent: "agent-a",
            source_note: "cache.md",
            source_version: "v1",
            text: OFFERED_NOTE,
            kind: kind::FACT,
            intent: intent::SHARE,
            reason: "it fits the receiver's area",
            source_dream_id: "sp1",
            source_op_id: "",
            now_ms: NOW,
        };
        match s.offer_place(&n).unwrap() {
            Placed::Placed(o) => o.id,
            Placed::Refused(why) => panic!("refused: {why}"),
        }
    }

    fn offered<'a>(id: &'a str) -> Offered<'a> {
        Offered { id, source_name: "Builder", source_note: "cache.md", kind: Kind::Fact, text: OFFERED_NOTE, why: "it fits the receiver's area" }
    }

    fn says(offers: serde_json::Value) -> ModelAnswer {
        ModelAnswer { text: json!({ "ops": [], "offers": offers }).to_string(), ..answer(json!([])) }
    }

    #[tokio::test]
    async fn the_prompt_carries_an_offer_as_data_with_who_sent_it_and_why() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let id = offer(&s);
        let (fs, os) = (files(), [offered(&id)]);
        let seen = std::sync::Mutex::new(String::new());
        let p = Pass { offers: &os, today: "2026-12-16", ..pass("d1", &fs, &[], &[]) };
        run(&s, &p, NOW, |prompt| {
            *seen.lock().unwrap() = prompt;
            async { Ok(answer(json!([]))) }
        })
        .await
        .unwrap();
        let p = seen.lock().unwrap();
        assert!(p.contains(&format!("OFFER id={id} from=Builder kind=fact note=cache.md why=it fits the receiver's area")), "{p}");
        assert!(p.contains("Clean the cache with the sweep script each week."));
        assert!(p.contains("Some blocks are OFFER blocks"));
    }

    #[tokio::test]
    async fn a_pass_with_no_offers_is_told_nothing_about_them() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let fs = files();
        let seen = std::sync::Mutex::new(String::new());
        run(&s, &pass("d1", &fs, &[], &[]), NOW, |prompt| {
            *seen.lock().unwrap() = prompt;
            async { Ok(answer(json!([]))) }
        })
        .await
        .unwrap();
        let p = seen.lock().unwrap();
        assert!(!p.contains("Some blocks are OFFER blocks"), "{p}");
        assert!(!p.contains("\"offers\""), "{p}");
    }

    #[tokio::test]
    async fn a_keep_is_recorded_as_an_add_tied_to_its_offer_which_stays_open_until_it_is_applied() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let id = offer(&s);
        let (fs, os) = (files(), [offered(&id)]);
        let p = Pass { offers: &os, today: "2026-12-16", ..pass("d1", &fs, &[], &[]) };
        let keep = json!([{ "offer": id, "decision": "keep", "file": "cache-cleanup.md", "reason": "about our cache" }]);
        let end = run(&s, &p, NOW, |_| async { Ok(says(keep)) }).await.unwrap();
        assert_eq!(end, End::Ready { ops: 2, dropped: 0 });
        let ops = s.dream_ops("d1").unwrap();
        assert_eq!((ops[0].op.as_str(), ops[0].filename.as_str()), ("add", "cache-cleanup.md"));
        // The kept note is new and nothing indexed it, so srv writes its line.
        assert!(ops[1].filename == "MEMORY.md" && ops[1].new_text.contains("](cache-cleanup.md)"), "{}", ops[1].new_text);
        assert!(ops[0].new_text.contains("Reported by Builder on 2026-12-16 (offer "), "{}", ops[0].new_text);
        assert!(ops[0].new_text.contains("Clean the cache with the sweep script each week."));
        let tied = s.offer_of_op("d1", &ops[0].id).unwrap().unwrap();
        assert_eq!((tied.id.as_str(), tied.state.as_str()), (id.as_str(), ostate::OFFERED));
    }

    #[tokio::test]
    async fn a_decline_ends_the_offer_with_the_reason_and_changes_no_note() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let id = offer(&s);
        let (fs, os) = (files(), [offered(&id)]);
        let p = Pass { offers: &os, today: "2026-12-16", ..pass("d1", &fs, &[], &[]) };
        let no = json!([{ "offer": id, "decision": "decline", "reason": "not my area" }]);
        let end = run(&s, &p, NOW, |_| async { Ok(says(no)) }).await.unwrap();
        assert_eq!(end, End::Nothing { dropped: 0 });
        let got = s.offer_get(&id).unwrap().unwrap();
        assert_eq!((got.state.as_str(), got.outcome_reason.as_str(), got.receiver_dream_id.as_str()), (ostate::DECLINED, "not my area", "d1"));
    }

    #[tokio::test]
    async fn a_decision_about_an_offer_the_prompt_did_not_carry_is_not_made() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let id = offer(&s);
        let fs = files();
        // The pass was given no offers, so a decline of one it was never shown changes nothing.
        let no = json!([{ "offer": id, "decision": "decline", "reason": "guess" }]);
        run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(says(no)) }).await.unwrap();
        assert_eq!(s.offer_get(&id).unwrap().unwrap().state, ostate::OFFERED);
    }
}

mod gives {
    use super::*;
    use crate::backend::memory::pollination_give::Target;
    use crate::backend::memory::pollination_match::{Kind, Receiver};
    use crate::backend::storage::pollination_offers::state as ostate;

    fn memory() -> Vec<MemoryFile> {
        let note = "---\nname: cache\ndescription: the cache\nmetadata:\n  type: project\n---\nClean the build cache weekly.\n";
        vec![
            MemoryFile { name: "MEMORY.md".into(), hash: "h0".into(), text: "- [Cache](cache.md)\n".into() },
            MemoryFile { name: "cache.md".into(), hash: "h1".into(), text: note.into() },
        ]
    }

    fn targets() -> Vec<Target> {
        let builder = Receiver { id: "agent-b".into(), name: "Builder".into(), area: "build cache".into(), qualifier: String::new() };
        vec![Target { file: "cache.md".into(), version: "h1".into(), kind: Kind::Fact, candidates: vec![builder] }]
    }

    fn gives(to: &str) -> ModelAnswer {
        let g = json!([{ "file": "cache.md", "to": to, "intent": "share", "reason": "it is about their area" }]);
        ModelAnswer { text: json!({ "ops": [], "gives": g }).to_string(), ..answer(json!([])) }
    }

    #[tokio::test]
    async fn a_pass_shown_receivers_lists_them_and_a_give_to_one_of_them_is_recorded_as_an_offer() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, ts) = (memory(), targets());
        let p = Pass { targets: &ts, source_agent: "agent-a", ..pass("d1", &fs, &[], &[]) };
        let seen = std::sync::Mutex::new(String::new());
        let end = run(&s, &p, NOW, |prompt| {
            *seen.lock().unwrap() = prompt;
            async { Ok(gives("agent-b")) }
        })
        .await
        .unwrap();
        assert_eq!(end, End::Nothing { dropped: 0 });
        let prompt = seen.lock().unwrap().clone();
        assert!(prompt.contains("note=cache.md kind=fact") && prompt.contains("  agent id=agent-b name=Builder area=build cache"), "{prompt}");
        assert!(prompt.contains("you may give it to one agent listed under it"));
        let made = s.offers_recent(10).unwrap();
        assert_eq!(made.len(), 1);
        let o = &made[0];
        assert_eq!((o.source_agent.as_str(), o.receiver_agent.as_str(), o.source_note.as_str(), o.source_version.as_str()), ("agent-a", "agent-b", "cache.md", "h1"));
        assert_eq!((o.source_dream_id.as_str(), o.state.as_str(), o.intent.as_str(), o.kind.as_str()), ("d1", ostate::OFFERED, "share", "fact"));
        assert_eq!(o.text, fs[1].text);
        assert_eq!(o.reason, "it is about their area");
    }

    #[tokio::test]
    async fn a_give_to_an_agent_that_was_not_listed_makes_no_offer_and_is_named_in_the_entry() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, ts) = (memory(), targets());
        let p = Pass { targets: &ts, source_agent: "agent-a", ..pass("d1", &fs, &[], &[]) };
        run(&s, &p, NOW, |_| async { Ok(gives("agent-z")) }).await.unwrap();
        assert!(s.offers_recent(10).unwrap().is_empty());
        let d = s.dream_get("d1").unwrap().unwrap();
        assert!(d.caps_hit.contains("give of cache.md dropped"), "{}", d.caps_hit);
    }

    #[tokio::test]
    async fn a_pass_shown_no_receivers_is_told_nothing_about_giving_and_a_give_it_makes_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let fs = memory();
        let seen = std::sync::Mutex::new(String::new());
        run(&s, &pass("d1", &fs, &[], &[]), NOW, |prompt| {
            *seen.lock().unwrap() = prompt;
            async { Ok(gives("agent-b")) }
        })
        .await
        .unwrap();
        assert!(!seen.lock().unwrap().contains("TARGETS"));
        assert!(s.offers_recent(10).unwrap().is_empty());
    }
}


mod pointers {
    use super::*;
    use crate::backend::memory::pollination_pointer::Wanted;
    use crate::backend::storage::pollination_offers::{intent, kind, state as ostate, NewOffer, Outcome, Placed};

    const NOTE: &str = "---\nname: cache\ndescription: how the build cache is cleaned\nmetadata:\n  type: project\n---\nClean the cache with the sweep script each week.\n";

    fn memory() -> Vec<MemoryFile> {
        vec![
            MemoryFile { name: "MEMORY.md".into(), hash: "h0".into(), text: "- [Cache](cache.md)\n".into() },
            MemoryFile { name: "cache.md".into(), hash: "h1".into(), text: NOTE.into() },
        ]
    }

    /// An offer of `cache.md` for hand over that a receiver kept.
    fn kept(s: &Store) -> String {
        let n = NewOffer {
            source_agent: "agent-a",
            receiver_agent: "agent-b",
            source_note: "cache.md",
            source_version: "h1",
            text: NOTE,
            kind: kind::FACT,
            intent: intent::HAND_OVER,
            reason: "their area",
            source_dream_id: "d0",
            source_op_id: "",
            now_ms: NOW,
        };
        let Placed::Placed(o) = s.offer_place(&n).unwrap() else { panic!("not placed") };
        assert!(s.offer_move(&o.id, ostate::ACCEPTED, &Outcome::default(), NOW + 1).unwrap());
        o.id
    }

    fn wanted(offer_id: &str) -> Wanted {
        Wanted { offer_id: offer_id.into(), file: "cache.md".into(), receiver_name: "Builder".into(), receiver_note: "cache-cleanup.md".into(), refresh: false }
    }

    #[tokio::test]
    async fn a_note_a_receiver_holds_becomes_a_pointer_operation_srv_wrote_and_tied_to_its_offer() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, id) = (memory(), kept(&s));
        let w = [wanted(&id)];
        let p = Pass { pointers: &w, ..pass("d1", &fs, &[], &[]) };
        let end = run(&s, &p, NOW, |_| async { Ok(answer(json!([]))) }).await.unwrap();
        assert_eq!(end, End::Ready { ops: 1, dropped: 0 });
        let ops = s.dream_ops("d1").unwrap();
        assert_eq!((ops[0].op.as_str(), ops[0].filename.as_str(), ops[0].id.as_str()), ("rewrite", "cache.md", "d1-op0"));
        assert!(ops[0].new_text.contains("how the build cache is cleaned: now held by Builder, note cache-cleanup.md."), "{}", ops[0].new_text);
        assert!(!ops[0].new_text.contains("sweep script"));
        let got = s.offer_get(&id).unwrap().unwrap();
        assert_eq!((got.pointer_dream_id.as_str(), got.pointer_op_id.as_str()), ("d1", "d1-op0"));
    }

    #[tokio::test]
    async fn a_pass_with_nothing_handed_over_writes_no_pointer_and_one_the_model_changes_the_note_for_is_left_to_it() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, id) = (memory(), kept(&s));
        let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(json!([]))) }).await.unwrap();
        assert_eq!(end, End::Nothing { dropped: 0 });
        assert_eq!(s.offer_get(&id).unwrap().unwrap().pointer_op_id, "");
        // The model rewrites the same note itself (keeping the text): srv leaves the note to that operation.
        s.dream_insert(&Dream::queued("d2", memory_kind::PERSONAL, "agent-a", trigger::NIGHTLY, NOW + 1)).unwrap();
        let keeps = format!("{NOTE}A line the model added.\n");
        let ops = json!([{ "op": "rewrite", "file": "cache.md", "reason": "tidy", "new_text": keeps,
            "evidence": [{ "source": "cache.md", "quote": "Clean the cache with the sweep script" }] }]);
        let w = [wanted(&id)];
        let p = Pass { pointers: &w, ..pass("d2", &fs, &[], &[]) };
        run(&s, &p, NOW + 2, move |_| async move { Ok(answer(ops)) }).await.unwrap();
        let ops = s.dream_ops("d2").unwrap();
        assert_eq!(ops.len(), 1);
        assert!(ops[0].new_text.contains("A line the model added."));
        assert_eq!(s.offer_get(&id).unwrap().unwrap().pointer_op_id, "");
        let d = s.dream_get("d2").unwrap().unwrap();
        assert!(d.caps_hit.contains("pointer for offer") && d.caps_hit.contains("another operation of this pass changes the note"), "{}", d.caps_hit);
    }
}

mod routing {
    use super::*;

    const QUOTE: &str = "never run a lab before the operator says yes";

    fn sessions() -> Vec<Source> {
        vec![Source { label: "person", name: "s1".into(), text: format!("Earlier today.\n{QUOTE}, said the person.\n") }]
    }

    fn memory() -> Vec<MemoryFile> {
        vec![MemoryFile { name: "MEMORY.md".into(), hash: "h0".into(), text: "- nothing yet\n".into() }]
    }

    fn said(quote: &str) -> ModelAnswer {
        let g = json!([{ "title": "Ask before a lab", "text": "Get the operator's yes first.", "reason": "it cost an hour", "source": "s1", "quote": quote }]);
        ModelAnswer { text: json!({ "ops": [], "global": g }).to_string(), ..answer(json!([])) }
    }

    #[tokio::test]
    async fn a_lessons_pass_told_it_may_route_proposes_a_global_entry_as_a_ready_dream_of_its_own_and_applies_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, ss) = (memory(), sessions());
        let p = Pass { lessons: true, routing: true, ..pass("d1", &fs, &ss, &[]) };
        let seen = std::sync::Mutex::new(String::new());
        let end = run(&s, &p, NOW, |prompt| {
            *seen.lock().unwrap() = prompt;
            async { Ok(said(QUOTE)) }
        })
        .await
        .unwrap();
        assert_eq!(end, End::Nothing { dropped: 0 });
        assert!(seen.lock().unwrap().contains("proposed for Global Memory instead"));
        let g = s.dream_get("d1-global").unwrap().unwrap();
        assert_eq!((g.memory_kind.as_str(), g.state.as_str(), g.agent_id.as_str()), ("global", "ready", ""));
        let ops = s.dream_ops("d1-global").unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!((ops[0].op.as_str(), ops[0].filename.as_str()), ("add", "routed-d1-0.md"));
        assert_eq!(ops[0].new_text, "# Ask before a lab\n\nGet the operator's yes first.");
        assert!(ops[0].reason.contains("agent-a") && ops[0].reason.contains("it cost an hour"), "{}", ops[0].reason);
        assert!(ops[0].applied_version_id.is_empty());
        assert!(s.dream_get("d1").unwrap().unwrap().caps_hit.contains("proposed for Global Memory: Ask before a lab"));
    }

    #[tokio::test]
    async fn a_pass_that_may_not_route_is_not_told_of_it_and_a_proposal_it_makes_is_not_read() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, ss) = (memory(), sessions());
        let seen = std::sync::Mutex::new(String::new());
        run(&s, &Pass { lessons: true, ..pass("d1", &fs, &ss, &[]) }, NOW, |prompt| {
            *seen.lock().unwrap() = prompt;
            async { Ok(said(QUOTE)) }
        })
        .await
        .unwrap();
        assert!(!seen.lock().unwrap().contains("Global Memory instead"));
        assert!(s.dream_get("d1-global").unwrap().is_none());
    }

    #[tokio::test]
    async fn a_proposal_that_breaks_a_rule_makes_no_dream_and_is_named_in_the_entry() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, ss) = (memory(), sessions());
        let p = Pass { lessons: true, routing: true, ..pass("d1", &fs, &ss, &[]) };
        run(&s, &p, NOW, |_| async { Ok(said("something nobody said in the session")) }).await.unwrap();
        assert!(s.dream_get("d1-global").unwrap().is_none());
        assert!(s.dream_get("d1").unwrap().unwrap().caps_hit.contains("for Global Memory was dropped"));
    }

    #[tokio::test]
    async fn a_title_global_memory_already_has_is_not_proposed_again() {
        let dir = tempfile::tempdir().unwrap();
        let s = store(&dir);
        queue(&s, "d1");
        let (fs, ss) = (memory(), sessions());
        let titles = ["ask before a lab".to_string()];
        let p = Pass { lessons: true, routing: true, global_titles: &titles, ..pass("d1", &fs, &ss, &[]) };
        run(&s, &p, NOW, |_| async { Ok(said(QUOTE)) }).await.unwrap();
        assert!(s.dream_get("d1-global").unwrap().is_none());
    }
}

#[test]
fn a_proposer_that_has_not_earned_autonomy_leaves_an_autonomous_pass_for_a_person() {
    use std::sync::{atomic::AtomicBool, Arc};
    let trusted = Arc::new(AtomicBool::new(false));
    let c = Checker { proposer_trusted: Some(trusted.clone()), ..second(true, ()) };
    assert!(!c.autonomous(), "an autonomous mode is not enough for a model that is not trusted");
    trusted.store(true, std::sync::atomic::Ordering::Relaxed);
    assert!(c.autonomous());
    let plain = second(true, ());
    assert!(plain.autonomous(), "a pass whose caller knew before the call is as it was");
}

#[tokio::test]
async fn an_index_line_srv_writes_is_applied_without_asking_the_checker() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let mut files = files();
    files.push(MemoryFile { name: "landing.md".into(), hash: "h3".into(), text: "Ships on ship.\n".into() });
    let checker = second(true, |_| async { Err::<ModelAnswer, _>(CallFailed::from("the checker was asked".to_string())) });
    let end = run_with(&s, &pass("d1", &files, &[], &[]), NOW, |_| async { Ok(answer(json!([]))) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Checked { approved: 1, refused: 0, dropped: 0 });
}

#[tokio::test]
async fn neither_the_proposer_nor_the_checker_nor_an_assistant_is_sent_a_note_with_a_secret() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let mut fs = files();
    fs.push(MemoryFile { name: "keys.md".into(), hash: "h9".into(), text: format!("The build uses {token}.\n") });
    let short = Short::of(&pass("d1", &fs, &[], &[]), 20_000).unwrap();
    assert!(!short.prompt().contains(&token), "the shorter prompt an assistant is shown");
    let sent = std::sync::Mutex::new(Vec::new());
    let checker = second(true, |p: String| {
        sent.lock().unwrap().push(p);
        async { Ok(said(verdicts(&[("tests__conflict_ab12.md", "approve")]))) }
    });
    let propose = |p: String| {
        sent.lock().unwrap().push(p);
        async { Ok(answer(remove_conflict_copy())) }
    };
    run_with(&s, &pass("d1", &fs, &[], &[]), NOW, propose, Some(checker)).await.unwrap();
    let sent = sent.lock().unwrap();
    assert_eq!(sent.len(), 2);
    assert!(sent.iter().all(|p| !p.contains(&token)));
}

#[tokio::test]
async fn a_removal_that_stands_on_a_note_left_out_for_a_secret_is_refused_before_any_check() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let mut fs = files();
    fs.push(MemoryFile { name: "keys.md".into(), hash: "h9".into(), text: format!("The build uses {token}.\n") });
    let ops = json!([{ "op": "remove", "file": "tests__conflict_ab12.md", "reason": "covered by keys.md",
        "evidence": [{ "source": "keys.md", "quote": "The build uses the token." }] }]);
    let checker = second(true, |_p: String| async { panic!("there is nothing to check") });
    let end = run_with(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(ops)) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Nothing { dropped: 1 });
}

#[tokio::test]
async fn an_index_left_out_for_a_secret_is_not_written_to_and_the_pass_still_works() {
    let token = format!("ghp_{}", "a1B2".repeat(9));
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let mut fs = files();
    fs[0].text = format!("- [Tests](tests.md)\nThe token is {token}.\n");
    fs.push(MemoryFile { name: "landing.md".into(), hash: "h3".into(), text: "Ships on ship.\n".into() });
    let end = run(&s, &pass("d1", &fs, &[], &[]), NOW, |_| async { Ok(answer(remove_conflict_copy())) }).await.unwrap();
    assert_eq!(end, End::Ready { ops: 1, dropped: 0 });
    assert!(s.dream_ops("d1").unwrap().iter().all(|o| o.filename != "MEMORY.md"));
    let d = s.dream_get("d1").unwrap().unwrap();
    assert!(d.caps_hit.contains("file omitted: MEMORY.md (it looks like it holds a secret)"), "{}", d.caps_hit);
}

#[tokio::test]
async fn the_line_of_a_note_the_checker_refused_to_add_is_not_written() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let ops = json!([{ "op": "add", "file": "gates.md", "new_text": "Run the gates before a push.\n", "reason": "said in a session",
        "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] }]);
    let checker = second(true, |_p: String| async { Ok(said(verdicts(&[("gates.md", "reject")]))) });
    let end = run_with(&s, &pass("d1", &files(), &[], &[]), NOW, |_| async { Ok(answer(ops)) }, Some(checker)).await.unwrap();
    assert!(matches!(end, End::Refused(_)), "{end:?}");
    let checks = s.dream_checks("d1").unwrap();
    assert_eq!((checks[1].outcome.as_str(), checks[1].why.as_str()), ("refused", "it names a note the pass did not add"));
}

#[tokio::test]
async fn with_no_second_check_a_line_srv_wrote_is_marked_as_srvs() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let mut files = files();
    files.push(MemoryFile { name: "landing.md".into(), hash: "h3".into(), text: "Ships on ship.\n".into() });
    run(&s, &pass("d1", &files, &[], &[]), NOW, |_| async { Ok(answer(json!([]))) }).await.unwrap();
    let checks = s.dream_checks("d1").unwrap();
    assert_eq!(checks.len(), 1);
    assert!(checks[0].srv_wrote());
}

#[tokio::test]
async fn srvs_line_leaves_the_passes_own_index_change_with_the_note_the_checker_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    queue(&s, "d1");
    let ops = json!([
        { "op": "add", "file": "gates.md", "new_text": "Run the gates before a push.\n", "reason": "said in a session",
          "evidence": [{ "source": "tests.md", "quote": "Run cargo tests one at a time." }] },
        { "op": "rewrite", "file": "MEMORY.md", "new_text": "- [Tests](tests.md)\nNotes of the build.\n", "reason": "a heading",
          "evidence": [{ "source": "MEMORY.md", "quote": "[Tests](tests.md)" }] },
    ]);
    let sent = std::sync::Mutex::new(String::new());
    let checker = second(true, |p: String| {
        *sent.lock().unwrap() = p;
        async { Ok(said(verdicts(&[("gates.md", "reject"), ("MEMORY.md", "approve")]))) }
    });
    let end = run_with(&s, &pass("d1", &files(), &[], &[]), NOW, |_| async { Ok(answer(ops)) }, Some(checker)).await.unwrap();
    assert_eq!(end, End::Checked { approved: 1, refused: 1, dropped: 0 });
    assert!(sent.lock().unwrap().contains("LINES-WRITTEN-BY-SRV (1)"), "the added note's line is shown as srv's");
    let index = s.dream_ops("d1").unwrap().into_iter().find(|o| o.filename == "MEMORY.md").unwrap();
    assert!(index.new_text.contains("Notes of the build.") && !index.new_text.contains("gates.md"), "{}", index.new_text);
}
