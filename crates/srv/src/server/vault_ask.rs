// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Asking the person to allow an agent's use of a Vault entry, and waiting for
//! how it ended (SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §5):
//! the one way every use (a fill, a command, a capture, a sign-in, a rotation)
//! asks, so each gets srv's deadline, the same attention and the same record of
//! who decided.

use std::time::Duration;

use crate::backend::vault::{agent_off, agent_set};
use crate::backend::vault::no_card::{self, Verdict};
use crate::backend::vault::uses::{self, Ended, UseAnswer, UseRequest};

use super::browser_vault_fill::Waiting;
use super::AppState;

/// How long past its own wait a caller waits, so srv's decision on silence
/// always reaches it first.
const GRACE: Duration = Duration::from_secs(5);
const _: () = assert!(GRACE.as_millis() > uses::MARGIN.as_millis() + uses::LATE.as_millis());

/// The Activity action of a use that nobody answered and that went ahead.
const ASKED: &str = "asked to use it";

enum AnswerWait {
    Answer(Option<UseAnswer>),
    StillWaiting(tokio::sync::oneshot::Receiver<UseAnswer>),
}

async fn wait_for_answer(mut answer: tokio::sync::oneshot::Receiver<UseAnswer>, wait: Duration) -> AnswerWait {
    match tokio::time::timeout(wait, &mut answer).await {
        Ok(Ok(a)) => AnswerWait::Answer(Some(a)),
        Ok(Err(_)) => AnswerWait::Answer(None),
        Err(_) => AnswerWait::StillWaiting(answer),
    }
}

/// Asks the person to allow `request` and waits at most `wait`: srv decides on
/// silence then. The tone and badges that say it waits are the asking agent's
/// pane's, where its card is, else `attention_block`'s. A use that went ahead
/// with no answer is recorded as such at once; every other outcome is recorded
/// by the caller, with what it did.
pub(super) async fn ask(state: &AppState, attention_block: &str, mut request: UseRequest, wait: Duration, headline: &str) -> (Ended, Option<UseAnswer>) {
    // The card lives in the asking agent's own pane: `pane` keeps it named while no window shows the pane, so the pane has
    // the card the moment it opens (the toast's "Go to agent"); `block_id` is empty then, as the lists that ask in every
    // window read it.
    request.pane = request.block_id.clone();
    // By the asking agent's own pane, which was verified: a name can be two agents'.
    request.agent_uid = state.reactive_handler.get_agent_by_block(&request.block_id).and_then(|a| a.uid).unwrap_or_default();
    request.block_id = shown_pane(state, &request.block_id);
    // A value an agent had the Vault read, and the person has not seen, is never used on silence.
    agent_set::apply(&state.identity_store, &mut request);
    // An entry the person keeps behind a card asks every time: no "Always", and silence is a no.
    if no_card::holds_back(&state.identity_store, &request.entry_id) {
        request.offer_always = false;
        request.silence_is_no = true;
    }
    // "Always" is no longer offered, so a late answer cannot save a grant for it.
    if !request.offer_always {
        request.standing.clear();
    }
    if let Some(ended) = without_card(state, &request) {
        return (ended, None);
    }
    let was_unseen = !request.set_by.is_empty();
    let (id, entry, label, agent) = (request.id.clone(), request.entry_id.clone(), request.entry_label.clone(), request.agent.clone());
    let agent_reason = request.agent_reason.clone();
    let target = target_of(&request);
    let attention_block = if request.block_id.is_empty() { attention_block.to_string() } else { request.block_id.clone() };
    let headline = notice(headline, uses::goes_ahead(&request));
    let about = if request.agent_typed { "changed-password" } else { "" };
    let standing = request.standing.clone();
    let windows = state.broker.clone();
    let answer = uses::uses().ask_watched(request, wait, move || super::vault_handlers::publish_event(&windows));
    let mut waiting = Waiting::new(id, state.clone());
    super::vault_handlers::publish(state);
    let _asking = crate::backend::user_attention::Asking::start_about(&state.broker, &state.mstore, &attention_block, "vault", about, &headline);
    let answer = match wait_for_answer(answer, wait + GRACE).await {
        AnswerWait::Answer(Some(a)) => Some(a),
        // The request was taken down without an answer: as a no.
        AnswerWait::Answer(None) => Some(UseAnswer::of(uses::Decision::Deny)),
        AnswerWait::StillWaiting(answer_rx) => {
            waiting.keep_until_answer();
            let late = LateAsk { was_unseen, entry: entry.clone(), label: label.clone(), agent: agent.clone(), target: target.clone(), standing };
            let state = state.clone();
            tokio::spawn(async move { watch_late_answer(state, late, answer_rx).await });
            None
        }
    };
    let mut ended = Ended::of(answer.as_ref());
    // The agent turned off, or the entry kept for the person, while the question counted down: silence approves neither.
    if ended == Ended::WentAhead && !agent_off::may_skip_card(&state.identity_store, &agent, &entry) {
        ended = Ended::NoAnswer;
    }
    // The value was replaced by an agent while the person was being asked: the card did not say so, and silence does not
    // approve a value nobody has seen. An answer they gave stands for this use, with no Always and no look at it counted.
    let replaced_meanwhile = !was_unseen && agent_set::is_unseen(&state.identity_store, &entry);
    if replaced_meanwhile {
        ended = match ended {
            Ended::WentAhead => Ended::NoAnswer,
            Ended::Always => Ended::Once,
            other => other,
        };
    }
    // The person's yes to a use of a value an agent had the Vault read is their look at it: it is trusted from now on.
    if answer.as_ref().is_some_and(clears_unseen) && !replaced_meanwhile {
        agent_set::clear(&state.identity_store, &entry);
    }
    if ended == Ended::WentAhead {
        let line = crate::backend::vault::Line { entry_id: &entry, label: &label, actor: &agent, action: ASKED, target: &target, outcome: uses::WENT_AHEAD_OUTCOME, reason: &agent_reason };
        crate::backend::vault::record_line(&state.identity_store, line);
    }
    (ended, answer)
}

