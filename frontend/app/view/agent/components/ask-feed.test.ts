// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { describe, expect, it, vi } from "vitest";
import { createAskFeed, createCardAnswer } from "./ask-feed";

interface Ask {
    id: string;
    pane: string;
}
type Answer = { asks: Ask[] };

const settled = () => new Promise((r) => setTimeout(r, 0));

/** A feed over a fake srv: the test sends events and resolves the first fetch when it chooses. */
function feed(opts: { moves?: boolean } = {}) {
    const onScreen = new Map<string, string>(); // card -> pane
    const closed: string[] = [];
    let cards = 0;
    let send!: (a: Answer) => void;
    let resolveFetch!: (a: Answer) => void;
    const subscribe = vi.fn((on: (a: Answer) => void) => void (send = on));
    const fetch = vi.fn(() => new Promise<Answer>((res) => (resolveFetch = res)));
    const f = createAskFeed<Ask, Answer>({
        name: "test asks",
        subscribe,
        fetch,
        listOf: (a) => a.asks,
        keyOf: (a) => a.id,
        placeOf: opts.moves ? (a) => a.pane : undefined,
        show: (a) => {
            const card = `${a.id}#${++cards}`;
            onScreen.set(card, a.pane);
            return {
                close: () => {
                    onScreen.delete(card);
                    closed.push(card);
                },
            };
        },
    });
    return { f, onScreen, closed, subscribe, fetch, send: (a: Answer) => send(a), resolveFetch: (a: Answer) => resolveFetch(a) };
}

describe("createAskFeed", () => {
    it("shows nothing before it is started, then one card per ask of the first fetch", async () => {
        const t = feed();
        expect(t.subscribe).not.toHaveBeenCalled();
        t.f.start();
        t.resolveFetch({ asks: [{ id: "a", pane: "p1" }, { id: "b", pane: "p2" }] });
        await settled();
        expect([...t.onScreen]).toEqual([["a#1", "p1"], ["b#2", "p2"]]);
    });

    // The stale case: the event arrives while the first fetch is still on its way.
    it("keeps the event's asks when the first fetch resolves after it, and shows nothing the fetch alone had", async () => {
        const t = feed();
        t.f.start();
        t.send({ asks: [{ id: "new", pane: "p1" }] });
        t.resolveFetch({ asks: [{ id: "old", pane: "p1" }] });
        await settled();
        expect([...t.onScreen.keys()]).toEqual(["new#1"]);
        expect(t.closed).toEqual([]);
    });

    it("closes the card of an ask srv's list no longer has, and leaves the others as they are", async () => {
        const t = feed();
        t.f.start();
        t.send({ asks: [{ id: "a", pane: "p1" }, { id: "b", pane: "p1" }] });
        t.send({ asks: [{ id: "b", pane: "p1" }] });
        expect(t.closed).toEqual(["a#1"]);
        expect([...t.onScreen.keys()]).toEqual(["b#2"]);
        // The same list again shows no second card.
        t.send({ asks: [{ id: "b", pane: "p1" }] });
        expect([...t.onScreen.keys()]).toEqual(["b#2"]);
    });

    it("moves an ask's card when its place changes, for a feed whose asks can move", () => {
        const t = feed({ moves: true });
        t.f.start();
        t.send({ asks: [{ id: "a", pane: "p1" }] });
        t.send({ asks: [{ id: "a", pane: "p2" }] });
        expect(t.closed).toEqual(["a#1"]);
        expect([...t.onScreen]).toEqual([["a#2", "p2"]]);
    });

    it("leaves the card where it is when its place changes, for a feed whose asks never move", () => {
        const t = feed();
        t.f.start();
        t.send({ asks: [{ id: "a", pane: "p1" }] });
        t.send({ asks: [{ id: "a", pane: "p2" }] });
        expect(t.closed).toEqual([]);
        expect([...t.onScreen]).toEqual([["a#1", "p1"]]);
    });

    it("asks srv again when an answer fails: the card of an ask srv no longer has goes, and the failure is still told", async () => {
        const t = feed();
        t.f.start();
        t.send({ asks: [{ id: "a", pane: "p1" }, { id: "b", pane: "p1" }] });
        const failed = t.f.answer(() => Promise.reject(new Error("already answered")));
        await expect(failed).rejects.toThrow("already answered");
        expect(t.fetch).toHaveBeenCalledTimes(2);
        t.resolveFetch({ asks: [{ id: "b", pane: "p1" }] });
        await settled();
        expect(t.closed).toEqual(["a#1"]);
        // One that goes through asks nothing.
        await t.f.answer(async () => {});
        expect(t.fetch).toHaveBeenCalledTimes(2);
    });

    it("subscribes and fetches once, however often it is started", () => {
        const t = feed();
        t.f.start();
        t.f.start();
        expect(t.subscribe).toHaveBeenCalledTimes(1);
        expect(t.fetch).toHaveBeenCalledTimes(1);
    });
});

describe("createCardAnswer", () => {
    it("is busy while the answer is sent, then closes the card", async () => {
        const close = vi.fn();
        const a = createCardAnswer(close);
        let done!: () => void;
        const sent = a.answer(() => new Promise<void>((res) => (done = res)));
        expect(a.busy()).toBe(true);
        expect(close).not.toHaveBeenCalled();
        done();
        await sent;
        expect(close).toHaveBeenCalledTimes(1);
        expect(a.error()).toBeNull();
    });

    it("keeps the card and says why when the answer failed, and can be answered again", async () => {
        const close = vi.fn();
        const a = createCardAnswer(close);
        await a.answer(() => Promise.reject(new Error("srv refused")));
        expect(close).not.toHaveBeenCalled();
        expect(a.busy()).toBe(false);
        expect(a.error()).toBe("srv refused");
        await a.answer(async () => {});
        expect(a.error()).toBeNull();
        expect(close).toHaveBeenCalledTimes(1);
    });
});
