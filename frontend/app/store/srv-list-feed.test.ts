// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import { followSrvList } from "./srv-list-feed";

/** A fetch whose answer the test gives when it chooses. */
function pending<A>() {
    let resolve!: (a: A) => void;
    let reject!: (e: unknown) => void;
    const promise = new Promise<A>((res, rej) => {
        resolve = res;
        reject = rej;
    });
    return { promise, resolve, reject };
}

const settled = () => new Promise((r) => setTimeout(r, 0));

describe("followSrvList", () => {
    afterEach(() => vi.restoreAllMocks());

    it("takes the first fetch's answer when no event came first", async () => {
        const taken: string[][] = [];
        const first = pending<{ asks: string[] }>();
        followSrvList({ name: "asks", subscribe: () => {}, fetch: () => first.promise, take: (a) => taken.push(a.asks) });
        expect(taken).toEqual([]);
        first.resolve({ asks: ["a"] });
        await settled();
        expect(taken).toEqual([["a"]]);
    });

    // The stale case: srv sent the list (an event) while the first fetch was still on its way. The fetch was
    // answered before that change, so taking it would put back what the event just replaced.
    it("drops the first fetch's answer once an event has arrived, however late the fetch resolves", async () => {
        const taken: string[][] = [];
        const first = pending<{ asks: string[] }>();
        let send!: (a: { asks: string[] }) => void;
        followSrvList({ name: "asks", subscribe: (on) => (send = on), fetch: () => first.promise, take: (a) => taken.push(a.asks) });
        send({ asks: ["new"] });
        first.resolve({ asks: ["old"] });
        await settled();
        expect(taken).toEqual([["new"]]);
        // An event that empties the list is an event too.
        send({ asks: [] });
        expect(taken).toEqual([["new"], []]);
    });

    it("takes every event after the fetch, in order", async () => {
        const taken: string[][] = [];
        let send!: (a: { asks: string[] }) => void;
        followSrvList({ name: "asks", subscribe: (on) => (send = on), fetch: async () => ({ asks: ["a"] }), take: (a) => taken.push(a.asks) });
        await settled();
        send({ asks: ["a", "b"] });
        send({ asks: ["b"] });
        expect(taken).toEqual([["a"], ["a", "b"], ["b"]]);
    });

    it("subscribes before it fetches, so no change between the two is missed", () => {
        const order: string[] = [];
        followSrvList({
            name: "asks",
            subscribe: () => void order.push("subscribe"),
            fetch: () => {
                order.push("fetch");
                return new Promise(() => {});
            },
            take: () => {},
        });
        expect(order).toEqual(["subscribe", "fetch"]);
    });

    it("logs a failed first fetch under the feed's name and keeps following events", async () => {
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        const taken: string[][] = [];
        let send!: (a: { asks: string[] }) => void;
        const first = pending<{ asks: string[] }>();
        followSrvList({ name: "pin asks", subscribe: (on) => (send = on), fetch: () => first.promise, take: (a) => taken.push(a.asks) });
        first.reject(new Error("srv is away"));
        await settled();
        expect(log).toHaveBeenCalledWith("pin asks: could not load them", expect.any(Error));
        send({ asks: ["a"] });
        expect(taken).toEqual([["a"]]);
    });
});
