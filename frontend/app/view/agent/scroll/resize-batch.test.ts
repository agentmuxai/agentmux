// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { census, startCensus } from "@/perf/census";
import { joinResizeBatch, resetResizeBatchForTests } from "./resize-batch";

/** A ResizeObserver whose rounds the test delivers by hand, with the entries it chooses. */
let created: FakeRO[] = [];
class FakeRO {
    observed = new Set<Element>();
    constructor(readonly cb: (entries?: unknown[]) => void) {
        created.push(this);
    }
    observe(el: Element): void {
        this.observed.add(el);
    }
    unobserve(el: Element): void {
        this.observed.delete(el);
    }
    disconnect(): void {
        this.observed.clear();
    }
}
const deliver = (...targets: Element[]): void => created[0].cb(targets.map((target) => ({ target })));
const deliverNothing = (): void => created[0].cb();

beforeEach(() => {
    resetResizeBatchForTests();
    created = [];
    vi.stubGlobal("ResizeObserver", FakeRO);
});
afterEach(() => {
    vi.unstubAllGlobals();
});

/** A member that writes what it is told to into one shared log. */
function member(name: string, log: string[], opts: { fail?: "measure" | "apply" } = {}) {
    return {
        measure: () => {
            log.push(`measure ${name}`);
            if (opts.fail === "measure") throw new Error(`${name} cannot measure`);
            return name;
        },
        apply: (m: string) => {
            log.push(`apply ${m}`);
            if (opts.fail === "apply") throw new Error(`${name} cannot apply`);
        },
        after: (m: string) => log.push(`after ${m}`),
    };
}

describe("joinResizeBatch", () => {
    it("makes one observer for every member, and runs all the reads, then all the writes, then all the page updates", () => {
        const log: string[] = [];
        const els = ["a", "b", "c"].map(() => document.createElement("div"));
        ["a", "b", "c"].forEach((n, i) => joinResizeBatch(member(n, log))!.observe(els[i]));
        expect(created).toHaveLength(1);
        deliver(...els);
        expect(log).toEqual([
            "measure a", "measure b", "measure c",
            "apply a", "apply b", "apply c",
            "after a", "after b", "after c",
        ]);
    });

    it("runs only the members whose element was reported, and every member when no entries are given", () => {
        const log: string[] = [];
        const a = document.createElement("div");
        const b = document.createElement("div");
        joinResizeBatch(member("a", log))!.observe(a);
        joinResizeBatch(member("b", log))!.observe(b);
        deliver(b);
        expect(log).toEqual(["measure b", "apply b", "after b"]);
        log.length = 0;
        deliverNothing();
        expect(log.filter((l) => l.startsWith("measure"))).toEqual(["measure a", "measure b"]);
    });

    it("stops running a member that left, and stops observing what it observed", () => {
        const log: string[] = [];
        const el = document.createElement("div");
        const other = document.createElement("div");
        const m = joinResizeBatch(member("gone", log))!;
        m.observe(el);
        joinResizeBatch(member("stays", log))!.observe(other);
        m.disconnect();
        expect(created[0].observed.has(el)).toBe(false);
        deliver(el, other);
        expect(log).toEqual(["measure stays", "apply stays", "after stays"]);
    });

    it("lets one member's failure stop nobody else, and reports it on its own", () => {
        const thrown: unknown[] = [];
        vi.stubGlobal("queueMicrotask", (f: () => void) => {
            try {
                f();
            } catch (e) {
                thrown.push(e);
            }
        });
        const log: string[] = [];
        const els = [document.createElement("div"), document.createElement("div"), document.createElement("div")];
        joinResizeBatch(member("a", log, { fail: "measure" }))!.observe(els[0]);
        joinResizeBatch(member("b", log, { fail: "apply" }))!.observe(els[1]);
        joinResizeBatch(member("c", log))!.observe(els[2]);
        deliver(...els);
        // a never measured, so it neither applies nor reports; b failed its write but its page update still ran.
        expect(log).toEqual(["measure a", "measure b", "measure c", "apply b", "apply c", "after b", "after c"]);
        expect(thrown.map((e) => (e as Error).message)).toEqual(["a cannot measure", "b cannot apply"]);
    });

    it("starts again on a different ResizeObserver, and is undefined where there is none", () => {
        joinResizeBatch(member("a", []))!.observe(document.createElement("div"));
        class Other extends FakeRO {}
        vi.stubGlobal("ResizeObserver", Other);
        joinResizeBatch(member("b", []))!.observe(document.createElement("div"));
        expect(created).toHaveLength(2);
        vi.stubGlobal("ResizeObserver", undefined);
        expect(joinResizeBatch(member("c", []))).toBeUndefined();
    });

    it("counts its rounds and the members in them in the census, so a log shows how much one callback now does", () => {
        const stop = startCensus()!;
        const log: string[] = [];
        const els = [document.createElement("div"), document.createElement("div")];
        joinResizeBatch(member("a", log))!.observe(els[0]);
        joinResizeBatch(member("b", log))!.observe(els[1]);
        deliver(...els);
        deliver(els[0]);
        census()!.key();
        const line = census()!.flush(0)!;
        stop();
        expect(line).toMatch(/resize-batch members 3/);
        expect(line).toMatch(/resize-batch rounds 2/);
    });
});
