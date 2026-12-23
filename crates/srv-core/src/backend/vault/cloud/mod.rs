// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A Vault's copy in AgentMux Cloud, as this machine writes and reads it: the encoding that is signed and hashed, the
//! signed documents, and the framing of a sealed part. Nothing here talks to a network, and nothing here holds a key
//! that opens a record.

pub mod canon;
pub mod chain;
pub mod ids;
pub mod part;
pub mod request;
pub mod wire;

#[cfg(test)]
mod chain_tests;
#[cfg(test)]
mod tests;
