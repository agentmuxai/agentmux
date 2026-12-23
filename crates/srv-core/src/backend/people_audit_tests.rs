// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

use std::cell::RefCell;

use super::*;
use crate::backend::audit_query::{query, Ctx, Sources};
use crate::backend::reactive::types::AuditLogEntry;
use crate::backend::rpc_types::{AuditCost, AuditEnd, AuditLinks, AuditPaneLink};
use crate::backend::storage::people::PersonRow;

const SAM: &str = "acct:4f2a9c";
const KIT: &str = "loc:77aa10";
const NOW: u64 = 10_000_000_000;
const DAY: u64 = 24 * 60 * 60 * 1000;

fn store() -> Store {
    let s = Store::open(std::path::Path::new(":memory:")).unwrap();
    s.apply_identity_schema_for_tests().unwrap();
    s
}

fn add(s: &Store, id: &str) {
    s.people_person_upsert(&PersonRow { person_id: id.into(), name: "Sam".into(), sources: vec!["lan".into()], ..Default::default() }, 100).unwrap();
}

fn share(s: &Store, who: &str, uid: &str) {
    s.people_grant(who, "audit_agents", uid, "read", "operator", "", 1_000).unwrap();
}

/// The agents' slugs, by uid: `uid-x` is `x`, and `uid-gone` has none.
fn slug_of(uid: &str) -> Option<String> {
    uid.strip_prefix("uid-").filter(|s| *s != "gone").map(String::from)
}

fn log(ts: u64, source: &str, target: &str, event: &str, outcome: Option<&str>) -> AuditLogEntry {
    AuditLogEntry {
        timestamp: ts,
        source_agent: (!source.is_empty()).then(|| source.to_string()),
        target_agent: target.to_string(),
        block_id: format!("block-{target}"),
        message_hash: "00ff00ff00ff00ff".into(),
        message_length: 400,
        success: true,
        error_message: None,
        request_id: format!("r{ts}"),
        outcome: outcome.map(String::from),
        reason: None,
        event_kind: event.into(),
        evicted_block: None,
        evicted_agent: None,
        audit_source_uid: String::new(),
        lan_claimed_uid: String::new(),
        wan: None,
        cli_native: None,
        turn: None,
        host: None,
        channel: None,
        version: None,
        tier: None,
        trust: None,
        msg_id: None,
        prompt: None,
        answer: None,
        level: None,
        standing: None,
    }
}

fn action(ts: u64, actor: &str, what: &str, target: &str) -> AuditLogEntry {
    log(ts, actor, target, "action", Some(what))
}

/// Run the real `audit.query` over a jekt file holding `entries`, and keep what was asked.
fn with_file<T>(entries: &[AuditLogEntry], f: impl FnOnce(&dyn Fn(&AuditQueryReq) -> Result<AuditQueryResult, String>, &RefCell<Vec<AuditQueryReq>>) -> T) -> T {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("jekt-audit.jsonl");
    std::fs::write(&path, entries.iter().map(|e| format!("{}\n", serde_json::to_string(e).unwrap())).collect::<String>()).unwrap();
    let asked = RefCell::new(Vec::new());
    let slug = |uid: &str| Some(format!("agent-{uid}"));
    let uid = |slug: &str| Some(format!("uid-{slug}"));
    let none = |_: &str| None;
    let exists = |_: &str| false;
    let src = Sources {
        channel: "dev",
        jekt_file: Some(&path),
        own_file: None,
        activity_dir: None,
        own_activity_dir: None,
        segments: None,
        ctx: Ctx { slug_of_uid: &slug, uid_of_slug: &uid, pane_of_agent: &none, block_exists: &exists },
    };
    let run = |req: &AuditQueryReq| {
        asked.borrow_mut().push(req.clone());
        query(&src, req)
    };
    f(&run, &asked)
}

/// A `run` that answers every query with the same rows.
fn canned(entries: Vec<AuditEntry>) -> impl Fn(&AuditQueryReq) -> Result<AuditQueryResult, String> {
    move |_| Ok(AuditQueryResult { entries: entries.clone(), next_cursor: None, not_recorded: vec![], totals: None, channel: None, other_channels: None, peers: None })
}

