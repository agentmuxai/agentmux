// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Starts a command-line product inside a pseudo-terminal (macOS and Linux) through `pty/ptyrun.py` and gives back its terminal
// (core/terminal.mjs). The command's time zero is the moment the helper forked it, so the helper's own start-up is never in a marker.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.

import { dirname, join } from "node:path";
import { fileURLToPath } from "node:url";
import { createTerminal } from "../core/terminal.mjs";
import { startLineHelper } from "./watcher.mjs";

const here = dirname(fileURLToPath(import.meta.url));
const PTYRUN = join(here, "pty", "ptyrun.py");

/**
 * Runs `exe args` in a terminal of `rows` x `cols` with `env`, in `cwd`. Resolves with `{ pid, startedAt, terminal }` when the
 * command has been forked (`pid` is the command's own, `startedAt` the fork time on the system clock), or rejects with what the
 * helper said when it could not start. `start(file, args, options)` is the helper starter, replaced in tests.
 */
export async function spawnTerminal({ exe, args = [], cwd, env, rows = 40, cols = 120, now, sleep, start = startLineHelper, python = "python3", timeoutMs = 20000 }) {
    const helper = start(python, [PTYRUN, ...(cwd ? ["--cwd", cwd] : []), "--rows", String(rows), "--cols", String(cols), "--", exe, ...args], { stdin: true, env });
    const terminal = createTerminal({ now, sleep, send: (m) => helper.write(JSON.stringify(m)), onClose: () => helper.stop() });
    let started = null;
    helper.onLine((line) => {
        let e;
        try {
            e = JSON.parse(line);
        } catch {
            return; // noise
        }
        if (e.event === "started") started = e;
        terminal.feed(e);
    });
    const end = now() + timeoutMs;
    while (started == null) {
        if (terminal.exited) {
            helper.stop();
            throw new Error(`the command did not start: ${terminal.exited.error || `the helper ended with code ${terminal.exited.code}`}`);
        }
        if (now() >= end) {
            helper.stop();
            throw new Error(`the command did not start within ${timeoutMs / 1000} s`);
        }
        await sleep(5);
    }
    return { pid: started.pid, startedAt: started.t, terminal };
}
