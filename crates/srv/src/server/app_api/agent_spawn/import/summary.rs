// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Whether an arriving agent keeps its running summary ([`place::SUMMARY_PART`]). A summary is taken over only from the
//! person's own computers: this one, one signed in to the account, or one paired as their own. The LAN gate says which those
//! are. A pin, or an offer the person accepted, is not enough. Without it the agent has the readable conversation.

use agentmux_common::jekt_sign::wan_instance_id;

use crate::backend::agent_archive::{place, SignatureState};
use crate::backend::lan::gate::PeerState;
use crate::server::lan_gate::classify::classify;
use crate::server::reactive::lan_continuity::REVOKED;

use super::{AppState, Loaded, Plan};

/// Whose computer signed the archive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Signer {
    /// One of the person's own.
    Own,
    /// Not known to be, and why, with what the person can do about it.
    NotOwn(String),
}

/// Whose computer has the install key `public_key`. Whatever the gate cannot tell is not the person's own.
pub(crate) async fn signer(state: &AppState, public_key: &[u8; 32]) -> Signer {
    let id = wan_instance_id(public_key);
    let wan = state.mstore.wan_identity().or_else(crate::backend::storage::wan_identity::global);
    if wan.and_then(|w| w.instance_get().ok().flatten()).is_some_and(|me| me.instance_id == id) {
        return Signer::Own;
    }
    let found = classify(state, &id).await;
    let why = match found.state {
        PeerState::Account | PeerState::PairedOwn => return Signer::Own,
        PeerState::PairedPerson => "it comes from another person's computer",
        PeerState::Unpaired if found.why == REVOKED => "the computer it comes from is revoked",
        PeerState::Legacy | PeerState::Unpaired => {
            "the computer it comes from is not paired with this one as your own. To have it, pair the two as your own computers and bring the agent over again"
        }
    };
    Signer::NotOwn(why.to_string())
}

/// [`signer`] for an archive with `signature`.
pub(super) async fn signer_of(state: &AppState, signature: &SignatureState) -> Signer {
    match signature {
        SignatureState::Valid { public_key } => signer(state, public_key).await,
        SignatureState::Unsigned => Signer::NotOwn("the archive is not signed, so nothing says which computer it comes from".to_string()),
        SignatureState::Invalid => Signer::NotOwn("the archive's signature does not verify".to_string()),
    }
}

/// Whether the archive holds a running summary that could go beside a conversation.
pub(super) fn carried(loaded: &Loaded) -> bool {
    loaded.manifest.part(place::SUMMARY_PART).is_some()
}

/// Puts the answer in the plan. A summary that is left out is said in one line.
pub(super) fn settle(plan: &mut Plan, loaded: &Loaded, signer: Signer) {
    match signer {
        _ if !carried(loaded) => {}
        Signer::Own => plan.takes_summary = true,
        Signer::NotOwn(why) => plan.warnings.push(format!("its running summary was left out: {why}")),
    }
}
