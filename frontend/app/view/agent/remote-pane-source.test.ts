// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, describe, expect, it, vi } from "vitest";
import type { RemotePaneChange } from "@/types/rpc/RemotePaneChange";
import type { RemotePaneLines } from "@/types/rpc/RemotePaneLines";
import type { RemotePaneOpenResult } from "@/types/rpc/RemotePaneOpenResult";
import { FIRST_SNAPSHOT_WAIT_MS, createRemotePaneSource, remotePaneEvent, type RemotePaneRpc } from "./remote-pane-source";
import { TranscriptCursor, type TranscriptFileEvent } from "./transcript-cursor";

const TARGET = { computer: "c1", agent: "korp" };

/** srv as the pane sees it: a ring of the host's lines from `from` on, of generation `gen`. */
function fakeSrv(opts: { gen?: string; from?: number; lines?: string[]; connection?: string } = {}) {
    const ring = { gen: opts.gen ?? "g1", from: opts.from ?? 0, lines: [...(opts.lines ?? [])] };
    const onHost: string[] = []; // the host's lines before the ring's first, read back by `older`
    let hear: ((c: RemotePaneChange) => void) | null = null;
    const calls: string[] = [];
    const names = new Map<string, string>(); // what each block keeps of the other computer's name
    const held = (offset: number, limit: number): RemotePaneLines => {
        const start = Math.max(offset, ring.from);
        const lines = ring.lines.slice(start - ring.from, start - ring.from + limit);
        return { gen: ring.gen, from_line: start, lines, next_line: ring.from + ring.lines.length, held_from: ring.from };
    };
    const rpc: RemotePaneRpc = {
        open: async (blockId) => {
            calls.push(`open ${blockId}`);
            const next = ring.from + ring.lines.length;
            return {
                event: remotePaneEvent(TARGET),
                lines: held(Math.max(0, next - 2000), 2000),
                provider: "claude",
                identity: null,
                status: null,
                pending: null,
                connection: { state: opts.connection ?? "live" },
                send: "allowed",
            } satisfies RemotePaneOpenResult;
        },
        range: async (_t, offset, limit) => {
            calls.push(`range ${offset}+${limit}`);
            return held(offset, limit);
        },
        older: async () => {
            calls.push("older");
            const page = onHost.splice(Math.max(0, onHost.length - 2), 2);
            ring.lines.unshift(...page);
            ring.from -= page.length;
            return held(ring.from, 0);
        },
        computers: async () => ({ computers: [{ id: "c1", hostname: "Atrium", address: "192.0.2.2:1", paired_ms: 1 }] }),
        rememberedName: (blockId) => names.get(blockId) ?? "",
        rememberName: async (blockId, name) => void names.set(blockId, name),
        send: async () => ({ status: "delivered" }),
        adoptProvider: async (blockId, provider) => {
            calls.push(`adopt ${blockId} ${provider}`);
        },
        close: async (blockId) => {
            calls.push(`close ${blockId}`);
        },
        onChange: (t, fn) => {
            expect(remotePaneEvent(t)).toBe("remotepane:c1:korp");
            hear = fn;
            return () => {
                hear = null;
            };
        },
    };
    return {
        rpc,
        ring,
        onHost,
        calls,
        tell: (c: RemotePaneChange) => hear?.(c),
        listening: () => hear !== null,
        append(...lines: string[]) {
            const line = ring.from + ring.lines.length;
            ring.lines.push(...lines);
            hear?.({ kind: "append", line, count: lines.length });
        },
    };
}

const flush = () => new Promise((r) => setTimeout(r, 0));
const decode = (ev: TranscriptFileEvent) => (ev.data64 ? new TextDecoder().decode(Uint8Array.from(atob(ev.data64), (c) => c.charCodeAt(0))) : "");

afterEach(() => vi.useRealTimers());

