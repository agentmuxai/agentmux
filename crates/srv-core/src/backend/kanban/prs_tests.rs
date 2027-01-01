// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::backend::storage::work_board::{CardUpdate, WorkCard};
use crate::backend::storage::work_prs::WorkPr;
use crate::backend::storage::work_queue::{ClaimFilter, WorkItem};

fn pr(repo: &str, number: u64) -> Option<PrRef> {
    Some(PrRef { repo: repo.into(), number })
}

#[test]
fn a_link_names_a_pr_as_an_address_a_reference_or_a_number() {
    assert_eq!(parse_pr_ref("https://github.com/AgentMuxAI/agentmux/pull/5248", ""), pr("agentmuxai/agentmux", 5248));
    assert_eq!(parse_pr_ref("https://github.com/o/r/pull/12/files?x=1", ""), pr("o/r", 12));
    assert_eq!(parse_pr_ref("github.com/o/r/pull/12#discussion", ""), pr("o/r", 12));
    assert_eq!(parse_pr_ref("o/r#7", "x/y"), pr("o/r", 7));
    assert_eq!(parse_pr_ref("#7", "o/r"), pr("o/r", 7));
    assert_eq!(parse_pr_ref(" 7 ", "o/r"), pr("o/r", 7));
    assert_eq!(parse_pr_ref("#7", "local:C:/work/x"), None, "a folder isn't a GitHub repository");
    assert_eq!(parse_pr_ref("#7", "remote:gitlab.com/group/api"), None, "a repository on another host isn't one either");
    assert_eq!(parse_pr_ref(" 7 ", "remote:gitlab.com/group/api"), None);
    assert_eq!(parse_pr_ref("#7", ""), None);
    assert_eq!(parse_pr_ref("https://github.com/o/r/issues/7", ""), None, "an issue isn't a PR");
    assert_eq!(parse_pr_ref("feature/x", "o/r"), None);
    assert_eq!(parse_pr_ref("#0", "o/r"), None);
}

#[test]
fn a_result_links_the_one_pr_it_names() {
    assert_eq!(pr_in_text("Opened PR #5248, waiting on review.", "o/r"), pr("o/r", 5248));
    assert_eq!(pr_in_text("Done in https://github.com/o/r/pull/9.", "x/y"), pr("o/r", 9));
    assert_eq!(pr_in_text("pr 12 merged; PR #12 again", "o/r"), pr("o/r", 12), "the same PR twice is one");
    assert_eq!(pr_in_text("PR #1 and PR #2", "o/r"), None, "two PRs: which one is unclear");
    assert_eq!(pr_in_text("fixed issue #12", "o/r"), None, "an issue number isn't a PR");
    assert_eq!(pr_in_text("SPR #12", "o/r"), None);
    assert_eq!(pr_in_text("PR #12", ""), None, "no repository to find it in");
    assert_eq!(pr_in_text("Merged as PR #12", "remote:gitlab.com/group/api"), None, "a number on another host is not a GitHub PR");
}

#[test]
fn githubs_answer_reads_as_open_merged_or_closed() {
    use serde_json::json;
    assert_eq!(pr_state(&json!({"state": "open", "merged_at": null})), Some(PrState::Open));
    assert_eq!(pr_state(&json!({"state": "closed", "merged_at": "2026-10-20T22:27:20Z"})), Some(PrState::Merged));
    assert_eq!(pr_state(&json!({"state": "closed", "merged": true})), Some(PrState::Merged));
    assert_eq!(pr_state(&json!({"state": "closed", "merged_at": null})), Some(PrState::Closed));
    assert_eq!(pr_state(&json!({"message": "Not Found"})), None);
}

fn task(id: &str, state: &str, pr_url: &str, repo: &str) -> BoardTask {
    BoardTask {
        item: WorkItem { id: id.into(), state: state.into(), ..item(id) },
        card: WorkCard { pr_url: pr_url.into(), repo: repo.into(), ..Default::default() },
    }
}

#[test]
fn tasks_with_a_pr_are_checked_until_merged_and_not_too_often() {
    let merged = |mut t: BoardTask| {
        t.card.pr = Some(WorkPr { merged_at: Some(5), ..Default::default() });
        t
    };
    let tasks = [
        task("a", "review", "#1", "o/r"),
        task("b", "claimed", "#2", "o/r"),
        task("c", "review", "", "o/r"),
        task("d", "review", "#4", "p/private"),
        task("e", "review", "#5", "o/r"),
        merged(task("f", "done", "#6", "o/r")),
        task("g", "done", "#7", "o/r"),
        task("h", "open", "#8", "o/r"),
        merged(task("i", "claimed", "#9", "o/r")),
    ];
    let mut checked = Checked::default();
    checked.private_repos.insert("p/private".into(), 0);
    checked.at.insert("e".into(), (1000, Some(PrState::Open)));
    let ids = |v: Vec<(String, PrRef)>| v.into_iter().map(|(id, _)| id).collect::<Vec<_>>();
    assert_eq!(
        ids(due(&tasks, &checked, 60_000)),
        ["a", "b", "g"],
        "e was just checked; d's repository is private; f and i are known merged; h waits"
    );
    assert_eq!(ids(due(&tasks, &checked, 1000 + CHECK_EVERY_MS)), ["a", "b", "g", "e"], "never looked at first");
    checked.at.insert("e".into(), (1000, Some(PrState::Closed)));
    assert_eq!(ids(due(&tasks, &checked, 1000 + CHECK_EVERY_MS)), ["a", "b", "g"], "a closed PR is looked at less often");
    assert_eq!(ids(due(&tasks, &checked, PRIVATE_FOR_MS)), ["a", "b", "d", "g", "e"]);
    checked.at.insert("e".into(), (1000, Some(PrState::Missing)));
    assert_eq!(ids(due(&tasks, &checked, 1000 + CHECK_EVERY_MS)), ["a", "b", "g"], "a mistyped PR is looked at hourly");
}

