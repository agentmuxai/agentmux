// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;

fn store_at(dir: &tempfile::TempDir) -> Store {
    Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap()
}

fn entry(agent: &str, id: &str, topic: &str, text: &str, pass: &str, at: i64) -> Entry {
    Entry {
        agent_id: agent.into(),
        id: id.into(),
        topic_id: topic.into(),
        kind: kind::DECISION.into(),
        text: text.into(),
        session_id: "s1".into(),
        first_pos: 0,
        last_pos: 3,
        quote: "keep the nightly pass off".into(),
        pass_id: pass.into(),
        created_at_ms: at,
        ..Default::default()
    }
}

fn texts(v: &[Entry]) -> Vec<&str> {
    v.iter().map(|e| e.text.as_str()).collect()
}

#[test]
fn topics_are_listed_by_agent_the_one_that_came_up_last_first_and_replaced_by_id() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    let t = |agent: &str, id: &str, name: &str, at: i64| Topic { agent_id: agent.into(), id: id.into(), name: name.into(), description: "d".into(), last_seen_ms: at };
    s.history_topic_put(&t("a", "t1", "Dreams", 10)).unwrap();
    s.history_topic_put(&t("a", "t2", "Retiring", 30)).unwrap();
    s.history_topic_put(&t("b", "t1", "Other agent", 99)).unwrap();
    s.history_topic_put(&t("a", "t1", "Dreams v2", 50)).unwrap();
    let names: Vec<_> = s.history_topics("a").unwrap().into_iter().map(|t| t.name).collect();
    assert_eq!(names, ["Dreams v2", "Retiring"]);
    assert!(s.history_topics("nobody").unwrap().is_empty());
}

#[test]
fn a_new_version_of_an_entry_is_appended_and_the_current_one_is_the_newest() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    assert_eq!(s.history_entry_put(&entry("a", "e1", "t1", "first wording", "p1", 10)).unwrap(), 1);
    assert_eq!(s.history_entry_put(&entry("a", "e1", "t1", "second wording", "p2", 20)).unwrap(), 2);
    assert_eq!(s.history_entry_put(&entry("a", "e2", "t1", "another entry", "p2", 25)).unwrap(), 1, "versions count per entry");
    assert_eq!(texts(&s.history_entries("a", None).unwrap()), ["another entry", "second wording"], "newest first, one row per entry");
    let versions = s.history_entry_versions("a", "e1").unwrap();
    assert_eq!((texts(&versions), versions.iter().map(|v| v.version).collect::<Vec<_>>()), (vec!["first wording", "second wording"], vec![1, 2]));
}

#[test]
fn entries_are_an_agents_own_and_can_be_listed_by_topic() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.history_entry_put(&entry("a", "e1", "t1", "in topic one", "p", 10)).unwrap();
    s.history_entry_put(&entry("a", "e2", "t2", "in topic two", "p", 20)).unwrap();
    s.history_entry_put(&entry("b", "e1", "t1", "another agent's", "p", 30)).unwrap();
    assert_eq!(texts(&s.history_entries("a", Some("t2")).unwrap()), ["in topic two"]);
    assert_eq!(texts(&s.history_entries("a", None).unwrap()).len(), 2);
    assert_eq!(texts(&s.history_entries("b", None).unwrap()), ["another agent's"]);
    assert!(s.history_entries("a", Some("none")).unwrap().is_empty());
}

#[test]
fn undoing_a_pass_brings_back_the_earlier_version_and_removes_what_it_created() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.history_entry_put(&entry("a", "e1", "t1", "kept wording", "p1", 10)).unwrap();
    s.history_entry_put(&entry("a", "e1", "t1", "rewritten wording", "p2", 20)).unwrap();
    s.history_entry_put(&entry("a", "e3", "t1", "made by the second pass", "p2", 21)).unwrap();
    // The same pass id under another agent is a different pass: undoing one must not touch the other.
    s.history_entry_put(&entry("b", "e9", "t1", "the other agent's", "p2", 22)).unwrap();
    assert!(s.history_undone_passes("a").unwrap().is_empty(), "nothing is undone yet");
    assert_eq!(s.history_undo_pass("a", "p2", 99).unwrap(), 2);
    assert_eq!(s.history_undone_passes("a").unwrap(), vec!["p2".to_string()], "the pass stays undone for a reload");
    assert_eq!(s.history_undone_passes("b").unwrap(), Vec::<String>::new(), "another agent's pass is not affected");
    assert_eq!(texts(&s.history_entries("a", None).unwrap()), ["kept wording"]);
    assert_eq!(texts(&s.history_entries("b", None).unwrap()), ["the other agent's"]);
    // Nothing is deleted: every version is still there, with when it was undone.
    let versions = s.history_entry_versions("a", "e1").unwrap();
    assert_eq!(versions.iter().map(|v| v.undone_at_ms).collect::<Vec<_>>(), [None, Some(99)]);
    // A second undo changes nothing, and a later pass takes the next number, never the undone one's.
    assert_eq!(s.history_undo_pass("a", "p2", 100).unwrap(), 0);
    assert_eq!(s.history_entry_put(&entry("a", "e1", "t1", "third wording", "p3", 30)).unwrap(), 3);
    assert_eq!(texts(&s.history_entries("a", None).unwrap()), ["third wording"]);
}

#[test]
fn an_unnamed_pass_undoes_nothing_and_an_unknown_one_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    s.history_entry_put(&entry("a", "e1", "t1", "an entry", "", 10)).unwrap();
    assert_eq!(s.history_undo_pass("a", "", 5).unwrap(), 0);
    assert_eq!(s.history_undo_pass("a", "nope", 5).unwrap(), 0);
    assert_eq!(texts(&s.history_entries("a", None).unwrap()), ["an entry"]);
}

#[test]
fn a_kind_the_layer_does_not_have_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let s = store_at(&dir);
    for k in kind::ALL {
        s.history_entry_put(&Entry { kind: k.into(), ..entry("a", &format!("e-{k}"), "t", "x", "p", 1) }).unwrap();
    }
    assert!(s.history_entry_put(&Entry { kind: "opinion".into(), ..entry("a", "bad", "t", "x", "p", 1) }).is_err());
    assert_eq!(s.history_entries("a", None).unwrap().len(), 4);
}
