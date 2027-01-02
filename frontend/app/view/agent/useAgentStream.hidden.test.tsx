// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane in a tab nobody can see writes its document in the scheduler's slow slot (every HIDDEN_DELAY_MS), however its
 * messages are interleaved. Transcript records and a command's output lines come by two subscriptions; this counts the
 * document writes that a run of both causes before the slow slot is due.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/ws", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/ws")>()),
    sendRawRpcMessage: () => {},
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: new Proxy({}, { get: () => async () => [] }) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { registerPane, unregisterPane } from "@/app/store/agent-pane-registration";
import { setKeepAliveBlockDormant } from "@/app/store/block-component-registry";
import { handleMuxEvent } from "@/app/store/mps";
import { HIDDEN_DELAY_MS, __resetStreamSchedulerForTests } from "./stream-scheduler";
import { useAgentStream } from "./useAgentStream";

const BLOCK = "hidden-writes";
const PAIRS = 20;

const send = (event: string, data: object) => handleMuxEvent({ event, scopes: [`block:${BLOCK}`], data } as any);
const record = (frame: object) =>
    send("blockfile", {
        zoneid: BLOCK,
        filename: "output",
        fileop: "append",
        data64: Buffer.from(JSON.stringify(frame) + "\n").toString("base64"),
    });
const outputLine = (i: number) =>
    send("tool_chunk", { op: "chunk", tool_id: "t1", kind: "stdout", content: `line ${i}\n`, timestamp: 1_000 + i });

describe("an agent pane in a hidden tab", () => {
    beforeEach(() => {
        vi.useFakeTimers({
            now: 1_800_000_000_000,
            toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date", "requestAnimationFrame", "cancelAnimationFrame"],
        });
        vi.spyOn(performance, "now").mockImplementation(() => Date.now() - 1_799_999_000_000);
        __resetStreamSchedulerForTests();
        setKeepAliveBlockDormant(BLOCK, true);
    });
    afterEach(() => {
        cleanup();
        __resetStreamSchedulerForTests();
        setKeepAliveBlockDormant(BLOCK, false);
        unregisterPane(BLOCK);
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it(`writes its document at most once for ${PAIRS} records and output lines that arrive together`, () => {
        const model = registerPane(BLOCK, { agentId: BLOCK });
        const real = model.dispatchDoc.bind(model);
        let writes = 0;
        (model as any).dispatchDoc = (cmd: any, ...rest: any[]) => {
            if (cmd.type === "StreamFlush") writes++; // one for each flush of the pane's queue
            return (real as any)(cmd, ...rest);
        };
        render(() => {
            useAgentStream({
                blockId: BLOCK,
                model,
                outputFormat: "claude-stream-json",
                documentNodes: model.document,
                turnPhase: () => model.state.turnPhase,
                compacting: () => model.state.compacting,
                enabled: true,
                provider: "claude",
                agentName: BLOCK,
            });
            return <div />;
        });
        // Long after the mount, so nothing of the mount itself holds or hurries a flush.
        vi.advanceTimersByTime(20_000);
        writes = 0;

        for (let i = 0; i < PAIRS; i++) {
            record({ type: "stderr", text: `ordinary warning ${i}` });
            outputLine(i);
        }
        const atOnce = writes;
        vi.advanceTimersByTime(HIDDEN_DELAY_MS * 4);
        expect(writes).toBeGreaterThan(0); // the pane did catch up in its slow slot
        expect(atOnce).toBeLessThanOrEqual(1);
    });
});
