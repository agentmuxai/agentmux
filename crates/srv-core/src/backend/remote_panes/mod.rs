// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Remote panes, the viewing side
//! (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md, phase 2): this computer
//! pairs with another one as a computer, to watch its agents and, when that computer's person allows it, send to
//! them.
//!
//! - The pairing is kept in Tower's paired-computer store (`tower::peers`), marked as a computer's: the host's
//!   address, port and certificate fingerprint on disk, its token and this computer's signing key ([`key`]) in the
//!   secret store.
//! - [`host`] is the connection: pinned TLS, the token, and a signature on every read of a conversation and every
//!   send.

pub mod host;
pub mod key;
