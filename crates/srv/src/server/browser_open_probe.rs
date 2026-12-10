// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A `Browser open` that answers only when the pane is drawn (#49722). The pane is a block in the store the moment it is
//! opened, but its page exists only once a window draws it; a pane docked in a tab no window shows is never drawn, and
//! an agent that got its id back found every later call refused. The open now asks the host for the pane's page for a
//! few seconds, and a pane that is still not drawn is closed and refused with the reason, so an id is never returned
//! for a pane with no page.

use std::future::Future;
use std::time::Duration;

use crate::server::AppState;

/// How long a freshly opened pane may take to be drawn (a window may have to be made for a floating one).
const DRAW_WITHIN: Duration = Duration::from_secs(10);
/// How often the host is asked until then.
const ASK_EVERY: Duration = Duration::from_millis(300);

/// What one question to the host about the pane's page came to.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Drawn {
    /// The page answered.
    Yes,
    /// No window draws the pane (yet).
    NotYet,
    /// The host could not say (no host registered, an error that is not about the pane being drawn): not a reason to refuse an open.
    Unknown,
}

/// Read the host's answer for `page_url` as [`Drawn`].
fn read(answer: Result<String, String>) -> Drawn {
    match answer {
        Ok(_) => Drawn::Yes,
        Err(e) if e.starts_with(super::browser_hidden_pane::NOT_RENDERED) => Drawn::NotYet,
        Err(_) => Drawn::Unknown,
    }
}

/// Ask `ask` until it says the page is drawn or cannot say, or `within` has gone by. `true` when the pane is drawn or the
/// host cannot say; `false` only when the host kept saying no window draws it.
async fn until_drawn<F, Fut>(mut ask: F, within: Duration, every: Duration) -> bool
where
    F: FnMut() -> Fut,
    Fut: Future<Output = Drawn>,
{
    let deadline = tokio::time::Instant::now() + within;
    loop {
        match ask().await {
            Drawn::NotYet => {}
            _ => return true,
        }
        if tokio::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(every).await;
    }
}

/// The refusal for an open whose pane no window drew, or `None` when it is drawn (or the host cannot say). The pane is
/// closed first, so nothing is left behind that the agent was told did not open.
pub(crate) async fn refusal_if_not_drawn(state: &AppState, pane: &str) -> Option<String> {
    let drawn = until_drawn(
        move || async move { read(crate::server::browser_bypass_routes::page_url(state, pane).await) },
        DRAW_WITHIN,
        ASK_EVERY,
    )
    .await;
    if drawn {
        return None;
    }
    let opts = crate::sagas::close_pane::CloseOpts { frontend_waits: true, ..Default::default() };
    if let Err(e) = crate::sagas::close_pane::run_with(state, vec![pane.to_string()], opts).await {
        tracing::warn!(pane = %pane, "[browser-open] a pane no window drew did not close: {e}");
    }
    Some(format!(
        "{}: no window drew the new pane {pane} within {} seconds, so it was closed again and nothing is left to clean up. A pane docked in a tab that no window shows is never drawn: open it with floating: true, or from a tab that is shown",
        super::browser_hidden_pane::NOT_RENDERED,
        DRAW_WITHIN.as_secs()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    #[test]
    fn only_the_hosts_not_drawn_answer_is_a_no() {
        assert_eq!(read(Ok("https://a.test/".into())), Drawn::Yes);
        assert_eq!(read(Err("PANE_NOT_RENDERED: the pane x exists".into())), Drawn::NotYet);
        assert_eq!(read(Err("this AgentMux instance's CEF host has not registered".into())), Drawn::Unknown);
        assert_eq!(read(Err("PANE_GONE: the pane x was closed".into())), Drawn::Unknown);
        assert_eq!(read(Err("couldn't read the page's address".into())), Drawn::Unknown);
    }

    #[tokio::test]
    async fn a_pane_drawn_after_a_few_asks_is_drawn() {
        let count = AtomicUsize::new(0);
        let asked = &count;
        let drawn = until_drawn(
            move || async move { if asked.fetch_add(1, Ordering::SeqCst) < 3 { Drawn::NotYet } else { Drawn::Yes } },
            Duration::from_secs(5),
            Duration::from_millis(5),
        )
        .await;
        assert!(drawn);
        assert_eq!(count.load(Ordering::SeqCst), 4);
    }

    #[tokio::test]
    async fn a_pane_no_window_ever_draws_is_not_drawn_at_the_end() {
        let count = AtomicUsize::new(0);
        let asked = &count;
        let drawn = until_drawn(
            move || async move {
                asked.fetch_add(1, Ordering::SeqCst);
                Drawn::NotYet
            },
            Duration::from_millis(60),
            Duration::from_millis(10),
        )
        .await;
        assert!(!drawn);
        assert!(count.load(Ordering::SeqCst) >= 2, "it asked more than once before giving up");
    }

    #[tokio::test]
    async fn a_host_that_cannot_say_never_refuses_the_open() {
        let drawn = until_drawn(|| async { Drawn::Unknown }, Duration::from_secs(5), Duration::from_millis(5)).await;
        assert!(drawn);
    }
}
