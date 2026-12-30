// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A pane torn off and brought straight back shows the agent's draft as it is now, not the copy this window had. */

import { cleanup, render, screen, fireEvent } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ draft: "" }));
vi.mock("@/app/store/rpc-api", async (orig) => {
    const real = (await orig()) as { RpcApi: Record<string, unknown> };
    return {
        ...real,
        RpcApi: {
            ...real.RpcApi,
            AgentInputDraftCommand: async (_c: unknown, d: { text?: string }) => {
                if (d.text !== undefined) hub.draft = d.text;
                return { text: hub.draft || null };
            },
            AgentInputHistoryCommand: () => Promise.resolve({ entries: [] }),
        },
    };
});
vi.mock("@/app/store/services", () => ({ WorkspaceService: { TearOffBlock: () => Promise.resolve("ws-new") } }));
vi.mock("@/store/global", async (orig) => ({ ...(await orig<object>()), getApi: () => ({ windows: { openFloatingPane: async () => {} } }) }));
vi.mock("@/layout/lib/layoutModelHooks", async (orig) => ({ ...(await orig<object>()), getLayoutModelForStaticTab: () => ({}) }));
// Dropping the pane from the layout takes its view down.
vi.mock("@/app/drag/pane-tearoff", () => ({ rollBackPaneTearOff: vi.fn(), removeTornOffPane: () => cleanup() }));
vi.mock("@/app/drag/tear-off-pool-helper", () => ({ measureSourcePaneSize: () => ({ width: 720, height: 480 }) }));

import { tearOffPane } from "@/app/drag/tear-off-pane";
import type { AgentViewModel } from "../agent-model";
import { AgentFooter } from "./AgentFooter";

afterEach(() => cleanup());

const vm = {
    blockId: "torn-off-pane",
    blockAtom: () => ({ meta: { agentId: "agent-torn-off" } }) as any,
    voiceTargetRef: { current: null },
    focusTargetRef: { current: null },
} as unknown as AgentViewModel;

const mount = () => {
    render(() => <AgentFooter agentName="Test" viewModel={vm} onSendMessage={() => {}} />);
    return screen.getByPlaceholderText(/Send message to/) as HTMLTextAreaElement;
};

describe("a pane torn off and brought back at once", () => {
    it("shows what was written in the other window", async () => {
        const ta = mount();
        ta.value = "half a mess";
        fireEvent.input(ta);
        await tearOffPane({ pane: { blockId: vm.blockId, members: [vm.blockId] }, sourceTabId: "t", sourceWsId: "w", screenX: 0, screenY: 0 });
        // Bringing it back is another drag: srv has answered the draft write long before.
        await new Promise((done) => setTimeout(done));
        hub.draft = "half a message, finished in the other window";
        const back = mount();
        await vi.waitFor(() => expect(back.value).toBe("half a message, finished in the other window"));
    });
});
