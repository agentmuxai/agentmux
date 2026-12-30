// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A provider that says it is busy: a 429 (Vertex's "Resource exhausted. Please try again later", an API's "too many
//! requests"). That is not an answer and not the account's quota: the same call goes through a little later. An
//! Antigravity agent says it as a reply and ends the turn as an answered one (`stopReason: "end_turn"`, the reply starting
//! with the warning mark); another harness may refuse the prompt with a JSON-RPC error. Either way the turn used to end there,
//! as if it were done, and the person had to send it again.
//!
//! srv now waits and sends the same prompt again, the pane showing the wait as it shows a CLI's own retry
//! (`agent_api_retry`). The wait doubles from 30 s up to 10 minutes, and a provider that says how long to wait
//! (`retry_after`) is believed when that is longer; after [`MAX_ATTEMPTS`] sends (about two hours) the turn is left as the
//! provider's refusal and the pane shows it as rate-limited, which the leader hears through the agent's failure event. A
//! Vertex capacity 429 on a Gemini 4 model can last longer than a few minutes, and an agent left idle after the first
//! three waits sat for hours until a leader noticed. Each wait is stretched by up to a fifth at random, so agents that were
//! refused together do not come back together. A message the person sent in the meantime is theirs: the turn is not
//! repeated over it.
//!
//! A pool that stays busy through [`FALLBACK_AFTER`] sends is not waited on any longer by an agent that has a model in
//! another pool (a Gemini 4 Neon agent has Gemini 4 Carbon, [`FALLBACKS`]): srv asks the harness to move the running
//! session to that model and, once it has, says so in the pane, sends the turn again a moment later and gives it the whole
//! ladder again on the new model. A switch the harness refuses changes nothing: the ladder goes on. Only the session moves:
//! the agent's saved model is not changed, so a restart is on its own model again.
//!
//! A spent ladder also holds the agent: it is stored with a reset ten minutes ahead (`PROVIDER_BUSY_TITLE`), so it counts as
//! limited until then and a message to it waits for the provider instead of starting a turn that would be turned away.

use std::time::Duration;

use serde_json::Value;

use super::*;
use crate::agents::failure::{classify, AgentFailure, FailureClass, PROVIDER_BUSY_HOLD_MS, PROVIDER_BUSY_TITLE};

/// How many times srv sends a busy turn again before it leaves the refusal standing.
pub(super) const MAX_ATTEMPTS: usize = 16;

/// The first wait, which doubles with each busy answer.
const FIRST_WAIT_SECS: u64 = 30;

/// The longest srv waits between two sends, whatever the provider asks for.
const LONGEST_WAIT_SECS: u64 = 600;

/// The most a wait is stretched by chance, as a fraction of it.
const JITTER: f64 = 0.2;

/// How many times a busy turn is sent again on the agent's own model before it moves to its fallback model.
pub(super) const FALLBACK_AFTER: usize = 3;

/// A model whose pool stays busy, and the model in another pool the agent moves to (`gemini-4-neon` shares Google's capacity
/// with every other Vertex user of it; Carbon has a pool of its own).
const FALLBACKS: &[(&str, &str)] = &[("gemini-4-neon", "gemini-4-carbon")];

/// The wait before a turn is sent on the fallback model, once the harness has taken the switch.
const FALLBACK_PAUSE_SECS: u64 = 3;

/// How long the harness has to answer the switch to the fallback model before the ladder goes on without it.
const SWITCH_ANSWER_SECS: u64 = 60;

/// The longest reply that can be the provider's busy warning and nothing else: a long one is the agent talking.
const BUSY_REPLY_MAX: usize = 400;

/// The wait before send number `attempt` (from 0): 30 s, 60 s, 120 s and so on up to ten minutes, or `None` when the ladder is
/// spent. `asked` is how long the provider said to wait (seconds), when it did: a longer ask than srv's own wait is believed,
/// up to the same ten minutes.
pub(super) fn backoff(attempt: usize, asked: Option<u64>) -> Option<Duration> {
    if attempt >= MAX_ATTEMPTS {
        return None;
    }
    let own = FIRST_WAIT_SECS.saturating_mul(1u64 << attempt.min(16)).min(LONGEST_WAIT_SECS);
    Some(Duration::from_secs(own.max(asked.unwrap_or(0)).min(LONGEST_WAIT_SECS)))
}

