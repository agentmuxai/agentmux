// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";
import {
    createTranscriptSettleLatch,
    EchoLedger,
    GAP_FILL_MAX_LINES,
    historyPin,
    TranscriptCursor,
    type CursorReadResult,
    type StreamPos,
    type TranscriptFileEvent,
} from "./transcript-cursor";

const G = "g:agent:def:current";
const B = "b:blk";

/** A stream on "disk" the cursor can read gaps from, plus what it did. */
function harness(opts: { lines?: string[]; gen?: string; stream?: string } = {}) {
    /** `was`: the place of a line of an older generation in the file as it is now, as srv keeps it for a rewrite. */
    const disk = { lines: opts.lines ?? [], gen: opts.gen ?? "g1", stream: opts.stream ?? G, was: {} as Record<string, (line: number) => number> };
    const delivered: string[] = [];
    /** Each delivered line's transcript position, null when not given. */
    const positions: Array<number | null> = [];
    const echoed: string[] = [];
    const resets: string[] = [];
    const reads: Array<[number, number, string]> = [];
    const logs: string[] = [];
    const ownEchoes = new Set<string>();
    let gate: Promise<void> | null = null;
    const cursor = new TranscriptCursor({
        deliver: (text, from) => {
            const lines = text.split("\n").filter((l) => l !== "");
            delivered.push(...lines);
            lines.forEach((_, i) => positions.push(from ? from.line + i : null));
        },
        echo: (text) => echoed.push(...text.split("\n").filter((l) => l !== "")),
        isOwnEcho: (line) => ownEchoes.delete(line),
        reset: (op) => resets.push(op),
        readRange: async (offset, limit, expectGen): Promise<CursorReadResult> => {
            reads.push([offset, limit, expectGen]);
            if (gate) await gate;
            if (expectGen !== disk.gen) return { lines: [], stream: disk.stream, gen: disk.gen, genMismatch: true, offset: disk.was[expectGen]?.(offset + limit) };
            return { lines: disk.lines.slice(offset, offset + limit), stream: disk.stream, gen: disk.gen };
        },
        log: (m) => logs.push(m),
    });
    return {
        cursor,
        disk,
        delivered,
        positions,
        echoed,
        resets,
        reads,
        logs,
        ownEchoes,
        /** Hold every read until the returned release is called. */
        holdReads(): () => void {
            let release!: () => void;
            gate = new Promise((r) => (release = r));
            return () => {
                gate = null;
                release();
            };
        },
    };
}

/** An append event for records `recs`, landing at `line` of each stream. */
function append(recs: string[], at: Array<[string, number]>, gen = "g1", echo?: string): TranscriptFileEvent {
    const pos: StreamPos[] = at.map(([stream, line]) => ({ stream, gen, line, lines: line + recs.length }));
    return { fileop: "append", data64: btoa(recs.map((r) => r + "\n").join("")), pos, echo };
}

const flush = () => new Promise((r) => setTimeout(r, 0));

