// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What one flush of a running command's output costs: the document's row list is copied once for the flush, not once
 * for each line in it.
 */

import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: new Proxy({}, { get: () => async () => undefined }) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { registerPane, unregisterPane } from "@/app/store/agent-pane-registration";
import type { DocumentNode, ToolNode } from "../../agent-model/types";
import { createStreamFlushQueue } from "./stream-flush-queue";

const BLOCK = "flush-copies";
const ROWS = 1_234; // a length nothing else in the flush has
const LINES = 50;

describe("a flush of command output", () => {
    afterEach(() => {
        vi.restoreAllMocks();
        unregisterPane(BLOCK);
    });

    it(`copies the row list at most once for ${LINES} lines`, () => {
        const model = registerPane(BLOCK, { agentId: BLOCK });
        const queue = createStreamFlushQueue(model);
        for (let i = 0; i < ROWS - 1; i++) queue.pushNewNode({ type: "markdown", id: `m${i}`, content: `row ${i}` } as DocumentNode);
        queue.pushNewNode({ type: "tool", id: "t1", tool: "Bash", params: { command: "make" }, status: "running" } as unknown as DocumentNode);
        queue.flushNow();
        expect(model.document()).toHaveLength(ROWS);

        for (let i = 0; i < LINES; i++) queue.pushToolChunk("t1", { kind: "stdout", content: `line ${i}\n`, timestamp: 1_000 + i });
        const realSlice = Array.prototype.slice;
        let copies = 0;
        vi.spyOn(Array.prototype, "slice").mockImplementation(function (this: unknown[], ...args: [number?, number?]) {
            if (this.length === ROWS && args.length === 0) copies++;
            return realSlice.apply(this, args);
        });
        queue.flushNow();
        vi.restoreAllMocks();

        const tool = model.document().find((n) => n.id === "t1") as ToolNode;
        expect(tool.log?.chunks).toHaveLength(LINES); // every line arrived
        expect(copies).toBeLessThanOrEqual(1);
    });
});
