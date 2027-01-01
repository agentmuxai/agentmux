// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! RPC communication layer: message routing and request/response engine.
//! Port of Go's pkg/wshutil/wshrouter.go and pkg/wshutil/wshrpc.go.

pub mod action_access;
pub mod action_commands;
pub mod action_record;
pub mod actor;
mod call_wait;
pub mod command_stats;
pub mod engine;
pub mod schema;
