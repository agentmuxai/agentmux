// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
// @vitest-environment jsdom

import { afterEach, describe, expect, it } from "vitest";
import { createStallWrites, describeStall, LEAD_MS, MIN_GAP_MS, pickTask, RETRY_MS, SAMPLE_MS, writesOf, type Write } from "./stall-writes";

afterEach(() => {
    document.body.innerHTML = "";
});

/** The records a change to the document makes. */
function recordsOf(change: () => void): MutationRecord[] {
    const o = new MutationObserver(() => {});
    o.observe(document.documentElement, { childList: true, attributes: true, characterData: true, subtree: true });
    change();
    const records = o.takeRecords();
    o.disconnect();
    return records;
}

describe("writesOf", () => {
    it("counts the elements a change adds and removes, and names attributes and texts without their values", () => {
        document.body.innerHTML = `<div class="pane"><span class="label">a</span><p class="old"><b>x</b></p></div>`;
        const pane = document.querySelector(".pane") as HTMLElement;
        const writes = writesOf(
            recordsOf(() => {
                const row = document.createElement("div");
                row.className = "agent-document-row";
                row.innerHTML = "<p><code>secret text</code></p>";
                pane.appendChild(row);
                pane.querySelector(".old")!.remove();
                pane.setAttribute("data-path", "C:/private/file.ts");
                pane.setAttribute("data-path", "C:/private/other.ts");
                (pane.querySelector(".label")!.firstChild as Text).data = "b";
            }),
            42,
        );
        const of = (kind: Write["kind"]) => writes.filter((w) => w.kind === kind).map((w) => `${w.what} ${w.n}`);
        expect(of("added")).toEqual(["div.agent-document-row 3"]);
        expect(of("removed")).toEqual(["p.old 2"]);
        expect(of("attr")).toEqual(["data-path div.pane 2"]);
        expect(of("text")).toEqual(["#text in span.label 1"]);
        expect(writes.every((w) => w.t === 42)).toBe(true);
        expect(JSON.stringify(writes)).not.toMatch(/secret|private/);
    });

    it("counts a text node put in an element as a text change there", () => {
        document.body.innerHTML = `<span class="spinner"></span>`;
        const spinner = document.querySelector(".spinner") as HTMLElement;
        const writes = writesOf(recordsOf(() => spinner.replaceChildren(document.createTextNode("/"))), 0);
        expect(writes).toEqual([{ t: 0, kind: "text", what: "span.spinner", n: 1 }]);
    });
});

describe("the stall-writes line", () => {
    const w = (t: number, kind: Write["kind"], what: string, n: number): Write => ({ t, kind, what, n });

    it("takes the longest long task that starts after the sample's first writes could be seen", () => {
        const tasks = [{ start: 1000 + LEAD_MS - 1, ms: 400 }, { start: 1600, ms: 70 }, { start: 2200, ms: 90 }];
        expect(pickTask(tasks, 1000)).toEqual({ start: 2200, ms: 90 });
        expect(pickTask([tasks[0]], 1000)).toBeNull();
    });

    it("sums the writes from just before the task to its end, and lists the heaviest first", () => {
        const task = { start: 5000, ms: 80 };
        const line = describeStall(
            task,
            [
                w(5000 - LEAD_MS - 1, "added", "div.too-early", 900),
                w(4900, "added", "div.agent-document-row", 1200),
                w(4950, "added", "div.agent-document-row", 300),
                w(4950, "removed", "div.agent-document-row", 700),
                w(4990, "attr", "class div.tile-node", 19),
                w(5010, "text", "#text in span.elapsed", 4),
                w(5081, "added", "div.too-late", 900),
            ],
            3,
        );
        expect(line).toBe(
            "[perf] stall-writes task=80ms sample=3s long-tasks=3: added 1500 elements, removed 700, attributes 19, texts 4" +
                " | added div.agent-document-row 1500 | removed div.agent-document-row 700 | attr class div.tile-node 19 | text #text in span.elapsed 4",
        );
        expect(describeStall(task, [], 1, 12)).toBe("[perf] stall-writes task=80ms sample=3s long-tasks=1 dropped=12: added 0 elements, removed 0, attributes 0, texts 0");
    });
});

describe("the sampler", () => {
    function harness() {
        let t = 10_000;
        const lines: string[] = [];
        let pending: (() => void) | null = null;
        const s = createStallWrites({ log: (l) => lines.push(l), now: () => t, later: (fn) => (pending = fn), cancel: () => (pending = null) });
        return {
            s,
            lines,
            at: (ms: number) => (t = ms),
            sampling: () => pending !== null,
            /** The sample's time is up. */
            endSample: () => {
                t += SAMPLE_MS;
                const fn = pending;
                pending = null;
                fn?.();
            },
        };
    }

    it("samples after a long task and writes one line for the longest task inside the sample, at most once in the gap", async () => {
        const h = harness();
        document.body.innerHTML = `<div class="pane"></div>`;
        const pane = document.querySelector(".pane") as HTMLElement;
        h.s.task(9_900, 80);
        expect(h.sampling()).toBe(true);
        h.at(10_900);
        pane.appendChild(document.createElement("section")).innerHTML = "<p></p><p></p>";
        // The page hears of a change right after the script that made it, so the change carries that moment.
        await new Promise((r) => setTimeout(r, 0));
        h.s.task(11_000, 120);
        h.endSample();
        expect(h.lines).toEqual(["[perf] stall-writes task=120ms sample=3s long-tasks=1: added 3 elements, removed 0, attributes 0, texts 0 | added section 3"]);
        // Inside the gap a long task starts nothing; after it, it does.
        h.s.task(13_900, 80);
        expect(h.sampling()).toBe(false);
        h.at(13_900 + MIN_GAP_MS);
        h.s.task(13_850 + MIN_GAP_MS, 60);
        expect(h.sampling()).toBe(true);
        h.s.stop();
        expect(h.sampling()).toBe(false);
    });

    it("writes nothing for a sample with no long task in it, and may try again sooner", () => {
        const h = harness();
        h.s.task(9_950, 60);
        h.endSample();
        expect(h.lines).toEqual([]);
        h.at(13_000 + RETRY_MS - 1);
        h.s.task(13_000 + RETRY_MS - 100, 60);
        expect(h.sampling()).toBe(false);
        h.at(13_000 + RETRY_MS);
        h.s.task(13_000 + RETRY_MS - 100, 60);
        expect(h.sampling()).toBe(true);
        h.s.stop();
    });

    it("does not start on a task reported long after it ran", () => {
        const h = harness();
        h.s.task(2_000, 300);
        expect(h.sampling()).toBe(false);
    });
});