#[test]
fn a_merge_is_in_the_first_release_made_at_or_after_it() {
    use serde_json::json;
    let releases = json!([
        {"tag_name": "v3", "draft": false, "created_at": "2026-10-24T10:00:00Z", "published_at": "2026-10-24T11:00:00Z"},
        {"tag_name": "draft", "draft": true, "created_at": "2026-10-23T20:00:00Z"},
        {"tag_name": "v2", "draft": false, "created_at": "2026-10-23T16:41:01Z", "published_at": "2026-10-23T17:35:12Z"},
        {"tag_name": "v1", "draft": false, "created_at": "2026-10-23T00:11:01Z", "published_at": "2026-10-23T01:04:40Z"}
    ]);
    let ms = |s: &str| chrono::DateTime::parse_from_rfc3339(s).unwrap().timestamp_millis();
    assert_eq!(
        release_containing(&releases, ms("2026-10-23T12:00:00Z")),
        Some(("v2".to_string(), ms("2026-10-23T17:35:12Z")))
    );
    assert_eq!(
        release_containing(&releases, ms("2026-10-23T18:00:00Z")).map(|r| r.0),
        Some("v3".to_string()),
        "the draft doesn't count"
    );
    assert_eq!(release_containing(&releases, ms("2026-10-24T12:00:00Z")), None, "not released yet");
    assert_eq!(merged_at(&json!({"merged_at": "2026-10-23T12:00:00Z"})), Some(ms("2026-10-23T12:00:00Z")));
    assert_eq!(merged_at(&json!({"merged_at": null})), None);
}

#[test]
fn releases_are_asked_about_per_repository_for_merged_unreleased_tasks() {
    let with_pr = |id: &str, repo: &str, merged: Option<i64>, released: &str| {
        let mut t = task(id, "done", "#1", repo);
        t.card.pr = Some(WorkPr { merged_at: merged, released_in: released.into(), released_at: None });
        t
    };
    let tasks = [
        with_pr("a", "o/r", Some(10), ""),
        with_pr("b", "o/r", Some(20), ""),
        with_pr("c", "o/r", Some(5), "v1"),
        with_pr("d", "o/s", None, ""),
        with_pr("e", "o/s", Some(30), ""),
    ];
    let mut checked = Checked::default();
    let mut by_repo: Vec<(String, Vec<String>)> = awaiting_release(&tasks, &checked, 1000)
        .into_iter()
        .map(|(r, v)| (r, v.into_iter().map(|(id, _)| id).collect()))
        .collect();
    by_repo.sort();
    assert_eq!(by_repo, [("o/r".to_string(), vec!["a".to_string(), "b".to_string()]), ("o/s".to_string(), vec!["e".to_string()])]);
    checked.releases_at.insert("o/r".into(), 1000);
    assert_eq!(awaiting_release(&tasks, &checked, 2000).keys().collect::<Vec<_>>(), ["o/s"], "o/r was just asked");
}

#[test]
fn a_named_pr_is_the_tasks_only_when_it_is_from_the_agents_branch() {
    use serde_json::json;
    let pr = json!({"number": 5200, "head": {"ref": "loap-3/x", "repo": {"full_name": "AgentMuxAI/agentmux"}}});
    assert!(is_from_branch(&pr, "agentmuxai/agentmux", "loap-3/x"));
    assert!(!is_from_branch(&pr, "agentmuxai/agentmux", "loap-3/other-work"), "a PR the result only mentions");
    assert!(!is_from_branch(&pr, "bob/agentmux", "loap-3/x"), "a fork's same-named branch");
    assert!(!is_from_branch(&pr, "agentmuxai/agentmux", ""), "no branch known: nothing linked");
    assert!(!is_from_branch(&json!({"number": 1, "head": {"ref": "x"}}), "o/r", "x"), "no head repository: nothing linked");
}

#[test]
fn the_budget_stops_at_the_hourly_limit_and_while_github_says_wait() {
    let b = Budget { calls: Mutex::new(Vec::new()), wait_until: AtomicI64::new(0) };
    for _ in 0..HOURLY_BUDGET {
        assert!(b.take(1000));
    }
    assert!(!b.take(2000), "the hour's calls are spent");
    assert!(b.take(1000 + 3_600_000), "an hour later they are back");
    b.wait_until.store(10_000_000, Ordering::Relaxed);
    assert!(!b.take(9_000_000));
}

fn item(id: &str) -> WorkItem {
    WorkItem {
        id: id.into(),
        title: format!("task {id}"),
        payload: "do it".into(),
        kind: String::new(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: String::new(),
        claimed_by: String::new(),
        target_agent_uid: String::new(),
        claimed_by_uid: String::new(),
        claim_expires: None,
        attempts: 0,
        max_attempts: 3,
        created_by: "tester".into(),
        created_by_uid: String::new(),
        created_at: 1000,
        updated_at: 1000,
        not_before: None,
        result: String::new(),
    }
}

#[test]
fn a_merged_pr_accepts_its_task_once_and_only_from_review() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    s.work_card_edit("t", None, None, Some("o/r"), None, 1000).unwrap();
    let pr = PrRef { repo: "o/r".into(), number: 12 };
    let f = ClaimFilter { kind: None, agent_id: "Loap-3".into(), agent_uid: String::new(), groups: vec![] };
    let c = s.work_queue_claim(&f, 2000, 60_000).unwrap().unwrap();
    assert!(!close_merged(&s, "t", &pr, 3000, 3000), "still in progress: not closed");

    assert!(link(&s, "t", &pr, PrSource::Holder, 3000));
    assert!(!link(&s, "t", &PrRef { repo: "o/r".into(), number: 13 }, PrSource::Holder, 3100), "an existing link is kept");
    assert_eq!(s.work_board_get("t").unwrap().unwrap().card.pr_url, "https://github.com/o/r/pull/12");

    s.work_submit("t", "Loap-3", "", c.attempts, "PR #12", 4000).unwrap().unwrap();
    assert!(close_merged(&s, "t", &pr, 4500, 5000));
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::DONE);
    assert!(!close_merged(&s, "t", &pr, 4500, 6000), "another srv got there first: nothing twice");
    let events = s.work_events("t", 50).unwrap();
    let accepted: Vec<_> = events.iter().filter(|e| e.kind == "accepted").collect();
    assert_eq!(accepted.len(), 1);
    assert_eq!((accepted[0].actor.as_str(), accepted[0].body.as_str()), ("GitHub", "PR #12 merged"));
}

#[test]
fn another_repositorys_link_gives_way_to_the_tasks_own_pull_request() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    s.work_card_edit("t", None, None, Some("o/r"), None, 1000).unwrap();
    let engine = "https://github.com/o/engine/pull/7";
    s.work_card_update("t", &CardUpdate { pr_url: Some(engine.into()), ..Default::default() }, 1100).unwrap();
    s.work_pr_merged("t", 1200, 1200).unwrap();

    assert!(!link(&s, "t", &PrRef { repo: "o/other".into(), number: 3 }, PrSource::Holder, 1300), "not the task's repository");
    assert!(link(&s, "t", &PrRef { repo: "o/r".into(), number: 12 }, PrSource::Holder, 1400));
    let card = s.work_board_get("t").unwrap().unwrap().card;
    assert_eq!(card.pr_url, "https://github.com/o/r/pull/12");
    assert!(card.pr.is_none(), "the other pull request's merge is not this one's");
    assert!(!link(&s, "t", &PrRef { repo: "o/r".into(), number: 13 }, PrSource::Holder, 1500), "its own link is kept");
}