struct LateAsk {
    was_unseen: bool,
    entry: String,
    label: String,
    agent: String,
    target: String,
    standing: Vec<uses::StandingGrant>,
}

/// A grant the caller would save on an in-time "Always", so a late one can save the same grant.
/// `updated_at` is the entry's revision as the person is shown it.
pub(super) fn grant(entry_id: &str, label: &str, key: &str, created_at: i64, updated_at: i64) -> uses::StandingGrant {
    uses::StandingGrant { entry_id: entry_id.to_string(), label: label.to_string(), key: key.to_string(), created_at, updated_at: Some(updated_at), only_if_chosen: false, agent: None }
}

/// The grants a late answer still saves: a person's "Always", and not a silence or a crowd.
/// A chosen card saves only its own grant. An answer with no card saves every grant that is not waiting on a choice.
pub(super) fn grants_to_save(answer: &UseAnswer, grants: &[uses::StandingGrant]) -> Vec<uses::StandingGrant> {
    if !matches!((answer.by, answer.decision), (uses::By::Person, uses::Decision::Always)) {
        return Vec::new();
    }
    let choice = answer.choice.as_deref();
    grants.iter().filter(|g| match choice {
        Some(id) => g.entry_id == id,
        None => !g.only_if_chosen,
    }).cloned().collect()
}

fn write_grant(store: &crate::backend::storage::store::Store, grant: &uses::StandingGrant) {
    let at = agentmux_common::time::now_ms();
    let _ = match grant.updated_at {
        Some(updated) => store.vault_grant_add_unchanged(&grant.entry_id, &grant.key, at, grant.created_at, updated).map(|_| ()),
        None => store.vault_grant_add(&grant.entry_id, &grant.key, at, grant.created_at),
    };
}

/// Saves the standing grants and, for an agent's own grant, the history line the in-time path writes.
/// The use the caller timed out on is not performed.
async fn save_late_grants(state: &AppState, grants: &[uses::StandingGrant]) {
    for grant in grants {
        if let Some(agent) = &grant.agent {
            if let Some(updated) = grant.updated_at {
                super::vault_agent_grant::give(state, &super::vault_agent_grant::Entry { id: &grant.entry_id, label: &grant.label, created_at: grant.created_at, updated_at: updated }, (&agent.uid, &agent.name), agent.what, &agent.scope).await;
            }
        } else {
            let (store, grant) = (state.identity_store.clone(), grant.clone());
            let _ = tokio::task::spawn_blocking(move || write_grant(&store, &grant)).await;
        }
    }
}

