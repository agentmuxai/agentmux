// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A hidden pane holds its transcript records (transcript-cursor.ts `hold`), while a tool's output lines come by their
 * own subscription and are dropped by the reducer when the node they belong to is not in the document yet. So the
 * record that makes the node has to be placed before the first of its lines.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/ws", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/ws")>()),
    sendRawRpcMessage: () => {},
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: new Proxy({}, { get: () => async () => [] }) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/block/pane-tab-visibility", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/block/pane-tab-visibility")>()),
    usePaneTabVisibility: () => () => "hidden",
}));

import { registerPane, unregisterPane } from "@/app/store/agent-pane-registration";
import { setKeepAliveBlockDormant } from "@/app/store/block-component-registry";
import { handleMuxEvent } from "@/app/store/mps";
import { HIDDEN_DELAY_MS, __resetStreamSchedulerForTests } from "./stream-scheduler";
import { useAgentStream } from "./useAgentStream";

const BLOCK = "hidden-output";
const LINES = 40;

const send = (event: string, data: object) => handleMuxEvent({ event, scopes: [`block:${BLOCK}`], data } as any);
const record = (frame: object) =>
    send("blockfile", {
        zoneid: BLOCK,
        filename: "output",
        fileop: "append",
        data64: Buffer.from(JSON.stringify(frame) + "\n").toString("base64"),
    });
const call = {
    type: "assistant",
    message: { id: "m1", content: [{ type: "tool_use", id: "t1", name: "Bash", input: { command: "seq 40" } }], stop_reason: "tool_use" },
};
const outputLine = (i: number) =>
    send("tool_chunk", { op: "chunk", tool_id: "t1", kind: "stdout", content: `line ${i}\n`, timestamp: 1_000 + i });

describe("a command's output in a hidden tab", () => {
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

    function mount() {
        const model = registerPane(BLOCK, { agentId: BLOCK });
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
        vi.advanceTimersByTime(20_000);
        return model;
    }
    const lines = (model: ReturnType<typeof mount>) =>
        (model.document().find((n) => n.type === "tool") as unknown as { log?: { chunks: { content: string }[] } } | undefined)?.log?.chunks.map(
            (c) => c.content,
        ) ?? [];
    const all = Array.from({ length: LINES }, (_, i) => `line ${i}\n`);

    it("keeps every line that arrives right after the call's record", () => {
        const model = mount();
        record(call);
        for (let i = 0; i < LINES; i++) outputLine(i);
        vi.advanceTimersByTime(HIDDEN_DELAY_MS * 4);
        expect(lines(model)).toEqual(all);
    });

    it("keeps every line when an earlier command's line still waits to be written", () => {
        const model = mount();
        record({ type: "assistant", message: { id: "m0", content: [{ type: "tool_use", id: "t0", name: "Bash", input: {} }], stop_reason: "tool_use" } });
        send("tool_chunk", { op: "chunk", tool_id: "t0", kind: "stdout", content: "earlier\n", timestamp: 500 });
        // The first call is placed; its line's write is still waiting for the slow slot.
        vi.advanceTimersByTime(20);
        record(call);
        for (let i = 0; i < LINES; i++) outputLine(i);
        vi.advanceTimersByTime(HIDDEN_DELAY_MS * 4);
        const second = model.document().filter((n) => n.type === "tool")[1] as unknown as { log?: { chunks: { content: string }[] } } | undefined;
        expect(second?.log?.chunks.map((c) => c.content) ?? []).toEqual(all);
    });

    it("keeps every line when other records arrive between them", () => {
        const model = mount();
        record(call);
        for (let i = 0; i < LINES; i++) {
            record({ type: "stderr", text: `ordinary warning ${i}` });
            outputLine(i);
        }
        vi.advanceTimersByTime(HIDDEN_DELAY_MS * 4);
        expect(lines(model)).toEqual(all);
    });

    it("keeps every line when they arrive over several frames", () => {
        const model = mount();
        record(call);
        for (let i = 0; i < LINES; i++) {
            outputLine(i);
            vi.advanceTimersByTime(40);
        }
        vi.advanceTimersByTime(HIDDEN_DELAY_MS * 4);
        expect(lines(model)).toEqual(all);
    });
});