#[test]
fn a_github_address_on_the_card_gives_way_to_the_tasks_own_pull_request() {
    assert!(crate::backend::storage::work_prs::gives_way(
        "https://github.com/O/R.git",
        "https://github.com/o/engine/pull/7",
        "o/r",
    ));
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    s.work_card_edit("t", None, None, Some("https://github.com/O/R.git"), None, 1000).unwrap();
    let engine = "https://github.com/o/engine/pull/7";
    s.work_card_update("t", &CardUpdate { pr_url: Some(engine.into()), ..Default::default() }, 1100).unwrap();
    s.work_pr_merged("t", 1200, 1200).unwrap();

    assert!(!link(&s, "t", &PrRef { repo: "o/other".into(), number: 3 }, PrSource::Holder, 1300), "not the task's repository");
    assert!(link(&s, "t", &PrRef { repo: "o/r".into(), number: 12 }, PrSource::Holder, 1400));
    let card = s.work_board_get("t").unwrap().unwrap().card;
    assert_eq!(card.repo, "https://github.com/O/R.git");
    assert_eq!(card.pr_url, "https://github.com/o/r/pull/12");
    assert!(card.pr.is_none(), "the other pull request's merge is not this one's");
}

#[test]
fn a_card_that_names_no_repository_keeps_its_pull_request_and_its_merge() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    assert!(s.work_board_get("t").unwrap().unwrap().card.repo.is_empty());
    s.work_card_pr_link("t", "upstream/app", 7, PrSource::Holder, 1100).unwrap();
    s.work_pr_merged("t", 1200, 1200).unwrap();

    s.work_card_pr_link("t", "fork/app", 12, PrSource::Holder, 1300).unwrap();
    let card = s.work_board_get("t").unwrap().unwrap().card;
    assert_eq!(card.pr_url, "https://github.com/upstream/app/pull/7");
    assert_eq!(card.pr.as_ref().and_then(|p| p.merged_at), Some(1200));
}

#[test]
fn a_person_linking_the_tasks_own_pull_request_replaces_another_repositorys() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    s.work_card_edit("t", None, None, Some("o/r"), None, 1000).unwrap();
    s.work_card_pr_link("t", "o/engine", 7, PrSource::Person, 1100).unwrap();
    s.work_pr_merged("t", 1200, 1200).unwrap();

    s.work_card_pr_link("t", "o/r", 12, PrSource::Person, 1300).unwrap();
    let card = s.work_board_get("t").unwrap().unwrap().card;
    assert_eq!(card.pr_url, "https://github.com/o/r/pull/12");
    assert!(card.pr.is_none());
}

#[test]
fn a_merge_does_not_accept_a_task_brought_back_after_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    s.work_card_edit("t", None, None, Some("o/r"), None, 1000).unwrap();
    let pr = PrRef { repo: "o/r".into(), number: 12 };
    let f = ClaimFilter { kind: None, agent_id: "Loap-3".into(), agent_uid: String::new(), groups: vec![] };
    let c = s.work_queue_claim(&f, 2000, 60_000).unwrap().unwrap();
    s.work_submit("t", "Loap-3", "", c.attempts, "PR #12", 3000).unwrap().unwrap();
    assert!(close_merged(&s, "t", &pr, 4000, 4000));
    s.work_reopen("t", 5000).unwrap().unwrap();
    history(&s, "t", "reopened", "done", "review", "", 5000);
    assert!(!close_merged(&s, "t", &pr, 4000, 6000), "the old merge says nothing about the reopened task");
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::REVIEW);
    // Nor does a later one: a reopened task waits for someone's accept.
    assert!(!close_merged(&s, "t", &pr, 7000, 7000));
}

#[test]
fn a_merge_after_a_send_back_closes_the_task_and_an_older_one_does_not() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    s.work_card_edit("t", None, None, Some("o/r"), None, 1000).unwrap();
    let pr = PrRef { repo: "o/r".into(), number: 12 };
    let f = ClaimFilter { kind: None, agent_id: "Loap-3".into(), agent_uid: String::new(), groups: vec![] };
    let c = s.work_queue_claim(&f, 2000, 60_000).unwrap().unwrap();
    s.work_submit("t", "Loap-3", "", c.attempts, "PR #12", 3000).unwrap().unwrap();
    s.work_send_back("t", 4000, 60_000).unwrap().unwrap();
    history(&s, "t", "sent_back", "review", "claimed", "", 4000);
    s.work_submit("t", "Loap-3", "", c.attempts, "again", 5000).unwrap().unwrap();
    assert!(!close_merged(&s, "t", &pr, 3500, 6000), "the merge is older than the send-back");
    assert!(close_merged(&s, "t", &pr, 7000, 7000));
}

/// ada claims, links #10, sees it merge at 2500 and gives the task up; then `agent` claims it and hands it in.
fn handed_in_after_an_earlier_merge(agent: &str, uid: &str) -> (Store, tempfile::TempDir) {
    let (s, dir) = open_store();
    filed(&s, "t", "o/r");
    let first = claim_as(&s, "ada", "uid-a", 2000);
    history(&s, "t", "claimed", "open", "claimed", "", 2000);
    link_as(&s, "t", "o/r", 10, PrSource::Holder, "uid-a", 2300);
    mark_merged(&s, "t", "o/r", 10, PrSource::Read, 2500);
    s.work_queue_release("t", "ada", "uid-a", first, "the rest is left", 3000).unwrap().unwrap();
    let attempt = claim_as(&s, agent, uid, 5000);
    history(&s, "t", "claimed", "open", "claimed", "", 5000);
    hand_in(&s, "t", agent, uid, attempt, 6000);
    (s, dir)
}

#[test]
fn a_merge_from_before_another_agent_took_the_task_does_not_close_its_hand_in() {
    let (s, _d) = handed_in_after_an_earlier_merge("bob", "uid-b");
    let pr = PrRef { repo: "o/r".into(), number: 10 };
    assert!(!close_merged(&s, "t", &pr, 2500, 7000));
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::REVIEW);
}

#[test]
fn a_holder_that_takes_the_task_again_still_has_its_own_merge_close_it() {
    let (s, _d) = handed_in_after_an_earlier_merge("ada", "uid-a");
    let pr = PrRef { repo: "o/r".into(), number: 10 };
    assert!(close_merged(&s, "t", &pr, 2500, 7000));
}

