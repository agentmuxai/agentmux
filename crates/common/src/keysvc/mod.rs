// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The parts of the Windows Vault key service that need no Windows (docs/specs/SPEC_WINDOWS_VAULT_KEY_ONLY_AGENTMUX_CAN_UNLOCK_2026_12_17.md):
//! the messages the server and the service exchange and how they are framed, the file the service keeps a wrapped key in,
//! the versions its floor compares, and the decision whether a caller may have the key. All pure: nothing here reads a
//! process, a file or the machine, so every rule is tested the same on every platform. The service reads the facts about a
//! caller from Windows and asks [`policy::decide`]; the server's client and the service share [`protocol`].

pub mod blob;
pub mod client;
pub mod policy;
pub mod protocol;
pub mod registry;
pub mod version;
