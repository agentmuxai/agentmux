// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A clean turn on an account is evidence for the whole account.
//!
//! A pane whose run ended on the plan's usage limit stays `limited` until the provider's reset, a clean
//! turn of its own, a sign-in or an account move (`limit_wake`, `limit_probe`). When the plan is raised
//! or the limit lifted before the reset, other agents on the same account are already working, and
//! every pane still marked limited, and the account itself (its state is read from its panes' stored
//! failures, `account_blocks_at`), waited for the reset days away. So when a turn ends clean on an
//! account, every other pane of that account whose usage limit was stored before that turn began
//! has its failure cleared at once, the held-message replay wakes, and each of those agents is told
//! once to continue, staggered as the reset wake is. A limit on one model alone is left: the clean turn may
//! have run another model.
//!
//! The scan is a map lookup unless some account has a stored limit: [`note_limited_blocks`] records
//! the accounts when a limit is stored and at start.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock};

use crate::agents::failure::{AgentFailure, FailureClass, ROUTE_CREDITS_TITLE};
use crate::backend::agent_state::{failure_of_block, RUN_ACCOUNT_META_KEY};
use crate::backend::eventbus::EventBus;
use crate::backend::obj::Block;
use crate::backend::storage::store::Store;

/// A limit stored less than this before a turn ended clean is left alone: that turn may have been
/// served just before the limit was hit.
pub const GRACE_MS: u64 = 30_000;

/// The accounts with a pane whose stored failure is a usage limit.
static LIMITED_ACCOUNTS: Mutex<Option<HashSet<String>>> = Mutex::new(None);

/// A check AgentMux started by itself on a pane, while its turn may still be running.
struct Checking {
    /// Until when a usage limit reported on the pane is this check's.
    until_ms: u64,
    /// The pane as it was before the check; gone once the check failed.
    before: Option<super::limit_wake::Before>,
}

/// By block id.
static CHECKING: Mutex<Option<HashMap<String, Checking>>> = Mutex::new(None);
/// How long after it started a check's turn may still be running.
const CHECK_WINDOW_MS: u64 = 10 * 60 * 1000;
/// How long after a check failed the same failure may still be reported.
const LATE_REPORT_MS: u64 = 30_000;
/// How long after a check worked its agent is told to carry on: by then the check's turn has ended, and what was held
/// for the agent has started one of its own.
const AFTER_CHECK_MS: u64 = 5_000;

fn checking() -> std::sync::MutexGuard<'static, Option<HashMap<String, Checking>>> {
    CHECKING.lock().unwrap_or_else(|e| e.into_inner())
}

/// A check is about to start on `block_id` (`account_episodes::early_lift`). BLOCKING.
pub fn check_started(block_id: &str, store: &Store) {
    let before = Some(super::limit_wake::before_clearing(store, block_id));
    let until_ms = agentmux_common::time::now_ms_u64() + CHECK_WINDOW_MS;
    checking().get_or_insert_with(HashMap::new).insert(block_id.to_string(), Checking { until_ms, before });
}

/// A failure was stored for `block_id`: a check running there did not work, so no later turn is taken for it.
pub(crate) fn check_failed(block_id: &str) {
    if let Some(check) = checking().as_mut().and_then(|c| c.get_mut(block_id)) {
        check.before = None;
        check.until_ms = check.until_ms.min(agentmux_common::time::now_ms_u64() + LATE_REPORT_MS);
    }
}

/// No check's turn is left on `block_id`: it could not be started, or something else cleared the pane.
pub fn check_over(block_id: &str) {
    if let Some(checks) = checking().as_mut() {
        checks.remove(block_id);
    }
}

/// Whether the turn of `block_id` is such a check: one that finds the limit still there is not the agent stopping.
pub(crate) fn is_checking(block_id: &str) -> bool {
    let now_ms = agentmux_common::time::now_ms_u64();
    checking().as_ref().and_then(|c| c.get(block_id)).is_some_and(|c| c.until_ms > now_ms)
}

/// The pane as it was before its check, once: for the clean turn that says the check worked.
fn take_check(block_id: &str) -> Option<super::limit_wake::Before> {
    let now_ms = agentmux_common::time::now_ms_u64();
    let taken = checking().as_mut()?.remove(block_id)?;
    taken.before.filter(|_| taken.until_ms > now_ms)
}

/// Told the account of every turn that ends clean, for what is kept about an account outside its panes.
static ON_CLEAN: OnceLock<fn(&str)> = OnceLock::new();

/// The first call stands.
pub fn set_on_clean_turn(hook: fn(&str)) {
    let _ = ON_CLEAN.set(hook);
}

