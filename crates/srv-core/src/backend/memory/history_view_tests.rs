// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn topic(id: &str, name: &str, last: i64) -> Topic {
    Topic { agent_id: "a".into(), id: id.into(), name: name.into(), description: "d".into(), last_seen_ms: last }
}

fn entry(id: &str, topic_id: &str) -> Entry {
    Entry { agent_id: "a".into(), id: id.into(), topic_id: topic_id.into(), ..Default::default() }
}

fn read(pass: &str, session: &str, outcome: &str, entries: i64, cost: Option<i64>, at: i64) -> ReadRow {
    ReadRow {
        agent_id: "a".into(),
        session_id: session.into(),
        pass_id: pass.into(),
        outcome: outcome.into(),
        entries,
        dropped: 1,
        input_tokens: 100,
        output_tokens: 10,
        cost_micro_usd: cost,
        at_ms: at,
        ..Default::default()
    }
}

#[test]
fn the_topic_index_counts_current_entries_and_puts_the_latest_topic_first() {
    let topics = [topic("t1", "Dreams", 10), topic("t2", "Retiring", 30), topic("t3", "Empty", 20)];
    let entries = [entry("e1", "t1"), entry("e2", "t1"), entry("e3", "t2")];
    let index = topic_index(&topics, &entries);
    let rows: Vec<_> = index.iter().map(|t| (t.name.as_str(), t.entries)).collect();
    assert_eq!(rows, [("Retiring", 1), ("Empty", 0), ("Dreams", 2)]);
}

#[test]
fn chunks_are_grouped_into_passes_with_their_counts_and_the_latest_pass_first() {
    let reads = [
        read("p2", "s3", read_outcome::RECORDED, 2, None, 300),
        read("p1", "s1", read_outcome::RECORDED, 1, Some(10_000), 200),
        read("p1", "s2", read_outcome::FAILED, 0, Some(5_000), 210),
        read("p1", "s2", read_outcome::HELD, 0, None, 220),
    ];
    let p = passes(&reads);
    assert_eq!(p.iter().map(|p| p.pass_id.as_str()).collect::<Vec<_>>(), ["p2", "p1"]);
    let p1 = &p[1];
    assert_eq!((p1.chunks, p1.done, p1.failed, p1.held, p1.entries, p1.dropped), (3, 1, 1, 1, 1, 3));
    assert_eq!((p1.input_tokens, p1.output_tokens, p1.at_ms), (300, 30, 220));
    assert_eq!(p1.sessions, ["s1", "s2"], "each session once");
    assert_eq!(p1.cost_micro_usd, Some(15_000));
}

#[test]
fn a_pass_with_no_priced_call_has_no_cost() {
    let p = passes(&[read("p1", "s1", read_outcome::RECORDED, 1, None, 1)]);
    assert_eq!(p[0].cost_micro_usd, None);
}

#[test]
fn no_reads_are_no_passes() {
    assert!(passes(&[]).is_empty());
}