/// `wait` stretched by up to a fifth, `unit` (0 to 1) being the chance: never shorter, so what the provider asked for still holds.
pub(super) fn with_jitter(wait: Duration, unit: f64) -> Duration {
    wait.mul_f64(1.0 + JITTER * unit.clamp(0.0, 1.0))
}

/// The model `select`'s current one falls back to when its pool stays busy, as the harness lists it: `None` when the
/// current model has no fallback (it is the fallback, or not one of [`FALLBACKS`]), the harness does not list it, or a
/// turn on it could not be booked in the Vertex spend ledger (it would be refused before it ran).
pub(super) fn fallback_for(select: &harness_options::Select) -> Option<String> {
    let (_, to) = FALLBACKS.iter().find(|(from, _)| *from == select.current)?;
    let model = select.resolve_value(to)?;
    crate::backend::agy_vertex::spend::can_price(&model).then_some(model)
}

/// What the pane says when the agent moved to its fallback model.
pub(super) fn fallback_text(from: &str, to: &str, sends: usize) -> String {
    format!("{from} stayed busy for {sends} tries, so this agent moved to {to} and sends the turn again there. Its saved model is unchanged.")
}

/// A chance in `[0, 1)`.
fn unit_random() -> f64 {
    (uuid::Uuid::new_v4().as_u128() % 10_000) as f64 / 10_000.0
}

/// The failure stored when every wait was spent and the provider is still busy: its own busy failure, held until `now_ms` plus
/// [`PROVIDER_BUSY_HOLD_MS`] so the agent counts as limited for that long (`agent_state::decide`).
pub(super) fn spent_failure(said: &str, now_ms: u64) -> AgentFailure {
    let mut failure = classify(None, None, said.trim(), None);
    failure.code = FailureClass::RateLimited;
    failure.title = PROVIDER_BUSY_TITLE.to_string();
    failure.resets_at_ms = Some(now_ms.saturating_add(PROVIDER_BUSY_HOLD_MS));
    failure
}

/// How long a provider's 429 error says to wait, in seconds: `retry_after` (or `retryAfter`, `retry_after_seconds`) in the
/// error's `data`, as a whole number or a numeric string. `None` when it does not say.
pub(super) fn retry_after_secs(error: &Value) -> Option<u64> {
    ["/data/retry_after", "/data/retryAfter", "/data/retry_after_seconds", "/data/retryAfterSeconds"].iter().find_map(|p| {
        let v = error.pointer(p)?;
        v.as_u64().or_else(|| v.as_str()?.trim().parse::<u64>().ok())
    })
}

/// Whether a whole reply is the harness's own warning that the provider is busy ("⚠ Resource exhausted. Please try again
/// later"): short, and opening with the warning mark, as the quota warning does (`acp_quota`).
pub(super) fn busy_reply(reply: &str) -> bool {
    let reply = reply.trim();
    reply.starts_with('\u{26a0}') && reply.len() <= BUSY_REPLY_MAX && classify(None, None, reply, None).code == FailureClass::RateLimited
}

/// Whether a resolved prompt was refused as busy, in either form: a JSON-RPC `error` that is the
/// provider being busy, or a reply that is the harness's busy warning and nothing else. A reservation
/// for such a prompt is released, not settled: the provider never took the prompt, so nothing was spent.
pub(super) fn busy_refusal(json: &Value, reply: &str) -> bool {
    json.get("error").is_some_and(busy_error) || busy_reply(reply)
}

/// Whether a turn's JSON-RPC `error` is the provider being busy: a 429, or words that say so.
pub(super) fn busy_error(error: &Value) -> bool {
    let status = ["/data/http_status", "/data/status"].iter().find_map(|p| error.pointer(p).and_then(Value::as_u64));
    status == Some(429) || classify(None, None, &error.to_string(), None).code == FailureClass::RateLimited
}