fn open_store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn filed(s: &Store, id: &str, repo: &str) {
    s.work_queue_enqueue(&item(id)).unwrap();
    s.work_card_ensure(id, 1000).unwrap();
    if !repo.is_empty() {
        s.work_card_edit(id, None, None, Some(repo), None, 1000).unwrap();
    }
}

fn claim_as(s: &Store, agent: &str, uid: &str, now: i64) -> i64 {
    let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: uid.into(), groups: vec![] };
    s.work_queue_claim(&f, now, 60_000).unwrap().unwrap().attempts
}

fn hand_in(s: &Store, id: &str, agent: &str, uid: &str, attempt: i64, now: i64) {
    s.work_submit(id, agent, uid, attempt, "handed in", now).unwrap().unwrap();
}

fn send_back(s: &Store, id: &str, now: i64) {
    s.work_send_back_waiting(id, now).unwrap().unwrap();
    history(s, id, "sent_back", "review", "open", "", now);
}

fn link_as(s: &Store, id: &str, repo: &str, number: u64, source: PrSource, by: &str, now: i64) {
    s.work_card_pr_link_by(id, repo, number, source, Some(by), false, now).unwrap();
}

fn annotate_pr(s: &Store, id: &str, url: &str, by: &str, now: i64) {
    s.work_card_update(
        id,
        &CardUpdate { pr_url: Some(url.into()), pr_by: Some(by.into()), pr_by_keep: true, ..Default::default() },
        now,
    )
    .unwrap();
}

fn mark_closed(s: &Store, id: &str, repo: &str, number: u64, now: i64) {
    let report = PrReport {
        repo: repo.into(),
        number,
        state: CardPrState::Closed,
        head: None,
        opened_at: Some(now - 1),
        merged_at: None,
        updated_at: now,
    };
    s.work_card_pr_apply(id, &report, PrSource::Read, now).unwrap();
}

fn mark_merged(s: &Store, id: &str, repo: &str, number: u64, source: PrSource, now: i64) {
    let report = PrReport {
        repo: repo.into(),
        number,
        state: CardPrState::Merged,
        head: None,
        opened_at: Some(now - 1),
        merged_at: Some(now),
        updated_at: now,
    };
    s.work_card_pr_apply(id, &report, source, now).unwrap();
}

fn with_follower(s: &Store, id: &str) {
    let mut next = item("next");
    next.created_at = 1;
    s.work_queue_enqueue(&next).unwrap();
    s.work_card_ensure("next", 1).unwrap();
    s.work_deps_set("next", &[id.to_string()]).unwrap();
}

fn follower(s: &Store) -> Option<String> {
    let f = ClaimFilter { kind: None, agent_id: "Naki".into(), agent_uid: "uid-n".into(), groups: vec![] };
    s.work_queue_claim(&f, 9000, 60_000).unwrap().map(|i| i.id)
}

/// A holder-linked merge in another repository, beside one open row on the card's repository.
fn holder_merge_beside_an_open_row() -> (Store, tempfile::TempDir) {
    let (s, dir) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    s.work_card_pr_link("t", "o/app", 3, PrSource::Event, 2600).unwrap();
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    (s, dir)
}

/// `closed` is whether the merge accepts the task and frees the task that waits on it.
fn expect_close(s: &Store, id: &str, pr: &PrRef, closed: bool) {
    assert_eq!(close_merged(s, id, pr, 8000, 8000), closed);
    let done = s.work_queue_get(id).unwrap().unwrap().state == work_state::DONE;
    assert_eq!(done, closed);
    assert_eq!(follower(s).as_deref() == Some("next"), closed);
}

#[test]
fn another_repositorys_merge_linked_by_someone_else_stays_in_review() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Person, 2500);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    let pr = PrRef { repo: "o/engine".into(), number: 7 };
    expect_close(&s, "t", &pr, false);
}

#[test]
fn another_repositorys_merge_linked_by_the_holder_accepts_the_task() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-a");
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-a", "a later report leaves the id");
    let pr = PrRef { repo: "o/engine".into(), number: 7 };
    expect_close(&s, "t", &pr, true);
}

#[test]
fn a_link_from_an_earlier_holder_does_not_accept_the_task() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let first = claim_as(&s, "ada", "uid-a", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    hand_in(&s, "t", "ada", "uid-a", first, 3000);
    send_back(&s, "t", 4000);
    assert!(s.work_assign("t", "bee", "uid-b", 4500).unwrap());
    let second = claim_as(&s, "bee", "uid-b", 5000);
    assert_ne!(second, first);
    hand_in(&s, "t", "bee", "uid-b", second, 5500);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 6000);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-a");
    let pr = PrRef { repo: "o/engine".into(), number: 7 };
    expect_close(&s, "t", &pr, false);
}

#[test]
fn a_hand_in_of_a_pull_request_already_on_the_card_records_who_handed_it_in() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    s.work_card_pr_link("t", "o/engine", 7, PrSource::Person, 1500).unwrap();
    let address = s.work_board_get("t").unwrap().unwrap().card.pr_url.clone();
    assert!(!address.is_empty());
    let pr = PrRef { repo: "o/engine".into(), number: 7 };
    assert!(super::link_as(&s, "t", &pr, PrSource::HandIn, Some("uid-b"), 2500));
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-b");
    assert_eq!(s.work_card_prs("t").unwrap()[0].source, "person", "a person stays the stronger source");
    assert_eq!(s.work_board_get("t").unwrap().unwrap().card.pr_url, address);
    assert!(!s.work_events("t", 20).unwrap().iter().any(|e| e.kind == "linked"));
    let other = PrRef { repo: "o/docs".into(), number: 3 };
    assert!(!super::link_as(&s, "t", &other, PrSource::HandIn, Some("uid-b"), 2600), "one that is not on the card is not added");
    assert!(s.work_card_prs("t").unwrap().iter().all(|p| p.number != 3));
    assert!(!super::link_as(&s, "t", &pr, PrSource::HandIn, None, 2700));
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-b");
    let attempt = claim_as(&s, "bee", "uid-b", 3000);
    hand_in(&s, "t", "bee", "uid-b", attempt, 3500);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 6000);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-b");
    expect_close(&s, "t", &pr, true);
}

#[test]
fn the_tasks_own_repository_accepts_whoever_linked_it() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    mark_merged(&s, "t", "o/app", 12, PrSource::Person, 2500);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    let pr = PrRef { repo: "o/app".into(), number: 12 };
    expect_close(&s, "t", &pr, true);
}

