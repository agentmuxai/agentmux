use super::*;

fn store() -> (Store, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::open_identity_store(&dir.path().join("identity-store.db")).unwrap();
    (s, dir)
}

fn item(id: &str, title: &str) -> WorkItem {
    WorkItem {
        id: id.into(),
        title: title.into(),
        payload: "do the thing".into(),
        kind: String::new(),
        target_agent: String::new(),
        target_group: String::new(),
        priority: 0,
        state: work_state::OPEN.into(),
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

fn any(agent: &str) -> ClaimFilter {
    ClaimFilter {
        kind: None,
        agent_id: agent.into(),
        agent_uid: String::new(),
        groups: vec![],
    }
}

/// Quota mode: an unnamed claim takes only a task aimed at the claimer, or at or above
/// the floor; with no floor everything open is still taken in priority order.
#[test]
fn a_floor_leaves_low_priority_open_work_to_a_claim_by_id() {
    let (s, _d) = store();
    let mut low = item("low", "chore");
    low.priority = 0;
    let mut high = item("high", "fix");
    high.priority = 2;
    let mut mine = item("mine", "my own");
    mine.target_agent = "agent1".into();
    for i in [&low, &high, &mine] {
        s.work_queue_enqueue(i).unwrap();
    }
    let first = s.work_queue_claim_with(&any("agent1"), 2000, 60_000, Some(1)).unwrap().unwrap();
    assert_eq!(first.id, "mine", "its own first");
    let second = s.work_queue_claim_with(&any("agent1"), 2000, 60_000, Some(1)).unwrap().unwrap();
    assert_eq!(second.id, "high", "at or above the floor");
    assert!(s.work_queue_claim_with(&any("agent1"), 2000, 60_000, Some(1)).unwrap().is_none(), "the chore is held back");
    assert_eq!(s.work_queue_held_by_floor(&any("agent1"), 2000, 1).unwrap(), 1, "and the count says so");
    let third = s.work_queue_claim_with(&any("agent1"), 2000, 60_000, None).unwrap().unwrap();
    assert_eq!(third.id, "low", "no floor: everything open");
    assert_eq!(s.work_queue_held_by_floor(&any("agent1"), 2000, 1).unwrap(), 0, "nothing left to hold back");
}

/// A low-priority task aimed at one of the claimer's groups is its own work, not held back.
#[test]
fn a_floor_does_not_hold_back_work_aimed_at_the_claimers_group() {
    let (s, _d) = store();
    let mut grouped = item("grouped", "for the group");
    grouped.target_group = "g1".into();
    grouped.priority = 0;
    s.work_queue_enqueue(&grouped).unwrap();
    let member = ClaimFilter { kind: None, agent_id: "agent1".into(), agent_uid: String::new(), groups: vec!["g1".into()] };
    assert_eq!(s.work_queue_held_by_floor(&member, 2000, 1).unwrap(), 0);
    assert_eq!(s.work_queue_claim_with(&member, 2000, 60_000, Some(1)).unwrap().unwrap().id, "grouped");
}

/// An agent that quits releases its claims at once (SPEC_AGENT_SELF_QUIT
/// §4.3). The lookup is scoped to it, with no cap: a fleet-wide list
/// capped at N could drop its claims on a busy queue (ReAgent P2, #3779).
#[test]
fn claimed_by_finds_all_of_one_agents_claims_and_nothing_else() {
    let (s, _d) = store();
    for i in 0..5 {
        s.work_queue_enqueue(&item(&format!("w{i}"), "t")).unwrap();
    }
    let claim_as = |agent: &str, uid: &str| {
        let f = ClaimFilter { kind: None, agent_id: agent.into(), agent_uid: uid.into(), groups: vec![] };
        s.work_queue_claim(&f, 2000, 120_000).unwrap().expect("an open item");
    };
    claim_as("Lark", "uid-lark");
    claim_as("Lark", "uid-lark");
    claim_as("Korp", "uid-korp");
    let lark = s.work_queue_claimed_by("Lark", "uid-lark").unwrap();
    assert_eq!(lark.len(), 2);
    assert!(lark.iter().all(|w| w.claimed_by == "Lark" && w.state == work_state::CLAIMED));
    assert_eq!(s.work_queue_claimed_by("Nobody", "").unwrap().len(), 0);
    assert_eq!(s.work_queue_claimed_by("", "").unwrap().len(), 0, "no identity: nothing");
}

// ---- identity M1b: the UID columns are written and round-trip --------

/// Positive case first: both UID columns round-trip. `target_agent_uid`
/// is what the enqueuer carried; `claimed_by_uid` is what the claimer
/// carried.
#[test]
fn uid_columns_are_written_at_enqueue_and_claim_and_round_trip() {
    let (s, _d) = store();
    let mut w = item("w-uid", "targeted");
    w.target_agent = "agenty-2".into();
    w.target_agent_uid = "4f3c-a91".into();
    s.work_queue_enqueue(&w).unwrap();

    let stored = s.work_queue_get("w-uid").unwrap().unwrap();
    assert_eq!(stored.target_agent_uid, "4f3c-a91");
    assert_eq!(stored.claimed_by_uid, "", "unclaimed: no claimer uid");

    let filter = ClaimFilter {
        kind: None,
        agent_id: "agenty-2".into(),
        agent_uid: "4f3c-a91".into(),
        groups: vec![],
    };
    let claimed = s.work_queue_claim(&filter, 2000, 60_000).unwrap().unwrap();
    assert_eq!(claimed.claimed_by, "agenty-2");
    assert_eq!(claimed.claimed_by_uid, "4f3c-a91");
    assert_eq!(claimed.target_agent_uid, "4f3c-a91");
}

/// Identity M4c-1: the enqueuer's UID is stored beside `created_by` and
/// read back by every read path (get, claim's RETURNING, list).
#[test]
fn created_by_uid_round_trips_through_enqueue_claim_and_list() {
    let (s, _d) = store();
    let mut w = item("w-cbu", "attributed");
    w.created_by_uid = "uid-enqueuer".into();
    s.work_queue_enqueue(&w).unwrap();
    let mut later = item("w-cbu-none", "unattributed");
    later.created_at = 1001;
    s.work_queue_enqueue(&later).unwrap();

    let stored = s.work_queue_get("w-cbu").unwrap().unwrap();
    assert_eq!(stored.created_by, "tester");
    assert_eq!(stored.created_by_uid, "uid-enqueuer");
    assert_eq!(
        s.work_queue_get("w-cbu-none")
            .unwrap()
            .unwrap()
            .created_by_uid,
        ""
    );

    let claimed = s
        .work_queue_claim(&any("a1"), 2000, 60_000)
        .unwrap()
        .unwrap();
    assert_eq!(claimed.id, "w-cbu");
    assert_eq!(claimed.created_by_uid, "uid-enqueuer");
    let listed = s.work_queue_list("", 10).unwrap();
    assert!(listed
        .iter()
        .any(|i| i.id == "w-cbu" && i.created_by_uid == "uid-enqueuer"));
}

/// Identity M3: an item addressed by UID is claimable by the agent with
/// that UID even if its name differs from `target_agent` (a rename), and
/// NOT by a different agent that happens to carry the same name.
#[test]
fn a_uid_targeted_item_is_claimable_by_uid_and_not_by_a_same_named_other() {
    let (s, _d) = store();
    let mut w = item("w-by-uid", "for agenty-3 specifically");
    w.target_agent = "AgentY".into();
    w.target_agent_uid = "4f3c-a91".into();
    s.work_queue_enqueue(&w).unwrap();

    // The EXACT same display name, different identity: not eligible.
    // The name branch must not short-circuit a UID-addressed item
    // (ReAgent P1 on #3563 — an earlier version of this test used a
    // different-case name, which dodged the case-sensitive `=`).
    let impostor = ClaimFilter {
        kind: None,
        agent_id: "AgentY".into(),
        agent_uid: "9b2e-7d4".into(),
        groups: vec![],
    };
    assert!(s.work_queue_claim(&impostor, 2000, 60_000).unwrap().is_none());
    // The exact name with NO uid at all is not enough either: a
    // UID-addressed item is claimable by identity only. (A claimer that
    // registered name-only before its row existed is locked out of its
    // own UID-targeted work until it carries the UID — recorded.)
    let nameless = ClaimFilter {
        kind: None,
        agent_id: "AgentY".into(),
        agent_uid: String::new(),
        groups: vec![],
    };
    assert!(s.work_queue_claim(&nameless, 2000, 60_000).unwrap().is_none());

    // The right identity under a NEW display name still claims it.
    let renamed = ClaimFilter {
        kind: None,
        agent_id: "Renamed".into(),
        agent_uid: "4f3c-a91".into(),
        groups: vec![],
    };
    let got = s.work_queue_claim(&renamed, 2000, 60_000).unwrap().unwrap();
    assert_eq!(got.id, "w-by-uid");
    assert_eq!(got.claimed_by_uid, "4f3c-a91");
}

/// No reader changes (spec §9.1 M1): a claimer that carries no UID — a
/// pre-M1a spawn, a quick-launch pane — is still eligible exactly as
/// before, and the column simply stays empty.
#[test]
fn a_claimer_without_a_uid_still_claims_and_leaves_the_column_empty() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w-nouid", "open to all"))
        .unwrap();
    let claimed = s
        .work_queue_claim(&any("agentx"), 2000, 60_000)
        .unwrap()
        .unwrap();
    assert_eq!(claimed.claimed_by, "agentx");
    assert_eq!(claimed.claimed_by_uid, "");
}

/// Every path that clears `claimed_by` clears `claimed_by_uid` with it —
/// release, reap, cancel. A UID left behind on an `open` row would be a
/// stale claim of a claimer that no longer holds it, which is exactly the
/// "derive state from what was previously stored" defect spec §10
/// constraint 2 forbids.
#[test]
fn release_reap_and_cancel_clear_the_claimer_uid_with_the_claimer() {
    let (s, _d) = store();
    let filter = ClaimFilter {
        kind: None,
        agent_id: "a1".into(),
        agent_uid: "uid-a1".into(),
        groups: vec![],
    };

    // release
    s.work_queue_enqueue(&item("w-rel", "release me")).unwrap();
    let c = s.work_queue_claim(&filter, 2000, 60_000).unwrap().unwrap();
    assert_eq!(c.claimed_by_uid, "uid-a1");
    assert!(s
        .work_queue_release("w-rel", "a1", "", c.attempts, "later", 3000)
        .unwrap()
        .is_some());
    assert_eq!(
        s.work_queue_get("w-rel").unwrap().unwrap().claimed_by_uid,
        ""
    );
    // Out of the pool, so the next section's claim cannot pick it up
    // (released rows return to `open` with their original created_at).
    assert!(s.work_queue_cancel("w-rel", "section done", 3100).unwrap());

    // reap (lease expired)
    s.work_queue_enqueue(&item("w-reap", "reap me")).unwrap();
    let c = s.work_queue_claim(&filter, 4000, 10).unwrap();
    assert_eq!(c.unwrap().id, "w-reap");
    s.work_queue_reap(5000).unwrap();
    let reaped = s.work_queue_get("w-reap").unwrap().unwrap();
    assert_eq!(reaped.claimed_by, "");
    assert_eq!(reaped.claimed_by_uid, "");
    assert!(s.work_queue_cancel("w-reap", "section done", 5100).unwrap());

    // cancel
    s.work_queue_enqueue(&item("w-can", "cancel me")).unwrap();
    s.work_queue_claim(&filter, 6000, 60_000).unwrap().unwrap();
    assert!(s.work_queue_cancel("w-can", "operator", 7000).unwrap());
    assert_eq!(
        s.work_queue_get("w-can").unwrap().unwrap().claimed_by_uid,
        ""
    );
}

#[test]
fn claim_returns_none_on_an_empty_queue() {
    let (s, _d) = store();
    assert!(s.work_queue_claim(&any("a1"), 2000, 60_000).unwrap().is_none());
}

/// The core guarantee: two agents racing for one item must not both get
/// it. Single-threaded here, but it drives the same conditional-UPDATE
/// path concurrency relies on — a SELECT-then-UPDATE refactor fails this.
#[test]
fn one_item_can_only_be_claimed_once() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w1", "only one")).unwrap();

    let first = s.work_queue_claim(&any("a1"), 2000, 60_000).unwrap();
    let second = s.work_queue_claim(&any("a2"), 2000, 60_000).unwrap();

    assert_eq!(first.map(|i| i.id), Some("w1".to_string()));
    assert!(second.is_none(), "a second claimant must not get the same item");
}