/// A switch to the fallback model that was sent and not yet answered.
struct Switch {
    /// The model it moves to, as the harness lists it.
    value: String,
    /// The two models' names, for the pane.
    from_name: String,
    to_name: String,
    answer: tokio::sync::oneshot::Receiver<Result<(), String>>,
}

/// What became of a busy answer.
pub(super) enum Busy {
    /// The same prompt is sent again after the wait.
    Retrying,
    /// Every wait was spent: the pane shows the refusal.
    Spent,
    /// The person has sent something since, or there is nothing to send again: the turn ends as it would have.
    Superseded,
}

impl AcpStdoutReader {
    /// The turn ended on a JSON-RPC `error` (`json`): when that is the provider being busy, send it again after the wait the error
    /// asks for (or srv's own) and report what became of it; `None` when it is some other error.
    pub(super) fn answer_busy_error(&self, json: &Value) -> Option<Busy> {
        let error = json.get("error").filter(|e| busy_error(e))?;
        Some(self.answer_busy_outcome(&json.to_string(), retry_after_secs(error)))
    }

    /// The turn ended on a busy answer (`said`): send it again after a wait, or show it as rate-limited once the ladder is
    /// spent.
    pub(super) fn answer_busy_outcome(&self, said: &str, retry_after: Option<u64>) -> Busy {
        let outcome = self.retry_busy_turn(said, retry_after);
        if matches!(outcome, Busy::Spent) {
            let failure = spent_failure(said, agentmux_common::time::now_ms_u64());
            crate::backend::blockcontroller::persistent::surface_failure(
                &self.block_id_stdout,
                &failure,
                self.broker_clone.as_deref(),
                &self.mstore_clone,
                &self.event_bus_clone,
            );
        }
        outcome
    }

    /// Ask the harness to move the running session to the fallback model of its current one ([`fallback_for`]): the switch
    /// to wait for, or `None` when it has no model to move to, has no open session, or its input is closed. Nothing is said
    /// or counted here: the harness may refuse it.
    fn fall_back_model(&self) -> Option<Switch> {
        let (tx, id, request, switch) = {
            let mut inner = self.inner_clone.lock().unwrap();
            let session = inner.session_id.clone()?;
            let tx = inner.stdin_tx.clone()?;
            let select = inner.harness.model.clone()?;
            let to = fallback_for(&select)?;
            let id = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
            let request = harness_options::switch_request(id, &session, &select.config_id, &select.wire_value(&to)).to_string();
            let (answer_tx, answer) = tokio::sync::oneshot::channel();
            // A model of the `models` block is answered with no options: the answer's handler shows the one it moved to.
            let moved_model = (select.config_id == harness_options::MODELS_BLOCK_ID).then(|| to.clone());
            inner.option_switches.insert(id, (answer_tx, moved_model));
            let name_of = |value: &str| select.choices.iter().find(|c| c.value == value).map_or_else(|| value.to_string(), |c| c.name.clone());
            let switch = Switch { from_name: name_of(&select.current), to_name: name_of(&to), value: to, answer };
            (tx, id, request, switch)
        };
        if tx.try_send(request).is_err() {
            self.inner_clone.lock().unwrap().option_switches.remove(&id);
            tracing::warn!(block_id = %self.block_id_stdout, "[acp] the fallback model could not be sent: channel full or closed");
            return None;
        }
        Some(switch)
    }