describe("TranscriptCursor", () => {
    it("holds events until the history load settles, then drops what history showed", () => {
        const h = harness();
        h.cursor.push(append(["r1"], [[G, 1]]));
        h.cursor.push(append(["r2"], [[G, 2]]));
        expect(h.delivered).toEqual([]);
        // History showed lines 0 and 1.
        h.cursor.settle({ stream: G, gen: "g1", next: 2 });
        expect(h.delivered).toEqual(["r2"]);
        expect(h.cursor.stats.duplicates).toBe(1);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g1", next: 3 });
    });

    it("tells the parser each delivered line's transcript position (tool-result unloading §3.2)", () => {
        const h = harness();
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.push(append(["a", "b"], [[G, 0]]));
        h.cursor.push(append(["a", "b", "c"], [[G, 0]])); // overlaps: only "c" is new
        expect(h.delivered).toEqual(["a", "b", "c"]);
        expect(h.positions).toEqual([0, 1, 2]);
    });

    it("keeps positions exact across a gap read that drops the user's own echo", async () => {
        const h = harness({ lines: ["l0", "echo", "l2", "l3"] });
        h.ownEchoes.add("echo");
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.push(append(["l3"], [[G, 3]]));
        await flush();
        expect(h.delivered).toEqual(["l0", "l2", "l3"]);
        expect(h.positions).toEqual([0, 2, 3]);
    });

    it("positions a remote agent's feed (`r:`) before it has a pin, so a replayed snapshot is not shown twice", async () => {
        const R = "r:c1:korp";
        const h = harness({ stream: R });
        // The history load ended with no pin: the first snapshot arrived past the pane's opening wait.
        h.cursor.settle(null);
        h.cursor.push(append(["a", "b"], [[R, 0]]));
        await flush();
        expect(h.positions).toEqual([0, 1]);
        // The feed connected again and replays what the pane shows, then adds one line.
        h.cursor.push(append(["a", "b", "c"], [[R, 0]]));
        await flush();
        expect(h.delivered).toEqual(["a", "b", "c"]);
        expect(h.cursor.stats.unpositioned).toBe(0);
    });

    it("drops duplicates and delivers in-order events synchronously", () => {
        const h = harness();
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.push(append(["a", "b"], [[G, 0]]));
        h.cursor.push(append(["a", "b"], [[G, 0]]));
        h.cursor.push(append(["c"], [[G, 2]]));
        expect(h.delivered).toEqual(["a", "b", "c"]);
        expect(h.cursor.stats.duplicates).toBe(1);
    });

    it("fills a gap by reading it, in order, and holds later events behind the read", async () => {
        const h = harness({ lines: ["l0", "l1", "l2", "l3", "l4"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        const release = h.holdReads();
        // Lines 1–2 were appended by another writer: no event for them.
        h.cursor.push(append(["l3"], [[G, 3]]));
        h.cursor.push(append(["l4"], [[G, 4]]));
        expect(h.delivered).toEqual([]);
        release();
        await flush();
        expect(h.reads).toEqual([[1, 2, "g1"]]);
        expect(h.delivered).toEqual(["l1", "l2", "l3", "l4"]);
        expect(h.cursor.stats.gapsFilled).toBe(1);
        expect(h.cursor.stats.gapLinesFilled).toBe(2);
        expect(h.cursor.position()!.next).toBe(5);
    });

    it("drops an event's records a gap read already delivered", async () => {
        // The poll read past a line whose own event was still in flight.
        const h = harness({ lines: ["l0", "l1", "l2", "l3"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.observeCount(3, G, "g1");
        await flush();
        h.cursor.push(append(["l2", "l3"], [[G, 2]]));
        expect(h.delivered).toEqual(["l0", "l1", "l2", "l3"]);
    });

    it("answers a generation change mid-fetch by skipping, not by mixing files", async () => {
        const h = harness({ lines: ["l0", "l1", "l2"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        const release = h.holdReads();
        h.cursor.push(append(["l2"], [[G, 2]]));
        // The file is replaced while the read is in flight.
        h.disk.gen = "g2";
        h.disk.lines = ["other"];
        release();
        await flush();
        expect(h.delivered).toEqual(["l2"]);
        expect(h.cursor.stats.linesSkipped).toBe(2);
        expect(h.logs.some((l) => l.includes("generation gone"))).toBe(true);
    });

    it("never fills from a new generation at the old one's line: it joins at the event", async () => {
        // Codex on #3663: replaced by a longer file whose replace event this
        // pane missed. Lines 2..3 of the NEW file are unrelated to what the
        // pane shows; reading them would splice another history in.
        const h = harness({ lines: ["n0", "n1", "n2", "n3", "n4"], gen: "g2" });
        h.cursor.settle({ stream: G, gen: "g1", next: 2 });
        h.cursor.push(append(["n4"], [[G, 4]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["n4"]);
        expect(h.cursor.stats.genChanges).toBe(1);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g2", next: 5 });
    });

    it("joins a recreated file (a new generation starting below its line) at the event", async () => {
        // agent:session:archive deleted the shared zone; the next session's
        // first record is line 0 of a new file.
        const h = harness({ lines: ["first"], gen: "g2" });
        h.cursor.settle({ stream: G, gen: "g1", next: 40 });
        h.cursor.push(append(["first"], [[G, 0]], "g2"));
        h.cursor.push(append(["second"], [[G, 1]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["first", "second"]);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g2", next: 2 });
    });

    it("joins a new generation at the event after an unpositioned record, to avoid repeats", () => {
        const h = harness({ lines: ["l0", "l1", "x", "l3"], gen: "g2" });
        h.cursor.settle({ stream: G, gen: "g1", next: 2 });
        // The epoch was dropped: this record has no position in G.
        h.cursor.push({ fileop: "append", data64: btoa("x\n"), pos: [{ stream: B, gen: "b1", line: 0, lines: 1 }] });
        h.cursor.push(append(["l3"], [[G, 3]], "g2"));
        expect(h.delivered).toEqual(["x", "l3"]);
        expect(h.reads).toEqual([]);
        expect(h.cursor.stats.unpositioned).toBe(1);
    });

    it("delivers events without positions as before", () => {
        const h = harness();
        h.cursor.settle(null);
        h.cursor.push({ fileop: "append", data64: btoa("plain\n") });
        expect(h.delivered).toEqual(["plain"]);
        expect(h.cursor.stats.unpositioned).toBe(1);
    });

    it("starts at the first event when history can't say where it ended", () => {
        const h = harness({ lines: ["l0", "l1", "l2", "l3"] });
        h.cursor.settle(null);
        h.cursor.push(append(["l3"], [[G, 3]]));
        expect(h.delivered).toEqual(["l3"]);
        expect(h.reads).toEqual([]);
    });

    it("fills from line 0 when history showed an empty stream", async () => {
        const h = harness({ lines: ["l0", "l1"] });
        h.cursor.settle("empty");
        h.cursor.push(append(["l1"], [[G, 1]]));
        await flush();
        expect(h.delivered).toEqual(["l0", "l1"]);
    });

    it("prefers the global zone before a pin, and pins to the history's stream after", () => {
        const h = harness();
        h.cursor.settle("empty");
        h.cursor.push(append(["a"], [[B, 0], [G, 0]]));
        expect(h.cursor.position()!.stream).toBe(G);

        const b = harness({ stream: B });
        b.cursor.settle({ stream: B, gen: "g1", next: 1 });
        b.cursor.push(append(["x"], [[B, 1], [G, 7]]));
        // Contiguous in B: follows the global zone from its line.
        expect(b.cursor.position()).toEqual({ stream: G, gen: "g1", next: 8 });
        expect(b.delivered).toEqual(["x"]);
    });

    it("hands echoes over without parsing them, and advances past them", () => {
        const h = harness();
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.push(append(["user"], [[G, 0]], "g1", "stdin"));
        h.cursor.push(append(["reply"], [[G, 1]]));
        expect(h.echoed).toEqual(["user"]);
        expect(h.delivered).toEqual(["reply"]);
        expect(h.cursor.position()!.next).toBe(2);
    });

    it("drops a gap line that echoes a message the pane already shows", async () => {
        const h = harness({ lines: ["reply0", "mine", "reply2"] });
        h.ownEchoes.add("mine");
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        h.cursor.push(append(["reply2"], [[G, 2]]));
        await flush();
        expect(h.delivered).toEqual(["reply2"]);
        expect(h.cursor.stats.ownEchoesDropped).toBe(1);
    });

    it("skips a gap too large to parse at once", () => {
        const h = harness();
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.push(append(["late"], [[G, GAP_FILL_MAX_LINES + 1]]));
        return flush().then(() => {
            expect(h.reads).toEqual([]);
            expect(h.delivered).toEqual(["late"]);
            expect(h.cursor.stats.linesSkipped).toBe(GAP_FILL_MAX_LINES + 1);
        });
    });

    it("reads a large gap in chunks", async () => {
        const lines = Array.from({ length: 2_500 }, (_, i) => `l${i}`);
        const h = harness({ lines });
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.observeCount(2_500, G, "g1");
        await flush();
        await flush();
        expect(h.reads.map(([o, n]) => [o, n])).toEqual([
            [0, 1000],
            [1000, 1000],
            [2000, 500],
        ]);
        expect(h.delivered).toEqual(lines);
    });

    it("skips the gap when the read fails, then carries on", async () => {
        const h = harness();
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        (h.cursor as any).deps.readRange = async () => {
            throw new Error("timeout");
        };
        h.cursor.push(append(["l2"], [[G, 2]]));
        await flush();
        h.cursor.push(append(["l3"], [[G, 3]]));
        expect(h.delivered).toEqual(["l2", "l3"]);
        expect(h.cursor.stats.linesSkipped).toBe(2);
    });

    it("ignores a count for another stream", async () => {
        const h = harness({ lines: ["l0"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.observeCount(1, B, "g1");
        await flush();
        expect(h.reads).toEqual([]);
    });

    it("leaves a count in another generation, larger or smaller, to the next event", async () => {
        // Codex on #3663: a count can't tell a re-count from a replacement.
        for (const count of [3, 1]) {
            const h = harness({ lines: ["n0", "n1", "n2"], gen: "g2" });
            h.cursor.settle({ stream: G, gen: "g1", next: 2 });
            h.cursor.observeCount(count, G, "g2");
            await flush();
            expect(h.delivered).toEqual([]);
            expect(h.cursor.position()).toEqual({ stream: G, gen: "g1", next: 2 });
        }
    });

    it("resets on truncate and delete, and starts the new file from line 0", async () => {
        const h = harness({ lines: ["n0", "n1"], gen: "g2" });
        h.cursor.settle({ stream: G, gen: "g1", next: 5 });
        h.cursor.push({ fileop: "delete" });
        h.cursor.push(append(["n1"], [[G, 1]], "g2"));
        await flush();
        expect(h.resets).toEqual(["delete"]);
        expect(h.delivered).toEqual(["n0", "n1"]);
    });

    it("joins after a replace: the restored content is history, not live", () => {
        const h = harness();
        h.cursor.settle({ stream: G, gen: "g1", next: 5 });
        h.cursor.push({ fileop: "replace", pos: [{ stream: G, gen: "g9", line: 0, lines: 40 }] });
        h.cursor.push(append(["new"], [[G, 40]], "g9"));
        expect(h.resets).toEqual(["replace"]);
        expect(h.delivered).toEqual(["new"]);
        expect(h.reads).toEqual([]);
    });

    it("keeps going after the parser throws", () => {
        const h = harness();
        let calls = 0;
        (h.cursor as any).deps.deliver = (text: string) => {
            calls++;
            if (calls === 1) throw new Error("bad record");
            h.delivered.push(text.trim());
        };
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        h.cursor.push(append(["bad"], [[G, 0]]));
        h.cursor.push(append(["good"], [[G, 1]]));
        expect(h.delivered).toEqual(["good"]);
        expect(h.logs.some((l) => l.includes("bad record"))).toBe(true);
    });

    it("stops after dispose, even with a read in flight", async () => {
        const h = harness({ lines: ["l0", "l1"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 0 });
        const release = h.holdReads();
        h.cursor.push(append(["l1"], [[G, 1]]));
        h.cursor.dispose();
        release();
        await flush();
        expect(h.delivered).toEqual([]);
    });
});

describe("EchoLedger", () => {
    const rec = (text: string) => JSON.stringify({ type: "user", message: { role: "user", content: text } });

    it("matches a gap line to a shown message once", () => {
        const l = new EchoLedger();
        l.accepted("hi");
        expect(l.isOwnEcho(rec("hi"))).toBe(true);
        expect(l.isOwnEcho(rec("hi"))).toBe(false);
    });

    it("doesn't match a message whose echo already arrived, in either order", () => {
        const before = new EchoLedger();
        before.accepted("a");
        before.echoed(rec("a") + "\n");
        expect(before.isOwnEcho(rec("a"))).toBe(false);

        const after = new EchoLedger();
        after.echoed(rec("b") + "\n");
        after.accepted("b");
        expect(after.isOwnEcho(rec("b"))).toBe(false);
    });

    it("ignores records that aren't user text", () => {
        const l = new EchoLedger();
        l.accepted("x");
        expect(l.isOwnEcho(JSON.stringify({ type: "assistant", message: { content: "x" } }))).toBe(false);
        expect(l.isOwnEcho('{"type":"user", broken')).toBe(false);
        expect(l.isOwnEcho(rec("x"))).toBe(true);
    });

    // SPEC_RENDERER_RECYCLE_WHEN_IDLE_2026_10_13.md §2: a shown row learns where its record sits.
    it("reports where a shown message's record was placed, in every order and path", () => {
        const placed: unknown[] = [];
        const l = new EchoLedger((id, record, at) => placed.push([id, record, at]));
        l.accepted("a", "user_1");
        l.echoed(rec("z") + "\n" + rec("a") + "\n", { gen: "g1", line: 40 });
        l.echoed(rec("b") + "\n", { gen: "g1", line: 42 });
        l.accepted("b", "user_2"); // its echo came first
        l.accepted("c", "user_3");
        expect(l.isOwnEcho(rec("c"), { gen: "g1", line: 50 })).toBe(true);
        expect(placed).toEqual([
            ["user_1", rec("a"), { gen: "g1", line: 41 }],
            ["user_2", rec("b"), { gen: "g1", line: 42 }],
            ["user_3", rec("c"), { gen: "g1", line: 50 }],
        ]);
    });

    it("reports nothing without a position or a row id", () => {
        const placed: unknown[] = [];
        const l = new EchoLedger((...a) => placed.push(a));
        l.accepted("a", "user_1");
        l.echoed(rec("a") + "\n"); // unpositioned
        l.accepted("b");
        l.echoed(rec("b") + "\n", { gen: "g1", line: 3 }); // no id
        expect(placed).toEqual([]);
    });
});

describe("historyPin", () => {
    it("ends where the lines the read returned end", () => {
        expect(historyPin(100, { lines: ["a", "b"], total: 102, stream: G, gen: "g1" })).toEqual({ stream: G, gen: "g1", next: 102 });
    });

    it("clamps an offset past the end (a stale high-water mark) to the total", () => {
        expect(historyPin(15_000, { lines: [], total: 100, stream: G, gen: "g1" })).toEqual({ stream: G, gen: "g1", next: 100 });
    });

    it("says nothing without a stream and generation", () => {
        expect(historyPin(0, { lines: ["a"], total: 1 })).toBeNull();
        expect(historyPin(0, null)).toBeNull();
    });
});

describe("createTranscriptSettleLatch", () => {
    it("delivers the first outcome to earlier and later listeners", () => {
        const latch = createTranscriptSettleLatch();
        const seen: unknown[] = [];
        latch.onSettle((o) => seen.push(o));
        latch.settle("empty");
        latch.settle(null);
        latch.onSettle((o) => seen.push(o));
        expect(seen).toEqual(["empty", "empty"]);
    });
});

// srv's history pass drops a finished reply's fragments, so the same transcript goes on under a new generation with fewer lines.
describe("a transcript that srv rewrote", () => {
    /** Lines 1..2 (fragments) of `g1` are gone in `g2`. `next`: the pane showed the lines before it. */
    const rewritten = (next: number, lines = ["typed there", "answer", "typed here", "ok"]) => {
        const h = harness({ lines: ["hello", ...lines], gen: "g2" });
        h.disk.was.g1 = (line) => (line >= 3 ? line - 2 : Math.min(line, 1));
        h.cursor.settle({ stream: G, gen: "g1", next });
        return h;
    };

    it("is followed by a line count: what another pane wrote since is shown, once", async () => {
        const h = rewritten(3);
        h.cursor.observeCount(3, G, "g2");
        await flush();
        h.cursor.observeCount(5, G, "g2");
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "typed here", "ok"]);
        expect(h.positions).toEqual([1, 2, 3, 4]);
        expect(h.cursor.stats.linesSkipped).toBe(0);
    });

    it("is followed by the pane's first line of its own after Move here, behind all that ran in the other pane", async () => {
        const h = rewritten(3);
        h.cursor.push(append(["ok"], [[G, 4]], "g2"));
        h.cursor.push({ fileop: "append", data64: btoa("fragment\n") });
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "typed here", "ok", "fragment"]);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g2", next: 5 });
    });

    it("is followed when the rewrite comes while a gap is read", async () => {
        const h = harness({ lines: ["hello", "f1", "f2", "typed there", "answer"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 3 });
        const release = h.holdReads();
        h.cursor.push(append(["answer"], [[G, 4]]));
        Object.assign(h.disk, { gen: "g2", lines: ["hello", "typed there", "answer"], was: { g1: (line: number) => (line >= 3 ? line - 2 : 1) } });
        release();
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer"]);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g2", next: 3 });
    });

    it("does not go back for an event of the generation before, and shows its line once", async () => {
        const h = rewritten(3);
        h.cursor.observeCount(5, G, "g2");
        h.cursor.push(append(["typed there"], [[G, 3]], "g1"));
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "typed here", "ok"]);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g2", next: 5 });
    });

    it("stays where it is for an event or a count of a generation srv no longer knows", async () => {
        const h = harness({ lines: ["a", "b"], gen: "g2" });
        h.cursor.settle({ stream: G, gen: "g2", next: 2 });
        h.cursor.push(append(["a"], [[G, 0]], "g0"));
        h.cursor.observeCount(9, G, "g0");
        await flush();
        expect(h.delivered).toEqual([]);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g2", next: 2 });
    });

    it("is followed after a reconnect, and a waiting event still brings its own line", async () => {
        const h = rewritten(3);
        h.cursor.catchUp(async () => ({ count: 5, stream: G, gen: "g2" }));
        h.cursor.push({ fileop: "append", data64: btoa("fragment\n") });
        h.cursor.push(append(["ok"], [[G, 4]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "typed here", "fragment", "ok"]);
    });

    it("does not repeat a reply whose pieces were joined while the pane had only some of them", async () => {
        const joined = '{"params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"one two"}}}}';
        // Lines 1..2 of g1 were the pieces; the pane had the first. Line 1 of g2 is both.
        const h = harness({ lines: ["hello", joined, "next"], gen: "g2" });
        h.disk.was.g1 = (line) => (line >= 3 ? line - 1 : Math.min(line, 1));
        h.cursor.settle({ stream: G, gen: "g1", next: 2 });
        h.cursor.observeCount(3, G, "g2");
        await flush();
        expect(h.delivered).toEqual(["next"]);
        expect(h.cursor.stats.linesSkipped).toBe(1);
    });

    // The pieces of a reply of an ACP agent are numbered lines, which a rewrite joins: an event then brings more records
    // than it has lines in the file. Line 0 is "hello"; lines 1, 2 of g1 are one line in g2.
    const piece = (text: string) => `{"params":{"update":{"sessionUpdate":"agent_message_chunk","content":{"text":"${text}"}}}}`;
    const joinedTwo = (line: number) => (line >= 3 ? line - 1 : Math.min(line, 1));

    it("loses no line behind an event whose records were joined", async () => {
        const h = harness({ lines: ["hello", piece("one two"), "tool", "next"], gen: "g2" });
        h.disk.was.g1 = joinedTwo;
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        h.cursor.observeCount(1, G, "g2"); // the pane is in g2 when the event of g1 comes
        h.cursor.push(append([piece("one "), piece("two"), "tool"], [[G, 1]], "g1"));
        h.cursor.push(append(["next"], [[G, 3]], "g2"));
        await flush();
        expect(h.delivered).toEqual([piece("one two"), "tool", "next"]);
        expect(h.positions).toEqual([1, 2, 3]);
    });

    it("loses no line behind an event whose records were joined while the gap before it was read", async () => {
        const h = harness({ lines: ["hello", "gap", piece("one "), piece("two"), "tool"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        const release = h.holdReads();
        h.cursor.push(append([piece("one "), piece("two"), "tool"], [[G, 2]]));
        h.cursor.push(append(["next"], [[G, 4]], "g2"));
        Object.assign(h.disk, { gen: "g2", lines: ["hello", "gap", piece("one two"), "tool", "next"], was: { g1: (line: number) => (line >= 4 ? line - 1 : Math.min(line, 2)) } });
        release();
        await flush();
        expect(h.delivered).toEqual(["gap", piece("one two"), "tool", "next"]);
        expect(h.positions).toEqual([1, 2, 3, 4]);
    });

    it("shows a joined reply whole when an event has only its last piece, with as many records as lines", async () => {
        const h = harness({ lines: ["hello", "gap", piece("one "), piece("two"), "tool"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        const release = h.holdReads();
        h.cursor.push(append([piece("two"), "tool"], [[G, 3]]));
        Object.assign(h.disk, { gen: "g2", lines: ["hello", "gap", piece("one two"), "tool"], was: { g1: (line: number) => (line >= 4 ? line - 1 : Math.min(line, 2)) } });
        release();
        await flush();
        expect(h.delivered).toEqual(["gap", piece("one two"), "tool"]);
    });

    it("is asked for again after a read that failed", async () => {
        const h = rewritten(3);
        const deps = (h.cursor as any).deps, read = deps.readRange;
        deps.readRange = async () => { throw new Error("timeout"); };
        h.cursor.observeCount(5, G, "g2");
        await flush();
        expect(h.delivered).toEqual([]);
        deps.readRange = read;
        h.cursor.observeCount(5, G, "g2");
        await flush();
        expect(h.delivered).toHaveLength(4);
    });
});

describe("a transcript that srv rewrote, when a read fails or a record had no place", () => {
    /** `g1` lines 1, 2 are gone in `g2`. `fails`: whether a read throws. */
    const pane = (pin: { gen: string; next: number }, fails: (limit: number, gen: string) => boolean) => {
        const h = harness({ lines: ["hello", "typed there", "answer", "ok"], gen: "g2" });
        h.disk.was.g1 = (line) => (line >= 3 ? line - 2 : Math.min(line, 1));
        const deps = (h.cursor as any).deps, read = deps.readRange;
        deps.readRange = async (offset: number, limit: number, gen: string) => {
            if (fails(limit, gen)) throw new Error("timeout");
            return read(offset, limit, gen);
        };
        h.cursor.settle({ stream: G, ...pin });
        return h;
    };

    it("loses no line when the first read fails and the second answers", async () => {
        let left = 1;
        const h = pane({ gen: "g1", next: 3 }, () => left-- > 0);
        h.cursor.push(append(["ok"], [[G, 3]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "ok"]);
    });

    it("does not ask for the place of an event in the file as it is, which srv can refuse while it grows", async () => {
        const h = pane({ gen: "g1", next: 3 }, (limit, gen) => limit === 0 && gen === "g2");
        h.cursor.push(append(["ok"], [[G, 3]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "ok"]);
    });

    it("goes on at the event when no read answers, and says that lines are missing", async () => {
        const h = pane({ gen: "g1", next: 1 }, () => true);
        h.cursor.push(append(["ok"], [[G, 3]], "g2"));
        h.cursor.push(append(["more"], [[G, 4]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["ok", "more"]);
        expect(h.cursor.stats.linesSkipped).toBe(2);
        expect(h.logs.join()).toContain("skipped 2 or more lines");
    });

    it("is not taken back by an event of the generation before when its own place can't be read", async () => {
        const h = pane({ gen: "g2", next: 4 }, (limit, gen) => limit === 0 && gen === "g2");
        h.cursor.push(append(["typed there"], [[G, 3]], "g1"));
        await flush();
        expect(h.delivered).toEqual([]);
        expect(h.cursor.position()).toEqual({ stream: G, gen: "g2", next: 4 });
    });

    it("loses no line when the first answer to an event has no place", async () => {
        const h = pane({ gen: "g1", next: 3 }, () => false);
        const was = h.disk.was.g1;
        let asked = 0;
        h.disk.was.g1 = (line) => (asked++ < 2 ? (undefined as unknown as number) : was(line)); // two lines are asked for each time
        h.cursor.push(append(["ok"], [[G, 3]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "ok"]);
    });

    it("is followed after an answer without its place, and a file that never has it is not asked for ever", async () => {
        const h = pane({ gen: "g1", next: 3 }, () => false);
        const was = h.disk.was.g1;
        delete h.disk.was.g1;
        h.cursor.observeCount(4, G, "g2");
        await flush();
        h.disk.was.g1 = was;
        h.cursor.observeCount(4, G, "g2");
        await flush();
        expect(h.delivered).toEqual(["typed there", "answer", "ok"]);

        const other = pane({ gen: "g0", next: 3 }, () => false);
        for (let i = 0; i < 10; i++) other.cursor.observeCount(4, G, "g2");
        await flush();
        expect(other.delivered).toEqual([]);
        expect(other.reads).toHaveLength(6); // three times, two lines each
    });

    it.each(["an event", "a count"])("is followed again once %s has placed what came after a record without a place", async (by) => {
        const h = harness({ lines: ["hello", "f1", "f2"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 2 });
        h.cursor.push({ fileop: "append", data64: btoa("x\n"), pos: [{ stream: B, gen: "b1", line: 0, lines: 1 }] });
        if (by === "an event") h.cursor.push(append(["f2"], [[G, 2]]));
        else h.cursor.observeCount(3, G, "g1");
        await flush();
        Object.assign(h.disk, { gen: "g2", lines: ["hello", "typed there"], was: { g1: (line: number) => (line >= 3 ? line - 2 : 1) } });
        h.cursor.observeCount(2, G, "g2");
        await flush();
        expect(h.delivered).toEqual(["x", "f2", "typed there"]);
    });
});

// As `readHostRange` of a remote pane answers: no place, and a mismatch for lines it no longer holds, in any generation.
describe("a remote pane's transcript", () => {
    const R = "r:c1:korp";
    const remote = (next: number) => {
        const h = harness({ stream: R });
        const held = { from: 10, lines: ["l10", "l11", "l12", "l13", "l14"] };
        let reads = 0;
        (h.cursor as any).deps.readRange = async (offset: number, limit: number, gen: string) => {
            if (++reads > 50) throw new Error("asked without end");
            const from = Math.max(offset, held.from);
            const lines = held.lines.slice(from - held.from, Math.max(0, offset + limit - held.from));
            const missing = gen !== h.disk.gen || (lines.length > 0 && from !== offset);
            return { lines: missing ? [] : lines, stream: R, gen: h.disk.gen, genMismatch: missing };
        };
        h.cursor.settle({ stream: R, gen: "g1", next });
        return { h, reads: () => reads };
    };

    it("goes on behind lines that are not held any more, and does not ask for them without end", async () => {
        const { h, reads } = remote(2);
        h.cursor.push(append(["l14"], [[R, 14]]));
        h.cursor.push(append(["l15"], [[R, 15]]));
        await flush();
        expect(reads()).toBe(1);
        expect(h.delivered).toEqual(["l14", "l15"]);
        expect(h.cursor.stats.linesSkipped).toBe(12);
    });

    it("reads a gap that is held, and joins a new generation at its first event", async () => {
        const { h } = remote(12);
        h.cursor.push(append(["l14"], [[R, 14]]));
        await flush();
        h.disk.gen = "g2";
        h.cursor.push(append(["new"], [[R, 3]], "g2"));
        await flush();
        expect(h.delivered).toEqual(["l12", "l13", "l14", "new"]);
        expect(h.cursor.position()).toEqual({ stream: R, gen: "g2", next: 4 });
    });
});

describe("catching up after a reconnect", () => {
    it("says when it is done, also when the pane goes away first", async () => {
        const h = harness({ lines: ["a", "b"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        await h.cursor.catchUp(async () => ({ count: 2, stream: G, gen: "g1" }));
        expect(h.delivered).toEqual(["b"]);
        await h.cursor.catchUp(async () => { throw new Error("gone"); });
        const unsettled = harness();
        const waiting = unsettled.cursor.catchUp(async () => ({ count: 0 }));
        unsettled.cursor.dispose();
        await waiting;
    });


    it("fills the gap before anything that arrives later", async () => {
        const h = harness({ lines: ["a", "b", "c"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        let answer: (c: { count: number; stream: string; gen: string }) => void = () => {};
        h.cursor.catchUp(() => new Promise((resolve) => (answer = resolve)));
        h.cursor.push({ fileop: "append", data64: btoa("fragment\n") });
        expect(h.delivered).toEqual([]);
        answer({ count: 3, stream: G, gen: "g1" });
        await new Promise((r) => setTimeout(r, 0));
        expect(h.delivered).toEqual(["b", "c", "fragment"]);
    });

    it("leaves a line a queued event brings to that event, after its fragments", async () => {
        const h = harness({ lines: ["a", "b", "reply"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        let answer: (c: { count: number; stream: string; gen: string }) => void = () => {};
        h.cursor.catchUp(() => new Promise((resolve) => (answer = resolve)));
        h.cursor.push({ fileop: "append", data64: btoa("fragment\n") });
        h.cursor.push(append(["reply"], [[G, 2]]));
        answer({ count: 3, stream: G, gen: "g1" });
        await flush();
        expect(h.delivered).toEqual(["b", "fragment", "reply"]);
    });

    it("is done only when the events that waited are shown too: Move here sends its message then", async () => {
        const h = harness({ lines: ["a", "b", "end of the turn"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        let answer: (c: { count: number; stream: string; gen: string }) => void = () => {};
        const done = h.cursor.catchUp(() => new Promise((resolve) => (answer = resolve))).then(() => [...h.delivered]);
        h.cursor.push(append(["end of the turn"], [[G, 2]]));
        answer({ count: 3, stream: G, gen: "g1" });
        expect(await done).toEqual(["b", "end of the turn"]);

        // Also when the pane goes away while they wait.
        const gone = harness({ lines: ["a", "b", "c", "d"] });
        gone.cursor.settle({ stream: G, gen: "g1", next: 1 });
        const waiting = gone.cursor.catchUp(async () => ({ count: 2, stream: G, gen: "g1" }));
        gone.cursor.push(append(["d"], [[G, 3]]));
        gone.cursor.dispose();
        await waiting;
    });

    it("is not held back by a queued event whose lines the cursor already has", async () => {
        const h = harness({ lines: ["a", "b", "c"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        let answer: (c: { count: number; stream: string; gen: string }) => void = () => {};
        h.cursor.catchUp(() => new Promise((resolve) => (answer = resolve)));
        h.cursor.push(append(["a"], [[G, 0]]));
        answer({ count: 3, stream: G, gen: "g1" });
        await flush();
        expect(h.delivered).toEqual(["b", "c"]);
        expect(h.cursor.stats.duplicates).toBe(1);
    });

    it("places what waited when the count can't be read", async () => {
        const h = harness({ lines: ["a"] });
        h.cursor.settle({ stream: G, gen: "g1", next: 1 });
        h.cursor.catchUp(() => Promise.reject(new Error("timeout")));
        h.cursor.push({ fileop: "append", data64: btoa("fragment\n") });
        await new Promise((r) => setTimeout(r, 0));
        expect(h.delivered).toEqual(["fragment"]);
    });
});