#[test]
fn claim_prefers_higher_priority_then_older_first() {
    let (s, _d) = store();
    let mut low = item("low", "low");
    low.priority = 0;
    low.created_at = 10;
    let mut high = item("high", "high");
    high.priority = 5;
    high.created_at = 99;
    let mut old = item("old", "old");
    old.priority = 5;
    old.created_at = 50;
    s.work_queue_enqueue(&low).unwrap();
    s.work_queue_enqueue(&high).unwrap();
    s.work_queue_enqueue(&old).unwrap();

    // priority 5 beats 0; within priority 5, created_at 50 beats 99.
    assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "old");
    assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "high");
    assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "low");
}

#[test]
fn not_before_defers_an_item_until_its_time() {
    let (s, _d) = store();
    let mut later = item("later", "later");
    later.not_before = Some(5_000);
    s.work_queue_enqueue(&later).unwrap();

    assert!(
        s.work_queue_claim(&any("a"), 4_999, 60_000).unwrap().is_none(),
        "must not be claimable before not_before"
    );
    assert!(
        s.work_queue_claim(&any("a"), 5_000, 60_000).unwrap().is_some(),
        "claimable exactly at not_before"
    );
}

#[test]
fn a_targeted_item_is_only_claimable_by_its_target() {
    let (s, _d) = store();
    let mut t = item("t", "for a2");
    t.target_agent = "a2".into();
    s.work_queue_enqueue(&t).unwrap();

    assert!(s.work_queue_claim(&any("a1"), 2000, 60_000).unwrap().is_none());
    assert_eq!(s.work_queue_claim(&any("a2"), 2000, 60_000).unwrap().unwrap().id, "t");
}