    fn retry_busy_turn(&self, said: &str, retry_after: Option<u64>) -> Busy {
        if std::mem::take(&mut self.inner_clone.lock().unwrap().busy_retry_dropped) {
            self.watch.lock().unwrap().end_busy_turn();
        }
        let (sends, moved) = {
            let watch = self.watch.lock().unwrap();
            (watch.busy_attempts, watch.busy_moved)
        };
        // The ordinary next wait: what follows with no fallback model, and when the harness refuses one.
        let step = backoff(sends, retry_after).map(|w| with_jitter(w, unit_random()));
        // Something queued is the person's newer message: it goes next, and this turn is not repeated over it.
        let prompt = {
            let inner = self.inner_clone.lock().unwrap();
            let superseded = inner.pending_prompt.is_some() || !self.outstanding_prompt_ids_clone.lock().unwrap().is_empty();
            inner.last_prompt.clone().filter(|_| !superseded)
        };
        // A pool that stayed busy through the first sends: the agent is moved to its fallback model, and the ladder starts
        // again there once the harness shows the new model. One move a turn.
        let switch = (prompt.is_some() && !moved && sends >= FALLBACK_AFTER).then(|| self.fall_back_model()).flatten();
        if switch.is_none() && step.is_none() {
            // The next turn gets the whole ladder again.
            self.watch.lock().unwrap().end_busy_turn();
            return Busy::Spent;
        }
        let Some(prompt) = prompt else { return Busy::Superseded };
        let ticket = self.rpc_id_clone.fetch_add(1, Ordering::Relaxed);
        self.inner_clone.lock().unwrap().busy_retry = Some(ticket);
        self.watch.lock().unwrap().busy_attempts = sends + 1;
        let pause = Duration::from_secs(FALLBACK_PAUSE_SECS);
        show_wait(self.broker_clone.as_deref(), &self.block_id_stdout, sends + 1, if switch.is_some() { pause } else { step.unwrap_or(pause) });
        let waiting = BusyWait {
            block_id: self.block_id_stdout.clone(),
            broker: self.broker_clone.clone(),
            filestore: self.filestore_clone.clone(),
            global_output_zone: self.global_output_zone.clone(),
            inner: self.inner_clone.clone(),
            watch: self.watch.clone(),
            rpc_id: self.rpc_id_clone.clone(),
            outstanding: self.outstanding_prompt_ids_clone.clone(),
            health: self.health_clone.clone(),
            mstore: self.mstore_clone.clone(),
            event_bus: self.event_bus_clone.clone(),
            ticket,
            sends,
            step,
            prompt,
            said: said.to_string(),
        };
        tokio::spawn(waiting.run(switch));
        Busy::Retrying
    }
}

/// One busy turn's wait: what it needs to send the turn again, or to give it up.
struct BusyWait {
    block_id: String,
    broker: Option<Arc<mps::Broker>>,
    filestore: Option<Arc<FileStore>>,
    global_output_zone: Option<String>,
    inner: Arc<Mutex<AcpInner>>,
    watch: Arc<Mutex<Brakes>>,
    rpc_id: Arc<AtomicU64>,
    outstanding: Arc<Mutex<HashSet<u64>>>,
    health: Arc<TurnActivityTracker>,
    mstore: Option<Arc<Store>>,
    event_bus: Option<Arc<EventBus>>,
    /// This wait's own mark in `AcpInner::busy_retry`: gone or changed, the turn is no longer this wait's to send.
    ticket: u64,
    /// How many sends had been made again when the provider answered busy.
    sends: usize,
    /// The ladder's ordinary next wait, `None` when every wait is spent.
    step: Option<Duration>,
    prompt: String,
    /// The busy answer, stored as the failure if the turn is given up.
    said: String,
}

impl BusyWait {
    /// Settle the fallback switch if one was asked for, wait, then send the turn again or give it up.
    async fn run(self, switch: Option<Switch>) {
        let wait = match switch {
            None => self.step,
            Some(switch) => self.settle(switch).await,
        };
        if let Some(wait) = wait {
            tokio::time::sleep(wait).await;
        }
        {
            let mut inner = self.inner.lock().unwrap();
            // Dropped by the person, or a later wait took its place.
            if inner.busy_retry != Some(self.ticket) {
                return;
            }
            inner.busy_retry = None;
        }
        match wait {
            Some(_) => {
                // Publish the resent turn as active before clearing the retry banner: otherwise the pane sees the retry
                // clear while still idle and releases a message typed during the wait ahead of the resent turn's answer.
                self.send_again();
                crate::backend::agent_api_retry::clear_srv_retry(self.broker.as_deref(), &self.block_id);
            }
            // The switch was refused with every wait already spent.
            None => {
                crate::backend::agent_api_retry::clear_srv_retry(self.broker.as_deref(), &self.block_id);
                self.give_up();
            }
        }
    }

