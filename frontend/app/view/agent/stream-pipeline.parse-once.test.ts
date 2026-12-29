// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** One transcript line is parsed once: the event it holds is not written out as JSON and read back on the way to its node. */

import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: new Proxy({}, { get: () => async () => undefined }) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { DocumentNode } from "../../agent-model/types";
import { parseHistoryLines } from "./parseHistoryLines";
import { createStreamPipeline, createStreamState, parseRecords } from "./stream-pipeline";

/** A tool's result: the largest events a transcript has. Its text marks the JSON calls that carry it. */
const MARK = "x".repeat(10_000);
const RESULT_LINE = JSON.stringify({
    type: "user",
    message: { role: "user", content: [{ type: "tool_result", tool_use_id: "t1", content: MARK }] },
});

/** How many times the result's text goes through JSON.parse and JSON.stringify while `run` runs. */
function countJson(run: () => void): { parsed: number; written: number } {
    const parse = JSON.parse;
    const stringify = JSON.stringify;
    const seen = { parsed: 0, written: 0 };
    vi.spyOn(JSON, "parse").mockImplementation((text, reviver) => {
        if (typeof text === "string" && text.includes(MARK)) seen.parsed++;
        return parse(text, reviver);
    });
    vi.spyOn(JSON, "stringify").mockImplementation(((value: any, ...rest: any[]) => {
        const text = (stringify as any)(value, ...rest);
        if (typeof text === "string" && text.includes(MARK)) seen.written++;
        return text;
    }) as typeof JSON.stringify);
    try {
        run();
    } finally {
        vi.restoreAllMocks();
    }
    return seen;
}

describe("a transcript line with a large tool result", () => {
    afterEach(() => vi.restoreAllMocks());

    it("is parsed once and never written back to JSON when it arrives live", () => {
        const nodes: DocumentNode[] = [];
        const nothing = vi.fn(() => []);
        const queue = {
            pushNewNode: (n: DocumentNode) => nodes.push(n),
            pushUpdatedNode: (n: DocumentNode) => nodes.push(n),
            pushToolChunk: nothing,
            scheduleFlush: nothing,
            flushNow: nothing,
            hasPendingNewOrUpdated: () => nodes.length > 0,
            pendingNewNodes: () => nodes,
        };
        const pipeline = createStreamPipeline(createStreamState("claude-stream-json", "agent"), {
            blockId: "parse-once",
            agentName: "agent",
            model: { dispatchPane: nothing, dispatchDoc: nothing },
            documentNodes: () => [],
            queue,
            rawQueue: queue,
            memory: { isHiding: () => false, onSessionEnd: () => null, maybeFireDeferred: nothing, catchUp: nothing, trigger: nothing },
            currentContextWindow: () => 200_000,
            isNewSession: () => false,
            readThinkingHeadline: () => null,
            readsUsage: true,
            finalizeTurn: nothing,
        } as any);

        const seen = countJson(() => parseRecords(pipeline, RESULT_LINE + "\n"));
        expect(JSON.stringify(nodes)).toContain(MARK); // the result did become a node
        expect(seen).toEqual({ parsed: 1, written: 0 });
    });

    it("is parsed once and never written back to JSON when it is loaded as history", () => {
        let nodes: DocumentNode[] = [];
        const seen = countJson(() => {
            nodes = parseHistoryLines([RESULT_LINE], "claude-stream-json", "agent").nodes;
        });
        expect(JSON.stringify(nodes)).toContain(MARK);
        expect(seen).toEqual({ parsed: 1, written: 0 });
    });
});
