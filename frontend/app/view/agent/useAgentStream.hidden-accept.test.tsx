// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A message that waited for the turn to end goes out while the pane is hidden. A hidden pane places its transcript
 * slowly (stream-inbox.ts, then the cursor's hold), while srv's "accepted" event is handled at once, so the pane has
 * to place what is waiting first: otherwise the question lands above the previous answer, and that answer's late
 * `result` closes the new turn.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type FileListener = (msg: { fileop: string; data64?: string }) => void;
const listeners: FileListener[] = [];
const events = new Map<string, (data: { message_id: string }) => void>();
let visibility = "hidden";

vi.mock("@/app/store/mps", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/mps")>()),
    getFileSubject: () => ({
        subscribe: (fn: FileListener) => {
            listeners.push(fn);
            return { unsubscribe: () => listeners.splice(listeners.indexOf(fn), 1) };
        },
    }),
    onMuxEvent: (name: string, fn: (data: { message_id: string }) => void) => {
        events.set(name, fn);
        return () => events.delete(name);
    },
}));
vi.mock("@/app/store/rpc-api", () => {
    const nothing = new Proxy({}, { get: () => async () => [] });
    return { RpcApi: nothing };
});
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/block/pane-tab-visibility", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/block/pane-tab-visibility")>()),
    usePaneTabVisibility: () => () => visibility,
}));

import { registerPane, unregisterPane } from "@/app/store/agent-pane-registration";
import { WpsEvent } from "@/app/store/mps-events";
import type { PendingMessage } from "../../agent-model/state";
import { __resetStreamSchedulerForTests } from "./stream-scheduler";
import { useAgentStream } from "./useAgentStream";

const BLOCK = "stream-hidden-accept";

function feed(frame: object): void {
    const data64 = Buffer.from(JSON.stringify(frame) + "\n").toString("base64");
    for (const fn of [...listeners]) fn({ fileop: "append", data64 });
}
const reply = (id: string, text: string) => ({
    type: "assistant",
    message: { id, model: "claude-test", content: [{ type: "text", text }], stop_reason: "end_turn" },
});
const result = { type: "result", subtype: "success", duration_ms: 1_000, num_turns: 1 };

describe("a message accepted while the pane is hidden", () => {
    beforeEach(() => {
        visibility = "hidden";
        vi.useFakeTimers({
            now: new Date("2026-11-03T10:00:00Z"),
            toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date", "requestAnimationFrame", "cancelAnimationFrame"],
        });
        vi.spyOn(performance, "now").mockImplementation(() => Date.now() - 1793700000000);
        __resetStreamSchedulerForTests();
    });
    afterEach(() => {
        cleanup();
        __resetStreamSchedulerForTests();
        unregisterPane(BLOCK);
        listeners.length = 0;
        events.clear();
        vi.useRealTimers();
        vi.restoreAllMocks();
    });

    it("lands after the answer before it, and its turn stays open", () => {
        const model = registerPane(BLOCK, { agentId: "hidden" });
        const [pending, setPending] = createSignal<PendingMessage[]>([]);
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
                agentName: "hidden",
                pendingMessages: pending,
            });
            return <div />;
        });
        model.dispatchPane({ type: "TurnStart", at: Date.now(), content: "Q1" });
        setPending([{ id: "q2", text: "Q2", timestamp: Date.now() } as unknown as PendingMessage]);

        // The first turn ends and the waiting message goes out before the hidden pane has placed the answer.
        feed(reply("m1", "A1"));
        feed(result);
        vi.advanceTimersByTime(40);
        events.get(WpsEvent.AgentMessageAccepted)!({ message_id: "q2" });
        vi.advanceTimersByTime(10_000);

        const rows = model.document().map((n) => (n as { content?: string; message?: string }).content ?? (n as { message?: string }).message);
        expect(rows.filter((r) => r === "A1" || r === "Q2")).toEqual(["A1", "Q2"]);
        expect(model.state.turnPhase.kind).not.toBe("Done");
    });
});