#[test]
fn a_group_targeted_item_is_claimable_only_by_a_member() {
    let (s, _d) = store();
    let mut g = item("g", "for reviewers");
    g.target_group = "reviewers".into();
    s.work_queue_enqueue(&g).unwrap();

    let outsider = ClaimFilter {
        kind: None,
        agent_id: "a1".into(),
        agent_uid: String::new(),
        groups: vec!["writers".into()],
    };
    let member = ClaimFilter {
        kind: None,
        agent_id: "a2".into(),
        agent_uid: String::new(),
        groups: vec!["reviewers".into()],
    };

    assert!(s.work_queue_claim(&outsider, 2000, 60_000).unwrap().is_none());
    assert_eq!(s.work_queue_claim(&member, 2000, 60_000).unwrap().unwrap().id, "g");
}

/// An agent with NO groups must still claim untargeted work — the
/// empty-group path builds a different SQL string, so it needs its own
/// coverage rather than being assumed equivalent to the group path.
#[test]
fn an_agent_with_no_groups_can_still_claim_untargeted_work() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("free", "anyone")).unwrap();
    assert_eq!(s.work_queue_claim(&any("a"), 2000, 60_000).unwrap().unwrap().id, "free");
}

#[test]
fn kind_filter_narrows_the_claim() {
    let (s, _d) = store();
    let mut review = item("r", "review");
    review.kind = "review".into();
    let mut repro = item("p", "repro");
    repro.kind = "repro".into();
    s.work_queue_enqueue(&review).unwrap();
    s.work_queue_enqueue(&repro).unwrap();

    let f = ClaimFilter {
        kind: Some("repro".into()),
        agent_id: "a".into(),
        agent_uid: String::new(),
        groups: vec![],
    };
    assert_eq!(s.work_queue_claim(&f, 2000, 60_000).unwrap().unwrap().id, "p");
}

