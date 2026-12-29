// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A pane that leaves its window (torn off, moved) and comes back shows what was written meanwhile, which is in the agent's
 * draft, not the copy this window had when it left.
 */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ drafts: new Map<string, string>(), inWindow: [] as string[], down: false, unloaded: false }));
vi.mock("@/app/store/rpc-api", async (orig) => {
    const real = (await orig()) as { RpcApi: Record<string, unknown> };
    return {
        ...real,
        RpcApi: {
            ...real.RpcApi,
            AgentInputDraftCommand: async (_c: unknown, d: { agent_id: string; text?: string }) => {
                if (hub.down) throw new Error("the connection is down");
                if (d.text !== undefined) hub.drafts.set(d.agent_id, d.text);
                return { text: hub.drafts.get(d.agent_id) ?? null };
            },
            AgentInputHistoryCommand: () => Promise.resolve({ entries: [] }),
        },
    };
});
vi.mock("@/app/store/global", async (orig) => ({
    ...(await orig<typeof import("@/app/store/global")>()),
    workspace: () => ({ tabids: ["tab-1"] }),
}));
vi.mock("@/app/store/mos", async (orig) => ({
    ...(await orig<typeof import("@/app/store/mos")>()),
    getObjectValue: () => (hub.unloaded ? null : { blockids: hub.inWindow }),
}));

import { AgentFooter } from "./AgentFooter";
import type { AgentViewModel } from "../agent-model";

beforeEach(() => vi.useFakeTimers());
afterEach(() => {
    cleanup();
    vi.useRealTimers();
    hub.down = false;
    hub.unloaded = false;
});

let seq = 0;

/** A box with "first idea" typed in it, then gone from the screen. */
async function typedThenGone() {
    const blockId = `left-window-${seq++}`;
    const agentId = `agent-${blockId}`;
    hub.inWindow = [blockId];
    const vm = {
        blockId,
        blockAtom: () => ({ meta: { agentId } }) as any,
        voiceTargetRef: { current: null },
        focusTargetRef: { current: null },
    } as unknown as AgentViewModel;
    const mount = async () => {
        render(() => <AgentFooter agentName="Test" viewModel={vm} onSendMessage={vi.fn()} />);
        await vi.advanceTimersByTimeAsync(100);
        return screen.getByPlaceholderText(/Send message to/) as HTMLTextAreaElement;
    };
    const ta = await mount();
    ta.value = "first idea";
    fireEvent.input(ta);
    const go = async (leaves: boolean) => {
        if (leaves) hub.inWindow = [];
        cleanup();
        await vi.advanceTimersByTimeAsync(10_000);
    };
    return { agentId, mount, go };
}

describe("a box whose pane left the window", () => {
    it("shows what the other window wrote when the pane comes back", async () => {
        const box = await typedThenGone();
        await box.go(true);
        expect(hub.drafts.get(box.agentId)).toBe("first idea");
        hub.drafts.set(box.agentId, "first idea, rewritten at length");
        expect((await box.mount()).value).toBe("first idea, rewritten at length");
    });

    it("is empty when the message was sent over there", async () => {
        const box = await typedThenGone();
        await box.go(true);
        hub.drafts.set(box.agentId, "");
        expect((await box.mount()).value).toBe("");
    });

    it("keeps its own text when the agent's draft could not be written", async () => {
        const box = await typedThenGone();
        hub.down = true;
        await box.go(true);
        hub.down = false;
        expect((await box.mount()).value).toBe("first idea");
    });

    it("keeps its own text while a window tab is not loaded, and forgets it once the pane proves gone", async () => {
        const box = await typedThenGone();
        hub.unloaded = true;
        await box.go(true);
        hub.drafts.set(box.agentId, "written elsewhere");
        hub.unloaded = false;
        await vi.advanceTimersByTimeAsync(10_000);
        expect((await box.mount()).value).toBe("written elsewhere");
    });

    it("keeps its own text when the window tab never loads", async () => {
        const box = await typedThenGone();
        hub.unloaded = true;
        await box.go(true);
        await vi.advanceTimersByTimeAsync(300_000);
        hub.drafts.set(box.agentId, "written elsewhere");
        expect((await box.mount()).value).toBe("first idea");
    });

    it("keeps its own text while the pane stays in the window", async () => {
        const box = await typedThenGone();
        await box.go(false);
        expect((await box.mount()).value).toBe("first idea");
    });
});
