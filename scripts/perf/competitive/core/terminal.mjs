// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A command-line product seen through its terminal. The pseudo-terminal helper reports each piece of output with the time it
// arrived; this keeps them, strips the control sequences, and answers "when did the screen first show this" for the markers of a
// command-line launch: T1 the first output byte, T2 the prompt ready, T3 the first streamed token of the reply, T4 the reply
// complete. Text is compared with all white space removed, because a terminal draws a space as a cursor move.
// Spec: docs/specs/SPEC_COMPETITIVE_BENCHMARK_MEMORY_AND_LOAD_TIME_2026_12_07.md section 4.1.

// CSI (cursor moves, colours), OSC (titles), character-set selects and the two-byte escapes.
const CONTROL = /\u001b\[[0-?]*[ -/]*[@-~]|\u001b\][^\u0007\u001b]*(?:\u0007|\u001b\\)|\u001b[()][A-Z0-9]|\u001b[=>78]/g;

/** The text without control sequences; a cursor-forward move becomes a space so words stay apart. */
export function stripControl(text) {
    return String(text)
        .replace(/\u001b\[\d*C/g, " ")
        .replace(CONTROL, "")
        .replace(/\r(?!\n)/g, "\n");
}

/** The text as the markers compare it: no control sequences and no white space at all. */
export function squash(text) {
    return stripControl(text).replace(/\s+/g, "");
}

/**
 * The terminal of one launched command. `feed(event)` takes the helper's events ({ event: "started" | "output" | "exit", t, ... });
 * `write` and `quit` send keystrokes and a hang-up through `send`. `now` and `sleep` are the driver's clock.
 */
export function createTerminal({ send = () => {}, now = () => Date.now(), sleep = (ms) => new Promise((r) => setTimeout(r, ms)), onClose = () => {} } = {}) {
    const chunks = [];
    let squashed = "";
    const ends = []; // where each chunk ends in `squashed`
    const state = { pid: null, exit: null, firstOutputAt: null };

    const terminal = {
        get pid() {
            return state.pid;
        },
        get exited() {
            return state.exit;
        },
        get firstOutputAt() {
            return state.firstOutputAt;
        },
        /** Everything the command has written so far, as text without control sequences. */
        text: () => stripControl(chunks.map((c) => c.text).join("")),
        /** The last `lines` non-empty lines of the screen text, for a picture-less record of what was there. */
        tail: (lines = 40) => terminal.text().split("\n").filter((l) => l.trim()).slice(-lines).join("\n"),
        feed(e) {
            if (e.event === "started") state.pid = e.pid;
            else if (e.event === "output") {
                if (state.firstOutputAt == null && e.data.length > 0) state.firstOutputAt = e.t;
                chunks.push({ t: e.t, text: e.data });
                squashed += squash(e.data);
                ends.push(squashed.length);
            } else if (e.event === "exit" && state.exit?.code == null) {
                // the helper's own exit line carries the command's code; the exit the driver adds when the helper process ends (no code) never replaces it
                state.exit = { t: e.t, code: e.code ?? null, error: e.error ?? null };
            }
        },
        write: (text) => send({ write: text }),
        quit: () => send({ quit: true }),
        close: () => onClose(),
        /**
         * The time of the first output of the command, or null at the timeout (or when it ended without writing).
         */
        async firstOutput(timeoutMs) {
            return poll(() => state.firstOutputAt, timeoutMs);
        },
        /**
         * The time, on the command's clock, at which the screen first showed text matching `pattern` (a RegExp or a string, compared
         * with white space removed, over everything written after `fromChunk`), or null at the timeout or when the command ended first.
         */
        async waitFor(pattern, { timeoutMs, from = 0 } = {}) {
            const test = typeof pattern === "string" ? (s) => s.includes(squash(pattern)) : (s) => pattern.test(s);
            const find = () => {
                const base = from > 0 ? (ends[from - 1] ?? 0) : 0;
                const seen = squashed.slice(base);
                if (!test(seen)) return null;
                // the first chunk after which it holds
                for (let i = from; i < ends.length; i++) if (test(squashed.slice(base, ends[i]))) return chunks[i].t;
                return chunks.at(-1)?.t ?? null;
            };
            return poll(find, timeoutMs);
        },
        /** How many chunks have arrived: the point a later `waitFor` can start from (after typing a prompt, for example). */
        mark: () => chunks.length,
    };

    async function poll(check, timeoutMs) {
        const end = now() + timeoutMs;
        for (;;) {
            const v = check();
            if (v != null) return v;
            if (state.exit && check() == null) return null;
            if (now() >= end) return null;
            await sleep(5);
        }
    }
    return terminal;
}