#[test]
fn the_tasks_own_repository_accepts_with_another_pull_request_open_or_closed() {
    for closed in [false, true] {
        let (s, _d) = open_store();
        filed(&s, "t", "o/app");
        with_follower(&s, "t");
        let attempt = claim_as(&s, "ada", "uid-a", 2000);
        mark_merged(&s, "t", "o/app", 12, PrSource::Holder, 2500);
        s.work_card_pr_link("t", "o/app", 13, PrSource::Holder, 2600).unwrap();
        if closed {
            mark_closed(&s, "t", "o/app", 13, 2700);
        }
        hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
        expect_close(&s, "t", &PrRef { repo: "o/app".into(), number: 12 }, true);
        let sibling = s.work_card_prs("t").unwrap().into_iter().find(|p| p.number == 13).unwrap();
        assert_eq!(sibling.state, if closed { "closed" } else { "open" });
    }
}

#[test]
fn another_repository_stays_while_another_pull_request_is_open_or_closed_unmerged() {
    for closed in [false, true] {
        let (s, _d) = open_store();
        filed(&s, "t", "o/app");
        with_follower(&s, "t");
        let attempt = claim_as(&s, "ada", "uid-a", 2000);
        link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
        s.work_card_pr_link("t", "o/engine", 8, PrSource::Event, 2600).unwrap();
        if closed {
            mark_closed(&s, "t", "o/engine", 8, 2700);
        }
        hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
        mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 6000);
        assert_eq!(s.work_card_prs("t").unwrap().iter().find(|p| p.number == 7).unwrap().linked_by, "uid-a");
        expect_close(&s, "t", &PrRef { repo: "o/engine".into(), number: 7 }, false);
    }
}

#[test]
fn a_link_while_waiting_by_another_agent_keeps_the_task_in_review() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    annotate_pr(&s, "t", "https://github.com/o/engine/pull/7", "uid-b", 1500);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-b");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 6000);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-b");
    expect_close(&s, "t", &PrRef { repo: "o/engine".into(), number: 7 }, false);
}

#[test]
fn a_link_while_waiting_by_the_same_agent_accepts_the_task() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    annotate_pr(&s, "t", "https://github.com/o/engine/pull/7", "uid-a", 1500);
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 6000);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-a");
    expect_close(&s, "t", &PrRef { repo: "o/engine".into(), number: 7 }, true);
}

#[test]
fn a_link_while_waiting_with_no_caller_id_keeps_the_task_in_review() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    annotate_pr(&s, "t", "https://github.com/o/engine/pull/7", "", 1500);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, work_card_prs::NO_AGENT);
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 6000);
    expect_close(&s, "t", &PrRef { repo: "o/engine".into(), number: 7 }, false);
}

#[test]
fn a_card_without_a_repository_uses_the_linker_and_the_other_pull_requests() {
    let (s, _d) = open_store();
    filed(&s, "t", "");
    with_follower(&s, "t");
    assert!(s.work_board_get("t").unwrap().unwrap().card.repo.is_empty());
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Person, 2500);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    expect_close(&s, "t", &PrRef { repo: "o/engine".into(), number: 7 }, false);

    let (s, _d) = open_store();
    filed(&s, "t", "");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    expect_close(&s, "t", &PrRef { repo: "o/engine".into(), number: 7 }, true);

    let (s, _d) = open_store();
    filed(&s, "t", "");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    s.work_card_pr_link("t", "o/app", 12, PrSource::Event, 2600).unwrap();
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    expect_close(&s, "t", &PrRef { repo: "o/engine".into(), number: 7 }, false);
}

#[test]
fn a_card_that_names_no_repository_keeps_the_holders_next_pull_request() {
    let (s, _d) = open_store();
    filed(&s, "t", "");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    let first = PrRef { repo: "o/engine".into(), number: 7 };
    let second = PrRef { repo: "o/app".into(), number: 12 };
    assert!(super::link_as(&s, "t", &first, PrSource::Holder, Some("uid-a"), 2500));
    let address = s.work_board_get("t").unwrap().unwrap().card.pr_url.clone();
    assert_eq!(address, "https://github.com/o/engine/pull/7");
    assert!(super::link_as(&s, "t", &second, PrSource::Holder, Some("uid-a"), 2600));
    let card = s.work_board_get("t").unwrap().unwrap().card;
    assert_eq!(card.pr_url, address);
    assert!(card.repo.is_empty());
    let rows = s.work_card_prs("t").unwrap();
    assert!(rows.iter().any(|p| p.repo == "o/engine" && p.number == 7));
    let added = rows.iter().find(|p| p.repo == "o/app" && p.number == 12).unwrap();
    assert_eq!(added.linked_by, "uid-a");
    assert_eq!(added.state, "open");
    let stranger = PrRef { repo: "o/docs".into(), number: 4 };
    assert!(!super::link_as(&s, "t", &stranger, PrSource::HandIn, Some("uid-a"), 2700));
    assert!(s.work_card_prs("t").unwrap().iter().all(|p| p.number != 4));
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    expect_close(&s, "t", &first, false);
    mark_merged(&s, "t", "o/app", 12, PrSource::Read, 5000);
    expect_close(&s, "t", &first, true);
}

#[test]
fn the_same_agent_handed_in_again_after_a_send_back_still_accepts() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let first = claim_as(&s, "ada", "uid-a", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::HandIn, "uid-a", 2500);
    hand_in(&s, "t", "ada", "uid-a", first, 3000);
    send_back(&s, "t", 4000);
    let second = claim_as(&s, "ada", "uid-a", 5000);
    assert_ne!(second, first, "a new attempt");
    hand_in(&s, "t", "ada", "uid-a", second, 5500);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 6000);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, "uid-a");
    let pr = PrRef { repo: "o/engine".into(), number: 7 };
    expect_close(&s, "t", &pr, true);
}

#[test]
fn an_old_row_without_an_id_counts_only_for_a_holder_or_a_hand_in() {
    let (s, _d) = open_store();
    let cases = [("holder", true), ("hand_in", true), ("person", false), ("event", false), ("read", false)];
    for (i, (source, accepts)) in cases.into_iter().enumerate() {
        let id = format!("t{i}");
        filed(&s, &id, "o/app");
        let attempt = claim_as(&s, "ada", "uid-a", 2000 + i as i64);
        hand_in(&s, &id, "ada", "uid-a", attempt, 3000 + i as i64);
        {
            let conn = s.conn().lock().unwrap();
            conn.execute(
                "INSERT INTO db_work_card_prs (work_id, repo, number, state, source, linked_at)
                 VALUES (?1, 'o/engine', 7, 'merged', ?2, 1)",
                rusqlite::params![id, source],
            )
            .unwrap();
        }
        let row = &s.work_card_prs(&id).unwrap()[0];
        assert_eq!(row.linked_by, "", "{source}");
        let pr = PrRef { repo: "o/engine".into(), number: 7 };
        assert_eq!(close_merged(&s, &id, &pr, 8000, 8000), accepts, "{source}");
        let done = s.work_queue_get(&id).unwrap().unwrap().state == work_state::DONE;
        assert_eq!(done, accepts, "{source}");
    }
}

