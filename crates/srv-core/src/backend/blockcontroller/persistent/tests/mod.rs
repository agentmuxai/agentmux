// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Unit tests for `PersistentSubprocessController`, one file per former
//! inline `mod *_tests` block. Each file opens with `use super::super::*;`
//! — the controller module itself — so it sees exactly what the inline
//! module used to see via `use super::*;`, private items included.

mod continuation;
mod fresh_start_disclosure;
mod muxbus_registration;
mod classify_exit_line;
mod send_input;
mod resume_poison;
mod agent_id;
mod shutdown;
mod loop_stop;
mod cap_interrupt;
mod reopen_guard;
mod eager_resume;
mod immediate_delivery;
mod single_live_instance;
mod resume_gate;
mod cli_native;
mod turn_ledger;
mod login_failure;
mod killed_mid_turn;
mod system_notes;
mod message_origin;
mod device_send;
mod spawn_process;
mod stop_during_eager_gate;
mod people;
mod kept_messages;
