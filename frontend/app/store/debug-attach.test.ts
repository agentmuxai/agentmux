// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, describe, expect, it, vi } from "vitest";
import { minutesLeft, parseState } from "./debug-attach";

describe("the attach state the window keeps", () => {
    it("reads the leases srv answers, and nothing else", () => {
        const s = parseState({ ok: true, attached: true, leases: [{ agent: "Agent One", levels: ["observe"], seconds_left: 90, reason: "task 5" }] }, 1000);
        expect(s).toEqual({ leases: [{ agent: "Agent One", levels: ["observe"], seconds_left: 90 }], readAt: 1000 });
    });

    it("takes an answer of another shape for nobody attached", () => {
        expect(parseState(null, 5).leases).toEqual([]);
        expect(parseState({ leases: "x" }, 5).leases).toEqual([]);
        expect(parseState({ leases: [null, 3] }, 5).leases).toEqual([]);
    });

    it("counts the minutes left down from when it was read, rounded up", () => {
        const lease = { agent: "a", levels: [], seconds_left: 125 };
        expect(minutesLeft(lease, 0, 0)).toBe(3);
        expect(minutesLeft(lease, 0, 70_000)).toBe(1);
        expect(minutesLeft(lease, 0, 125_000)).toBe(0);
        expect(minutesLeft(lease, 0, 500_000)).toBe(0);
    });
});

describe("when the window reads who is attached", () => {
    afterEach(() => {
        vi.useRealTimers();
        vi.unstubAllGlobals();
        vi.resetModules();
        vi.doUnmock("@/app/store/mps");
    });

    async function started() {
        const handlers: Record<string, () => void> = {};
        vi.resetModules();
        vi.doMock("@/app/store/mps", () => ({ onMuxEvent: (name: string, h: () => void) => void (handlers[name] = h) }));
        const answers = [{ leases: [] }, { leases: [{ agent: "Agent One", levels: ["observe"], seconds_left: 600 }] }];
        let calls = 0;
        vi.stubGlobal("fetch", async () => ({ ok: true, json: async () => answers[Math.min(calls++, answers.length - 1)] }));
        const mod = await import("./debug-attach");
        mod.startDebugAttach();
        await vi.waitFor(() => expect(calls).toBe(1));
        return { mod, handlers, calls: () => calls };
    }

    it("reads again when srv says the set changed, not on a short timer", async () => {
        vi.useFakeTimers({ toFake: ["setInterval", "clearInterval"] });
        const { mod, handlers, calls } = await started();
        expect(Object.keys(handlers)).toEqual(["debug:attach:changed"]);
        expect(mod.debugAttach().leases).toEqual([]);
        // The old 4 s poll is gone: a few of them pass and nothing is read.
        vi.advanceTimersByTime(12_000);
        expect(calls()).toBe(1);
        handlers["debug:attach:changed"]();
        await vi.waitFor(() => expect(mod.debugAttach().leases.map((l) => l.agent)).toEqual(["Agent One"]));
        expect(calls()).toBe(2);
    });
});