#[test]
fn heartbeat_and_complete_are_holder_only() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "held")).unwrap();
    let c = s.work_queue_claim(&any("owner"), 2000, 60_000).unwrap().unwrap();

    assert!(s.work_queue_heartbeat("w", "impostor", "", c.attempts, 3000, 60_000).unwrap().is_none());
    assert!(s.work_queue_heartbeat("w", "owner", "", c.attempts, 3000, 60_000).unwrap().is_some());

    assert!(s.work_queue_complete("w", "impostor", "", c.attempts, "nope", 4000).unwrap().is_none());
    assert!(s.work_queue_complete("w", "owner", "", c.attempts, "shipped", 4000).unwrap().is_some());

    let done = s.work_queue_get("w").unwrap().unwrap();
    assert_eq!(done.state, work_state::DONE);
    assert_eq!(done.result, "shipped");
    assert!(done.claim_expires.is_none());
}

/// Identity M4c-2 (spec §6.5.9), the colliding-names fixture: two
/// agents both answer to `agenty`. When the row and the caller both have
/// a UID, only the UID decides; otherwise the name does, as before.
#[test]
fn a_holder_is_matched_by_uid_when_both_are_known() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "held")).unwrap();
    let mut by_y = any("agenty");
    by_y.agent_uid = "uid-y".into();
    let c = s.work_queue_claim(&by_y, 2000, 60_000).unwrap().unwrap();
    let n = c.attempts;

    // The other `agenty`, attributed: its name matches, its UID does not.
    assert_eq!(s.work_queue_heartbeat("w", "agenty", "uid-y2", n, 3000, 60_000).unwrap(), None);
    assert_eq!(s.work_queue_complete("w", "agenty", "uid-y2", n, "no", 3000).unwrap(), None);
    assert_eq!(s.work_queue_release("w", "agenty", "uid-y2", n, "no", 3000).unwrap(), None);
    // The holder's UID decides, whatever name the request carries.
    assert_eq!(
        s.work_queue_heartbeat("w", "AgentY", "uid-y", n, 3000, 60_000).unwrap(),
        Some(HolderMatch::Uid)
    );
    // An Unattributed request keeps the name path.
    assert_eq!(
        s.work_queue_heartbeat("w", "agenty", "", n, 3000, 60_000).unwrap(),
        Some(HolderMatch::Name)
    );
    assert_eq!(s.work_queue_heartbeat("w", "AgentY", "", n, 3000, 60_000).unwrap(), None);
    assert_eq!(
        s.work_queue_complete("w", "AgentY", "uid-y", n, "done", 4000).unwrap(),
        Some(HolderMatch::Uid)
    );
    assert_eq!(s.work_queue_get("w").unwrap().unwrap().result, "done");

    // A row claimed with no UID keeps the name path for an attributed
    // caller too.
    s.work_queue_enqueue(&item("w2", "held by name")).unwrap();
    let c = s.work_queue_claim(&any("agenty"), 5000, 60_000).unwrap().unwrap();
    assert_eq!(c.claimed_by_uid, "");
    assert_eq!(
        s.work_queue_release("w2", "agenty", "uid-y2", c.attempts, "back", 6000).unwrap(),
        Some(HolderMatch::Name)
    );
    assert_eq!(s.work_queue_get("w2").unwrap().unwrap().state, work_state::OPEN);
}

