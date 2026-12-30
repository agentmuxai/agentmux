// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import type { WaitingApp, WaitingPane } from "@/app/notification/waiting-for-you";
import type { AttentionItem } from "@/app/notification/attention-list";
import { ledTip, ledWaits, nextWait, otherWindowWaits } from "./waiting-led";

const pane = (blockId: string, since: number, what = "asks you a question"): WaitingPane => ({ blockId, what, since, kinds: ["own"] });
const app = (key: string, since: number): WaitingApp => ({ key, kind: "consent", what: "asks for your consent", since });
const who = (blockId: string) => ({ name: blockId === "b1" ? "Korp" : "Loap", color: "#fff", ...(blockId === "b1" ? { agentId: "korp" } : {}) });

describe("what the waiting LED lists", () => {
    it("puts the panes and the requests with no pane in one list, the one waiting longest first", () => {
        const waits = ledWaits([pane("b2", 30), pane("b1", 10)], [app("k1", 20)], who);
        expect(waits.map((w) => [w.name, w.since])).toEqual([["Korp", 10], ["AgentMux", 20], ["Loap", 30]]);
    });

    it("is empty while nothing waits, so the item is not shown", () => {
        expect(ledWaits([], [], who)).toEqual([]);
    });

    it("sends a pane's click to its pane and a request with no pane to where its kind is answered", () => {
        const [first, second] = ledWaits([pane("b1", 10)], [app("k1", 20)], who);
        expect(first.click).toMatchObject({ to: "pane", item: { blockId: "b1", name: "Korp", agentId: "korp" } });
        expect(second.click).toEqual({ to: "app", kind: "consent", key: "k1" });
    });
});

describe("the click", () => {
    const waits = ledWaits([pane("b1", 10), pane("b2", 20), pane("b3", 30)], [], who);

    it("goes to the oldest first, then each in turn, and round again", () => {
        const first = nextWait(waits, undefined)!;
        expect(first.key).toBe("pane:b1");
        const second = nextWait(waits, first.key)!;
        expect(second.key).toBe("pane:b2");
        const third = nextWait(waits, second.key)!;
        expect(third.key).toBe("pane:b3");
        expect(nextWait(waits, third.key)!.key).toBe("pane:b1");
    });

    it("starts again at the oldest when the one it went to was answered", () => {
        expect(nextWait(waits.slice(1), "pane:b1")!.key).toBe("pane:b2");
    });

    it("has nowhere to go with nothing waiting", () => {
        expect(nextWait([], undefined)).toBeUndefined();
    });
});

describe("the hover", () => {
    it("says how many wait and who, then how to use the click", () => {
        const tip = ledTip(ledWaits([pane("b1", 10), pane("b2", 20)], [], who));
        expect(tip).toBe("2 prompts wait for you\n\nKorp asks you a question\nLoap asks you a question\nClick to go to the one waiting longest; click again for the next");
    });

    it("says it in the singular for one", () => {
        expect(ledTip(ledWaits([pane("b1", 10)], [], who)).split("\n")[0]).toBe("1 prompt waits for you");
    });

    it("lists six at most, then says how many more", () => {
        const many = Array.from({ length: 9 }, (_, i) => pane(`b${i}`, i));
        const lines = ledTip(ledWaits(many, [], who)).split("\n");
        expect(lines).toHaveLength(1 + 1 + 6 + 1 + 1);
        expect(lines[8]).toBe("and 3 more");
    });
});

describe("the waits of other windows", () => {
    const item = (blockId: string, since: number, local = false): AttentionItem => ({ blockId, name: "Korp", what: "needs you", since, local });

    it("lists a pane only srv's rows report, a floating pane's or another window's, after this window's own", () => {
        const others = otherWindowWaits([pane("b1", 10)], [item("b1", 10, true), item("bf", 5)], [], who);
        expect(others.map((o) => o.blockId)).toEqual(["bf"]);
        const waits = ledWaits([pane("b1", 10)], [], who, others);
        expect(waits.map((w) => w.key)).toEqual(["pane:bf", "pane:b1"]);
        expect(waits[0].click).toMatchObject({ to: "pane", item: { blockId: "bf", local: false } });
    });

    it("lists a wait srv announced for another window, once, named by who owns the pane", () => {
        const e = { blockId: "b1", kind: "consent", what: "asks for your consent", since: 7 };
        const others = otherWindowWaits([], [item("b1", 9)], [e, { ...e, since: 8 }], who);
        expect(others).toHaveLength(1);
        const fromAnnouncement = otherWindowWaits([], [], [e], who);
        expect(fromAnnouncement).toMatchObject([{ blockId: "b1", name: "Korp", agentId: "korp", what: "asks for your consent", since: 7, local: false, kinds: ["consent"] }]);
    });

    it("shows the LED whenever any window's wait exists, and nothing when none does", () => {
        expect(ledWaits([], [], who, otherWindowWaits([], [], [], who))).toEqual([]);
        expect(ledWaits([], [], who, [item("bf", 5)])).toHaveLength(1);
    });
});