#[test]
fn a_merge_written_with_an_older_time_does_not_hide_the_task_from_a_delta() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    s.work_card_edit("t", None, None, Some("o/r"), None, 1000).unwrap();
    let pr = PrRef { repo: "o/r".into(), number: 12 };
    let f = ClaimFilter { kind: None, agent_id: "Loap-3".into(), agent_uid: String::new(), groups: vec![] };
    let c = s.work_queue_claim(&f, 2000, 60_000).unwrap().unwrap();
    s.work_submit("t", "Loap-3", "", c.attempts, "PR #12", 5000).unwrap().unwrap();
    // The window's newest stamp is 5000; the merge loop read its clock before its GitHub calls and closes with 2000.
    assert!(close_merged(&s, "t", &pr, 2000, 2000));
    let (since, _, _) = s.work_board_list_since_in(None, 0, 5000, 10, 6000).unwrap();
    assert!(
        since.iter().any(|t| t.item.id == "t"),
        "a stale write time must not push the accepted task behind the window: {:?}",
        since.iter().map(|t| (t.item.id.as_str(), t.item.updated_at)).collect::<Vec<_>>()
    );
}

#[test]
fn closing_on_merge_is_on_unless_turned_off() {
    assert!(close_on_merge_enabled(&HashMap::new()));
    let off = HashMap::from([(SETTING_CLOSE_ON_MERGE.to_string(), serde_json::json!(false))]);
    assert!(!close_on_merge_enabled(&off));
}

#[test]
fn a_just_opened_pr_is_the_one_created_since_the_command_not_an_older_one() {
    use serde_json::json;
    let seen = chrono::DateTime::parse_from_rfc3339("2026-10-21T05:00:00Z").unwrap().timestamp_millis();
    let list = json!([
        {"number": 90, "created_at": "2026-09-01T10:00:00Z", "head": {"ref": "x"}},
        {"number": 120, "created_at": "2026-10-21T05:00:20Z", "head": {"ref": "x"}},
    ]);
    assert_eq!(pick_opened(&list, None, seen), Some(120), "the merged PR of last month isn't this command's");
    assert_eq!(pick_opened(&json!([list[0]]), None, seen), None);
    let skewed = json!([{"number": 7, "created_at": "2026-10-21T04:58:00Z", "head": {"ref": "x"}}]);
    assert_eq!(pick_opened(&skewed, None, seen), Some(7), "a clock a little behind is allowed for");
    let newest = json!([
        {"number": 130, "created_at": "2026-10-21T05:01:00Z", "head": {"ref": "someone-else"}},
        {"number": 129, "created_at": "2026-10-21T05:00:30Z", "head": {"ref": "x"}},
    ]);
    assert_eq!(pick_opened(&newest, Some("x"), seen), Some(129), "a fork's PR found by its branch among the newest");
    assert_eq!(pick_opened(&json!({"message": "x"}), None, seen), None);
}

/// The loop's own list holds a task its agent completed (done) within the
/// board's window, so its merge and release are still followed; not one
/// finished before it.
#[test]
fn the_watch_list_follows_finished_tasks_for_the_boards_window() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    let now = 10 * super::super::FINISHED_WINDOW_MS;
    for (id, updated) in [("recent", now - 1000), ("old", now - super::super::FINISHED_WINDOW_MS - 1000)] {
        let mut w = item(id);
        w.created_at = updated;
        w.updated_at = updated;
        s.work_queue_enqueue(&w).unwrap();
        s.work_card_ensure(id, updated).unwrap();
        s.work_card_update(id, &CardUpdate { pr_url: Some("https://github.com/o/r/pull/1".into()), ..Default::default() }, updated)
            .unwrap();
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_queue SET state = 'done', updated_at = ?2 WHERE id = ?1", rusqlite::params![id, updated])
            .unwrap();
    }
    let ids: Vec<String> = watch_list(&s, now).unwrap().into_iter().map(|t| t.item.id).collect();
    assert_eq!(ids, ["recent"]);
    let tasks = watch_list(&s, now).unwrap();
    assert!(watched(&tasks[0]), "a finished task whose merge isn't known yet is watched");
}

#[test]
fn githubs_answer_for_a_pr_becomes_a_report_for_the_cards_list() {
    let pr = PrRef { repo: "o/r".into(), number: 12 };
    let open = serde_json::json!({
        "state": "open", "merged_at": null, "created_at": "2026-11-20T10:00:00Z", "updated_at": "2026-11-20T11:00:00Z",
        "head": { "sha": "abc123", "ref": "x/y" }
    });
    let r = report_of(&pr, &open, 5).unwrap();
    assert_eq!((r.repo.as_str(), r.number, r.state), ("o/r", 12, CardPrState::Open));
    assert_eq!(r.head.as_deref(), Some("abc123"));
    assert_eq!(r.updated_at, rfc3339_ms("2026-11-20T11:00:00Z").unwrap(), "GitHub's own time, not ours");
    assert_eq!(r.opened_at, rfc3339_ms("2026-11-20T10:00:00Z"));

    let merged = serde_json::json!({ "state": "closed", "merged_at": "2026-11-20T12:00:00Z", "updated_at": "2026-11-20T12:00:01Z" });
    let r = report_of(&pr, &merged, 5).unwrap();
    assert_eq!((r.state, r.merged_at), (CardPrState::Merged, rfc3339_ms("2026-11-20T12:00:00Z")));
    assert_eq!(r.head, None);

    let closed = serde_json::json!({ "state": "closed", "merged_at": null });
    let r = report_of(&pr, &closed, 77).unwrap();
    assert_eq!((r.state, r.updated_at), (CardPrState::Closed, 77), "no time from GitHub: now");
    assert_eq!(report_of(&pr, &serde_json::json!({ "message": "Not Found" }), 5), None, "an answer with no state tells nothing");
}

