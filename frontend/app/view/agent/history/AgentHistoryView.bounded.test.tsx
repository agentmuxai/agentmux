// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Opening History puts a bounded number of rows on the page, however long the conversation is and
 * whatever it holds. A tool call that never got its result (a turn cut off by a restart or a crash)
 * stays "running" for ever, and used to keep every row after it mounted.
 *
 * The real view and list; only the transcript reads are stubbed. jsdom has no layout, so the rows
 * counted are the always-mounted ones: the windowed rows above them have no viewport to fill.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { Emitter } from "@/util/emitter";
import { TURN_TAIL_MAX_NODES } from "../../../agent-model/streaming-buffer";
import { snapshot } from "@/app/store/agent-pane-layout-store";

const STREAM = "g:agent:a1:current";
const disk = { lines: [] as string[] };

vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        BlockfileLineCountCommand: vi.fn(async () => ({ count: disk.lines.length, stream: STREAM, gen: "g1" })),
        BlockfileReadRangeCommand: vi.fn(async (_c: unknown, req: { offset: number; limit: number }) => ({
            lines: disk.lines.slice(req.offset, req.offset + req.limit),
            total: disk.lines.length,
            stream: STREAM,
            gen: "g1",
        })),
    },
}));

let subject = new Emitter<unknown>();
vi.mock("@/app/store/mps", () => ({
    getFileSubject: () => Object.assign(subject, { release: () => {} }),
    onMuxEvent: () => () => {},
    muxEventSubscribe: () => () => {},
}));

import { AgentHistoryView, HISTORY_PAGE, HISTORY_PUBLISH_MIN_INTERVAL_MS } from "./AgentHistoryView";
import { resetHistoryPlacesForTests } from "./history-place";

const NODES = 18_000;
/** Tool calls per record: several nodes to a line, so one page of lines holds the whole conversation. */
const PER_LINE = 18;

const ev = (event: object): string => JSON.stringify(event);
const user = (message: string) => ev({ type: "user", message: { role: "user", content: message }, amx: { v: 1, verified: true, origin: { kind: "user" } } });
const calls = (ids: string[]) =>
    ev({ type: "assistant", message: { content: ids.map((id) => ({ type: "tool_use", id, name: "Bash", input: { command: `ls ${id}` } })) } });
const results = (ids: string[]) =>
    ev({ type: "user", message: { content: ids.map((id) => ({ type: "tool_result", tool_use_id: id, content: "ok" })) } });

/** `count` tool calls in turns of `turn` calls each. With `unanswered`, the first call never gets its result. */
function conversation(count: number, turn: number, unanswered: boolean, from = 0): string[] {
    const lines: string[] = [];
    for (let at = from; at < from + count; at += PER_LINE) {
        if ((at - from) % turn === 0) lines.push(user(`q${at}`));
        const ids = Array.from({ length: Math.min(PER_LINE, from + count - at) }, (_, i) => `tu${at + i}`);
        lines.push(calls(ids), results(unanswered && at === from ? ids.slice(1) : ids));
    }
    return lines;
}

const flush = async (ms = 0) => {
    await vi.advanceTimersByTimeAsync(ms);
    for (let i = 0; i < 5; i++) await Promise.resolve();
};

const rows = () => document.querySelectorAll(".agent-document-row").length;
/** The tail's hard limit, and a few rows the window may add. */
const BOUND = 2 * TURN_TAIL_MAX_NODES + 20;

/** How many rows the list has, mounted or not: the windowed ones the layout holds and the mounted tail. */
const listed = () => (snapshot("hist-b:history")?.orderedIds.length ?? 0) + rows();

async function open(): Promise<void> {
    render(() => <AgentHistoryView blockId="hist-b" sourceBlockId="live-b" outputFormat={() => "claude-stream-json"} />);
    await flush(100);
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal(
        "ResizeObserver",
        class {
            observe() {}
            unobserve() {}
            disconnect() {}
        }
    );
    vi.spyOn(console, "info").mockImplementation(() => {});
    subject = new Emitter<unknown>();
});
afterEach(() => {
    cleanup();
    resetHistoryPlacesForTests();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
});

describe.each([
    ["one huge last turn", NODES],
    ["many turns", 36],
])("History over 18,000 nodes, %s", (_name, turn) => {
    it.each([
        ["every call answered", false],
        ["one call never answered", true],
    ])("puts a bounded number of rows on the page: %s", async (_case, unanswered) => {
        disk.lines = conversation(NODES, turn, unanswered);
        await open();
        expect(disk.lines.length).toBeLessThanOrEqual(HISTORY_PAGE);
        expect(listed()).toBeGreaterThanOrEqual(NODES);
        expect(rows()).toBeGreaterThan(0);
        expect(rows()).toBeLessThanOrEqual(BOUND);
    });

    it("stays bounded while it follows a live agent", async () => {
        disk.lines = conversation(NODES, turn, true);
        await open();
        const added = conversation(240, turn, false, NODES);
        const line = disk.lines.length;
        disk.lines.push(...added);
        subject.next({
            fileop: "append",
            data64: btoa(added.map((l) => l + "\n").join("")),
            pos: [{ stream: STREAM, gen: "g1", line, lines: line + added.length }],
        });
        await flush(2 * HISTORY_PUBLISH_MIN_INTERVAL_MS);
        expect(rows()).toBeGreaterThan(0);
        expect(rows()).toBeLessThanOrEqual(BOUND);
    });
});

describe("closing History", () => {
    it("takes its rows and its layout with it", async () => {
        disk.lines = conversation(360, 36, false);
        await open();
        expect(rows()).toBeGreaterThan(0);
        cleanup();
        expect(rows()).toBe(0);
        expect(snapshot("hist-b:history")).toBeNull();
    });
});
