// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A Vault's copy in AgentMux Cloud, as this machine writes and reads it: the encoding that is signed and hashed, the
//! signed documents, the sealed records, the framing of a sealed part and the calls to the service. Only [`client`] talks
//! to a network and only [`store`] keeps anything: elsewhere the caller hands in the keys a record is sealed and opened with.

pub mod canon;
pub mod chain;
pub mod client;
pub mod ids;
pub mod keys;
pub mod part;
pub mod push;
pub mod record;
pub mod request;
pub mod store;
pub mod wire;

#[cfg(test)]
mod chain_tests;
#[cfg(test)]
mod tests;
