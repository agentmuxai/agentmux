// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Warp adapter (a terminal app written in Rust, drawn on the GPU, with built-in agents). It is compared like with like against
// AgentMux's window: first window, first content, first echoed input, and the memory of the whole tree with no agent started. No model
// is involved at this stage, so there is no mock endpoint; sessions are a later stage.
//
// What its documentation and source say (read 2026-12-09, not run): a per-user installer puts `warp.exe` in
// `%LOCALAPPDATA%\Programs\Warp` (to be checked on the host); its first start shows an onboarding with a sign-in that can be skipped,
// which a person answers once before the lab; its analytics and crash reports are switched off by hand in Settings, Privacy (there is
// no environment switch, and the harness does not write its settings file); it takes a single-instance lock, checks for an update on
// its own and cannot be told not to (a network check inside every launch); with its window closed it does not necessarily leave, so
// the run ends the whole tree. Its shell and the console host it starts are its descendants, which the descendant rule counts. It draws
// with the GPU, so a machine without one may show no window or a blank one: that is then the result for Warp, not a harness fault.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 2, 3, 4.2.

import { createInstalledAppAdapter, macProgramFor, windowsCandidatesFor } from "./installed-app.mjs";

/** `env` is empty on purpose: Warp has no environment switch for its telemetry, so a person turns it off once, by hand. The macOS program name is from its bundle layout and is not checked on a Mac yet. */
const SPEC = { id: "warp", name: "Warp", windows: { folder: "Warp", program: "warp.exe" }, macProgram: "stable", env: {} };

/** Where a per-user install on Windows puts the program, then a machine-wide one; the first that exists is used. */
export const windowsCandidates = (env) => windowsCandidatesFor(SPEC, env);

/** The program inside a macOS app folder. */
export const macProgram = (app) => macProgramFor(SPEC, app);

/** `ctx` and `deps` as in `installed-app.mjs`. */
export const createWarpAdapter = (deps = {}) => createInstalledAppAdapter(SPEC, deps);

export default createWarpAdapter();
