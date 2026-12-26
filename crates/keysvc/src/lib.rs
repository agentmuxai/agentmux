// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The Windows Vault key service (docs/specs/SPEC_WINDOWS_VAULT_KEY_ONLY_AGENTMUX_CAN_UNLOCK_2026_12_17.md): what it
//! answers to each request, where it keeps a user's wrapped key, and how the key is wrapped. The pieces that need no
//! Windows ([`acl`], [`handler`], [`store`], [`wrap`]) are tested on every platform; [`machine`], [`service`] and the pipe are the Windows part.

pub mod acl;
#[cfg(windows)]
mod authenticode;
#[cfg(windows)]
mod caller;
#[cfg(windows)]
mod fileinfo;
#[cfg(windows)]
mod handle;
pub mod handler;
#[cfg(windows)]
pub mod machine;
#[cfg(windows)]
mod mitigations;
pub mod paths;
#[cfg(windows)]
mod pipe;
#[cfg(windows)]
mod process;
#[cfg(windows)]
mod register;
#[cfg(windows)]
pub mod service;
pub mod store;
pub mod wrap;

// This test binary must hold this checkout's code, not another clone's from
// a shared target directory (`agentmux_common::checkout`).
#[cfg(test)]
agentmux_common::checkout_guard!();
