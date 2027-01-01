// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! How the engine waits for a call handler.
//!
//! A caller that set its own timeout keeps it: that is its own limit on how long it waits, and the handler is
//! dropped at it, as before. A caller that set none used to get the engine's 5 s default, and at 5 s the handler's
//! future was dropped mid-run, which can leave state half-done and reported the work as failed although it was
//! only slow. Now such a call is never dropped: it is logged as slow (at 5 s, then every 30 s, naming the command
//! and the block) and waited for. One backstop stays so a handler that hangs for good is still visible to the
//! person: at 10 minutes the caller is answered with a named error, and the handler keeps running (and is logged
//! when it ends).

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use super::engine::HandlerResult;
use crate::backend::rpc_types::RpcContext;

/// How long a call with no timeout of its own runs before it is logged as slow.
const SLOW_AFTER: Duration = Duration::from_secs(5);
/// How often a call that is still running says so after that.
const STILL_RUNNING_EVERY: Duration = Duration::from_secs(30);
/// The longest the caller of a call with no timeout of its own waits for an answer.
const BACKSTOP: Duration = Duration::from_secs(10 * 60);

/// The caller was answered before its handler finished.
pub(super) struct TimedOut {
    /// The engine's own backstop ended the wait (the handler is still running), not the caller's timeout.
    backstop: bool,
}

impl TimedOut {
    /// What the caller is told. A caller's own timeout keeps its old text.
    pub(super) fn text(&self, command: &str, timeout_ms: i64) -> String {
        if self.backstop {
            format!("EC-TIME: {command} still running after 10 min; it carries on")
        } else {
            format!("EC-TIME: timeout ({timeout_ms}ms)")
        }
    }
}

/// Wait for `fut`, the handler of `command` (see `wait_for`), and count the call while an attach is reading the instance's
/// numbers (`command_stats`: calls, reply bytes, handler time).
pub(super) async fn await_handler(
    fut: Pin<Box<dyn Future<Output = HandlerResult> + Send>>,
    own_timeout: Option<Duration>,
    command: &str,
    ctx: &RpcContext,
) -> Result<HandlerResult, TimedOut> {
    let started = std::time::Instant::now();
    let result = wait_for(fut, own_timeout, command, ctx).await;
    match &result {
        Ok(Ok(reply)) => super::command_stats::note(command, started.elapsed(), reply.as_ref(), true),
        _ => super::command_stats::note(command, started.elapsed(), None, false),
    }
    result
}

/// Wait for `fut`, the handler of `command`: until `own_timeout` when the caller set one, else until it finishes (see
/// the module comment).
async fn wait_for(
    fut: Pin<Box<dyn Future<Output = HandlerResult> + Send>>,
    own_timeout: Option<Duration>,
    command: &str,
    ctx: &RpcContext,
) -> Result<HandlerResult, TimedOut> {
    if let Some(limit) = own_timeout {
        return tokio::time::timeout(limit, fut).await.map_err(|_| TimedOut { backstop: false });
    }
    let mut fut = fut;
    let mut waited = Duration::ZERO;
    let mut step = SLOW_AFTER;
    loop {
        let this_step = step.min(BACKSTOP - waited);
        tokio::select! {
            result = &mut fut => return Ok(result),
            _ = tokio::time::sleep(this_step) => {}
        }
        waited += this_step;
        if waited >= BACKSTOP {
            tracing::warn!(command, block_id = %ctx.blockid, waited_s = waited.as_secs(), "[rpc] a call is still running at the backstop: the caller is answered, the handler carries on");
            let command = command.to_string();
            tokio::spawn(async move {
                let result = fut.await;
                tracing::info!(command = %command, ok = result.is_ok(), "[rpc] a call answered at the backstop has now finished");
            });
            return Err(TimedOut { backstop: true });
        }
        tracing::warn!(command, block_id = %ctx.blockid, waited_s = waited.as_secs(), "[rpc] a call is still running; waiting for it to finish");
        step = STILL_RUNNING_EVERY;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn after(secs: u64, result: HandlerResult) -> Pin<Box<dyn Future<Output = HandlerResult> + Send>> {
        Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(secs)).await;
            result
        })
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_call_with_no_timeout_of_its_own_is_never_dropped() {
        let ctx = RpcContext::default();
        let answered = await_handler(after(120, Ok(Some(json!({ "done": true })))), None, "agent.open", &ctx).await;
        assert!(matches!(answered, Ok(Ok(Some(v))) if v == json!({ "done": true })));
    }

    #[tokio::test(start_paused = true)]
    async fn a_slow_call_that_fails_reports_its_own_error() {
        let ctx = RpcContext::default();
        let answered = await_handler(after(40, Err("the tab is gone".to_string())), None, "agent.open", &ctx).await;
        assert!(matches!(answered, Ok(Err(e)) if e == "the tab is gone"));
    }

    #[tokio::test(start_paused = true)]
    async fn a_callers_own_timeout_is_kept() {
        let ctx = RpcContext::default();
        let answered = await_handler(after(60, Ok(None)), Some(Duration::from_millis(2500)), "x.probe", &ctx).await;
        let Err(e) = answered else { panic!("the caller's own limit must still apply") };
        assert_eq!(e.text("x.probe", 2500), "EC-TIME: timeout (2500ms)");
    }

    #[tokio::test(start_paused = true)]
    async fn a_handler_that_hangs_for_good_is_answered_at_the_backstop_and_keeps_running() {
        let ctx = RpcContext::default();
        let (done_tx, done_rx) = tokio::sync::oneshot::channel();
        let hung: Pin<Box<dyn Future<Output = HandlerResult> + Send>> = Box::pin(async move {
            tokio::time::sleep(Duration::from_secs(3600)).await;
            let _ = done_tx.send(());
            Ok(None)
        });
        let answered = await_handler(hung, None, "agent.stuck", &ctx).await;
        let Err(e) = answered else { panic!("a hung handler must be answered at the backstop") };
        assert_eq!(e.text("agent.stuck", 5000), "EC-TIME: agent.stuck still running after 10 min; it carries on");
        assert!(done_rx.await.is_ok(), "the handler was not dropped: it ran to its end");
    }
}