/// Codex P1 on PR #2898 — the ABA case. `agent_id` is stable across
/// claims, so after expire → reap → *the same agent* reclaims, a delayed
/// call left over from the FIRST claim satisfies any holder-and-state
/// predicate and would operate on the SECOND claim. The `attempts` fence
/// is what separates the two claim instances.
#[test]
fn a_stale_call_from_a_previous_claim_cannot_touch_the_new_one() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "reclaimed by the same agent")).unwrap();

    let first = s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
    assert_eq!(first.attempts, 1);
    assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));

    // SAME agent id picks it up again — the whole point of the case.
    let second = s.work_queue_claim(&any("a1"), 3_000, 60_000).unwrap().unwrap();
    assert_eq!(second.attempts, 2, "the reclaim is a distinct claim instance");

    // Everything below is the FIRST claim's fence arriving late.
    assert!(
        s.work_queue_complete("w", "a1", "", first.attempts, "stale result", 4_000).unwrap().is_none(),
        "a stale completion must not close out the newer claim"
    );
    assert!(
        s.work_queue_heartbeat("w", "a1", "", first.attempts, 4_000, 60_000).unwrap().is_none(),
        "a stale heartbeat must not extend the newer claim"
    );
    assert!(
        s.work_queue_release("w", "a1", "", first.attempts, "stale release", 4_000).unwrap().is_none(),
        "a stale release must not reopen the newer claim"
    );

    let live = s.work_queue_get("w").unwrap().unwrap();
    assert_eq!(live.state, work_state::CLAIMED, "the second claim is untouched");
    assert_eq!(live.result, "");

    // And the CURRENT fence still works.
    assert!(s.work_queue_complete("w", "a1", "", second.attempts, "real result", 5_000).unwrap().is_some());
    assert_eq!(s.work_queue_get("w").unwrap().unwrap().result, "real result");
}

