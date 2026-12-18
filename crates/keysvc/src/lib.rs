// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows Vault key service (docs/specs/SPEC_WINDOWS_VAULT_KEY_ONLY_AGENTMUX_CAN_UNLOCK_2026_12_17.md): what it
//! answers to each request, where it keeps a user's wrapped key, and how the key is wrapped. The pieces that need no
//! Windows ([`acl`], [`handler`], [`store`], [`wrap`]) are tested on every platform; [`machine`] is the Windows part.

pub mod acl;
pub mod handler;
#[cfg(windows)]
pub mod machine;
pub mod store;
pub mod wrap;
