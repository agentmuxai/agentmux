// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Wave Terminal adapter (an Electron terminal app over a Go server, `wavesrv`, which it starts as its child). Read from its source at
// v0.14.5 and tried on Windows: the per-user installer puts `Wave.exe` in `%LOCALAPPDATA%\Programs\waveterm`; its settings and data
// follow WAVETERM_CONFIG_HOME and WAVETERM_DATA_HOME; it asks before it quits unless WAVETERM_NOCONFIRMQUIT is set, which would
// leave it running at the end of a run. Its other settings, telemetry and update checks included, are left as they come.
// Its first start shows a welcome screen that must be answered once before a terminal can be typed into.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 2, 3, 4.2.

import { createInstalledAppAdapter, macProgramFor, windowsCandidatesFor } from "./installed-app.mjs";

const SPEC = { id: "wave", name: "Wave Terminal", windows: { folder: "waveterm", program: "Wave.exe" }, macProgram: "Wave", env: { WAVETERM_NOCONFIRMQUIT: "1" } };

/** Where a per-user install on Windows puts the program, then a machine-wide one; the first that exists is used. */
export const windowsCandidates = (env) => windowsCandidatesFor(SPEC, env);

/** The program inside a macOS app folder. */
export const macProgram = (app) => macProgramFor(SPEC, app);

/** `ctx` and `deps` as in `installed-app.mjs`. */
export const createWaveAdapter = (deps = {}) => createInstalledAppAdapter(SPEC, deps);

export default createWaveAdapter();
