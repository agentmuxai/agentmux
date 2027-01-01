// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The model call of a memory pass, made by an assistant (SPEC_CONNECT_AN_ASSISTANT_REMOTE_MCP §6.1): one more
//! implementation of the call a pass takes as a parameter. It parks the prompt where `Dreams next` returns it and waits for
//! `Dreams submit`; the scheduler, the chunk planner, the checks and the record stay the pass's own.
//!
//! The answer's meaning belongs to the pass: this call only carries text. Whether a pass may be offered to an assistant at
//! all (the agent's privacy floor against the vendor's level, history text kept out, Global Memory left out unless chosen)
//! is decided before a task is made, by the runner list; a pass that is refused there never becomes a task on the board.
//!
//! Away is a hold, not a failure: a silent assistant, a connection that ended and a wait that ran out answer
//! `CallFailed { skip: true }`, so the pass stops, the chunk is read again another night and the driver's failure count
//! does not move. A prompt the assistant could not be shown whole is an ordinary failure, so the walk goes on to the next runner.

use std::time::Duration;

use super::dream_exchange::{exchange, Asked, Exchange};
use crate::backend::memory::dream_runner::{CallFailed, ModelAnswer};

/// How long one chunk waits for its `submit`.
pub(crate) const CHUNK_WAIT: Duration = Duration::from_secs(10 * 60);

/// The most bytes of a prompt an assistant can be shown whole: the answer is cut at 40 KB (`memory_read` counts bytes the
/// same way), and `next` adds a note of about 400 bytes and a verdict of at most 2000 to the prompt, so a larger prompt
/// would reach the assistant with its end missing.
pub(crate) const MAX_PROMPT: usize = 36_000;

/// Whether a prompt is longer than an assistant can be shown.
pub(crate) fn too_long(prompt: &str) -> bool {
    prompt.len() > MAX_PROMPT
}

/// Refuses a prompt that is too long, so the walk goes on to the next runner. Asked before a pass is put on an assistant's board
/// or waits for its claim: either can take a day, and the answer is the same after it.
pub(crate) fn fits(prompt: &str) -> Result<(), String> {
    if too_long(prompt) {
        return Err(format!("the pass's text is longer than an assistant can be shown ({MAX_PROMPT} bytes)"));
    }
    Ok(())
}

/// Who the call is for: the dream task on the connection's board, and the connection that holds it.
pub(crate) struct AssistantCall<'a> {
    /// The task's work id.
    pub task: &'a str,
    /// The connection's id.
    pub connection: &'a str,
    /// How the connection is shown (`Entry::label`), kept as the model's name in the pass's record.
    pub label: &'a str,
}

/// Makes the call on the srv's own exchange.
pub(crate) async fn ask_assistant(call: &AssistantCall<'_>, prompt: String) -> Result<ModelAnswer, CallFailed> {
    ask_on(exchange(), call, prompt, CHUNK_WAIT).await
}

pub(crate) async fn ask_on(ex: &Exchange, call: &AssistantCall<'_>, prompt: String, wait: Duration) -> Result<ModelAnswer, CallFailed> {
    fits(&prompt)?;
    match ex.ask(call.task, prompt, wait).await {
        Asked::Proposal(text) => Ok(ModelAnswer {
            text,
            model: format!("assistant: {}", call.label),
            account_id: call.connection.to_string(),
            // What the assistant's own use costs the person is not known here.
            ..ModelAnswer::default()
        }),
        Asked::TimedOut => Err(CallFailed { reason: format!("{} did not answer within {} minutes", call.label, wait.as_secs().div_ceil(60)), spent: None, skip: true }),
        Asked::Closed => Err(CallFailed { reason: format!("the connection of {} ended or the pass was closed", call.label), spent: None, skip: true }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::assistant::dream_exchange::{Next, Submitted};
    use std::sync::Arc;

    fn call() -> AssistantCall<'static> {
        AssistantCall { task: "task-1", connection: "conn_x", label: "Claude (3456)" }
    }

    #[tokio::test]
    async fn the_proposal_is_the_answer_and_the_record_names_the_assistant() {
        let ex = Arc::new(Exchange::default());
        let asker = {
            let ex = ex.clone();
            tokio::spawn(async move { ask_on(&ex, &call(), "prompt".into(), Duration::from_secs(5)).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        assert!(matches!(ex.next("task-1"), Next::Got { prompt: Some(p), .. } if p == "prompt"));
        assert_eq!(ex.submit("task-1", 1, "{}".into()), Submitted::Taken);
        let answer = asker.await.unwrap().unwrap();
        assert_eq!(answer.text, "{}");
        assert_eq!(answer.model, "assistant: Claude (3456)");
        assert_eq!(answer.account_id, "conn_x");
        assert_eq!(answer.cost_usd, None);
    }

    #[tokio::test]
    async fn silence_and_a_closed_pass_are_holds_not_failures() {
        let ex = Arc::new(Exchange::default());
        let silent = ask_on(&ex, &call(), "p".into(), Duration::from_millis(30)).await.unwrap_err();
        assert!(silent.skip, "{}", silent.reason);
        let closing = {
            let ex = ex.clone();
            tokio::spawn(async move { ask_on(&ex, &call(), "p".into(), Duration::from_secs(5)).await })
        };
        tokio::time::sleep(Duration::from_millis(10)).await;
        ex.close("task-1");
        assert!(closing.await.unwrap().unwrap_err().skip);
    }

    #[tokio::test]
    async fn a_prompt_too_long_to_be_shown_whole_is_an_ordinary_failure_and_parks_nothing() {
        let ex = Exchange::default();
        let err = ask_on(&ex, &call(), "x".repeat(MAX_PROMPT + 1), Duration::from_millis(30)).await.unwrap_err();
        assert!(!err.skip);
        // The bound is bytes: 20000 two-byte letters are 20000 characters and 40000 bytes.
        let wide = ask_on(&ex, &call(), "é".repeat(MAX_PROMPT / 2 + 1), Duration::from_millis(30)).await.unwrap_err();
        assert!(!wide.skip);
        assert_eq!(ex.next("task-1"), Next::NoPass);
    }
}