fn entry(id: &str, ts: u64, kind: &str, agent: Option<&str>, summary: &str) -> AuditEntry {
    AuditEntry {
        id: id.into(),
        ts_ms: ts,
        kind: kind.into(),
        agent_id: agent.map(String::from),
        from: None,
        to: None,
        summary: summary.into(),
        outcome: None,
        reason: None,
        cost: None,
        links: AuditLinks::default(),
        provenance: None,
        prompt: None,
        answer: None,
        level: None,
        standing: None,
    }
}

fn read(s: &Store, who: &str, req: &SharedAuditReq, entries: &[AuditLogEntry]) -> Result<SharedAuditPage, Refused> {
    with_file(entries, |run, _| shared_audit_page(s, who, req, NOW, &slug_of, run, None))
}

fn ids(page: &SharedAuditPage) -> Vec<&str> {
    page.rows.iter().map(|r| r.summary.as_str()).collect()
}

#[test]
fn someone_who_is_not_one_of_your_people_is_refused() {
    let s = store();
    assert!(!s.people_may(KIT, "audit_agents", "uid-korp", "read"));
    let got = read(&s, KIT, &SharedAuditReq::default(), &[action(NOW - 1000, "agent:korp", "agent.start", "korp")]);
    assert_eq!(got, Err(Refused::NotShared));
}

#[test]
fn a_person_with_nothing_shared_is_refused() {
    let s = store();
    add(&s, SAM);
    assert_eq!(read(&s, SAM, &SharedAuditReq::default(), &[]), Err(Refused::NotShared));
}

#[test]
fn another_kind_of_share_does_not_open_the_audit() {
    let s = store();
    add(&s, SAM);
    s.people_grant(SAM, "kanban_board", "uid-korp", "read", "operator", "", 1).unwrap();
    s.people_grant(SAM, "agent_message", "uid-korp", "message", "operator", "", 1).unwrap();
    assert_eq!(read(&s, SAM, &SharedAuditReq::default(), &[]), Err(Refused::NotShared));
}

#[test]
fn a_revoked_share_is_refused_on_the_next_read() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let entries = [action(NOW - 1000, "agent:korp", "agent.start", "korp")];
    assert_eq!(read(&s, SAM, &SharedAuditReq::default(), &entries).unwrap().rows.len(), 1);
    assert!(s.people_revoke(SAM, "audit_agents", "uid-korp", NOW as i64).unwrap());
    assert_eq!(read(&s, SAM, &SharedAuditReq::default(), &entries), Err(Refused::NotShared));
}

#[test]
fn an_agent_that_is_not_shared_is_refused_the_same_way() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let got = read(&s, SAM, &SharedAuditReq { agent_uid: Some("uid-opaz".into()), ..Default::default() }, &[action(NOW - 1000, "agent:opaz", "agent.start", "opaz")]);
    assert_eq!(got, Err(Refused::NotShared), "the answer for an agent that exists is the answer for one that does not");
    assert_eq!(read(&s, SAM, &SharedAuditReq { agent_uid: Some("nope".into()), ..Default::default() }, &[]), Err(Refused::NotShared));
}

#[test]
fn a_share_whose_agent_has_no_slug_gives_nothing() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-gone");
    assert_eq!(read(&s, SAM, &SharedAuditReq::default(), &[]), Err(Refused::NotShared));
}

#[test]
fn only_the_shared_agents_own_rows_are_shown() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let entries = [
        action(NOW - 1000, "agent:korp", "agent.start", "korp"),
        // Another agent acting on the shared one: it names it at the other end, and it is not Korp's row.
        action(NOW - 2000, "agent:opaz", "agent.stop", "korp"),
        // The shared agent acting on another: Korp's own row, shown without the target.
        action(NOW - 3000, "agent:korp", "agent.stop", "opaz"),
        // A row of an agent that is not shared.
        action(NOW - 4000, "agent:opaz", "agent.start", "opaz"),
        // The person's own earlier read, and the operator's act on the agent: neither has the agent as its actor.
        action(NOW - 5000, "person:acct:4f2a9c", ACCESS_ACTION, "korp"),
        action(NOW - 6000, "operator", "agent.stop", "korp"),
    ];
    let got = read(&s, SAM, &SharedAuditReq::default(), &entries).unwrap();
    assert_eq!(ids(&got), ["korp agent.start", "korp agent.stop"]);
    assert!(got.rows.iter().all(|r| r.agent_id == "korp"));
    assert!(!got.rows.iter().any(|r| r.summary.contains("opaz")), "the other end of an action is not shown");
}

