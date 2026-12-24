// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A read that starts below a tool's call: the row must still have the call's name and input, although the pane may never
 * load the line the call is on. The real hook over the real reducer and an in-memory transcript.
 */

import { createRoot } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AgentSessionReadCommand: vi.fn(),
        BlockfileLineCountCommand: vi.fn(),
        BlockfileReadRangeCommand: vi.fn(),
        BlockfileReadStateCommand: vi.fn(),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("../virtualization/scroll-memo", () => ({ hasScrolledUpMemo: () => true, noteOlderHistoryLoaded: vi.fn() }));

import type { AgentPaneModel } from "@/app/store/agent-pane-model";
import { update } from "@/app/store/agent-document/reducer";
import { initialState, type AgentDocumentCommand } from "@/app/store/agent-document/types";
import { sleep } from "@/util/util";
import type { ToolNode } from "../../../agent-model/types";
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
        // The newest 200 lines, then a page of 2,000 that starts at the result.
        transcript([call("t1", "/a.ts"), result("t1"), ...filler(2199)]);
        const m = mount();
        await flush();
        await m.hook.loadOlder();
        await flush();

        expect(m.hook.historyOffset()).toBe(1);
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
});
