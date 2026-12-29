// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A read that starts below a tool's call: the row must still have the call's name and input, although the pane may never
 * load the line the call is on. The real hook over the real reducer and an in-memory transcript.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ openTail: vi.fn(), scrolledUp: { value: true } }));

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentSessionReadCommand: vi.fn(),
        BlockfileLineCountCommand: vi.fn(),
        BlockfileReadRangeCommand: vi.fn(),
        BlockfileReadStateCommand: vi.fn(),
        AgentOpenTailCommand: hub.openTail,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("../virtualization/scroll-memo", () => ({ hasScrolledUpMemo: () => hub.scrolledUp.value, noteOlderHistoryLoaded: vi.fn() }));

import type { AgentPaneModel } from "@/app/store/agent-pane-model";
import { update } from "@/app/store/agent-document/reducer";
import { initialState, type AgentDocumentCommand } from "@/app/store/agent-document/types";
import { setLastInputForTests } from "@/app/store/last-input";
import { sleep } from "@/util/util";
import type { ToolNode } from "../../../agent-model/types";
import { __resetOpenTailForTests } from "./open-tail";
import { useHistoryPagination } from "./useHistoryPagination";

let RpcApi: typeof import("@/app/store/rpc-api").RpcApi;
let dispose: (() => void) | null = null;

const user = (text: string) => JSON.stringify({ type: "user", message: { content: text } });
const call = (id: string, file: string) =>
    JSON.stringify({ type: "assistant", message: { role: "assistant", content: [{ type: "tool_use", id, name: "Read", input: { file_path: file } }] } });
const result = (id: string) =>
    JSON.stringify({ type: "user", message: { role: "user", content: [{ type: "tool_result", tool_use_id: id, content: "ok" }] } });
const filler = (n: number) => Array.from({ length: n }, (_, i) => user(`m${i}`));

/** Serve `lines`; a read with `tail_bytes` is cut at line `budgetCut`, as srv cuts a turn bigger than the budget. */
const transcript = (lines: string[], budgetCut = 0) => {
    vi.mocked(RpcApi.BlockfileLineCountCommand).mockResolvedValue({ count: lines.length } as never);
    vi.mocked(RpcApi.BlockfileReadRangeCommand).mockImplementation((async (
        _c: unknown,
        req: { offset: number; limit: number; tail_bytes?: number }
    ) => {
        const from = req.tail_bytes ? Math.max(req.offset, budgetCut) : req.offset;
        return { lines: lines.slice(from, req.offset + req.limit), offset: from, total: lines.length, stream: "b:blk-1", gen: "g1" };
    }) as never);
};
const reads = () => vi.mocked(RpcApi.BlockfileReadRangeCommand).mock.calls.length;

const flush = async () => {
    for (let i = 0; i < 12; i++) await sleep(0);
};

const mount = (over: Record<string, unknown> = {}) => {
    let state = initialState();
    const model = {
        blockId: "blk-1",
        document: () => state.nodes,
        disposed: false,
        dispatchPane: () => [],
        dispatchDoc: (cmd: AgentDocumentCommand) => {
            const r = update(state, cmd);
            state = r.state;
            return r.events;
        },
    } as unknown as AgentPaneModel;
    let hook!: ReturnType<typeof useHistoryPagination>;
    createRoot((d) => {
        dispose = d;
        hook = useHistoryPagination({ blockId: "blk-1", model, outputFormat: () => "claude-stream-json", log: vi.fn(), ...over });
    });
    const rows = () =>
        state.nodes.filter((n): n is ToolNode => n.type === "tool").map((n) => [n.toolName, (n.params as { file_path?: string }).file_path, n.status]);
    return { hook, rows };
};

beforeEach(async () => {
    vi.clearAllMocks();
    hub.openTail.mockReset();
    hub.scrolledUp.value = true; // the first screen only where a test wants it
    __resetOpenTailForTests();
    setLastInputForTests(0);
    ({ RpcApi } = await import("@/app/store/rpc-api"));
});

afterEach(() => {
    dispose?.();
    dispose = null;
});