#[test]
fn the_poll_writes_what_github_says_into_the_cards_list_without_double_counting() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1).unwrap();
    s.work_card_update("t", &CardUpdate { pr_url: Some("https://github.com/o/r/pull/1".into()), ..Default::default() }, 2).unwrap();
    let pr = PrRef { repo: "o/r".into(), number: 1 };
    let answer = serde_json::json!({ "state": "closed", "merged_at": "2026-11-20T12:00:00Z", "updated_at": "2026-11-20T12:00:01Z" });
    let report = report_of(&pr, &answer, 10).unwrap();
    assert!(s.work_card_pr_apply("t", &report, PrSource::Read, 10).unwrap().newly_merged);
    assert!(!s.work_card_pr_apply("t", &report, PrSource::Read, 20).unwrap().changed, "the next poll finds nothing new");
    let row = &s.work_card_prs("t").unwrap()[0];
    assert_eq!((row.state.as_str(), row.source.as_str()), ("merged", "holder"), "the holder's link stays the holder's");
}

#[test]
fn a_pull_request_a_person_puts_in_place_of_the_only_one_is_asked_about() {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    s.work_queue_enqueue(&item("t")).unwrap();
    s.work_card_ensure("t", 1000).unwrap();
    let f = ClaimFilter { kind: None, agent_id: "Loap-3".into(), agent_uid: String::new(), groups: vec![] };
    let c = s.work_queue_claim(&f, 2000, 60_000).unwrap().unwrap();
    assert!(link(&s, "t", &PrRef { repo: "o/r".into(), number: 12 }, PrSource::Holder, 2500));
    s.work_submit("t", "Loap-3", "", c.attempts, "PR #12", 3000).unwrap().unwrap();
    assert!(s.work_card_pr_unlink("t", "o/r", 12, 4000).unwrap());
    assert!(s.work_card_pr_link("t", "o/r", 13, PrSource::Person, 5000).unwrap());
    let tasks = watch_list(&s, 6000).unwrap();
    let asked: Vec<_> = due(&tasks, &Checked::default(), 6000).into_iter().map(|(id, pr)| (id, pr.number)).collect();
    assert_eq!(asked, [("t".to_string(), 13)]);
}

#[test]
fn a_stale_sibling_is_read_before_another_repositorys_merge_can_block() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    s.work_card_pr_link("t", "o/app", 3, PrSource::Event, 2600).unwrap();
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    let merging = PrRef { repo: "o/engine".into(), number: 7 };
    let pending = unfinished_siblings_of(&s, "t", &merging);
    assert_eq!(pending.len(), 1, "the unread row is still open");
    assert_eq!(pending[0].number, 3);
    assert!(pending[0].repo.eq_ignore_ascii_case("o/app"));
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    expect_close(&s, "t", &merging, false);
    mark_merged(&s, "t", "o/app", 3, PrSource::Read, 5000);
    assert!(unfinished_siblings_of(&s, "t", &merging).is_empty(), "a merged sibling is finished");
    expect_close(&s, "t", &merging, true);
}

#[test]
fn the_tasks_own_merge_does_not_ask_about_another_pull_request() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    s.work_card_pr_link("t", "o/app", 12, PrSource::Holder, 2500).unwrap();
    s.work_card_pr_link("t", "o/engine", 8, PrSource::Event, 2600).unwrap();
    let merging = PrRef { repo: "o/app".into(), number: 12 };
    assert!(unfinished_siblings_of(&s, "t", &merging).is_empty());
}

#[test]
fn a_sibling_is_read_only_when_the_merge_can_accept_the_task() {
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    s.work_card_pr_link("t", "o/engine", 7, PrSource::Holder, 2500).unwrap();
    s.work_card_pr_link("t", "o/app", 3, PrSource::Event, 2600).unwrap();
    let merging = PrRef { repo: "o/engine".into(), number: 7 };
    assert_eq!(unfinished_siblings_of(&s, "t", &merging).len(), 1, "the row is still unfinished");
    assert!(siblings_to_read(&s, "t", &merging, true, 8000).is_empty(), "the task is not in Review");
    let attempt = claim_as(&s, "ada", "uid-a", 2700);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    assert!(siblings_to_read(&s, "t", &merging, false, 8000).is_empty(), "closing on merge is off");
    assert_eq!(siblings_to_read(&s, "t", &merging, true, 8000).len(), 1);
}

#[test]
fn a_sibling_is_not_read_when_the_merge_cannot_accept_the_task() {
    use crate::backend::storage::work_done_rules::PointKind;
    let merging = PrRef { repo: "o/engine".into(), number: 7 };
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-b", 2500);
    s.work_card_pr_link("t", "o/app", 3, PrSource::Event, 2600).unwrap();
    let attempt = claim_as(&s, "ada", "uid-a", 2700);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    assert!(siblings_to_read(&s, "t", &merging, true, 8000).is_empty(), "someone else linked it");

    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    s.work_card_pr_link("t", "o/app", 3, PrSource::Event, 2600).unwrap();
    let attempt = claim_as(&s, "ada", "uid-a", 2700);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    s.work_done_set("t", &[(PointKind::Evidence, "the notes".into())], false).unwrap();
    assert!(siblings_to_read(&s, "t", &merging, true, 8000).is_empty(), "a point is still unmet");

    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    s.work_card_pr_link("t", "o/app", 3, PrSource::Event, 2600).unwrap();
    let attempt = claim_as(&s, "ada", "uid-a", 2700);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    assert!(s.work_accept("t", 4000).unwrap().is_some());
    assert!(s.work_reopen("t", 5000).unwrap().is_some());
    history(&s, "t", "reopened", "done", "review", "", 5000);
    assert!(siblings_to_read(&s, "t", &merging, true, 8000).is_empty(), "a reopened task waits for a person");

    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "uid-a", 2500);
    s.work_card_pr_link("t", "o/app", 3, PrSource::Event, 2600).unwrap();
    let first = claim_as(&s, "ada", "uid-a", 2700);
    hand_in(&s, "t", "ada", "uid-a", first, 3000);
    send_back(&s, "t", 5000);
    let second = claim_as(&s, "ada", "uid-a", 6000);
    hand_in(&s, "t", "ada", "uid-a", second, 6500);
    assert!(siblings_to_read(&s, "t", &merging, true, 4500).is_empty(), "sent back after the merge");
    assert_eq!(siblings_to_read(&s, "t", &merging, true, 7000).len(), 1, "a later merge is still this holder's");
}

#[test]
fn a_holder_with_no_token_is_the_one_who_handed_the_task_in() {
    let merging = PrRef { repo: "o/engine".into(), number: 7 };
    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "", 2500);
    assert_eq!(s.work_card_prs("t").unwrap()[0].linked_by, work_card_prs::NO_AGENT);
    hand_in(&s, "t", "ada", "", attempt, 3000);
    let task = s.work_board_get("t").unwrap().unwrap();
    assert_eq!((task.item.claimed_by.as_str(), task.item.claimed_by_uid.as_str()), ("ada", ""));
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    expect_close(&s, "t", &merging, true);

    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "Ada", 2500);
    hand_in(&s, "t", "ada", "", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    expect_close(&s, "t", &merging, true);

    let (s, _d) = open_store();
    filed(&s, "t", "o/app");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "bee", "", 2000);
    link_as(&s, "t", "o/engine", 7, PrSource::Holder, "ada", 2500);
    hand_in(&s, "t", "bee", "", attempt, 3000);
    mark_merged(&s, "t", "o/engine", 7, PrSource::Read, 4000);
    expect_close(&s, "t", &merging, false);
}