describe("remote pane source (SPEC_REMOTE_PANES phase 2)", () => {
    it("opens on the newest lines held, by their line numbers on the host", async () => {
        const srv = fakeSrv({ from: 40, lines: ["a", "b", "c"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        expect(source.stream).toBe("r:c1:korp");
        expect(await source.open()).toEqual({ gen: "g1", from_line: 40, lines: ["a", "b", "c"] });
        expect(await source.open()).toEqual({ gen: "g1", from_line: 40, lines: ["a", "b", "c"] });
        expect(srv.calls.filter((c) => c.startsWith("open"))).toEqual(["open block-1"]);
    });

    it("waits for a connecting feed's first snapshot, and opens empty when none comes", async () => {
        const srv = fakeSrv({ gen: "", connection: "connecting" });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        const opening = source.open();
        await flush();
        srv.ring.gen = "g2";
        srv.ring.from = 5;
        srv.ring.lines.push("x", "y");
        srv.tell({ kind: "snapshot", from_line: 5, next_line: 7 });
        expect(await opening).toEqual({ gen: "g2", from_line: 5, lines: ["x", "y"] });

        vi.useFakeTimers();
        const never = createRemotePaneSource("block-2", TARGET, fakeSrv({ gen: "", connection: "connecting" }).rpc).open();
        await vi.advanceTimersByTimeAsync(FIRST_SNAPSHOT_WAIT_MS);
        expect(await never).toEqual({ gen: "", from_line: 0, lines: [] });
    });

    it("turns the feed's appends into positioned events, in order", async () => {
        const srv = fakeSrv({ lines: ["a"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        const events: TranscriptFileEvent[] = [];
        const sub = source.subject.subscribe((ev) => events.push(ev));
        srv.append("b", "c");
        srv.append("d");
        await flush();
        expect(events.map((e) => [e.fileop, e.pos, decode(e)])).toEqual([
            ["append", [{ stream: "r:c1:korp", gen: "g1", line: 1, lines: 3 }], "b\nc\n"],
            ["append", [{ stream: "r:c1:korp", gen: "g1", line: 3, lines: 4 }], "d\n"],
        ]);
        sub.unsubscribe();
        srv.append("e");
        await flush();
        expect(events).toHaveLength(2);
    });

    it("starts over when a snapshot is of another transcript, and follows on when it is the same one", async () => {
        const srv = fakeSrv({ lines: ["a", "b"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        const events: TranscriptFileEvent[] = [];
        source.subject.subscribe((ev) => events.push(ev));
        srv.append("c");
        srv.tell({ kind: "snapshot", from_line: 0, next_line: 3 });
        await flush();
        expect(events.map((e) => e.fileop)).toEqual(["append", "append"]);
        srv.ring.gen = "g9";
        srv.ring.lines.splice(0, 3, "new");
        srv.tell({ kind: "snapshot", from_line: 0, next_line: 1 });
        await flush();
        expect(events.slice(2).map((e) => [e.fileop, e.pos?.[0]?.gen, decode(e)])).toEqual([
            ["truncate", undefined, ""],
            ["append", "g9", "new\n"],
        ]);
    });

    it("starts over when the first snapshot after opening is of another transcript than the opening history", async () => {
        const srv = fakeSrv({ lines: ["a", "b"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        await source.open();
        const events: TranscriptFileEvent[] = [];
        source.subject.subscribe((ev) => events.push(ev));
        // The feed's next word is a snapshot of generation g2: the pane's g1 history is not part of it.
        srv.ring.gen = "g2";
        srv.ring.lines.splice(0, 2, "new");
        srv.tell({ kind: "snapshot", from_line: 0, next_line: 1 });
        await flush();
        expect(events.map((e) => [e.fileop, decode(e)])).toEqual([
            ["truncate", ""],
            ["append", "new\n"],
        ]);
    });

    it("starts a new transcript at the lines it shows, instead of reading it from its first", async () => {
        const srv = fakeSrv({ lines: ["a", "b"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        const seen: string[] = [];
        const cursor = new TranscriptCursor({
            deliver: (text) => seen.push(text),
            echo: () => {},
            isOwnEcho: () => false,
            reset: (fileop, startsAt) => seen.push(`<${fileop} ${startsAt}>`),
            readRange: source.readRange,
            log: () => {},
        });
        source.subject.subscribe((ev) => cursor.push(ev));
        const page = await source.open();
        cursor.settle({ stream: source.stream, gen: page.gen, next: 2 });
        // A new session ran while the pane was asleep, longer than a snapshot is read back.
        Object.assign(srv.ring, { gen: "g2", from: 0, lines: Array.from({ length: 2005 }, (_, i) => `n${i}`) });
        srv.tell({ kind: "snapshot", from_line: 0, next_line: 2005 });
        await flush();
        await flush();
        expect(seen[0]).toBe("<truncate 5>");
        expect(seen[1].startsWith("n5\n")).toBe(true);
        expect(seen).toHaveLength(2);
    });

    it("says where the first lines start when the pane opened before its feed had any", async () => {
        const srv = fakeSrv({ gen: "", connection: "ended" });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        const starts: number[] = [];
        source.onStartOver((from) => starts.push(from));
        const events: TranscriptFileEvent[] = [];
        source.subject.subscribe((ev) => events.push(ev));
        await source.open();
        Object.assign(srv.ring, { gen: "g1", from: 40, lines: ["x"] });
        srv.tell({ kind: "snapshot", from_line: 40, next_line: 41 });
        await flush();
        expect(starts).toEqual([40]);
        expect(events.map((e) => e.fileop)).toEqual(["append"]);
    });

    it("reads a gap only from what srv holds", async () => {
        const srv = fakeSrv({ from: 10, lines: ["k", "l", "m"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        expect(await source.readRange(11, 2, "g1")).toEqual({ lines: ["l", "m"], stream: "r:c1:korp", gen: "g1", genMismatch: false });
        expect((await source.readRange(4, 3, "g1")).genMismatch).toBe(true);
        expect((await source.readRange(11, 2, "g0")).genMismatch).toBe(true);
    });

    it("reads older pages from what is held, then from the host, and stops at the start", async () => {
        const srv = fakeSrv({ from: 4, lines: ["e", "f", "g", "h"] });
        srv.onHost.push("a", "b", "c", "d");
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        await source.open();
        expect(await source.older(6, 2000)).toEqual({ gen: "g1", from_line: 4, lines: ["e", "f"] });
        expect(srv.calls).not.toContain("older");
        expect(await source.older(4, 2000)).toEqual({ gen: "g1", from_line: 2, lines: ["c", "d"] });
        expect(await source.older(2, 1)).toEqual({ gen: "g1", from_line: 1, lines: ["b"] });
        expect(await source.older(0, 2000)).toBeNull();
    });

    it("reads older pages of the generation the feed moved to, not the one the pane opened on", async () => {
        const srv = fakeSrv({ from: 0, lines: ["a"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        await source.open();
        source.subject.subscribe(() => {});
        Object.assign(srv.ring, { gen: "g2", from: 0, lines: ["x", "y", "z"] });
        srv.tell({ kind: "snapshot", from_line: 0, next_line: 3 });
        await flush();

        expect(await source.older(2, 2000)).toEqual({ gen: "g2", from_line: 0, lines: ["x", "y"] });
    });

    it("feeds the transcript cursor, which places live lines after the history the pane opened on", async () => {
        const srv = fakeSrv({ from: 0, lines: ["h0", "h1"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        const delivered: string[] = [];
        const cursor = new TranscriptCursor({
            deliver: (text) => delivered.push(text),
            echo: () => {},
            isOwnEcho: () => false,
            reset: () => delivered.push("<reset>"),
            readRange: source.readRange,
            log: () => {},
        });
        source.subject.subscribe((ev) => cursor.push(ev));
        const page = await source.open();
        srv.append("l2");
        cursor.settle({ stream: source.stream, gen: page.gen, next: page.from_line + page.lines.length });
        // A snapshot after a reconnect repeats what the pane has: only the new line is placed.
        srv.ring.lines.push("l3");
        srv.tell({ kind: "snapshot", from_line: 0, next_line: 4 });
        await flush();
        await flush();
        expect(delivered.join("")).toBe("l2\nl3\n");
    });

    it("tells the banner how the feed stands, and whose computer it is", async () => {
        const srv = fakeSrv({ lines: ["a"], connection: "reconnecting" });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        expect(source.connection().state).toBe("connecting");
        // Before srv says whose it is, and with nothing kept: words, not the id.
        expect(source.hostname()).toBe("another computer");
        await source.open();
        await flush();
        expect(source.connection().state).toBe("reconnecting");
        expect(source.hostname()).toBe("Atrium");
        srv.tell({ kind: "connection", connection: { state: "ended", reason: "unpaired", message: "gone" } });
        expect(source.connection()).toEqual({ state: "ended", reason: "unpaired", message: "gone" });
    });

    it("learns what the host lets this computer do from its open answer, and again when its hello says so", async () => {
        const srv = fakeSrv({ lines: ["a"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        expect(source.drive.grant()).toBe("unknown");
        await source.open();
        expect(source.drive.grant()).toBe("allowed");
        srv.tell({ kind: "send", send: "off" });
        expect(source.drive.grant()).toBe("off");
        srv.tell({ kind: "send", send: "allowed" });
        expect(source.drive.grant()).toBe("allowed");
    });

    it("keeps a grant the host sent while the open was pending: the answer's is older", async () => {
        const srv = fakeSrv({ lines: ["a"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        srv.tell({ kind: "send", send: "off" });
        await source.open();
        expect(source.drive.grant()).toBe("off");
    });

    it("gives the pane the provider its feed names, before its first screen is read", async () => {
        const srv = fakeSrv({ lines: ["a"] });
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        await source.open();
        expect(srv.calls).toContain("adopt block-1 claude");
        expect(srv.calls.indexOf("adopt block-1 claude")).toBeGreaterThan(srv.calls.indexOf("open block-1"));
    });

    it("says on the banner why a feed could not be opened, and still lets the pane fail its load", async () => {
        const srv = fakeSrv();
        srv.rpc.open = async () => {
            throw new Error("That computer is not paired any more. Pair again.");
        };
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        await expect(source.open()).rejects.toThrow("not paired any more");
        expect(source.connection()).toEqual({ state: "ended", reason: "unavailable", message: "That computer is not paired any more. Pair again." });
    });

    it("keeps a newer change of the feed when the open that was pending then fails", async () => {
        const srv = fakeSrv();
        srv.rpc.open = async () => {
            srv.tell({ kind: "connection", connection: { state: "live" } });
            throw new Error("timed out");
        };
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        await expect(source.open()).rejects.toThrow("timed out");
        expect(source.connection().state).toBe("live");
    });

    it("lets the feed go when the pane closes", async () => {
        const srv = fakeSrv();
        const source = createRemotePaneSource("block-1", TARGET, srv.rpc);
        expect(srv.listening()).toBe(true);
        source.dispose();
        source.dispose();
        expect(srv.listening()).toBe(false);
        expect(srv.calls.filter((c) => c.startsWith("close"))).toEqual(["close block-1"]);
    });
});

describe("the other computer's name", () => {
    it("is still said once this computer no longer keeps it, and an id never is", async () => {
        const srv = fakeSrv({ lines: ["a"] });
        const known = createRemotePaneSource("block-1", TARGET, srv.rpc);
        await vi.waitFor(() => expect(known.hostname()).toBe("Atrium"));
        known.dispose();

        const gone = { ...srv.rpc, computers: async () => ({ computers: [] }) };
        expect(createRemotePaneSource("block-1", TARGET, gone).hostname()).toBe("Atrium");
        expect(createRemotePaneSource("block-2", TARGET, gone).hostname()).toBe("another computer");
    });
});