describe("a read that starts below a tool's call", () => {
    it("names the first row of the usual open", async () => {
        // 201 lines: the newest 200 start at the result.
        transcript([call("t1", "/a.ts"), result("t1"), ...filler(199)]);
        const m = mount();
        await flush();

        expect(m.rows()).toEqual([["Read", "/a.ts", "success"]]);
        expect(m.hook.historyOffset()).toBe(1);
    });

    it("names it on a restore the byte budget cut at a result, without loading more", async () => {
        const lines = [user("go"), call("t1", "/a.ts"), call("t2", "/b.ts"), result("t1"), result("t2")];
        transcript(lines, 3);
        vi.mocked(RpcApi.AgentSessionReadCommand).mockResolvedValue({
            content: JSON.stringify({ schemaVersion: 2, highWaterMark: lines.length, sourceBlockId: "blk-1" }),
        } as never);
        const m = mount({ definitionId: "def-1", restoreBytes: () => 1 });
        await flush();

        expect(m.rows()).toEqual([
            ["Read", "/a.ts", "success"],
            ["Read", "/b.ts", "success"],
        ]);
        expect(m.hook.historyOffset()).toBe(3);
    });

    it("looks further back when the call is far above its result", async () => {
        transcript([call("t1", "/a.ts"), ...filler(500), result("t1"), ...filler(199)]);
        const m = mount();
        await flush();

        expect(m.rows()).toEqual([["Read", "/a.ts", "success"]]);
    });

    it("names the first row of an older page", async () => {
        // The newest 200 lines, then a page of 2,000 that would start at the result: it starts at the turn after it,
        // and the call and its result arrive together in the page before.
        transcript([call("t1", "/a.ts"), result("t1"), ...filler(2199)]);
        const m = mount();
        await flush();
        await m.hook.loadOlder();
        await flush();

        expect(m.hook.historyOffset()).toBe(2);
        expect(m.rows()).toEqual([]);

        await m.hook.loadOlder();
        await flush();

        expect(m.hook.historyOffset()).toBe(0);
        expect(m.rows()).toEqual([["Read", "/a.ts", "success"]]);
    });

    it("reads nothing more when every row has its name", async () => {
        transcript([call("t1", "/a.ts"), result("t1"), ...filler(50)]);
        const m = mount();
        await flush();

        expect(m.rows()).toEqual([["Read", "/a.ts", "success"]]);
        expect(reads()).toBe(1);
    });

    it("stops looking when the call is nowhere above", async () => {
        transcript([...filler(300), result("gone"), ...filler(199)]);
        const m = mount();
        await flush();

        expect(m.rows()).toEqual([["Unknown", undefined, "success"]]);
        // The open, then 200 lines back, then the rest down to the first line.
        expect(reads()).toBe(3);
    });

    it("searches once for an id with no call, however many pages bring it", async () => {
        // The same orphan result is in the newest page and again in the older one.
        transcript([...filler(1999), result("gone"), ...filler(100), result("gone"), ...filler(199)]);
        const m = mount();
        await flush();
        const afterOpen = reads();
        await m.hook.loadOlder();
        await flush();

        expect(reads()).toBe(afterOpen + 1); // the older page's own read
    });

    /** A first screen of the lines from `start`; a fill's read is cut at `budgetCut`. */
    const firstScreen = (lines: string[], start: number, over: Record<string, unknown> = {}, budgetCut = 0) => {
        transcript(lines, budgetCut);
        hub.scrolledUp.value = false;
        hub.openTail.mockResolvedValue({
            lines: lines.slice(start),
            stream: "b:blk-1",
            gen: "g1",
            start_line: start,
            end_line: lines.length,
            total_lines: lines.length,
        });
        return mount(over);
    };
    const filled = () => vi.waitFor(() => expect(vi.mocked(RpcApi.BlockfileReadRangeCommand)).toHaveBeenCalled(), { timeout: 6000 });

    it("starts no search from a first screen while the fill is about to read the call's line", async () => {
        const m = firstScreen([user("go"), call("t1", "/a.ts"), ...filler(20), user("next"), result("t1")], 22);
        await filled();
        await flush();

        expect(m.rows()).toEqual([["Read", "/a.ts", "success"]]);
        expect(reads()).toBe(1); // the fill's page, and no look back
    });

    it("searches after the fill for what it left unnamed", async () => {
        const lines = [call("t1", "/a.ts"), ...filler(5), user("cut"), ...filler(20), user("next"), result("t1")];
        // The fill's page is cut by the byte budget above the call, so it ends with the row still unnamed.
        const m = firstScreen(lines, 27, { restoreBytes: () => 1_000_000 }, 6);
        await vi.waitFor(() => expect(m.rows()).toEqual([["Read", "/a.ts", "success"]]), { timeout: 6000 });

        expect(reads()).toBe(2); // the fill's page, then the look back
    });

    it("looks back at once when no fill follows a first screen", async () => {
        const m = firstScreen([call("t1", "/a.ts"), user("next"), result("t1")], 1, { restoreTurns: () => 4 });
        await flush();

        expect(m.rows()).toEqual([["Read", "/a.ts", "success"]]);
        expect(reads()).toBe(1);
    });
});