    /// What the harness answered to the switch: the wait that follows, `None` when the ladder is spent.
    async fn settle(&self, switch: Switch) -> Option<Duration> {
        let answered = tokio::time::timeout(Duration::from_secs(SWITCH_ANSWER_SECS), switch.answer).await;
        // Dropped by the person, or a later wait took its place: nothing more is shown for this turn.
        let ours = self.inner.lock().unwrap().busy_retry == Some(self.ticket);
        let why = match answered {
            Ok(Ok(Ok(()))) if self.runs(&switch.value) => {
                // The model moved, whatever became of the turn: say so, and give it the whole ladder there.
                {
                    let mut watch = self.watch.lock().unwrap();
                    watch.busy_attempts = 1;
                    watch.busy_moved = true;
                }
                tracing::info!(block_id = %self.block_id, to = %switch.value, sends = self.sends, "[acp] the provider stayed busy; the agent moved to its fallback model");
                self.say_moved(&switch.from_name, &switch.to_name);
                let pause = Duration::from_secs(FALLBACK_PAUSE_SECS);
                if ours {
                    show_wait(self.broker.as_deref(), &self.block_id, 1, pause);
                }
                return Some(pause);
            }
            Ok(Ok(Ok(()))) => "its answer does not show the new model".to_string(),
            Ok(Ok(Err(refusal))) => refusal,
            Ok(Err(_)) => "the agent stopped before it answered".to_string(),
            Err(_) => "it did not answer".to_string(),
        };
        tracing::warn!(block_id = %self.block_id, to = %switch.value, why = %why, "[acp] the harness did not take the fallback model; the ladder goes on");
        if let (true, Some(step)) = (ours, self.step) {
            show_wait(self.broker.as_deref(), &self.block_id, self.sends + 1, step);
        }
        self.step
    }

    /// Whether the harness shows `model` as the one it runs.
    fn runs(&self, model: &str) -> bool {
        self.inner.lock().unwrap().harness.model.as_ref().is_some_and(|select| select.current == model)
    }

    /// Say in the pane that the agent moved from one model to another.
    fn say_moved(&self, from: &str, to: &str) {
        let Some(broker) = self.broker.as_ref() else { return };
        let error = serde_json::json!({ "jsonrpc": "2.0", "id": 0, "error": { "code": -32603, "message": fallback_text(from, to, self.sends) } });
        crate::backend::blockcontroller::shell::handle_append_block_file(
            broker,
            &self.block_id,
            ACP_OUTPUT_SUBJECT,
            format!("{error}\n").as_bytes(),
            self.filestore.as_ref(),
            self.global_output_zone.as_deref(),
        );
    }

    /// Send the same prompt again, when the turn is still the one that was busy.
    fn send_again(&self) {
        let mut inner = self.inner.lock().unwrap();
        // No prompt in flight, nothing queued, and the last thing sent is the one waiting (a newer message the person sent
        // in the wait changed it), on a process that is still there.
        if inner.stdin_tx.is_none() || inner.pending_prompt.is_some() || inner.last_prompt.as_deref() != Some(self.prompt.as_str()) {
            return;
        }
        if !self.outstanding.lock().unwrap().is_empty() {
            return;
        }
        let Some(sid) = inner.session_id.clone() else { return };
        inner.pending_prompt = Some(self.prompt.clone().into());
        inner.pending_failed_write = false;
        flush_held_prompt(
            &self.block_id,
            &self.rpc_id,
            &self.outstanding,
            &self.health,
            self.broker.as_ref(),
            self.filestore.as_ref(),
            self.global_output_zone.as_deref(),
            &mut inner,
            &sid,
        );
    }

