// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Asking the person to allow an agent's use of a Vault entry, and waiting for
//! how it ended (SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §5):
//! the one way every use (a fill, a command, a capture, a sign-in, a rotation)
//! asks, so each gets srv's deadline, the same attention and the same record of
//! who decided.

use std::time::Duration;

use crate::backend::vault::agent_set;
use crate::backend::vault::no_card::{self, Verdict};
use crate::backend::vault::uses::{self, Ended, UseAnswer, UseRequest};

use super::browser_vault_fill::Waiting;
use super::AppState;

/// How long past its own wait a caller waits, so srv's decision on silence
/// always reaches it first.
const GRACE: Duration = Duration::from_secs(5);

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
    request.block_id = shown_pane(state, &request.block_id);
    // A value an agent had the Vault read, and the person has not seen, is never used on silence.
    agent_set::apply(&state.identity_store, &mut request);
    if let Some(ended) = without_card(state, &request) {
        return (ended, None);
    }
    let was_unseen = !request.set_by.is_empty();
    let (id, entry, label, agent) = (request.id.clone(), request.entry_id.clone(), request.entry_label.clone(), request.agent.clone());
    let agent_reason = request.agent_reason.clone();
    let target = target_of(&request);
    let attention_block = if request.block_id.is_empty() { attention_block.to_string() } else { request.block_id.clone() };
    let headline = notice(headline, uses::goes_ahead(&request));
    let answer = uses::uses().ask(request, wait);
    let mut waiting = Waiting::new(id, state.clone());
    super::vault_handlers::publish(state);
    let _asking = crate::backend::user_attention::Asking::start(&state.broker, &state.mstore, &attention_block, "vault", &headline);
    let answer = match wait_for_answer(answer, wait + GRACE).await {
        AnswerWait::Answer(Some(a)) => Some(a),
        // The request was taken down without an answer: as a no.
        AnswerWait::Answer(None) => Some(UseAnswer::of(uses::Decision::Deny)),
        AnswerWait::StillWaiting(answer_rx) => {
            waiting.keep_until_answer();
            let state = state.clone();
            let identity_store = state.identity_store.clone();
            let was_unseen = was_unseen;
            let late_entry = entry.clone();
            let late_label = label.clone();
            let late_agent = agent.clone();
            let late_target = target.clone();
            tokio::spawn(async move {
                if let Ok(answer) = answer_rx.await {
                    let replaced_meanwhile = !was_unseen && agent_set::is_unseen(&identity_store, &late_entry);
                    if clears_unseen(&answer) && !replaced_meanwhile {
                        agent_set::clear(&identity_store, &late_entry);
                    }
                    crate::backend::vault::record_line(
                        &identity_store,
                        crate::backend::vault::Line {
                            entry_id: &late_entry,
                            label: &late_label,
                            actor: &late_agent,
                            action: "answered a request after caller timed out",
                            target: &late_target,
                            outcome: late_answer_outcome(&answer),
                            reason: "",
                        },
                    );
                }
                super::vault_handlers::publish(&state);
            });
            None
        }
    };
    let mut ended = Ended::of(answer.as_ref());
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
    use super::{clears_unseen, late_answer_outcome, notice, wait_for_answer, AnswerWait};
    use crate::backend::vault::uses::{By, Decision, UseAnswer};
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
}