#[test]
fn several_shared_agents_are_listed_newest_first_each_by_its_own_rows() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    share(&s, SAM, "uid-opaz");
    let entries = [
        action(NOW - 1000, "agent:korp", "a.one", "korp"),
        action(NOW - 3000, "agent:korp", "a.three", "korp"),
        action(NOW - 2000, "agent:opaz", "a.two", "opaz"),
        action(NOW - 4000, "agent:clam", "a.four", "clam"),
    ];
    let got = read(&s, SAM, &SharedAuditReq::default(), &entries).unwrap();
    assert_eq!(ids(&got), ["korp a.one", "opaz a.two", "korp a.three"]);
    assert_eq!(got.agents.len(), 2);
    let one = read(&s, SAM, &SharedAuditReq { agent_uid: Some("uid-opaz".into()), ..Default::default() }, &entries).unwrap();
    assert_eq!(ids(&one), ["opaz a.two"]);
}

#[test]
fn nothing_older_than_seven_days_is_shown() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let entries = [action(NOW - 8 * DAY, "agent:korp", "too.old", "korp"), action(NOW - 6 * DAY, "agent:korp", "in.window", "korp")];
    let got = read(&s, SAM, &SharedAuditReq::default(), &entries).unwrap();
    assert_eq!(ids(&got), ["korp in.window"]);
    assert_eq!(got.since_ms, NOW - WINDOW_MS);
    // Asking for a time before the window does not reach it, and a time after now does not reach the future.
    let got = read(&s, SAM, &SharedAuditReq { until_ms: Some(NOW - 7 * DAY - 1), ..Default::default() }, &entries).unwrap();
    assert!(got.rows.is_empty());
    let got = with_file(&entries, |run, asked| {
        let page = shared_audit_page(&s, SAM, &SharedAuditReq { until_ms: Some(u64::MAX), ..Default::default() }, NOW, &slug_of, run, None).unwrap();
        assert_eq!(asked.borrow()[0].until_ms, Some(NOW));
        page
    });
    assert_eq!(got.rows.len(), 1);
}

#[test]
fn messages_and_thoughts_are_never_asked_for_or_accepted() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    for kind in ["jekt", "thought", "JEKT", "nonsense"] {
        let got = read(&s, SAM, &SharedAuditReq { kinds: Some(vec![kind.into()]), ..Default::default() }, &[]);
        assert!(matches!(got, Err(Refused::Kind(_))), "{kind}");
    }
    let got = read(&s, SAM, &SharedAuditReq { kinds: Some(vec!["action".into(), "jekt".into()]), ..Default::default() }, &[]);
    assert!(matches!(got, Err(Refused::Kind(_))), "one refused kind refuses the request");
    with_file(&[], |run, asked| {
        shared_audit_page(&s, SAM, &SharedAuditReq::default(), NOW, &slug_of, run, None).unwrap();
        let kinds = asked.borrow()[0].kinds.clone().unwrap();
        assert!(!kinds.iter().any(|k| k == "jekt" || k == "thought"), "{kinds:?}");
        let req = asked.borrow()[0].clone();
        assert_eq!((req.text, req.cursor, req.totals, req.scope), (None, None, None, None), "no search, no cursor, no totals");
    });
}

#[test]
fn a_jekt_between_agents_is_not_shown_even_if_it_reaches_the_filter() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let mut jekt = entry("j1", NOW - 10, "jekt", None, "korp → opaz: delivered, 400 bytes");
    jekt.from = Some(AuditEnd { agent_id: "korp".into(), links: AuditLinks::default() });
    let rows = [jekt, entry("j2", NOW - 20, "jekt", Some("korp"), "korp ← opaz")];
    let got = shared_audit_page(&s, SAM, &SharedAuditReq::default(), NOW, &slug_of, &canned(rows.to_vec()), None).unwrap();
    assert!(got.rows.is_empty());
}

