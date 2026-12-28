// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A send just after the other computer's AgentMux restarted meets what this one remembers of it, which is out of date. When
//! nothing can have been taken there (no connection, whether it is refused or nothing answers, or an answer of 401), the
//! agent is looked up once more and whatever is new is tried, by the same steps and checks. Anything that leaves open whether
//! the message is there (no answer once connected, a cut connection, another error) is not followed by a second try, so a
//! message can't arrive twice.

use std::collections::VecDeque;
use std::time::Duration;

use crate::backend::lan::discovery::LanInstance;
use crate::backend::reactive::types::InjectionRequest;
use crate::server::AppState;

/// The longest a connection to this computer or a LAN peer is waited for, so that a port where nothing listens ends as no
/// connection rather than as no answer. A refusal can take 2 s on its own.
pub(crate) const CONNECT_LIMIT: Duration = Duration::from_secs(4);

/// What an attempt says about the peer it used.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Nothing is left open.
    #[default]
    Known,
    /// Nothing was taken there: there was no connection, or the answer was 401.
    Gone,
    /// The message may be there.
    MayHaveIt,
}

/// What a message that got no answer says.
pub(crate) fn reach_of_error(e: &reqwest::Error) -> Reach {
    if e.is_connect() {
        Reach::Gone
    } else {
        Reach::MayHaveIt
    }
}

/// What a question that carries no message says when it gets no answer: no connection, or none in time, and nothing was
/// taken there.
pub(crate) fn reach_of_unanswered_question(e: &reqwest::Error) -> Reach {
    if e.is_connect() || e.is_timeout() {
        Reach::Gone
    } else {
        Reach::Known
    }
}

/// What an answer with an error status says.
pub(crate) fn reach_of_status(status: reqwest::StatusCode) -> Reach {
    if status == reqwest::StatusCode::UNAUTHORIZED {
        Reach::Gone
    } else {
        Reach::MayHaveIt
    }
}

/// Sends to a computer of the network by its entry `first`, and once more by another start of it when nothing was taken
/// there. Every send to a computer goes through here, so one rule holds for all. `send` is one attempt.
pub(crate) async fn to_computer<T, F, Sent>(state: &AppState, first: &LanInstance, send: F) -> Result<T, String>
where
    F: Fn(LanInstance) -> Sent,
    Sent: std::future::Future<Output = Result<T, (String, Reach)>>,
{
    let mut entry = first.clone();
    let mut sent = send(entry.clone()).await;
    if matches!(sent, Err((_, Reach::Gone))) {
        if let Some(other) = state.lan_discovery.entry_of_install_besides(&entry) {
            entry = other;
            sent = send(entry.clone()).await;
        }
    }
    if sent.is_ok() {
        state.lan_discovery.entry_reached(&entry);
    }
    sent.map_err(|(why, _)| why)
}

/// The peers one message is tried at, each an address and a key: those remembered for the agent, then, once, any that
/// looking again finds.
#[derive(Default)]
pub(crate) struct Peers {
    queue: VecDeque<(String, String)>,
    tried: Vec<(String, String)>,
    looked_again: bool,
    gone: bool,
    may_have_it: bool,
}

impl Peers {
    pub(crate) fn new(remembered: Vec<(String, String)>) -> Self {
        Self { queue: remembered.into(), ..Self::default() }
    }

    pub(crate) fn note(&mut self, reach: Reach) {
        self.gone |= reach == Reach::Gone;
        self.may_have_it |= reach == Reach::MayHaveIt;
    }

    pub(crate) async fn next(&mut self, state: &AppState, req: &InjectionRequest) -> Option<(String, String)> {
        if self.queue.is_empty() {
            // Boxed: the lookup is rare, and its future is large.
            Box::pin(self.look_again(state, req)).await;
        }
        let peer = self.queue.pop_front()?;
        self.tried.push(peer.clone());
        Some(peer)
    }

    async fn look_again(&mut self, state: &AppState, req: &InjectionRequest) {
        // A receipt goes to one install, and says nothing of where the agent of that name is.
        if !self.gone || req.route_install.is_some() {
            return;
        }
        state.lan_discovery.evict_agent(&req.target_agent);
        if self.looked_again || self.may_have_it {
            return;
        }
        self.looked_again = true;
        let found = state.lan_discovery.find_agent_all(&req.target_agent, &state.local_http_client).await;
        self.queue = found.into_iter().filter(|peer| !self.tried.contains(peer)).collect();
        if self.queue.is_empty() {
            // Nothing new yet: forgotten again, so the next message asks.
            state.lan_discovery.evict_agent(&req.target_agent);
        }
    }
}