/// The account a pane's run launched on.
fn account_of(block: &Block) -> Option<String> {
    block.meta.get(RUN_ACCOUNT_META_KEY).and_then(|a| a.as_str()).filter(|a| !a.is_empty()).map(str::to_string)
}

/// Whether `block` holds a usage limit a clean turn on its account can clear: a plan's limit, not a
/// route out of credits (its own episode ends it, `route_credits`).
fn holds_plan_limit(block: &Block) -> bool {
    failure_of_block(block).is_some_and(|f| f.code == FailureClass::UsageLimit && f.title != ROUTE_CREDITS_TITLE)
}

/// Whether a limit's window (`seven_day_opus`) covers one model alone, which a clean turn says nothing about: it may have
/// run another model.
pub fn limit_is_on_one_model(window: &str) -> bool {
    window.strip_prefix("seven_day_").is_some_and(|model| model != "overage_included")
}

/// Records the accounts of the panes in `blocks` that hold a usage limit.
pub fn note_limited_blocks(blocks: &[Block]) {
    let accounts: Vec<String> = blocks.iter().filter(|b| holds_plan_limit(b)).filter_map(account_of).collect();
    if accounts.is_empty() {
        return;
    }
    LIMITED_ACCOUNTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).extend(accounts);
}

/// A usage limit is being stored for `block_id` (`persist_last_failure`, before the write): records the
/// pane's account so a clean turn on it looks for the panes to clear. Reads the account from the pane,
/// not the stored limit, which is not there yet.
pub fn note_failure(block_id: &str, failure: &AgentFailure, store: &Store) {
    if failure.code != FailureClass::UsageLimit || failure.title == ROUTE_CREDITS_TITLE {
        return;
    }
    if let Some(account) = store.get::<Block>(block_id).ok().flatten().as_ref().and_then(account_of) {
        LIMITED_ACCOUNTS.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(account);
    }
}

fn is_noted(account: &str) -> bool {
    LIMITED_ACCOUNTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_some_and(|set| set.contains(account))
}

fn forget(account: &str) {
    if let Some(set) = LIMITED_ACCOUNTS.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
        set.remove(account);
    }
}

/// What a clean turn on `account` clears: the panes (other than the one that ran) whose usage limit
/// was stored at least [`GRACE_MS`] before `now_ms`, and whether any pane of the account still
/// holds one afterwards.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Plan {
    pub clear: Vec<String>,
    pub still_limited: bool,
}

pub(crate) fn plan(blocks: &[Block], account: &str, clean_block: &str, now_ms: u64) -> Plan {
    let mut plan = Plan { clear: Vec::new(), still_limited: false };
    for block in blocks.iter().filter(|b| b.oid != clean_block && holds_plan_limit(b)) {
        if account_of(block).as_deref() != Some(account) {
            continue;
        }
        let Some(failure) = failure_of_block(block) else { continue };
        let stored_at = failure.at_ms;
        let one_model = failure.limit_window.as_deref().is_some_and(limit_is_on_one_model);
        // One stored before the field existed has no time: it is old.
        if !one_model && stored_at.is_none_or(|at| at.saturating_add(GRACE_MS) <= now_ms) {
            plan.clear.push(block.oid.clone());
        } else {
            plan.still_limited = true;
        }
    }
    plan
}

