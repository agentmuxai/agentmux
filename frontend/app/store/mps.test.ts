// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Regression tests for the resubscribe payload (issue #3482).
 *
 * `makeMuxReSubCommand` rebuilds the whole `scopes` array from every live
 * subscriber and re-sends it on every subscribe. Without dedup, a caller that
 * repeatedly subscribes to one scope makes each message larger than the last —
 * live, that reached a 2.9 MB message re-sent ~13x/sec and crashed the app.
 */

import { beforeEach, describe, expect, it, vi } from "vitest";

const { sent } = vi.hoisted(() => ({ sent: [] as any[] }));

vi.mock("./ws", () => ({
    sendRawRpcMessage: (msg: any) => {
        sent.push(msg);
    },
}));

import { getFileSubject, handleMuxEvent, mpsReconnectHandler, muxEventSubscribe } from "./mps";
import { __resetTabSwitchCover, beginTabSwitchCover, revealTabSwitchCover, TAB_SWITCH_COVER_FADE_MS } from "./tab-switch-cover";

/** The scopes of the most recently sent eventsub command. */
function lastScopes(): string[] {
    const last = sent[sent.length - 1];
    return last?.data?.scopes ?? [];
}

function lastCommand(): any {
    return sent[sent.length - 1];
}

beforeEach(() => {
    sent.length = 0;
});

describe("output and telemetry wait for the cover reveal", () => {
    it("holds blockfile while the cover fades and delivers it after the fade, never during", () => {
        vi.useFakeTimers();
        try {
            __resetTabSwitchCover();
            const seen: string[] = [];
            const handler = (event: any) => seen.push(event.event);
            const offFile = muxEventSubscribe({ eventType: "blockfile", handler });
            const offChunk = muxEventSubscribe({ eventType: "tool_chunk", handler });
            beginTabSwitchCover("tab-2");
            revealTabSwitchCover(1);
            handleMuxEvent({ event: "blockfile", data: {}, scopes: [] } as any);
            vi.advanceTimersByTime(20);
            expect(seen).toEqual([]);
            // Arrive at the instant the fade ends, before the held backlog's 0 ms drain timer: goes behind it.
            const fadeEnd = TAB_SWITCH_COVER_FADE_MS + 40;
            setTimeout(() => handleMuxEvent({ event: "tool_chunk", data: {}, scopes: [] } as any), fadeEnd - 20);
            vi.advanceTimersByTime(TAB_SWITCH_COVER_FADE_MS + 100);
            vi.advanceTimersByTime(1);
            expect(seen).toEqual(["blockfile", "tool_chunk"]);
            offFile();
            offChunk();
        } finally {
            __resetTabSwitchCover();
            vi.useRealTimers();
        }
    });
});

describe("makeMuxReSubCommand scopes", () => {
    it("collapses repeated subscriptions to the same scope into one entry", () => {
        const scope = "block:86aa8882-603a-4dfa-8bed-db2b4c75f84c";
        const unsubs = [];
        for (let i = 0; i < 50; i++) {
            unsubs.push(
                muxEventSubscribe({ eventType: "test:dup", scope, handler: () => {} }),
            );
        }

        // Without dedup this array would hold 50 identical strings, and the
        // payload would have grown on every one of those 50 sends.
        expect(lastScopes()).toEqual([scope]);

        unsubs.forEach((u) => u());
    });

    it("keeps distinct scopes, so dedup does not narrow what is subscribed", () => {
        const a = "block:aaaa1111-0000-0000-0000-000000000000";
        const b = "block:bbbb2222-0000-0000-0000-000000000000";
        const u1 = muxEventSubscribe({ eventType: "test:distinct", scope: a, handler: () => {} });
        const u2 = muxEventSubscribe({ eventType: "test:distinct", scope: b, handler: () => {} });
        // A duplicate of one of them must not drop the other.
        const u3 = muxEventSubscribe({ eventType: "test:distinct", scope: a, handler: () => {} });

        expect(lastScopes().slice().sort()).toEqual([a, b].sort());

        u1();
        u2();
        u3();
    });

    it("still promotes a blank scope to allscopes", () => {
        const u1 = muxEventSubscribe({
            eventType: "test:allscopes",
            scope: "block:cccc3333-0000-0000-0000-000000000000",
            handler: () => {},
        });
        const u2 = muxEventSubscribe({ eventType: "test:allscopes", handler: () => {} });

        expect(lastCommand().data.allscopes).toBe(true);
        expect(lastScopes()).toEqual([]);

        u1();
        u2();
    });

    it("drops a scope from the payload once its last subscriber unsubscribes", () => {
        const a = "block:dddd4444-0000-0000-0000-000000000000";
        const b = "block:eeee5555-0000-0000-0000-000000000000";
        const u1 = muxEventSubscribe({ eventType: "test:unsub", scope: a, handler: () => {} });
        const u2 = muxEventSubscribe({ eventType: "test:unsub", scope: b, handler: () => {} });
        expect(lastScopes().slice().sort()).toEqual([a, b].sort());

        u2();
        expect(lastScopes()).toEqual([a]);

        u1();
    });

    it("warns once when subscribers for one event type run away", () => {
        const warn = vi.spyOn(console, "warn").mockImplementation(() => {});
        const scope = "block:ffff6666-0000-0000-0000-000000000000";
        const unsubs = [];
        // The threshold is 200; go comfortably past it.
        for (let i = 0; i < 260; i++) {
            unsubs.push(
                muxEventSubscribe({ eventType: "test:leak", scope, handler: () => {} }),
            );
        }

        expect(warn).toHaveBeenCalledTimes(1);
        expect(String(warn.mock.calls[0][0])).toContain("test:leak");
        // The payload stayed bounded the whole time despite the leak.
        expect(lastScopes()).toEqual([scope]);

        unsubs.forEach((u) => u());
        warn.mockRestore();
    });
});