#[test]
fn a_page_is_capped_and_continues_from_where_it_stopped() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let entries: Vec<AuditLogEntry> = (0..300).map(|i| action(NOW - 1000 - i, "agent:korp", "tick", "korp")).collect();
    let got = with_file(&entries, |run, asked| {
        let page = shared_audit_page(&s, SAM, &SharedAuditReq { limit: Some(10_000), ..Default::default() }, NOW, &slug_of, run, None).unwrap();
        assert_eq!(asked.borrow()[0].limit, Some(200), "what is asked of the Audit is capped too");
        page
    });
    // The Audit gave 200 and has more: the oldest of them may be one of several at its time, so the page stops above it
    // and the next one starts at it.
    assert_eq!(got.rows.len(), 199);
    let next = got.next_until_ms.expect("more to read");
    assert_eq!(next, got.rows.last().unwrap().ts_ms - 1);
    let rest = read(&s, SAM, &SharedAuditReq { until_ms: Some(next), limit: Some(200), ..Default::default() }, &entries).unwrap();
    assert_eq!(rest.rows.len(), 101);
    assert_eq!(rest.next_until_ms, None);
    let few = read(&s, SAM, &SharedAuditReq { limit: Some(0), ..Default::default() }, &entries).unwrap();
    assert_eq!(few.rows.len(), 1, "a limit of nothing gives one row, not all of them");
}

/// Every row of `entries` reached by following `next_until_ms` from the first page, with the number of pages it took.
fn walk(s: &Store, entries: &[AuditLogEntry], limit: u32) -> (Vec<String>, usize) {
    let (mut ids, mut until, mut pages) = (Vec::new(), None, 0);
    loop {
        let page = read(s, SAM, &SharedAuditReq { limit: Some(limit), until_ms: until, ..Default::default() }, entries).unwrap();
        pages += 1;
        ids.extend(page.rows.iter().map(|r| r.id.clone()));
        match page.next_until_ms {
            Some(n) if pages < 50 => until = Some(n),
            _ => return (ids, pages),
        }
    }
}

#[test]
fn rows_sharing_a_millisecond_are_never_lost_at_a_page_boundary() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    share(&s, SAM, "uid-opaz");
    // Five of Korp's rows and three of Opaz's at one time, then more below it: a page of 3 would end inside the tie.
    let mut entries: Vec<AuditLogEntry> = (0..5).map(|i| action(NOW - 1000, "agent:korp", &format!("tie.{i}"), "korp")).collect();
    entries.extend((0..3).map(|i| action(NOW - 1000, "agent:opaz", &format!("tie.{i}"), "opaz")));
    entries.extend((0..4).map(|i| action(NOW - 2000 - i, "agent:korp", "older", "korp")));
    let (ids, pages) = walk(&s, &entries, 3);
    assert_eq!(ids.len(), 12, "every row is on exactly one page: {ids:?}");
    let unique: std::collections::HashSet<_> = ids.iter().collect();
    assert_eq!(unique.len(), 12, "and on only one");
    assert!(pages >= 2);
}

#[test]
fn a_tie_at_the_end_of_an_agents_own_page_is_read_whole_on_the_next() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    // 100 distinct times, then 150 rows at one time: the Audit's 200 end 100 rows into the tie.
    let mut entries: Vec<AuditLogEntry> = (0..100).map(|i| action(NOW - 1000 - i, "agent:korp", "tick", "korp")).collect();
    entries.extend((0..150).map(|_| action(NOW - 5000, "agent:korp", "tie", "korp")));
    let (ids, _) = walk(&s, &entries, 200);
    assert_eq!(ids.len(), 250, "{} of 250", ids.len());
}

#[test]
fn more_rows_in_one_millisecond_than_the_audit_holds_still_ends() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let entries: Vec<AuditLogEntry> = (0..250).map(|_| action(NOW - 1000, "agent:korp", "burst", "korp")).collect();
    let (ids, pages) = walk(&s, &entries, 200);
    assert_eq!(ids.len(), 200, "what the Audit gave for that time");
    assert!(pages < 50, "the walk ended: {pages} pages");
}

#[test]
fn a_row_carries_no_text_link_cost_or_other_party() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let mut e = entry("a1", NOW - 5, "action", Some("korp"), "korp agent.stop on opaz (failed: could not open C:/secret/plan.txt)");
    e.outcome = Some("agent.stop".into());
    e.reason = Some("because the operator said so".into());
    e.prompt = Some("the dialog said: type the code 1234".into());
    e.answer = Some("1234".into());
    e.cost = Some(AuditCost { input: 1, cache_read: 0, output: 1, cache_write: None, usd: Some(0.5), usd_missing: None, basis: "estimated".into() });
    e.to = Some(AuditEnd { agent_id: "opaz".into(), links: AuditLinks::default() });
    e.links = AuditLinks { pane: Some(AuditPaneLink { block_id: "block-korp".into() }), ..Default::default() };
    let got = shared_audit_page(&s, SAM, &SharedAuditReq::default(), NOW, &slug_of, &canned(vec![e]), None).unwrap();
    let json = serde_json::to_value(&got.rows[0]).unwrap();
    let keys: Vec<&str> = json.as_object().unwrap().keys().map(String::as_str).collect();
    assert!(keys.iter().all(|k| ["id", "ts_ms", "kind", "agent_id", "summary", "outcome"].contains(k)), "{keys:?}");
    let text = json.to_string();
    for leaked in ["opaz", "secret", "plan.txt", "1234", "operator said", "block-korp", "dialog"] {
        assert!(!text.contains(leaked), "{leaked} in {text}");
    }
    assert_eq!(got.rows[0].summary, "korp agent.stop (failed)");
}

