// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The greeting's buttons are the person's words: they go through the send function the pane gives it (the
 * composer's), never a call of their own, so they arrive with the header typed words get.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const hub = vi.hoisted(() => ({ folder: vi.fn<() => Promise<string | null>>(), agentInput: vi.fn(), agentSend: vi.fn() }));

vi.mock("@/app/store/global", () => ({ getApi: () => ({ showOpenFolderDialog: () => hub.folder() }), atoms: {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ResolvePrereqsCommand: async () => ({ results: [{ tool: "git", found: true }] }),
        AgentInputCommand: hub.agentInput,
        AgentSendCommand: hub.agentSend,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/first-start-state", () => ({
    firstStartForeman: () => "foreman-1",
    firstStartUnspoken: () => "",
    writeFirstStart: async () => {},
}));

import type { DocumentNode } from "../../agent-model/node-types";
import { conversationUnknown } from "../agent/conversation-at-open";
import { ForemanGreeting } from "./ForemanGreeting";

function mount(over: { signedOut?: boolean; agentId?: string; readFailed?: boolean } = {}) {
    const feed = { readiness: { phase: () => "live" as const, pendingGates: () => [] }, history: { openFailed: () => over.readFailed ?? false } };
    const send = vi.fn();
    const [nodes, setNodes] = createSignal<DocumentNode[]>([]);
    render(() => (
        <ForemanGreeting
            agentId={over.agentId ?? "foreman-1"}
            documentNodes={nodes}
            loading={() => conversationUnknown(feed)}
            providerName={() => "Claude"}
            signedIn={() => !over.signedOut}
            signedOut={() => over.signedOut ?? false}
            send={send}
        />
    ));
    return { send, setNodes };
}

afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

describe("the foreman's greeting", () => {
    it("sends a button's words once, through the composer's send and no other way", () => {
        const { send } = mount();
        const button = screen.getByTestId("foreman-start-around");
        fireEvent.click(button);
        fireEvent.click(button);
        expect(send).toHaveBeenCalledTimes(1);
        expect(send).toHaveBeenCalledWith("Show me around");
        expect(hub.agentInput).not.toHaveBeenCalled();
        expect(hub.agentSend).not.toHaveBeenCalled();
    });

    it("asks for the folder first, and sends nothing when that is cancelled", async () => {
        hub.folder.mockResolvedValueOnce(null).mockResolvedValueOnce("/work/shop");
        const { send } = mount();
        const button = screen.getByTestId("foreman-start-project");
        fireEvent.click(button);
        await waitFor(() => expect(hub.folder).toHaveBeenCalledTimes(1));
        // The button is locked until the folder window has answered.
        await new Promise((r) => setTimeout(r, 0));
        expect(send).not.toHaveBeenCalled();
        fireEvent.click(button);
        await waitFor(() => expect(send).toHaveBeenCalledWith("Work on a project I have: /work/shop"));
    });

    it("is not drawn over a conversation that could not be read", () => {
        mount({ readFailed: true });
        expect(screen.queryByTestId("foreman-greeting")).toBeNull();
    });

    it("sends nothing while signed out", () => {
        const { send } = mount({ signedOut: true });
        fireEvent.click(screen.getByTestId("foreman-start-new"));
        expect(send).not.toHaveBeenCalled();
    });

    it("is only the foreman's, and goes once something is said", () => {
        mount({ agentId: "someone-else" });
        expect(screen.queryByTestId("foreman-greeting")).toBeNull();
        cleanup();
        const { setNodes } = mount();
        setNodes([{ type: "user_message", id: "s", message: "context", isStartup: true }] as DocumentNode[]);
        expect(screen.queryByTestId("foreman-greeting")).not.toBeNull();
        // A sign-in line is AgentMux's, not something said: the greeting stays and leaves it in view.
        setNodes([{ type: "markdown", id: "system_notification_sign_in", content: "✓ Logged in" }] as DocumentNode[]);
        expect(document.querySelector(".start-greeting--rows")).not.toBeNull();
        setNodes([{ type: "user_message", id: "m", message: "hi" }] as DocumentNode[]);
        expect(screen.queryByTestId("foreman-greeting")).toBeNull();
    });
});