/// A turn on `block_id` ended clean. When its account has other panes still marked limited, clears
/// them, wakes the replay and tells their agents to continue. Returns how many were cleared. It also
/// drops a sign-in launch mark left on the pane (a block read). Then a map lookup when no account has a
/// stored limit. BLOCKING.
pub fn clean_turn(block_id: &str, mstore: &Option<Arc<Store>>, event_bus: &Option<Arc<EventBus>>) -> usize {
    super::agent_state::clear_launch_mark(block_id, mstore, event_bus);
    // A check that worked: its agent carries on, as the account's others are told to below.
    if let Some(before) = take_check(block_id) {
        super::limit_wake::nudge_after(block_id, AFTER_CHECK_MS, before);
    }
    let Some(store) = mstore else { return 0 };
    if let Some(hook) = ON_CLEAN.get() {
        if let Some(account) = store.get::<Block>(block_id).ok().flatten().as_ref().and_then(account_of) {
            hook(&account);
        }
    }
    if LIMITED_ACCOUNTS.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_none_or(HashSet::is_empty) {
        return 0;
    }
    let Some(account) = store.get::<Block>(block_id).ok().flatten().as_ref().and_then(account_of) else { return 0 };
    if !is_noted(&account) {
        return 0;
    }
    let blocks = store.get_all::<Block>().unwrap_or_default();
    let Plan { clear, still_limited } = plan(&blocks, &account, block_id, agentmux_common::time::now_ms_u64());
    // What waits for each agent is read before its limit is cleared: clearing lets it run.
    let waiting: Vec<_> = clear.iter().map(|id| super::limit_wake::before_clearing(store, id)).collect();
    for id in &clear {
        check_over(id);
        super::blockcontroller::core::persist_last_failure(id, None, mstore, event_bus);
    }
    if !still_limited {
        forget(&account);
    }
    if clear.is_empty() {
        return 0;
    }
    tracing::info!(cleared = clear.len(), "limit evidence: a clean turn on the account cleared the limit of its other panes");
    super::reactive::held_jekt_wake().notify_one();
    for (n, (id, before)) in clear.iter().zip(waiting).enumerate() {
        super::limit_wake::nudge_after(id, n as u64 * super::limit_wake::NUDGE_STAGGER_MS, before);
    }
    clear.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane(store: &Store, account: Option<&str>, failure: Option<serde_json::Value>) -> Block {
        let mut b = Block { oid: uuid::Uuid::new_v4().to_string(), ..Default::default() };
        if let Some(account) = account {
            b.meta.insert(RUN_ACCOUNT_META_KEY.to_string(), serde_json::json!(account));
        }
        if let Some(failure) = failure {
            b.meta.insert(crate::backend::blockcontroller::core::META_LAST_FAILURE.to_string(), failure);
        }
        store.insert(&mut b).unwrap();
        b
    }

    fn limit(at_ms: Option<u64>, resets_at_ms: Option<u64>) -> serde_json::Value {
        let mut f = serde_json::json!({"code": "usage_limit", "title": "Usage limit reached", "detail": "", "retryable": false});
        if let Some(at) = at_ms {
            f[crate::backend::blockcontroller::core::META_FAILURE_AT_MS] = serde_json::json!(at);
        }
        if let Some(r) = resets_at_ms {
            f["resetsAtMs"] = serde_json::json!(r);
        }
        f
    }

    const NOW: u64 = 10_000_000;

    #[test]
    fn a_clean_turn_clears_the_other_panes_of_its_account_that_were_limited_before_it() {
        let store = Store::open_in_memory().unwrap();
        let ran = pane(&store, Some("acct-a"), None);
        let old = pane(&store, Some("acct-a"), Some(limit(Some(NOW - 600_000), Some(NOW + 86_400_000))));
        let no_time = pane(&store, Some("acct-a"), Some(limit(None, None)));
        let other_account = pane(&store, Some("acct-b"), Some(limit(Some(NOW - 600_000), None)));
        let no_account = pane(&store, None, Some(limit(Some(NOW - 600_000), None)));
        let plan = plan(&[ran.clone(), old.clone(), no_time.clone(), other_account, no_account], "acct-a", &ran.oid, NOW);
        assert_eq!(plan, Plan { clear: vec![old.oid, no_time.oid], still_limited: false });
    }

    #[test]
    fn a_limit_stored_just_before_the_turn_ended_is_kept_and_keeps_the_account_noted() {
        let store = Store::open_in_memory().unwrap();
        let ran = pane(&store, Some("acct-a"), None);
        let fresh = pane(&store, Some("acct-a"), Some(limit(Some(NOW - GRACE_MS + 1), Some(NOW + 60_000))));
        assert_eq!(plan(&[ran.clone(), fresh], "acct-a", &ran.oid, NOW), Plan { clear: vec![], still_limited: true });
    }

    #[test]
    fn a_limit_on_one_model_is_not_cleared_by_a_clean_turn() {
        let store = Store::open_in_memory().unwrap();
        let ran = pane(&store, Some("acct-a"), None);
        let windowed = |window: &str| {
            let mut f = limit(Some(NOW - 600_000), Some(NOW + 86_400_000));
            f["limitWindow"] = serde_json::json!(window);
            pane(&store, Some("acct-a"), Some(f))
        };
        let (opus, week, extra, session) = (windowed("seven_day_opus"), windowed("seven_day"), windowed("seven_day_overage_included"), windowed("five_hour"));
        let got = plan(&[ran.clone(), opus, week.clone(), extra.clone(), session.clone()], "acct-a", &ran.oid, NOW);
        assert_eq!(got, Plan { clear: vec![week.oid, extra.oid, session.oid], still_limited: true });
    }

    #[test]
    fn a_route_out_of_credits_and_other_failures_are_not_cleared_by_a_clean_turn() {
        let store = Store::open_in_memory().unwrap();
        let ran = pane(&store, Some("acct-a"), None);
        let credits = pane(
            &store,
            Some("acct-a"),
            Some(serde_json::json!({"code": "usage_limit", "title": ROUTE_CREDITS_TITLE, "detail": "", "retryable": false, "atMs": 1})),
        );
        let signed_out = pane(&store, Some("acct-a"), Some(serde_json::json!({"code": "auth", "title": "x", "detail": "", "retryable": false, "atMs": 1})));
        assert_eq!(plan(&[ran.clone(), credits, signed_out], "acct-a", &ran.oid, NOW), Plan { clear: vec![], still_limited: false });
    }

    #[test]
    fn a_clean_turn_clears_the_stored_failures_of_its_accounts_other_panes() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let account = format!("acct-{}", uuid::Uuid::new_v4());
        let ran = pane(&store, Some(&account), None);
        let limited = pane(&store, Some(&account), Some(limit(Some(1), Some(u64::MAX / 2))));
        let elsewhere = pane(&store, Some("acct-elsewhere"), Some(limit(Some(1), Some(u64::MAX / 2))));
        let (mstore, bus) = (Some(store.clone()), None);

        assert_eq!(clean_turn(&ran.oid, &mstore, &bus), 0, "nothing noted yet: nothing is scanned");
        note_limited_blocks(&store.get_all::<Block>().unwrap());
        assert_eq!(clean_turn(&ran.oid, &mstore, &bus), 1);

        let stored = |b: &Block| store.get::<Block>(&b.oid).unwrap().unwrap().meta.contains_key("agent:last_failure");
        assert!(!stored(&limited), "the account's other pane is no longer limited");
        assert!(stored(&elsewhere), "another account is not spoken for");
        assert_eq!(clean_turn(&ran.oid, &mstore, &bus), 0, "the account is forgotten once nothing on it is limited");
    }

    #[test]
    fn a_checks_pane_is_taken_once_and_only_its_own() {
        let store = Store::open_in_memory().unwrap();
        let checked = pane(&store, Some("acct-a"), Some(limit(Some(1), None)));
        let other = pane(&store, Some("acct-a"), Some(limit(Some(1), None)));
        check_started(&checked.oid, &store);
        assert!(is_checking(&checked.oid));
        assert!(!is_checking(&other.oid));
        assert!(take_check(&other.oid).is_none());
        assert!(take_check(&checked.oid).is_some());
        assert!(take_check(&checked.oid).is_none(), "one note for one check");
        check_started(&other.oid, &store);
        check_over(&other.oid);
        assert!(!is_checking(&other.oid));
        check_started(&other.oid, &store);
        check_failed(&other.oid);
        assert!(is_checking(&other.oid), "the failure just stored is still the check's");
        assert!(take_check(&other.oid).is_none(), "a later clean turn is not the check's");
    }

    #[test]
    fn a_limit_stored_through_persist_last_failure_is_noted_before_it_is_written() {
        let store = Arc::new(Store::open_in_memory().unwrap());
        let account = format!("acct-{}", uuid::Uuid::new_v4());
        let ran = pane(&store, Some(&account), None);
        let hit = pane(&store, Some(&account), None);
        let (mstore, bus) = (Some(store.clone()), None);
        let failure: AgentFailure = serde_json::from_value(serde_json::json!({"code": "usage_limit", "title": "Usage limit reached", "detail": "", "stderrTail": "", "retryable": false})).unwrap();

        // The pane hits the limit after startup: nothing was noted by hand.
        crate::backend::blockcontroller::core::persist_last_failure(&hit.oid, Some(&failure), &mstore, &bus);
        let stored = |b: &Block| store.get::<Block>(&b.oid).unwrap().unwrap().meta.contains_key("agent:last_failure");
        assert!(stored(&hit));
        // Made old enough for the grace window.
        let mut meta = crate::backend::obj::MetaMapType::new();
        let mut f = store.get::<Block>(&hit.oid).unwrap().unwrap().meta["agent:last_failure"].clone();
        f[crate::backend::blockcontroller::core::META_FAILURE_AT_MS] = serde_json::json!(1);
        meta.insert("agent:last_failure".to_string(), f);
        crate::backend::wcore::object_meta::update_object_meta(&store, &format!("block:{}", hit.oid), &meta).unwrap();

        assert_eq!(clean_turn(&ran.oid, &mstore, &bus), 1, "a clean turn on the account clears the pane that hit the limit");
        assert!(!stored(&hit));
    }
}
