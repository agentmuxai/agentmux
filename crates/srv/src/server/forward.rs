// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The two types a forwarding attempt is made of, split out of `reactive.rs` so the dispatcher stays
//! under the file-size ratchet: one forward candidate, and what an attempt concluded.

/// One forward candidate: where to POST, how to authenticate, and what the
/// echoed marker should claim about the hop if it lands.
pub(super) struct ForwardPeer<'a> {
    /// Base URL of the peer srv (no path), e.g. `http://127.0.0.1:1234`.
    pub url: &'a str,
    /// `X-AuthKey` value; skipped entirely when empty.
    pub auth_key: &'a str,
    /// Which tier resolved this candidate. It says whether this is a LAN peer (`is_lan_forward_kind`) and whether that
    /// peer is another person's computer (`person_send::KIND`); else it is a log field.
    pub kind: &'a str,
    /// Channel the candidate came from, for the cross-channel registry tier.
    /// `None` where the notion doesn't apply.
    pub channel: Option<&'a str>,
    pub trust: super::jekt_echo::EchoTrust<'a>,
}

/// What one forward attempt concluded. The distinction that matters is
/// [`Stale`](ForwardOutcome::Stale) vs
/// [`Inconclusive`](ForwardOutcome::Inconclusive): only the former is evidence
/// about the *candidate*, and only the former may drive an eviction.
pub(super) enum ForwardOutcome {
    /// The peer delivered it. The sender echo has already been emitted; the
    /// caller should return this body verbatim.
    Delivered(serde_json::Value),
    /// The peer answered without delivering (`success` was not `true`), or was
    /// unreachable at the transport level. Both are consistent with a registry
    /// entry or discovery-cache entry pointing at something that is no longer
    /// there — but neither *proves* it (a startup race looks identical), so
    /// each tier applies its own eviction policy on top of this.
    Stale,
    /// Something failed that says nothing about whether the candidate is
    /// alive — a non-2xx status, or a body that wasn't JSON. **Never evict on
    /// this**; fall through to the next candidate/tier and leave the entry be.
    Inconclusive,
    /// The peer refused the jekt's files for a reason no other candidate
    /// would change (`jekt_files::refused`): end the search with its answer.
    Refused(serde_json::Value),
    /// The request went out and no answer came in time (a peer that polls fine but does not take the message).
    NoAnswer,
}
