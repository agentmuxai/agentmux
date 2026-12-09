// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Emdash adapter (an open-source Electron desktop app that runs coding agents in parallel, in separate work trees). It is compared
// like with like against AgentMux's window: first window, first content, first echoed input, and the memory of the whole tree with no
// agent started. No model is involved at this stage, so there is no mock endpoint; sessions are a later stage.
//
// What its source says (read 2026-12-09, not run): a per-user installer puts `Emdash.exe` in `%LOCALAPPDATA%\Programs\Emdash` (the
// builder's default, to be checked on the host); its profile is `%APPDATA%\emdash`; the first start shows an onboarding (a GitHub
// sign-in step that can be skipped, then a welcome screen with a button), which a person answers once before the lab and which then
// does not return; telemetry goes off with `TELEMETRY_ENABLED=false`; a packaged build checks for an update 30 seconds after the
// start and cannot be told not to; it takes a single-instance lock and, with its window closed, may stay in the tray, so the run ends
// the whole tree. The main program starts a dozen worker processes of its own executable, which the descendant rule counts.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md sections 2, 3, 4.2.

import { createInstalledAppAdapter, macProgramFor, windowsCandidatesFor } from "./installed-app.mjs";

const SPEC = { id: "emdash", name: "Emdash", windows: { folder: "Emdash", program: "Emdash.exe" }, macProgram: "Emdash", env: { TELEMETRY_ENABLED: "false" } };

/** Where a per-user install on Windows puts the program, then a machine-wide one; the first that exists is used. */
export const windowsCandidates = (env) => windowsCandidatesFor(SPEC, env);

/** The program inside a macOS app folder. */
export const macProgram = (app) => macProgramFor(SPEC, app);

/** `ctx` and `deps` as in `installed-app.mjs`. */
export const createEmdashAdapter = (deps = {}) => createInstalledAppAdapter(SPEC, deps);

export default createEmdashAdapter();