    /// Store the provider-busy failure, as a spent ladder does.
    fn give_up(&self) {
        self.watch.lock().unwrap().end_busy_turn();
        let failure = spent_failure(&self.said, agentmux_common::time::now_ms_u64());
        crate::backend::blockcontroller::persistent::surface_failure(&self.block_id, &failure, self.broker.as_deref(), &self.mstore, &self.event_bus);
    }
}

/// Show the pane that the turn is sent again after `wait`, as send number `attempt`.
fn show_wait(broker: Option<&crate::backend::mps::Broker>, block_id: &str, attempt: usize, wait: Duration) {
    let max_retries = u32::try_from(MAX_ATTEMPTS).unwrap_or(u32::MAX);
    let attempt_no = u32::try_from(attempt.min(MAX_ATTEMPTS)).unwrap_or(u32::MAX);
    let wait_ms = u64::try_from(wait.as_millis()).unwrap_or(u64::MAX);
    crate::backend::agent_api_retry::show_srv_retry(broker, block_id, attempt_no, max_retries, wait_ms);
    tracing::info!(block_id = %block_id, attempt = attempt_no, wait_secs = wait.as_secs(), "[acp] the provider is busy; the turn is sent again after a wait");
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn waits_double_from_thirty_seconds_to_ten_minutes_then_stop() {
        let waits: Vec<u64> = (0..MAX_ATTEMPTS).map(|n| backoff(n, None).unwrap().as_secs()).collect();
        assert_eq!(&waits[..6], &[30, 60, 120, 240, 480, 600]);
        assert!(waits[5..].iter().all(|w| *w == 600), "no wait is longer than ten minutes");
        assert_eq!(backoff(MAX_ATTEMPTS, None), None);
        // About two hours in all: a capacity 429 that lasts is ridden out, not left to a leader to notice.
        assert!((7000..=8000).contains(&waits.iter().sum::<u64>()), "{}", waits.iter().sum::<u64>());
    }

    #[test]
    fn a_longer_ask_from_the_provider_is_believed_up_to_ten_minutes() {
        assert_eq!(backoff(0, Some(90)), Some(Duration::from_secs(90)));
        assert_eq!(backoff(3, Some(10)), Some(Duration::from_secs(240)), "a shorter ask never shortens srv's own wait");
        assert_eq!(backoff(0, Some(86_400)), Some(Duration::from_secs(600)));
    }

    #[test]
    fn the_providers_retry_after_is_read_as_seconds() {
        assert_eq!(retry_after_secs(&json!({ "data": { "retry_after": 45 } })), Some(45));
        assert_eq!(retry_after_secs(&json!({ "data": { "retryAfter": "30" } })), Some(30));
        assert_eq!(retry_after_secs(&json!({ "data": { "retry_after_seconds": 2 } })), Some(2));
        assert_eq!(retry_after_secs(&json!({ "data": { "http_status": 429 } })), None);
        assert_eq!(retry_after_secs(&json!({ "message": "busy" })), None);
    }

    fn models(current: &str, listed: &[&str]) -> harness_options::Select {
        harness_options::Select {
            config_id: "model".into(),
            current: current.into(),
            choices: listed.iter().map(|m| harness_options::Choice { value: (*m).into(), name: format!("name of {m}") }).collect(),
        }
    }

    #[test]
    fn a_neon_agent_falls_back_to_carbon_when_the_harness_lists_it() {
        let both = models("gemini-4-neon", &["gemini-4-neon", "gemini-4-carbon", "gemini-4-hydrogen"]);
        assert_eq!(fallback_for(&both).as_deref(), Some("gemini-4-carbon"));
        assert_eq!(fallback_for(&models("gemini-4-neon", &["gemini-4-neon"])), None, "a model the harness does not list is never moved to");
    }

    #[test]
    fn every_fallback_is_a_model_the_vertex_spend_ledger_can_book() {
        // A fallback the ledger refuses would turn a busy pool into an agent that never answers.
        for (from, to) in FALLBACKS {
            assert!(crate::backend::agy_vertex::spend::can_price(to), "{from} falls back to {to}, which has no price");
        }
    }

    #[test]
    fn a_model_that_is_the_fallback_or_has_none_stays_where_it_is() {
        let all = ["gemini-4-neon", "gemini-4-carbon", "gemini-4-hydrogen"];
        assert_eq!(fallback_for(&models("gemini-4-carbon", &all)), None, "the fallback has no fallback: no ping-pong");
        assert_eq!(fallback_for(&models("gemini-4-hydrogen", &all)), None);
    }

    #[test]
    fn the_pane_names_both_models_and_the_tries() {
        let said = fallback_text("Gemini 4 Neon", "Gemini 4 Carbon", 3);
        assert!(said.contains("Gemini 4 Neon") && said.contains("Gemini 4 Carbon") && said.contains("3 tries"), "{said}");
    }

    #[test]
    fn a_wait_is_stretched_by_up_to_a_fifth_and_never_shortened() {
        let wait = Duration::from_secs(100);
        assert_eq!(with_jitter(wait, 0.0), wait);
        assert_eq!(with_jitter(wait, 1.0), Duration::from_secs(120));
        assert_eq!(with_jitter(wait, 0.5), Duration::from_secs(110));
        assert_eq!(with_jitter(wait, 7.0), Duration::from_secs(120), "a chance past 1 is 1");
        assert!((0..50).all(|_| (0.0..1.0).contains(&unit_random())));
    }

    #[test]
    fn a_spent_ladder_is_stored_as_a_busy_provider_held_for_ten_minutes() {
        let failure = spent_failure("\u{26a0} Resource exhausted. Please try again later", 1_000);
        assert_eq!((failure.code, failure.title.as_str()), (FailureClass::RateLimited, PROVIDER_BUSY_TITLE));
        assert_eq!(failure.resets_at_ms, Some(1_000 + 10 * 60 * 1000));
    }

    #[test]
    fn vertexs_429_reply_is_busy() {
        assert!(busy_reply("\u{26a0} Resource exhausted. Please try again later"));
        assert!(busy_reply("  \u{26a0} Resource exhausted. Please try again later\n"));
    }

    #[test]
    fn an_ordinary_or_long_reply_is_not_busy() {
        // Not the warning mark: the agent talking about a 429.
        assert!(!busy_reply("The provider answered Resource exhausted, so I will wait."));
        assert!(!busy_reply("\u{26a0} The file is read-only."));
        let long = format!("\u{26a0} Resource exhausted. {}", "x".repeat(BUSY_REPLY_MAX));
        assert!(!busy_reply(&long));
    }

    #[test]
    fn a_busy_refusal_is_either_form_and_an_ordinary_resolution_is_not() {
        let busy_error = json!({ "id": 7, "error": { "code": -32603, "message": "request failed", "data": { "http_status": 429 } } });
        assert!(busy_refusal(&busy_error, ""), "a 429 error: the reservation is released");
        let busy_reply_json = json!({ "id": 7, "result": { "stopReason": "end_turn" } });
        assert!(busy_refusal(&busy_reply_json, "\u{26a0} Resource exhausted. Please try again later"), "a busy-warning reply: released too");
        let other_error = json!({ "id": 7, "error": { "code": -32603, "message": "invalid params" } });
        assert!(!busy_refusal(&other_error, "some answered text"), "another error settles as spent");
        assert!(!busy_refusal(&busy_reply_json, "here is the answer"), "an ordinary answer settles as spent");
    }

    #[test]
    fn a_429_error_is_busy_and_another_error_is_not() {
        assert!(busy_error(&json!({ "code": -32603, "message": "request failed", "data": { "http_status": 429 } })));
        assert!(busy_error(&json!({ "code": -32603, "message": "Resource exhausted. Please try again later" })));
        assert!(!busy_error(&json!({ "code": -32603, "message": "invalid params" })));
    }
}