/// The issue-#2518 lesson: a claimant that dies must not hold the row
/// forever.
#[test]
fn reap_returns_an_expired_lease_to_the_pool() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "abandoned")).unwrap();
    s.work_queue_claim(&any("ghost"), 1_000, 5_000).unwrap().unwrap(); // expires 6000

    assert_eq!(s.work_queue_reap(5_999).unwrap(), (0, 0), "not yet expired");
    assert_eq!(s.work_queue_reap(6_000).unwrap(), (1, 0), "expired at the boundary");

    let back = s.work_queue_get("w").unwrap().unwrap();
    assert_eq!(back.state, work_state::OPEN);
    assert_eq!(back.claimed_by, "");
    assert_eq!(back.attempts, 1, "the dead attempt is still counted");
    assert!(s.work_queue_claim(&any("someone-else"), 7_000, 60_000).unwrap().is_some());
}

/// A poison item that crashes every taker must eventually stop cycling.
/// This also pins the ordering INSIDE `work_queue_reap`: if the reopen
/// pass ran before the fail pass, an already-exhausted row would be handed
/// out for one more doomed round-trip.
#[test]
fn a_poison_item_is_parked_as_failed_once_attempts_are_exhausted() {
    let (s, _d) = store();
    let mut poison = item("p", "kills takers");
    poison.max_attempts = 2;
    s.work_queue_enqueue(&poison).unwrap();

    s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
    assert_eq!(s.work_queue_reap(2_000).unwrap(), (1, 0));

    s.work_queue_claim(&any("a2"), 3_000, 1_000).unwrap().unwrap();
    let (reopened, failed) = s.work_queue_reap(4_000).unwrap();
    assert_eq!((reopened, failed), (0, 1), "second expiry exhausts max_attempts");

    let dead = s.work_queue_get("p").unwrap().unwrap();
    assert_eq!(dead.state, work_state::FAILED);
    assert!(
        s.work_queue_claim(&any("a3"), 5_000, 60_000).unwrap().is_none(),
        "a failed item must never be handed out again"
    );
}

#[test]
fn release_returns_the_item_but_keeps_the_attempt() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "hot potato")).unwrap();
    let c = s.work_queue_claim(&any("a1"), 1_000, 60_000).unwrap().unwrap();

    assert!(s.work_queue_release("w", "impostor", "", c.attempts, "not mine", 2_000).unwrap().is_none());
    assert!(s.work_queue_release("w", "a1", "", c.attempts, "cannot do this", 2_000).unwrap().is_some());

    let back = s.work_queue_get("w").unwrap().unwrap();
    assert_eq!(back.state, work_state::OPEN);
    assert_eq!(back.attempts, 1, "a voluntary release still consumed an attempt");
    assert_eq!(s.work_queue_claim(&any("a2"), 3_000, 60_000).unwrap().unwrap().id, "w");
}