describe("a window follows the output of the blocks it reads, and no others", () => {
    const file = (zoneid: string, filename: string, data64 = "eA==") => ({ zoneid, filename, fileop: "append", data64 });
    const blockfile = (data: any) => ({ event: "blockfile", scopes: [`block:${data.zoneid}`], data }) as any;
    const askedFor = () => (lastCommand().command === "eventsub" ? [...lastScopes()].sort() : []);

    it("asks srv for a block's output when a pane reads it, and gives it up with the last reader", () => {
        const first = getFileSubject("blk-a", "term");
        expect(askedFor()).toEqual(["block:blk-a"]);
        const second = getFileSubject("blk-a", "term");
        const other = getFileSubject("blk-b", "output");
        expect(askedFor()).toEqual(["block:blk-a", "block:blk-b"]);
        first.release();
        expect(askedFor()).toEqual(["block:blk-a", "block:blk-b"]);
        second.release();
        expect(askedFor()).toEqual(["block:blk-b"]);
        other.release();
        expect(lastCommand().command).toBe("eventunsub");
    });

    it("asks once for a block whose two files are read, and keeps it until both are let go", () => {
        const term = getFileSubject("blk-c", "term");
        const output = getFileSubject("blk-c", "output");
        expect(askedFor()).toEqual(["block:blk-c"]);
        term.release();
        expect(askedFor()).toEqual(["block:blk-c"]);
        output.release();
        expect(lastCommand().command).toBe("eventunsub");
    });

    it("asks srv again when a pane reads a block the window already follows, so a reopened pane repairs a refused ask", () => {
        const first = getFileSubject("blk-r", "output");
        const asked = sent.length;
        const second = getFileSubject("blk-r", "output");
        expect(sent.length).toBe(asked + 1);
        expect(lastCommand().command).toBe("eventsub");
        expect(askedFor()).toEqual(["block:blk-r"]);
        first.release();
        second.release();
        expect(lastCommand().command).toBe("eventunsub");
    });

    it("hands an event to the pane that reads that file, and to no other", () => {
        const seen: string[] = [];
        const term = getFileSubject("blk-d", "term");
        const output = getFileSubject("blk-d", "output");
        term.subscribe((e: any) => seen.push(`term:${e.data64}`));
        output.subscribe((e: any) => seen.push(`output:${e.data64}`));
        handleMuxEvent(blockfile(file("blk-d", "term", "dA==")));
        handleMuxEvent(blockfile(file("blk-d", "output", "bw==")));
        handleMuxEvent(blockfile(file("blk-x", "term", "eg==")));
        expect(seen).toEqual(["term:dA==", "output:bw=="]);
        term.release();
        output.release();
    });
});

describe("a reconnect while events are still held", () => {
    it("subscribes again although a held event's subscriber throws", () => {
        vi.useFakeTimers();
        const logged = vi.spyOn(console, "error").mockImplementation(() => {});
        try {
            __resetTabSwitchCover();
            const seen: string[] = [];
            const off = muxEventSubscribe({
                eventType: "tool_chunk",
                handler: (event: any) => {
                    seen.push(event.data);
                    if (event.data === "bad") throw new Error("subscriber failed");
                },
            });
            beginTabSwitchCover("tab-2");
            revealTabSwitchCover(1);
            handleMuxEvent({ event: "tool_chunk", data: "bad", scopes: [] } as any);
            handleMuxEvent({ event: "tool_chunk", data: "next", scopes: [] } as any);
            sent.length = 0;
            mpsReconnectHandler();
            expect(seen).toEqual(["bad", "next"]);
            expect(sent.map((m) => m.command)).toContain("eventsub");
            off();
        } finally {
            logged.mockRestore();
            __resetTabSwitchCover();
            vi.useRealTimers();
        }
    });
});
