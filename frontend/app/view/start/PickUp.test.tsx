// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** No row under "Pick up again" is a name and a time with nothing between them. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const row = (agent_id: string, state: string) => ({ agent_id, name: agent_id, state });

vi.mock("@/app/deeplinks/open", () => ({ openDestination: async () => {} }));
vi.mock("@/app/modals/palette-agents", () => ({ goToAgent: async () => {} }));
vi.mock("@/app/notification/attention-list", () => ({ attentionItems: () => [] }));
vi.mock("@/app/notification/waiting-for-you", () => ({ waitingText: () => undefined }));
vi.mock("@/app/store/agent-runtime-live", () => ({
    sharedAgentRuntime: () => ({ rows: () => [row("busy", "working"), row("rested", "idle"), row("locked", "signed_out")] }),
}));
vi.mock("@/app/store/global", () => ({ atoms: { activeTabId: () => "tab" }, MOS: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        HistoryAgentsCommand: async () => ({
            agents: [
                { definition_id: "rested", last_active_ms: 2, deleted: false },
                { definition_id: "locked", last_active_ms: 1, deleted: false },
            ],
        }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("./empty-tab", () => ({ knownAgents: () => ["busy", "rested", "locked"].map((id) => ({ id, name: id })) }));

import { PickUp } from "./PickUp";

afterEach(cleanup);

describe("a row with nothing known about the agent", () => {
    it("still says something, and says ready only when the agent is", async () => {
        const { container } = render(() => <PickUp tabId="tab" />);
        const notes = () => [...container.querySelectorAll(".start-row-note")].map((el) => el.textContent);
        await vi.waitFor(() => expect(notes()).toEqual(["Working", "Ready", "Signed out"]));
    });
});