/// Codex P2 on PR #2898: releasing on the FINAL allowed attempt used to
/// return the row to `open` unconditionally, so a hot-potato item could
/// cycle claim→release→claim forever — the reaper cannot park it, because
/// a released row is no longer `claimed`. That silently defeated the
/// attempt bound for precisely the case it exists to bound.
#[test]
fn releasing_on_the_final_attempt_fails_the_item_instead_of_reopening_it() {
    let (s, _d) = store();
    let mut hot = item("w", "nobody can do this");
    hot.max_attempts = 2;
    s.work_queue_enqueue(&hot).unwrap();

    let c1 = s.work_queue_claim(&any("a1"), 1_000, 60_000).unwrap().unwrap();
    assert!(s.work_queue_release("w", "a1", "", c1.attempts, "not for me", 1_500).unwrap().is_some());
    assert_eq!(s.work_queue_get("w").unwrap().unwrap().state, work_state::OPEN,
               "attempt 1 of 2 — still has a life left");

    let c2 = s.work_queue_claim(&any("a2"), 2_000, 60_000).unwrap().unwrap();
    assert_eq!(c2.attempts, 2, "final allowed attempt");
    assert!(s.work_queue_release("w", "a2", "", c2.attempts, "nor me", 2_500).unwrap().is_some());

    let dead = s.work_queue_get("w").unwrap().unwrap();
    assert_eq!(dead.state, work_state::FAILED, "exhausted release must park, not reopen");
    assert!(
        s.work_queue_claim(&any("a3"), 3_000, 60_000).unwrap().is_none(),
        "the cycle must be broken, not merely slowed"
    );
}

#[test]
fn a_hand_back_returns_the_task_with_its_attempt_and_is_not_offered_to_the_same_agent_again() {
    let (s, _d) = store();
    let mut hot = item("w", "hot");
    hot.max_attempts = 2;
    s.work_queue_enqueue(&hot).unwrap();
    // Three agents hand it back in turn: no real attempt was used, so it is never parked as failed.
    for (who, at) in [("lazo", 1_500), ("korp", 2_500), ("posa", 3_500)] {
        let c = s.work_queue_claim(&any(who), at, 60_000).unwrap().expect(who);
        assert_eq!(c.attempts, 1, "{who}: the attempt is given back each time");
        assert!(s.work_queue_hand_back("w", who, "", c.attempts, "outside my seat", at + 100).unwrap().is_some());
        let back = s.work_queue_get("w").unwrap().unwrap();
        assert_eq!((back.state.as_str(), back.attempts, back.result.as_str()), ("open", 0, "outside my seat"));
        assert!(s.work_queue_claim(&any(who), at + 200, 60_000).unwrap().is_none(), "{who} is not offered it again");
    }
    // Someone who has not handed it back still takes it.
    assert!(s.work_queue_claim(&any("agenta"), 4_000, 60_000).unwrap().is_some());
}

#[test]
fn a_task_aimed_at_the_agent_is_its_own_again_after_a_hand_back_and_the_reminder_stays_quiet() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "pool")).unwrap();
    let c = s.work_queue_claim(&any("lazo"), 1_000, 60_000).unwrap().unwrap();
    assert!(s.work_queue_hand_back("w", "lazo", "", c.attempts, "outside my seat", 1_100).unwrap().is_some());
    assert!(s.work_queue_claim(&any("lazo"), 1_200, 60_000).unwrap().is_none(), "unaimed: skipped");
    // The task is later aimed at the agent that handed it back: an unnamed claim returns it.
    {
        let conn = s.conn().lock().unwrap();
        conn.execute("UPDATE db_work_queue SET target_agent = 'lazo' WHERE id = 'w'", []).unwrap();
    }
    assert!(s.work_queue_claim(&any("lazo"), 1_300, 60_000).unwrap().is_some(), "aimed at it: its own again");
    // The idle reminder never names a task the agent handed back, however long ago.
    assert!(s.work_recently_released_by("w", "lazo", 1_000_000_000, 3_600_000).unwrap());
    assert!(!s.work_recently_released_by("w", "korp", 1_000_000_000, 3_600_000).unwrap());
}

