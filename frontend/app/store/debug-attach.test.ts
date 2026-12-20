// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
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
