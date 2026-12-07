// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The gate on what another machine on the LAN may do here
//! (`docs/specs/SPEC_LAN_PEOPLE_AND_PAIRING_CODE_GATE_2026_12_07.md`): which install a request came from
//! ([`origin`]), which state that install is in ([`classify`]), and what the state allows ([`crate::backend::lan::gate`]).
//!
//! - [`layer`] is the middleware on the LAN routes: it reads the install envelope, gates the routes that need nothing
//!   from the body (remote operations, files, names and status), and hands the origin on.
//! - [`jekt`] is the gate on a jekt, after its signature is checked: unpaired installs are refused and counted, another
//!   person's agents arrive as `person-verified`, for the agents shared with them and nothing else.
//! - [`admit`] is the call Chat and every other caller makes for an install it is about to talk to.

use crate::backend::lan::gate::{verdict, PeerState, Surface, Verdict};
use crate::server::AppState;

pub(crate) mod classify;
pub(crate) mod jekt;
pub(crate) mod layer;
pub(crate) mod origin;
pub(crate) mod people;
pub(crate) mod refusals;

#[cfg(test)]
mod tests;

/// A LAN peer for the tests of other modules that call a LAN route: a machine with an install key of its own and a peer paired
/// with it as one of its own machines, whose envelope a request can carry.
#[cfg(test)]
pub(crate) mod test_support {
    use std::sync::Arc;

    use crate::backend::reactive::types::LanOrigin;
    use crate::backend::storage::wan_identity::pairings::{Made, Pairing, Relation};
    use crate::backend::storage::wan_identity::WanIdentityStore;
    use crate::server::AppState;

    const SEED: [u8; 32] = [77; 32];

    /// The peer's install id; the machine is given an identity store and the peer is paired as one of its own.
    pub(crate) fn peer_id(state: &AppState) -> String {
        let wan = state.mstore.wan_identity().unwrap_or_else(|| {
            let dir = tempfile::tempdir().unwrap();
            let wan = Arc::new(WanIdentityStore::open(&dir.path().join("wan.db")).unwrap());
            std::mem::forget(dir);
            state.mstore.set_wan_identity(wan.clone());
            wan
        });
        wan.instance_ensure("test-host").unwrap();
        let public = ed25519_dalek::SigningKey::from_bytes(&SEED).verifying_key().to_bytes();
        let id = agentmux_common::jekt_sign::wan_instance_id(&public);
        let now = agentmux_common::time::now_secs();
        wan.lan_pairing_put(&Pairing { install_id: id.clone(), public_key: String::new(), host_hint: "peer".into(), person_id: "loc:test".into(), person_name: "Test".into(), nickname: "test".into(), relation: Relation::Own, made: Made::Hand, paired_at: now, last_seen_at: now, seal: String::new() }).unwrap();
        id
    }

    /// The origin a request from that peer has.
    pub(crate) fn origin(state: &AppState) -> LanOrigin {
        LanOrigin::Install(peer_id(state))
    }

    /// A request builder that carries that peer's envelope.
    pub(crate) trait LanSigned {
        fn lan_signed(self, state: &AppState, method: &str, path_and_query: &str, body: &[u8]) -> Self;
    }

    impl LanSigned for axum::http::request::Builder {
        fn lan_signed(self, state: &AppState, method: &str, path_and_query: &str, body: &[u8]) -> Self {
            peer_id(state);
            let me = super::origin::own_install_id(state).unwrap();
            crate::backend::lan::envelope::sign(&SEED, method, path_and_query, body, &me, agentmux_common::time::now_secs()).into_iter().fold(self, |b, (k, v)| b.header(k, v))
        }
    }
}

/// The answer of [`admit`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Admit {
    Allow,
    /// Refused, with a sentence the person can read.
    Refuse(String),
}

/// Whether this machine may talk to, or take a request of the kind `surface` from, the install `install_id`: the
/// table of section 5.2 for the state the install is in. Chat calls it for any route that does not go through the jekt
/// path (`Surface::Chat`), and sends nothing to, and takes nothing from, an install that is refused.
pub(crate) async fn admit(state: &AppState, install_id: &str, surface: Surface) -> Admit {
    let classified = classify::classify(state, install_id).await;
    match verdict(classified.state, surface) {
        Verdict::Allow => Admit::Allow,
        Verdict::Refuse(reason) if classified.state == PeerState::Unpaired && !classified.why.is_empty() => Admit::Refuse(format!("{reason}: {}", classified.why)),
        Verdict::Refuse(reason) => Admit::Refuse(reason.to_string()),
    }
}
