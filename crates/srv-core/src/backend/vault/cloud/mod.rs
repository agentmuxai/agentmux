// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
//! A Vault's copy in AgentMux Cloud, as this machine writes and reads it: the encoding that is signed and hashed, the
//! signed documents, the sealed records, the framing of a sealed part, the reading and writing of a copy and the
//! calls to the service. Only [`client`] talks to a network and only [`store`] keeps anything about a copy. A record is sealed with
//! keys the caller hands in; [`read`] opens this machine's own copy of them from the member list it has checked. [`run`] puts
//! these together for one Vault, out of the records [`local`] reads from its log, and [`asked`] keeps what the person
//! asked of it and how that went.

pub mod asked;
pub mod canon;
pub mod chain;
pub mod client;
pub mod ids;
pub mod keys;
pub mod local;
pub mod part;
pub mod push;
pub mod read;
pub mod record;
pub mod request;
pub mod run;
pub mod store;
pub mod wire;
pub mod write;

#[cfg(test)]
mod chain_tests;
#[cfg(test)]
mod read_tests;
#[cfg(test)]
mod tests;