async fn watch_late_answer(state: AppState, late: LateAsk, answer_rx: tokio::sync::oneshot::Receiver<UseAnswer>) {
    if let Ok(answer) = answer_rx.await {
        let replaced_meanwhile = !late.was_unseen && agent_set::is_unseen(&state.identity_store, &late.entry);
        if clears_unseen(&answer) && !replaced_meanwhile {
            agent_set::clear(&state.identity_store, &late.entry);
        }
        // The entry was replaced while the card was up: an in-time Always is kept as once and saves no grant.
        if !replaced_meanwhile {
            save_late_grants(&state, &grants_to_save(&answer, &late.standing)).await;
        }
        crate::backend::vault::record_line(
            &state.identity_store,
            crate::backend::vault::Line {
                entry_id: &late.entry,
                label: &late.label,
                actor: &late.agent,
                action: "answered a request after caller timed out",
                target: &late.target,
                outcome: late_answer_outcome(&answer),
                reason: "",
            },
        );
    }
    super::vault_handlers::publish(&state);
}

fn clears_unseen(answer: &UseAnswer) -> bool {
    matches!(answer.by, uses::By::Person) && matches!(answer.decision, uses::Decision::Once | uses::Decision::Always)
}

fn late_answer_outcome(answer: &UseAnswer) -> &'static str {
    match (answer.by, answer.decision) {
        (uses::By::Person, uses::Decision::Once) => "approved after caller timed out; use not performed",
        (uses::By::Person, uses::Decision::Always) => "always approved after caller timed out; use not performed",
        (uses::By::Person, uses::Decision::Deny) => "denied after caller timed out",
        (uses::By::Silence, uses::Decision::Once) => "approved by silence after caller timed out; use not performed",
        (uses::By::Silence, uses::Decision::Always) => "always approved by silence after caller timed out; use not performed",
        (uses::By::Silence, uses::Decision::Deny) => "denied by silence after caller timed out",
        (uses::By::Crowded, _) => "dropped by crowding after caller timed out",
    }
}

/// An agent's plain use of a secret (a fill, a sign-in, a command) goes ahead with no card on its reason and within its pace
/// (`no_card`); the record line of a use that goes ahead is written here, before the value moves. A refusal (no reason, over
/// the pace) is written by the caller, with the line of the use it refused. `None` when the person is asked as before.
fn without_card(state: &AppState, request: &UseRequest) -> Option<Ended> {
    match no_card::decide(&state.identity_store, request, agentmux_common::time::now_ms()) {
        Verdict::Card => None,
        Verdict::NeedsReason => Some(Ended::NeedsReason),
        Verdict::OverPace(_, minutes) => Some(Ended::OverPace(minutes)),
        Verdict::WrongPlace => Some(Ended::WrongPlace),
        Verdict::Off => Some(Ended::Off),
        Verdict::Go => {
            // A share is recorded by its handler once it is made (its own "asked to be given it" line).
            if !request.share {
                let target = target_of(request);
                let outcome = if request.set_by.is_empty() { no_card::NO_CARD_OUTCOME } else { no_card::NO_CARD_UNSEEN_OUTCOME };
                let line = crate::backend::vault::Line { entry_id: &request.entry_id, label: &request.entry_label, actor: &request.agent, action: ASKED, target: &target, outcome, reason: &request.agent_reason };
                crate::backend::vault::record_line(&state.identity_store, line);
            }
            Some(Ended::Once)
        }
    }
}

/// The notification's text: what the agent wants, and what silence does
/// (spec §6): "Builder wants to rotate Stripe: goes ahead in 30 s unless you
/// deny", or "...: needs your yes" for an ID or card entry.
fn notice(headline: &str, goes_ahead: bool) -> String {
    if goes_ahead {
        format!("{headline}: goes ahead in {} s unless you deny", uses::VETO.as_secs())
    } else {
        format!("{headline}: needs your yes")
    }
}

/// `out`, a successful answer to the agent, saying it went ahead because nobody
/// answered, when it did (spec §5.1).
pub(super) fn with_approval(mut out: serde_json::Value, went_ahead: bool) -> serde_json::Value {
    if went_ahead {
        out["approval"] = serde_json::json!(uses::WENT_AHEAD);
    }
    out
}

/// What a command's agent is told about the entries it was given because
/// nobody answered, if any.
pub(super) fn approval(labels: &[String]) -> Option<String> {
    (!labels.is_empty()).then(|| format!("{} ({})", uses::WENT_AHEAD, labels.join(", ")))
}