#[test]
fn a_hand_back_by_a_stale_or_other_holder_changes_nothing() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "t")).unwrap();
    let c = s.work_queue_claim(&any("a1"), 1_500, 60_000).unwrap().unwrap();
    assert!(s.work_queue_hand_back("w", "impostor", "", c.attempts, "no", 2_000).unwrap().is_none());
    assert!(s.work_queue_hand_back("w", "a1", "", c.attempts + 1, "stale", 2_000).unwrap().is_none());
    assert_eq!(s.work_queue_get("w").unwrap().unwrap().state, work_state::CLAIMED);
}

/// Defence in depth for the same finding: even if a row somehow reaches
/// `open` with its attempts already spent, the claim query itself must
/// refuse it rather than trusting release/reap to have parked it.
#[test]
fn an_open_row_with_exhausted_attempts_is_not_claimable() {
    let (s, _d) = store();
    let mut spent = item("w", "already spent");
    spent.max_attempts = 1;
    s.work_queue_enqueue(&spent).unwrap();

    // Force the state release/reap would normally never leave behind.
    s.work_queue_claim(&any("a1"), 1_000, 60_000).unwrap().unwrap();
    {
        let conn = s.conn().lock().unwrap();
        conn.execute(
            "UPDATE db_work_queue SET state = 'open', claimed_by = '' WHERE id = 'w'",
            [],
        )
        .unwrap();
    }

    assert!(
        s.work_queue_claim(&any("a2"), 2_000, 60_000).unwrap().is_none(),
        "attempts >= max_attempts must fail closed at the claim query"
    );
}

#[test]
fn cancel_removes_an_item_from_circulation_from_either_state() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("o", "open one")).unwrap();
    s.work_queue_enqueue(&item("c", "claimed one")).unwrap();
    // Cancel "o" out of the way so the claim below deterministically takes "c".
    assert!(s.work_queue_cancel("o", "not needed", 1_500).unwrap());
    s.work_queue_claim(&any("a1"), 2_000, 60_000).unwrap().unwrap();

    assert!(s.work_queue_cancel("c", "superseded", 2_500).unwrap());
    assert_eq!(s.work_queue_get("c").unwrap().unwrap().state, work_state::CANCELLED);
    assert!(s.work_queue_claim(&any("a2"), 3_000, 60_000).unwrap().is_none());
    // A second cancel is a no-op, not an error.
    assert!(!s.work_queue_cancel("c", "again", 3_000).unwrap());
}

#[test]
fn a_completed_item_is_never_reaped_or_reclaimed() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("w", "finished")).unwrap();
    let c = s.work_queue_claim(&any("a1"), 1_000, 1_000).unwrap().unwrap();
    assert!(s.work_queue_complete("w", "a1", "", c.attempts, "ok", 1_500).unwrap().is_some());

    assert_eq!(s.work_queue_reap(9_999).unwrap(), (0, 0), "a done row has no live lease");
    assert!(s.work_queue_claim(&any("a2"), 9_999, 60_000).unwrap().is_none());
}

#[test]
fn list_filters_by_state_and_respects_the_limit() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("a", "a")).unwrap();
    s.work_queue_enqueue(&item("b", "b")).unwrap();
    s.work_queue_claim(&any("x"), 2_000, 60_000).unwrap().unwrap();

    assert_eq!(s.work_queue_list("", 10).unwrap().len(), 2);
    assert_eq!(s.work_queue_list(work_state::CLAIMED, 10).unwrap().len(), 1);
    assert_eq!(s.work_queue_list(work_state::OPEN, 10).unwrap().len(), 1);
    assert_eq!(s.work_queue_list("", 1).unwrap().len(), 1);
}

#[test]
fn enqueue_rejects_a_duplicate_id_rather_than_silently_overwriting() {
    let (s, _d) = store();
    s.work_queue_enqueue(&item("dup", "first")).unwrap();
    assert!(s.work_queue_enqueue(&item("dup", "second")).is_err());
    assert_eq!(s.work_queue_get("dup").unwrap().unwrap().title, "first");
}
