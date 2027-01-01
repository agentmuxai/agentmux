// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The agent pane of an agent that moved: where it went and the way back, in place of the conversation, until it is brought back. */
import type { AgentRuntime } from "@/types/rpc/AgentRuntime";
import { cleanup, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const settled = vi.hoisted(() => vi.fn());
vi.mock("@/app/tab/agent-mount-watch", () => ({ agentMountSettled: (id: string) => settled(id) }));
const [rowNow, setRow] = createSignal<AgentRuntime | undefined>(undefined);
vi.mock("@/app/store/agent-runtime-live", () => ({ sharedAgentRuntime: () => ({ rowOfBlock: () => rowNow() }) }));
vi.mock("./agent-view", () => ({ AgentPresentationView: () => <div data-testid="presentation" /> }));
vi.mock("./components/AgentPicker", () => ({ AgentPicker: () => <div data-testid="picker" /> }));
vi.mock("./history/AgentHistoryTabView", () => ({ AgentHistoryTabView: () => <div data-testid="history" /> }));
vi.mock("./components/AgentMovePanel", () => ({
    AgentMovePanel: (p: { agentId: string; agentName: string }) => <div data-testid="move-panel">{`${p.agentName}:${p.agentId}`}</div>,
}));

import { isRemotePane, REMOTE_AGENT_KEY, REMOTE_COMPUTER_KEY } from "@/app/store/remote-pane-guard";
import { AgentBlockContent } from "./agent-block-content";

const row = (extra: Partial<AgentRuntime> = {}): AgentRuntime => ({
    agent_id: "uid-a",
    state: "stopped",
    desired: "stopped",
    name: "Alpha",
    provider: "claude",
    icon: "",
    runtime: "host",
    ...extra,
});
const model = (agentId?: string) => ({ blockId: "blk", blockAtom: () => ({ oid: "blk", meta: agentId ? { agentId } : {} }), agentDefinitions: () => [], progressBarMount: undefined }) as never;

describe("the agent pane of a moved agent", () => {
    afterEach(() => {
        cleanup();
        settled.mockReset();
        setRow(undefined);
    });

    it("shows where it went and the way back instead of the conversation, and the conversation again once the mark is cleared", () => {
        setRow(row({ handover: { state: "moved", to: "chamber", at_ms: 1_700_000_000_000 } }));
        render(() => <AgentBlockContent model={model("uid-a")} />);
        expect(screen.getByTestId("agent-moved-pane").textContent).toContain("Moved to chamber");
        expect(screen.getByTestId("move-panel").textContent).toBe("Alpha:uid-a");
        expect(screen.queryByTestId("presentation")).toBeNull();
        expect(settled).toHaveBeenCalledWith("blk");
        setRow(row());
        expect(screen.queryByTestId("agent-moved-pane")).toBeNull();
        expect(screen.getByTestId("presentation")).toBeTruthy();
    });

    it("says handed over for an agent that is on its way, and shows the conversation for an agent that is here", () => {
        setRow(row({ handover: { state: "handed_over", to: "a file", at_ms: 1 } }));
        render(() => <AgentBlockContent model={model("uid-a")} />);
        expect(screen.getByTestId("agent-moved-pane").textContent).toContain("Handed over");
        cleanup();
        setRow(row());
        render(() => <AgentBlockContent model={model("uid-a")} />);
        expect(screen.getByTestId("presentation")).toBeTruthy();
    });

    it("leaves the picker alone for a pane with no agent", () => {
        render(() => <AgentBlockContent model={model()} />);
        expect(screen.getByTestId("picker")).toBeTruthy();
        expect(screen.queryByTestId("agent-moved-pane")).toBeNull();
    });
});

// A pane moved to another tab mounts there before the old one is disposed, both under one block id.
describe("the remote mark of a moved pane", () => {
    afterEach(() => cleanup());

    it("stays for the newer pane when the older one goes, so its calls are still held back", () => {
        const meta = { [REMOTE_COMPUTER_KEY]: "other-computer", [REMOTE_AGENT_KEY]: "their-agent" };
        const remote = { blockId: "blk-remote", blockAtom: () => ({ oid: "blk-remote", meta }), agentDefinitions: () => [], progressBarMount: undefined } as never;
        const older = render(() => <AgentBlockContent model={remote} />);
        const newer = render(() => <AgentBlockContent model={remote} />);

        older.unmount();
        expect(isRemotePane("blk-remote")).toBe(true);

        newer.unmount();
        expect(isRemotePane("blk-remote")).toBe(false);
    });
});
