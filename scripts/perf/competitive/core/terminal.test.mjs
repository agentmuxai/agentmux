// @vitest-environment node
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import { createTerminal, squash, stripControl } from "./terminal.mjs";

/** A terminal on a clock that moves when something sleeps; `out(t, text)` makes the command write at that time. */
function setup() {
    const state = { t: 0, sent: [] };
    const term = createTerminal({ now: () => state.t, sleep: async (ms) => (state.t += ms), send: (m) => state.sent.push(m) });
    return { term, state, out: (t, data) => term.feed({ event: "output", t, data }) };
}

describe("control sequences", () => {
    it("are removed, a cursor move forward is a space, and a carriage return alone starts a new line", () => {
        expect(stripControl("\u001b[1mFrame\u001b[22m\u001b[1Cwindow\u001b]0;title\u0007\u001b[?2004h")).toBe("Frame window");
        expect(stripControl("a\rb\r\nc")).toBe("a\nb\r\nc");
        expect(squash("\u001b[2KFrame   window\r\nprocess")).toBe("Framewindowprocess");
    });
});

describe("the terminal", () => {
    it("keeps the first output time and the text, and says what the command did last", () => {
        const { term, out } = setup();
        expect(term.firstOutputAt).toBeNull();
        term.feed({ event: "started", t: 1, pid: 77 });
        out(10, "\u001b[?25lhello ");
        out(20, "world\r\n");
        expect(term.pid).toBe(77);
        expect(term.firstOutputAt).toBe(10);
        expect(term.text()).toBe("hello world\r\n");
        expect(term.tail(1)).toBe("hello world\r");
        term.feed({ event: "exit", t: 30, code: 129 });
        expect(term.exited).toEqual({ t: 30, code: 129, error: null });
    });
    it("keeps the command's own exit code when the driver reports the helper's end after it", () => {
        const { term } = setup();
        term.feed({ event: "exit", t: 30, code: 3 });
        term.feed({ event: "exit", t: null, error: "" });
        expect(term.exited).toEqual({ t: 30, code: 3, error: null });
        const other = setup();
        other.term.feed({ event: "exit", t: null, error: "no command" });
        other.term.feed({ event: "exit", t: 40, code: 2 });
        expect(other.term.exited).toMatchObject({ t: 40, code: 2 });
    });
    it("gives the time of the output after which a pattern first held, even when it is split across chunks and cursor moves", async () => {
        const { term, out, state } = setup();
        out(100, "Claude\u001b[1CCode v2.1");
        out(200, "\n\u001b[2K> ");
        out(300, "more");
        expect(await term.waitFor(/ClaudeCodev2\.1/, { timeoutMs: 1000 })).toBe(100);
        expect(await term.waitFor(/ClaudeCodev2\.1\n?>/, { timeoutMs: 1000 })).toBe(200);
        expect(await term.waitFor("claude code", { timeoutMs: 50 })).toBeNull(); // a string is compared as written, case included
        expect(await term.waitFor("Claude Code", { timeoutMs: 50 })).toBe(100);
        expect(state.t).toBeGreaterThan(0);
    });
    it("waits for output that arrives later, and gives null at the timeout", async () => {
        const { term, out, state } = setup();
        const wait = term.waitFor("ready", { timeoutMs: 500 });
        setTimeout(() => out(400, "re"), 0);
        expect(await wait).toBeNull();
        expect(state.t).toBeGreaterThanOrEqual(500);
    });
    it("searches only what came after a mark, so a word typed into the prompt is not taken for the reply", async () => {
        const { term, out } = setup();
        out(10, "say hi");
        const m = term.mark();
        expect(await term.waitFor("hi", { timeoutMs: 20 })).toBe(10);
        expect(await term.waitFor("hi", { timeoutMs: 20, from: m })).toBeNull();
        out(50, "Frame window");
        expect(await term.waitFor("Framewindow", { timeoutMs: 20, from: m })).toBe(50);
    });
    it("stops waiting when the command ended and the text never came", async () => {
        const { term, state } = setup();
        term.feed({ event: "exit", t: 5, code: 1 });
        expect(await term.waitFor("never", { timeoutMs: 10_000 })).toBeNull();
        expect(await term.firstOutput(10_000)).toBeNull();
        expect(state.t).toBe(0);
    });
    it("sends keystrokes and the hang-up through the helper", () => {
        const { term, state } = setup();
        term.write("say hi\r");
        term.quit();
        expect(state.sent).toEqual([{ write: "say hi\r" }, { quit: true }]);
    });
});