#[test]
fn a_tool_call_is_its_tools_name_alone() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let rows = vec![
        entry("t1", NOW - 5, "tool", Some("korp"), "Bash cat C:/Users/me/.ssh/id_rsa"),
        entry("t2", NOW - 6, "tool", Some("korp"), "Read C:/work/secret-plan.md"),
        entry("t3", NOW - 7, "turn", Some("korp"), "turn ended (ok) 12s"),
    ];
    let got = shared_audit_page(&s, SAM, &SharedAuditReq::default(), NOW, &slug_of, &canned(rows), None).unwrap();
    assert_eq!(ids(&got), ["Bash", "Read", "turn ended (ok) 12s"]);
}

#[test]
fn a_long_summary_is_cut_to_its_first_line() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let long = format!("korp started (claude)\nsecond line {}", "x".repeat(500));
    let rows = vec![entry("s1", NOW - 5, "agent_start", Some("korp"), &long), entry("s2", NOW - 6, "registry", Some("korp"), &"y".repeat(500))];
    let got = shared_audit_page(&s, SAM, &SharedAuditReq::default(), NOW, &slug_of, &canned(rows), None).unwrap();
    assert_eq!(got.rows[0].summary, "korp started (claude)");
    assert!(got.rows[1].summary.chars().count() <= SUMMARY_MAX + 1);
}

#[test]
fn a_persons_own_read_is_written_to_the_owners_audit_and_a_preview_writes_none() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    share(&s, SAM, "uid-opaz");
    let told = RefCell::new(Vec::new());
    let note = |who: &str, a: &SharedAuditAgent| told.borrow_mut().push(format!("{who}>{}", a.agent_id));
    shared_audit_page(&s, SAM, &SharedAuditReq::default(), NOW, &slug_of, &canned(vec![]), Some(&note)).unwrap();
    assert_eq!(*told.borrow(), [format!("{SAM}>korp"), format!("{SAM}>opaz")]);
    told.borrow_mut().clear();
    // A refused read is not a read of anything.
    add(&s, KIT);
    assert!(shared_audit_page(&s, KIT, &SharedAuditReq::default(), NOW, &slug_of, &canned(vec![]), Some(&note)).is_err());
    assert!(told.borrow().is_empty());
    // The owner's preview passes no note.
    shared_audit_page(&s, SAM, &SharedAuditReq::default(), NOW, &slug_of, &canned(vec![]), None).unwrap();
    assert!(told.borrow().is_empty());
}

#[test]
fn a_persons_read_shows_in_the_owners_audit_as_a_person_not_an_agent() {
    let entries = [action(NOW - 10, "person:acct:4f2a9c", ACCESS_ACTION, "korp")];
    with_file(&entries, |run, _| {
        let page = run(&AuditQueryReq { kinds: Some(vec!["action".into()]), ..Default::default() }).unwrap();
        let row = &page.entries[0];
        assert_eq!(row.agent_id, None, "a person has no agent history");
        assert_eq!(row.summary, format!("person acct:4f2a9c {ACCESS_ACTION} on korp"));
        assert!(row.links.history.is_none());
    });
}

#[test]
fn a_person_never_sees_the_rows_that_record_people_reading() {
    let s = store();
    add(&s, SAM);
    share(&s, SAM, "uid-korp");
    let entries = [action(NOW - 10, "person:acct:4f2a9c", ACCESS_ACTION, "korp"), action(NOW - 20, "person:loc:77aa10", ACCESS_ACTION, "korp")];
    assert!(read(&s, SAM, &SharedAuditReq::default(), &entries).unwrap().rows.is_empty());
}