#[test]
fn a_github_address_on_the_card_is_that_repository() {
    assert_eq!(work_card_prs::owner_and_repo("https://github.com/O/App.git"), Some("o/app".into()));
    assert_eq!(work_card_prs::owner_and_repo("https://github.com/o/app"), Some("o/app".into()));
    assert_eq!(work_card_prs::owner_and_repo("http://www.github.com/O/App"), Some("o/app".into()));
    assert_eq!(work_card_prs::owner_and_repo("github.com/o/app"), Some("o/app".into()));
    assert_eq!(work_card_prs::owner_and_repo("www.github.com/o/app.git"), Some("o/app".into()));
    assert_eq!(work_card_prs::owner_and_repo("o/app"), Some("o/app".into()));
    assert!(work_card_prs::owner_and_repo("local:checkout").is_none());
    assert!(work_card_prs::owner_and_repo("gitlab.com/group/project").is_none());
    assert!(work_card_prs::owner_and_repo("https://gitlab.com/group/project").is_none());
    assert!(work_card_prs::owner_and_repo("host/group/project").is_none());
    assert!(work_card_prs::owner_and_repo("проект/app").is_none());
    assert!(work_card_prs::owner_and_repo("local:/éa/app").is_none());

    let (s, _d) = open_store();
    filed(&s, "t", "https://github.com/O/App.git");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/app", 12, PrSource::Person, 4000);
    expect_close(&s, "t", &PrRef { repo: "o/app".into(), number: 12 }, true);

    let (s, _d) = open_store();
    filed(&s, "t", "https://github.com/o/engine");
    with_follower(&s, "t");
    let attempt = claim_as(&s, "ada", "uid-a", 2000);
    hand_in(&s, "t", "ada", "uid-a", attempt, 3000);
    mark_merged(&s, "t", "o/app", 12, PrSource::Person, 4000);
    expect_close(&s, "t", &PrRef { repo: "o/app".into(), number: 12 }, false);
}

#[test]
fn a_missing_sibling_does_not_block_and_a_private_one_does() {
    let merging = PrRef { repo: "o/engine".into(), number: 7 };
    let open = PrRef { repo: "o/app".into(), number: 3 };
    let (s, _d) = holder_merge_beside_an_open_row();
    assert_eq!(siblings_to_read(&s, "t", &merging, true, 8000).len(), 1, "the row is still read later");
    assert!(!close_merged_unseen(&s, "t", &merging, 8000, 8000, &Unseen::none()));
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::REVIEW);

    let (s, _d) = holder_merge_beside_an_open_row();
    let mut checked = Checked::default();
    checked.siblings.insert(sibling_look_key("t", &open), (1, Some(PrState::Missing)));
    let missing = Unseen::from_checked(&checked, "t");
    assert!(close_merged_unseen(&s, "t", &merging, 8000, 8000, &missing));
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::DONE);
    assert_eq!(follower(&s).as_deref(), Some("next"));

    let (s, _d) = holder_merge_beside_an_open_row();
    let mut checked = Checked::default();
    checked.private_repos.insert(open.repo.clone(), 1);
    let private = Unseen::from_checked(&checked, "t");
    assert!(!close_merged_unseen(&s, "t", &merging, 8000, 8000, &private), "a private repository stays in the way");
    assert_eq!(s.work_queue_get("t").unwrap().unwrap().state, work_state::REVIEW);

    let (s, _d) = holder_merge_beside_an_open_row();
    let mut checked = Checked::default();
    checked.siblings.insert(sibling_look_key("t", &open), (1, Some(PrState::Open)));
    checked.private_repos.insert(open.repo.clone(), 1);
    let seen = Unseen::from_checked(&checked, "t");
    assert!(!close_merged_unseen(&s, "t", &merging, 8000, 8000, &seen), "a read open row still blocks");
    checked.siblings.insert(sibling_look_key("t", &open), (1, None));
    checked.private_repos.clear();
    let failed = Unseen::from_checked(&checked, "t");
    assert!(!close_merged_unseen(&s, "t", &merging, 8000, 8000, &failed), "a failed look still blocks");
}

#[test]
fn a_sibling_waits_its_own_interval_and_a_private_repository_is_skipped() {
    let sibling = PrRef { repo: "o/app".into(), number: 3 };
    let mut checked = Checked::default();
    assert!(sibling_due(&checked, "t", &sibling, 0), "never asked");
    checked.siblings.insert(sibling_look_key("t", &sibling), (1_000, Some(PrState::Open)));
    assert!(!sibling_due(&checked, "t", &sibling, 1_000 + CHECK_EVERY_MS - 1));
    assert!(sibling_due(&checked, "t", &sibling, 1_000 + CHECK_EVERY_MS));
    assert!(sibling_due(&checked, "other", &sibling, 1_000), "another task has its own wait");
    checked.siblings.insert(sibling_look_key("t", &sibling), (1_000, Some(PrState::Closed)));
    assert!(!sibling_due(&checked, "t", &sibling, 1_000 + CHECK_EVERY_MS), "a closed one waits an hour");
    assert!(sibling_due(&checked, "t", &sibling, 1_000 + CLOSED_CHECK_EVERY_MS));
    checked.siblings.insert(sibling_look_key("t", &sibling), (1_000, Some(PrState::Missing)));
    assert!(!sibling_due(&checked, "t", &sibling, 1_000 + CHECK_EVERY_MS), "a missing one waits an hour");
    checked.private_repos.insert(sibling.repo.clone(), 0);
    assert!(!sibling_due(&checked, "t", &sibling, PRIVATE_FOR_MS - 1), "a private repository is set aside");
    assert!(sibling_due(&checked, "t", &sibling, PRIVATE_FOR_MS));
    checked.siblings.insert(sibling_look_key("gone", &sibling), (1, None));
    let live: std::collections::HashSet<&str> = ["t"].into_iter().collect();
    retain_live(&mut checked, &live);
    assert!(checked.siblings.contains_key(&sibling_look_key("t", &sibling)));
    assert!(!checked.siblings.contains_key(&sibling_look_key("gone", &sibling)));
}
