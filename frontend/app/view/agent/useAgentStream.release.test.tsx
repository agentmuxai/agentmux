// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A closed agent pane lets go of its block's output. The hook takes the block's file subject (store/mps.ts), and srv sends
 * the window that block's output for as long as the subject is held. This counts the block scopes the window still asks for
 * after its panes are gone.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const { sent } = vi.hoisted(() => ({ sent: [] as any[] }));
vi.mock("@/app/store/ws", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/store/ws")>()),
    sendRawRpcMessage: (msg: any) => void sent.push(msg),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: new Proxy({}, { get: () => async () => [] }) }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { registerPane, unregisterPane } from "@/app/store/agent-pane-registration";
import { __resetStreamSchedulerForTests } from "./stream-scheduler";
import { useAgentStream } from "./useAgentStream";

/** The blocks whose output the window asks srv for, by the last message about `blockfile`. */
function followed(): string[] {
    const last = sent.filter((m) => (m.data?.event ?? m.data) === "blockfile").at(-1);
    return last?.command === "eventsub" ? (last.data.scopes ?? []) : [];
}

function openPane(blockId: string): () => void {
    const model = registerPane(blockId, { agentId: blockId });
    const { unmount } = render(() => {
        useAgentStream({
            blockId,
            model,
            outputFormat: "claude-stream-json",
            documentNodes: model.document,
            turnPhase: () => model.state.turnPhase,
            compacting: () => model.state.compacting,
            enabled: true,
            provider: "claude",
            agentName: blockId,
        });
        return <div />;
    });
    return () => {
        unmount();
        unregisterPane(blockId);
    };
}

describe("a closed agent pane's output feed", () => {
    beforeEach(() => {
        sent.length = 0;
        vi.useFakeTimers();
        __resetStreamSchedulerForTests();
    });
    afterEach(() => {
        cleanup();
        __resetStreamSchedulerForTests();
        vi.useRealTimers();
    });

    it("is let go: ten panes opened and closed leave no block followed", () => {
        const blocks = Array.from({ length: 10 }, (_, i) => `release-${i}`);
        const close = blocks.map(openPane);
        expect(followed()).toHaveLength(10); // the panes do ask for their output while open

        close.forEach((run) => run());
        vi.advanceTimersByTime(1_000);
        expect(followed()).toHaveLength(0);
    });
});
