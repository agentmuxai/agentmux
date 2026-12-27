// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! A send just after the other computer's AgentMux restarted meets what this one remembers of it, which is out of date. When
//! that takes nothing (the connection is refused, or the answer is 401), the agent is looked up once more and whatever is
//! new is tried, by the same steps and checks. Anything that leaves open whether the message is there (no answer in time, a
//! cut connection, another error) is not followed by a second try, so a message can't arrive twice.

use std::collections::VecDeque;

use crate::backend::reactive::types::InjectionRequest;
use crate::server::AppState;

/// What an attempt says about the peer it used.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Reach {
    /// Nothing is left open.
    #[default]
    Known,
    /// Nothing was taken there: the connection was refused, or the answer was 401.
    Gone,
    /// The message may be there.
    MayHaveIt,
}

/// What a request that got no answer says.
pub(crate) fn reach_of_error(e: &reqwest::Error) -> Reach {
    let no_connection = e.is_connect() && !e.is_timeout();
    if no_connection && refused(e) {
        Reach::Gone
    } else if no_connection {
        Reach::Known
    } else {
        Reach::MayHaveIt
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

fn refused(e: &reqwest::Error) -> bool {
    let mut cause = std::error::Error::source(e);
    while let Some(c) = cause {
        if c.downcast_ref::<std::io::Error>().is_some_and(|io| io.kind() == std::io::ErrorKind::ConnectionRefused) {
            return true;
        }
        cause = c.source();
    }
    false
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
