// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::memory::dream_proposal::label;
use serde_json::json;

const NOW: i64 = 1_800_000_000_000;

fn store(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn span(id: &str, last_ms: i64, ended: bool) -> SessionSpan {
    SessionSpan { session_id: id.into(), first_ms: last_ms - 10, last_ms, ended, cwd: None }
}

/// The quote the person said in a session.
fn quote_of(session: &str) -> String {
    format!("keep the {session} notes short and dated")
}

/// A session holds one person message, at the time of its last activity.
fn lines_of(session: &str, from: i64, to: i64) -> Result<Vec<RecordLine>, String> {
    let ms = match session {
        "s1" => 300,
        "s2" => 200,
        "s3" => 100,
        _ => return Ok(Vec::new()),
    };
    let all = vec![RecordLine { pos: 0, ms, label: label::PERSON, text: format!("please {}", quote_of(session)) }];
    Ok(all.into_iter().filter(|l| l.ms >= from && l.ms < to).collect())
}

fn answered(text: String, cost: Option<f64>) -> ModelAnswer {
    ModelAnswer { text, model: "m".into(), account_id: "acct".into(), input_tokens: 500, output_tokens: 50, cost_usd: cost }
}

/// An answer for the session a call reads: one entry under the topic "Notes".
fn answer_for(session: &str) -> String {
    json!({
        "topics": [{ "name": "Notes", "description": "how notes are kept" }],
        "entries": [{ "topic": "Notes", "kind": "decision", "text": format!("Notes of {session} stay short."), "first_pos": 0, "last_pos": 0, "quote": quote_of(session) }]
    })
    .to_string()
}

/// The session a prompt carries, found by the quote in it.
fn session_in(prompt: &str) -> &'static str {
    ["s1", "s2", "s3"].into_iter().find(|s| prompt.contains(&quote_of(s))).expect("a known session in the prompt")
}

fn sessions() -> Vec<SessionSpan> {
    vec![span("s2", 200, true), span("s1", 300, true), span("s3", 100, true), span("open", 400, false)]
}

fn plan<'a>(pass_id: &'a str, sessions: &'a [SessionSpan], caps: &'a Caps, max_chunks: usize, budget: u64) -> PassPlan<'a> {
    PassPlan { agent_id: "a", pass_id, sessions, caps, max_chunks, budget_micro_usd: budget }
}

#[tokio::test]
async fn ended_sessions_are_read_newest_first_and_each_read_is_recorded() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    let order = std::sync::Mutex::new(Vec::new());
    let end = run_pass(&s, &plan("p1", &ss, &caps, 10, u64::MAX), NOW, lines_of, |prompt| {
        let session = session_in(&prompt);
        order.lock().unwrap().push(session);
        async move { Ok(answered(answer_for(session), Some(0.01))) }
    })
    .await
    .unwrap();
    assert_eq!(*order.lock().unwrap(), ["s1", "s2", "s3"], "newest first, and the open session is not read");
    assert_eq!((end.recorded_chunks, end.entries, end.topics, end.left_over), (3, 3, 1, 0), "{end:?}");
    assert_eq!((end.input_tokens, end.output_tokens, end.spent_micro_usd), (1500, 150, 30_000));

    let reads = s.history_reads_of_pass("p1").unwrap();
    assert_eq!(reads.len(), 3);
    assert!(reads.iter().all(|r| r.outcome == read_outcome::RECORDED && r.entries == 1 && r.cost_micro_usd == Some(10_000)));
    assert_eq!(s.history_entries("a", None).unwrap().len(), 3);
    assert_eq!(s.history_spent_micro_usd_since("a", 0).unwrap(), 30_000);
}

#[tokio::test]
async fn a_chunk_read_to_an_end_is_not_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    let call = |prompt: String| {
        let session = session_in(&prompt);
        async move { Ok(answered(answer_for(session), None)) }
    };
    run_pass(&s, &plan("p1", &ss, &caps, 10, u64::MAX), NOW, lines_of, call).await.unwrap();
    let again = run_pass(&s, &plan("p2", &ss, &caps, 10, u64::MAX), NOW + 1, lines_of, |_| async { Err(CallFailed { reason: "sent again".into(), spent: None, skip: false }) }).await.unwrap();
    assert_eq!((again.skipped_done, again.recorded_chunks, again.failed_chunks, again.left_over), (3, 0, 0, 0), "no call was made");
}