/// Where the use was for, as the Activity line names it.
fn target_of(r: &UseRequest) -> String {
    if !r.command.is_empty() {
        r.command.chars().take(160).collect()
    } else if r.field.is_empty() {
        r.origin.clone()
    } else {
        format!("{} ({})", r.origin, r.field)
    }
}

/// `block_id` while a window shows that pane, else none: a request from an agent whose pane no window holds (a parked
/// agent, a closed window) is asked in every window, where it can be answered, not as a card nobody sees.
pub(super) fn shown_pane(state: &AppState, block_id: &str) -> String {
    let shown = !block_id.is_empty() && crate::backend::notify::router::resolve_click_target(&state.mstore, block_id).is_some_and(|t| !t.window_ids.is_empty());
    if shown {
        block_id.to_string()
    } else {
        String::new()
    }
}

/// The asking agent's own pane, for its request: the card is answered there.
/// Empty when the agent's identity doesn't name one.
pub(super) fn agent_pane(state: &AppState, caller: Option<&crate::server::caller::Caller>, auth: &agentmux_common::api_types::UiAutomationAuth) -> String {
    super::ui_handlers::verified_block_id(state, caller, auth).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::{clears_unseen, grants_to_save, late_answer_outcome, notice, wait_for_answer, write_grant, AnswerWait};
    use crate::backend::storage::store::Store;
    use crate::backend::storage::vault::VaultRow;
    use crate::backend::vault::uses::{self, By, Decision, UseAnswer};
    use std::time::Duration;

    #[test]
    fn the_notice_says_what_silence_does() {
        assert_eq!(notice("Builder wants to use Stripe", true), "Builder wants to use Stripe: goes ahead in 30 s unless you deny");
        assert_eq!(notice("Builder wants to fill your passport", false), "Builder wants to fill your passport: needs your yes");
    }

    #[tokio::test(start_paused = true)]
    async fn a_wait_timeout_keeps_the_answer_receiver_for_a_later_person_answer() {
        let (tx, rx) = tokio::sync::oneshot::channel();
        let waiting = wait_for_answer(rx, Duration::from_secs(30));
        tokio::pin!(waiting);
        tokio::select! {
            _ = &mut waiting => panic!("the approval wait should not finish before its deadline"),
            _ = tokio::task::yield_now() => {}
        }
        tokio::time::advance(Duration::from_secs(30)).await;
        let AnswerWait::StillWaiting(rx) = waiting.await else {
            panic!("the approval should remain answerable after the caller wait");
        };
        tx.send(UseAnswer::of(Decision::Once)).unwrap_or_else(|_| panic!("the detached watcher still owns the request"));
        assert!(rx.await.is_ok());
    }

    #[tokio::test(start_paused = true)]
    async fn a_timed_out_ask_leaves_the_card_until_the_person_answers() {
        let id = format!("late-card-{}", uuid::Uuid::new_v4().simple());
        let state = super::super::tests::test_state();
        let request = uses::UseRequest {
            id: id.clone(),
            agent: format!("late-agent-{}", uuid::Uuid::new_v4().simple()),
            kind: "card".into(),
            entry_id: "entry-late".into(),
            entry_label: "Card".into(),
            no_silence: true,
            ..Default::default()
        };
        let state2 = state.clone();
        let asked = tokio::spawn(async move { super::ask(&state2, "", request, Duration::from_millis(1), "use a card").await });
        let listed = |id: &str| uses::uses().list().iter().any(|u| u.id == id);
        for _ in 0..30 {
            if listed(&id) {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(listed(&id), "the card is listed while the caller is still waiting");
        tokio::time::advance(Duration::from_millis(1) + super::GRACE + Duration::from_millis(1)).await;
        for _ in 0..30 {
            if asked.is_finished() {
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(asked.is_finished(), "the caller wait ended");
        let (ended, answer) = asked.await.expect("the ask finished");
        assert_eq!(ended, uses::Ended::NoAnswer);
        assert!(answer.is_none());
        assert!(listed(&id), "the card stays listed after the caller stopped waiting");
        assert!(uses::uses().answer(&id, UseAnswer::of(Decision::Once)));
        assert!(!listed(&id), "answering removes the card");
    }

    #[test]
    fn only_a_person_answer_clears_unseen_trust() {
        assert!(clears_unseen(&UseAnswer::of(Decision::Once)));
        assert!(clears_unseen(&UseAnswer::of(Decision::Always)));
        assert!(!clears_unseen(&UseAnswer { by: By::Silence, ..UseAnswer::of(Decision::Once) }));
        assert!(!clears_unseen(&UseAnswer { by: By::Crowded, ..UseAnswer::of(Decision::Always) }));
    }

    #[test]
    fn late_answers_record_who_decided_without_attributing_non_person_answers() {
        assert_eq!(late_answer_outcome(&UseAnswer::of(Decision::Once)), "approved after caller timed out; use not performed");
        assert_eq!(late_answer_outcome(&UseAnswer { by: By::Silence, ..UseAnswer::of(Decision::Once) }), "approved by silence after caller timed out; use not performed");
        assert_eq!(late_answer_outcome(&UseAnswer { by: By::Crowded, ..UseAnswer::of(Decision::Deny) }), "dropped by crowding after caller timed out");
    }

    fn one_grant(entry_id: &str, key: &str, only_if_chosen: bool) -> uses::StandingGrant {
        let mut grant = super::grant(entry_id, entry_id, key, 10, 0);
        grant.only_if_chosen = only_if_chosen;
        grant
    }

    fn ids(grants: &[uses::StandingGrant]) -> Vec<&str> {
        grants.iter().map(|g| g.entry_id.as_str()).collect()
    }

    #[test]
    fn a_late_answer_saves_a_grant_only_for_a_persons_always() {
        let grant = one_grant("login", "signin:a|p|https://ex", false);
        assert_eq!(ids(&grants_to_save(&UseAnswer::of(Decision::Always), &[grant.clone()])), ["login"]);
        assert!(grants_to_save(&UseAnswer::of(Decision::Once), &[grant.clone()]).is_empty());
        assert!(grants_to_save(&UseAnswer::of(Decision::Deny), &[grant.clone()]).is_empty());
        assert!(grants_to_save(&UseAnswer { by: By::Silence, ..UseAnswer::of(Decision::Always) }, &[grant.clone()]).is_empty());
        assert!(grants_to_save(&UseAnswer { by: By::Crowded, ..UseAnswer::of(Decision::Always) }, &[grant]).is_empty());
    }

    #[test]
    fn a_late_always_saves_the_chosen_card_and_the_unnamed_fallback() {
        let grants = [one_grant("named", "site", false), one_grant("other", "site", true)];
        let chosen = UseAnswer { choice: Some("other".into()), ..UseAnswer::of(Decision::Always) };
        assert_eq!(ids(&grants_to_save(&chosen, &grants)), ["other"]);
        assert_eq!(ids(&grants_to_save(&UseAnswer::of(Decision::Always), &grants)), ["named"]);
        let missed = UseAnswer { choice: Some("missing".into()), ..UseAnswer::of(Decision::Always) };
        assert!(grants_to_save(&missed, &grants).is_empty());
    }

    fn store() -> Store {
        let store = Store::open_in_memory().unwrap();
        store.apply_identity_schema_for_tests().unwrap();
        store
    }

    fn entry(id: &str, created: i64, updated: i64) -> VaultRow {
        VaultRow { id: id.into(), kind: "login".into(), label: "Example".into(), fields: "{}".into(), tags: "[]".into(), sealed: vec![1], created_at: created, updated_at: updated, last_used_at: 0, vault_id: "personal".into() }
    }

    #[test]
    fn a_late_person_always_writes_the_grant_for_the_entry_as_shown() {
        let store = store();
        store.vault_insert(&entry("login", 10, 20)).unwrap();
        let mut grant = one_grant("login", "signin:a|p|https://ex", false);
        grant.created_at = 10;
        grant.updated_at = Some(20);
        let saved = grants_to_save(&UseAnswer::of(Decision::Always), &[grant]);
        write_grant(&store, &saved[0]);
        assert!(store.vault_grant_check("login", "signin:a|p|https://ex").unwrap());

        let mut changed = one_grant("login", "signin:other", false);
        changed.created_at = 10;
        changed.updated_at = Some(99);
        write_grant(&store, &changed);
        assert!(!store.vault_grant_check("login", "signin:other").unwrap(), "an entry edited since the question");

        let mut recreated = one_grant("login", "signin:new", false);
        recreated.created_at = 11;
        write_grant(&store, &recreated);
        assert!(!store.vault_grant_check("login", "signin:new").unwrap(), "the same id made again");

        write_grant(&store, &one_grant("gone", "signin:gone", false));
        assert!(!store.vault_grant_check("gone", "signin:gone").unwrap(), "an entry deleted while the question was open");
    }

    #[test]
    fn a_late_always_stores_the_revision_and_skips_an_edited_entry() {
        let store = store();
        store.vault_insert(&entry("login", 10, 20)).unwrap();
        let same = super::grant("login", "Example", "site", 10, 20);
        assert_eq!(same.updated_at, Some(20));
        assert_eq!(store.vault_grant_add_unchanged("login", "site", 1, 10, 20).unwrap(), 1);
        assert!(store.vault_grant_check("login", "site").unwrap(), "an unchanged entry");

        let edited = super::grant("login", "Example", "site-edited", 10, 21);
        assert_eq!(edited.updated_at, Some(21));
        assert_eq!(store.vault_grant_add_unchanged("login", "site-edited", 1, 10, 21).unwrap(), 0);
        assert!(!store.vault_grant_check("login", "site-edited").unwrap(), "an entry edited since the question");
    }

    #[tokio::test]
    async fn an_agent_grant_is_saved_only_when_the_entry_is_still_as_shown() {
        let state = super::super::tests::test_state();
        state.identity_store.vault_insert(&entry("login", 10, 20)).unwrap();
        let shown = super::super::vault_agent_grant::Entry { id: "login", label: "Example", created_at: 10, updated_at: 20 };
        super::super::vault_agent_grant::give(&state, &shown, ("uid-1", "Builder"), crate::backend::vault::agent_grants::FILL, "https://ex").await;
        let key = crate::backend::vault::agent_grants::key("uid-1", crate::backend::vault::agent_grants::FILL, "https://ex");
        assert!(state.identity_store.vault_grant_check("login", &key).unwrap(), "an unchanged entry");
        let history = || state.identity_store.vault_activity_list(20).unwrap().into_iter().map(|row| row.action).collect::<Vec<_>>().join("\n");
        let saved = history();
        assert!(saved.contains("let an agent fill it without asking"), "the grant is in the history: {saved}");

        let stale = super::super::vault_agent_grant::Entry { updated_at: 99, ..shown };
        super::super::vault_agent_grant::give(&state, &stale, ("uid-1", "Builder"), crate::backend::vault::agent_grants::FILL, "https://other").await;
        let other = crate::backend::vault::agent_grants::key("uid-1", crate::backend::vault::agent_grants::FILL, "https://other");
        assert!(!state.identity_store.vault_grant_check("login", &other).unwrap(), "an entry edited since the question");
        let after = history();
        assert_eq!(after.matches("let an agent fill it without asking").count(), 1, "an edited entry writes no success line: {after}");
    }

    #[tokio::test(start_paused = true)]
    async fn a_use_carries_the_uid_of_the_asking_panes_agent() {
        let (id, block, uid) = (format!("uid-card-{}", uuid::Uuid::new_v4().simple()), uuid::Uuid::new_v4().to_string(), uuid::Uuid::new_v4().to_string());
        let agent = format!("parked-{}", uuid::Uuid::new_v4().simple());
        let state = super::super::tests::test_state();
        state.reactive_handler.register_agent_full(&agent, &block, None, 0, None, Some(&uid), "test.vault").unwrap();
        let request = uses::UseRequest { id: id.clone(), agent: agent.clone(), block_id: block, kind: "card".into(), entry_id: "entry-uid".into(), entry_label: "Card".into(), no_silence: true, ..Default::default() };
        let state2 = state.clone();
        let asked = tokio::spawn(async move { super::ask(&state2, "", request, Duration::from_secs(30), "use a card").await });
        let listed = |id: &str| uses::uses().list().into_iter().find(|u| u.id == id);
        for _ in 0..30 {
            if listed(&id).is_some() {
                break;
            }
            tokio::task::yield_now().await;
        }
        let waiting = listed(&id).expect("the request is listed");
        assert_eq!((waiting.agent_uid.as_str(), waiting.block_id.as_str()), (uid.as_str(), ""), "no window shows the pane: the agent's row asks, and finds it by this");
        assert!(uses::uses().answer(&id, UseAnswer::of(Decision::Deny)));
        asked.await.unwrap();
    }
}
