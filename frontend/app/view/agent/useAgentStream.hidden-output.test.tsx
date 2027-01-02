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
const pane = vi.hoisted(() => ({ visibility: "hidden", readRange: async (): Promise<unknown> => ({ lines: [] }) }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: new Proxy({}, { get: (_t, name) => (name === "BlockfileReadRangeCommand" ? () => pane.readRange() : async () => []) }),
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/block/pane-tab-visibility", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/block/pane-tab-visibility")>()),
    usePaneTabVisibility: () => () => pane.visibility,
}));

import { registerPane, unregisterPane } from "@/app/store/agent-pane-registration";
import { setKeepAliveBlockDormant } from "@/app/store/block-component-registry";
import { handleMuxEvent } from "@/app/store/mps";
import { HIDDEN_DELAY_MS, __resetStreamSchedulerForTests } from "./stream-scheduler";
import { useAgentStream } from "./useAgentStream";

const BLOCK = "hidden-output";
const LINES = 40;

const send = (event: string, data: object) => handleMuxEvent({ event, scopes: [`block:${BLOCK}`], data } as any);
const record = (frame: object, line?: number) =>
    send("blockfile", {
        zoneid: BLOCK,
        filename: "output",
        fileop: "append",
        data64: Buffer.from(JSON.stringify(frame) + "\n").toString("base64"),
        ...(line === undefined ? {} : { pos: [{ stream: `b:${BLOCK}`, gen: "g1", line, lines: line + 1 }] }),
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
        pane.visibility = "hidden";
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

    // The turn's end is among the records the pane holds, and a shell's row is already waiting to be written.
    it("leaves the turn done when a shell opened beside its end", () => {
        const model = mount();
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "Q" });
        record(call);
        vi.advanceTimersByTime(HIDDEN_DELAY_MS * 4);
        send("shell_node_create", { shell_id: "s1", cmd: "sleep 1", title: "background", timestamp: Date.now() });
        record({ type: "result", subtype: "success", duration_ms: 1_000, num_turns: 1 });
        outputLine(0); // hands the turn's end on to the cursor, which holds it
        vi.advanceTimersByTime(HIDDEN_DELAY_MS * 4);
        expect(model.document().some((n) => n.type === "shell")).toBe(true);
        expect(model.state.turnPhase.kind).toBe("Done");
    });

    // The call's row is behind a read of the lines the pane missed, so it cannot be placed when the flush runs.
    describe.each(["hidden", "active"])("while a gap is read, in a %s tab", (visibility) => {
        const before = { type: "stderr", text: "before the gap" };
        const served = { lines: [JSON.stringify({ type: "stderr", text: "in the gap" })], stream: `b:${BLOCK}`, gen: "g1" };
        it.each([
            ["brings rows", () => Promise.resolve(served)],
            ["brings nothing", () => Promise.resolve({ lines: [], stream: `b:${BLOCK}`, gen: "g1" })],
            ["fails", () => Promise.reject(new Error("gone"))],
        ])("keeps every line when the read %s", async (_how, answer) => {
            pane.visibility = visibility;
            let finish: () => void = () => {};
            pane.readRange = () => new Promise((resolve, reject) => (finish = () => void answer().then(resolve, reject)));
            const model = mount();
            record(before, 0);
            await vi.advanceTimersByTimeAsync(HIDDEN_DELAY_MS * 2);
            record(call, 2);
            for (let i = 0; i < LINES; i++) outputLine(i);
            await vi.advanceTimersByTimeAsync(HIDDEN_DELAY_MS * 4);
            finish();
            await vi.advanceTimersByTimeAsync(HIDDEN_DELAY_MS * 4);
            expect(lines(model)).toEqual(all);
        });
    });
});