#[tokio::test]
async fn max_chunks_limits_a_pass_and_the_rest_is_left_for_another_night_newest_first() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    let call = |prompt: String| {
        let session = session_in(&prompt);
        async move { Ok(answered(answer_for(session), None)) }
    };
    let first = run_pass(&s, &plan("p1", &ss, &caps, 2, u64::MAX), NOW, lines_of, call).await.unwrap();
    assert_eq!((first.recorded_chunks, first.left_over), (2, 1));
    let second = run_pass(&s, &plan("p2", &ss, &caps, 2, u64::MAX), NOW + 1, lines_of, call).await.unwrap();
    assert_eq!((second.recorded_chunks, second.skipped_done, second.left_over), (1, 2, 0), "the oldest session was left, and is read now");
}

#[tokio::test]
async fn a_pass_stops_when_its_budget_is_spent_and_counts_what_it_left() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    // Each call costs 0.20; the budget is 0.25: the second call is made (0.20 < 0.25), the third is not (0.40 >= 0.25).
    let end = run_pass(&s, &plan("p1", &ss, &caps, 10, 250_000), NOW, lines_of, |prompt| {
        let session = session_in(&prompt);
        async move { Ok(answered(answer_for(session), Some(0.20))) }
    })
    .await
    .unwrap();
    assert_eq!((end.recorded_chunks, end.capped, end.left_over, end.spent_micro_usd), (2, true, 1, 400_000), "{end:?}");
}

#[tokio::test]
async fn a_calls_without_a_price_do_not_use_up_the_budget() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    let end = run_pass(&s, &plan("p1", &ss, &caps, 10, 1), NOW, lines_of, |prompt| {
        let session = session_in(&prompt);
        async move { Ok(answered(answer_for(session), None)) }
    })
    .await
    .unwrap();
    assert_eq!((end.recorded_chunks, end.capped), (3, false));
}

#[tokio::test]
async fn a_route_that_cannot_take_a_call_stops_the_pass_and_the_chunk_is_read_later() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    let end = run_pass(&s, &plan("p1", &ss, &caps, 10, u64::MAX), NOW, lines_of, |_| async {
        Err(CallFailed { reason: "at its usage limit".into(), spent: None, skip: true })
    })
    .await
    .unwrap();
    assert!(end.held.as_deref().is_some_and(|w| w.contains("usage limit")), "{end:?}");
    assert_eq!((end.recorded_chunks, end.left_over), (0, 3));
    let reads = s.history_reads_of_pass("p1").unwrap();
    assert_eq!(reads.len(), 1);
    assert_eq!(reads[0].outcome, read_outcome::HELD);
    assert!(!s.history_chunk_done("a", &reads[0].session_id, reads[0].from_ms, reads[0].to_ms).unwrap());
}

#[tokio::test]
async fn three_failed_chunks_in_a_row_stop_the_pass_and_a_failed_chunk_is_read_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let mut many = sessions();
    many.push(span("s4", 50, true));
    let caps = Caps::default();
    let end = run_pass(&s, &plan("p1", &many, &caps, 10, u64::MAX), NOW, lines_of, |_| async {
        Err(CallFailed { reason: "timeout".into(), spent: None, skip: false })
    })
    .await
    .unwrap();
    // s4 has no lines in `lines_of`, so it plans no chunk: the three sessions with text fail in a row.
    assert_eq!((end.failed_chunks, end.recorded_chunks, end.left_over), (3, 0, 0), "{end:?}");
    assert!(end.stopped.as_deref().is_some_and(|w| w.contains("in a row")), "{end:?}");
    let reads = s.history_reads_of_pass("p1").unwrap();
    assert!(reads.iter().all(|r| r.outcome == read_outcome::FAILED && r.note.contains("timeout")));
    assert!(!s.history_chunk_done("a", &reads[0].session_id, reads[0].from_ms, reads[0].to_ms).unwrap());
}

#[tokio::test]
async fn a_success_resets_the_run_of_failures() {
    let dir = tempfile::tempdir().unwrap();
    let s = store(&dir);
    let (ss, caps) = (sessions(), Caps::default());
    let n = std::sync::atomic::AtomicUsize::new(0);
    let end = run_pass(&s, &plan("p1", &ss, &caps, 10, u64::MAX), NOW, lines_of, |prompt| {
        let call_no = n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let session = session_in(&prompt);
        async move {
            if call_no == 1 {
                Err(CallFailed { reason: "timeout".into(), spent: None, skip: false })
            } else {
                Ok(answered(answer_for(session), None))
            }
        }
    })
    .await
    .unwrap();
    assert_eq!((end.recorded_chunks, end.failed_chunks, end.stopped.is_none()), (2, 1, true), "{end:?}");
}
