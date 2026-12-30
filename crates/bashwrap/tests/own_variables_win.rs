// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

//! The real program, on Windows: a command sees the variables the wrapper was started with, not the ones saved in the
//! registry (`child_env.rs`). Every Windows saves `PROCESSOR_REVISION` for the machine, so the test only has to start the
//! wrapper with another value of it: nothing is written to the registry.

#![cfg(windows)]

// This binary must hold this checkout's code (`agentmux_common::checkout`).
agentmux_common::checkout_guard!();

mod own_files;

use agentmux_common::win32::NoWindow;

#[test]
fn a_command_gets_the_wrappers_own_variables() {
    let b64 = {
        use base64::engine::general_purpose::URL_SAFE_NO_PAD;
        use base64::Engine as _;
        URL_SAFE_NO_PAD.encode("echo \"rev=$PROCESSOR_REVISION name=$AGENTMUX_AGENT_ID pager=$PAGER\"; command -v grep")
    };
    let mut cmd = std::process::Command::new(env!("CARGO_BIN_EXE_agentmux-bashwrap"));
    cmd.envs(own_files::vars())
        .args(["exec", "--tool-id=test-own-variables", &format!("--b64-cmd={b64}")])
        .env("PROCESSOR_REVISION", "this-agents-own")
        .env("AGENTMUX_AGENT_ID", "this-agent")
        .env("PAGER", "less")
        .no_window();
    let out = cmd.output().expect("run the real agentmux-bashwrap binary");
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.contains("rev=this-agents-own name=this-agent"), "{text}");
    assert!(text.contains("pager=cat"), "what the wrapper sets on purpose stays: {text}");
    assert!(text.contains("/grep"), "the coreutils are still on PATH: {text}");
    own_files::assert_used();
}
