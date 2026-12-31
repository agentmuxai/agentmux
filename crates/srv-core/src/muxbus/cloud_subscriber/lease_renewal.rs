// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Keeps the relay lease of every subscribed agent while a session is open. It runs beside the session, not as one of the
//! session's steps: a pull can wait minutes on a file download, and a lease lasts 60 s.
//!
//! Every network step of the session is bounded in time, and the supervisor, whose beat renewal never stamps, ends the loop's
//! task (renewal with it) if anything else hangs, so a hung session does not keep its leases.

use std::collections::HashSet;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::{get_global_subscriber, is_subscribed, live_names, shared_token_now};
use crate::backend::reactive::handler::{get_global_handler, ReactiveHandler};
use crate::backend::storage::store::Store;
use crate::muxbus::wan_lease::Outcome;

/// Claim or renew `agent_id`'s lease before its pull. An agent only listened for ([`live_names::listen_only`]) claims
/// nothing: [`Outcome::Unknown`], which pulls.
pub(super) async fn claim_for_pull(base: &str, agent_id: &str, token: &str, http: &reqwest::Client, handler: &ReactiveHandler) -> Outcome {
    claim_for_pulls(base, &[agent_id.to_string()], token, http, handler).await.pop().unwrap_or(Outcome::Unknown)
}

/// [`claim_for_pull`] for each of `agents`, in their order.
pub(super) async fn claim_for_pulls(base: &str, agents: &[String], token: &str, http: &reqwest::Client, handler: &ReactiveHandler) -> Vec<Outcome> {
    let listening = live_names::listen_only(handler, agents).await;
    futures_util::future::join_all(agents.iter().map(|agent_id| {
        let claims = !listening.contains(agent_id);
        async move { crate::muxbus::wan_lease::ensure(base, agent_id, token, http, || claims && is_subscribed(agent_id)).await }
    }))
    .await
}

/// Run `session` to its end, with `renew` once at the start and then `every` so often, however long the session stays
/// inside one step. Both stop when the session ends.
pub(super) async fn beside<S, F>(session: S, every: Duration, mut renew: impl FnMut() -> F) -> S::Output
where
    S: Future,
    F: Future<Output = ()>,
{
    let renewing = async {
        let mut due = tokio::time::interval(every);
        due.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            due.tick().await;
            renew().await;
        }
    };
    tokio::select! {
        ended = session => ended,
        _ = renewing => unreachable!("the renewals never end"),
    }
}

/// Renew the lease of every agent in the subscription that a pane runs, and release those of agents only listened for
/// ([`live_names::listen_only`]). It also brings the subscription up to date with the live panes.
pub(super) async fn renew(base: &str, token: &str, http: &reqwest::Client, agents: &Arc<Mutex<HashSet<String>>>, shared_store: &Arc<Store>) {
    let handler = get_global_handler();
    let (live, dir) = live_names::subscribe_live(handler).await;
    let mut registered: Vec<String> = agents.lock().unwrap().iter().cloned().collect();
    // Never renew a lease for an agent no live block holds: drop the leaked subscription instead. A drop goes through the
    // session's RemoveAgent arm, which unsubscribes and releases the lease; `drop_if_orphaned` re-checks liveness so a
    // respawn registering meanwhile keeps its subscription.
    let orphans = live_names::orphaned_subscriptions(&registered, &live, &dir);
    if !orphans.is_empty() {
        if let Some(sub) = get_global_subscriber() {
            for agent_id in &orphans {
                if sub.drop_if_orphaned(agent_id, |a| handler.has_live_name(a) || live_names::is_held(a, &live, &dir)) {
                    tracing::warn!(
                        agent = %agent_id,
                        "cloud_subscriber: subscribed agent has no live pane — dropped it and released its WAN lease"
                    );
                }
            }
        }
        registered.retain(|a| !orphans.contains(a));
    }
    let asleep = live_names::listen_only(handler, &registered).await;
    for agent_id in asleep.iter().filter(|a| crate::muxbus::wan_lease::is_held(a)) {
        let token = shared_token_now(shared_store, token).await;
        // Kept if a pane runs it again, under any of its names, by the time the release has its turn.
        crate::muxbus::wan_lease::release(base, agent_id, &token, http, || !live_names::runs_now(handler, agent_id, &dir)).await;
    }
    registered.retain(|a| !asleep.contains(a));
    // One request renews every held lease that is due (`renew_held_batch`); anything it leaves out, and every agent on a
    // relay without the batch route, goes one by one.
    let shared = shared_token_now(shared_store, token).await;
    let batched = crate::muxbus::wan_lease::renew_held_batch(base, &registered, &shared, http, |a| {
        agents.lock().unwrap().iter().any(|s| s.eq_ignore_ascii_case(a))
    })
    .await;
    for (agent_id, outcome) in &batched {
        if let crate::muxbus::wan_lease::Outcome::HeldElsewhere(where_) = outcome {
            crate::backend::agent_admission::fence_agent_named(agent_id, where_);
        }
    }
    registered.retain(|a| !batched.contains_key(&a.trim().to_lowercase()));
    futures_util::future::join_all(registered.iter().map(|agent_id| async move {
        let per_agent = crate::muxbus::agent_credentials::ensure_agent_credential(agent_id, shared_store, http).await;
        let agent_token = match per_agent {
            Some(t) => t,
            None => shared_token_now(shared_store, token).await,
        };
        // Re-checked under the lease's per-agent lock: a Take over may have released it since this list was copied.
        let still_subscribed = || agents.lock().unwrap().contains(agent_id);
        if let crate::muxbus::wan_lease::Outcome::HeldElsewhere(where_) =
            crate::muxbus::wan_lease::ensure(base, agent_id, &agent_token, http, still_subscribed).await
        {
            crate::backend::agent_admission::fence_agent_named(agent_id, &where_);
        }
    }))
    .await;
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    #[tokio::test]
    async fn leases_are_renewed_while_the_session_waits_on_one_step() {
        let renewed = AtomicUsize::new(0);
        let count = &renewed;
        // One step of a session that does not come back for a while, as a pull waiting on a file download does.
        let session = async {
            tokio::time::sleep(Duration::from_millis(600)).await;
            "ended"
        };
        let ended = super::beside(session, Duration::from_millis(50), move || async move {
            count.fetch_add(1, Ordering::SeqCst);
        })
        .await;
        assert_eq!(ended, "ended");
        assert!(renewed.load(Ordering::SeqCst) >= 4, "renewed {} times", renewed.load(Ordering::SeqCst));
    }
}
