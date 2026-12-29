// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! Runs once before this test program's tests, while it has one thread: see `test_support::use_an_own_agentmux_folder`.

#[ctor::ctor(unsafe)]
fn use_an_own_agentmux_folder() {
    agentmux_srv_core::test_support::use_an_own_agentmux_folder();
}
