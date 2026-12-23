// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Chat can be opened from outside a pane: the status bar's count and a toast's Open go to the People pane. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const opened = vi.hoisted(() => vi.fn(async (..._args: unknown[]) => "block-1"));
vi.mock("@/app/store/block-component-registry", () => ({ openOrFocusPaneIdByView: opened }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ChatListCommand: async () => ({
            me: { kind: "person", id: "local", name: "Me" },
            conversations: [{ id: "c1", kind: "channel", name: "ops", unread: 2, mentions: 0, muted: false, members: [], last_message_at: 1 }],
        }),
        ChatSetPresenceCommand: async () => {},
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/window/window-focus", () => ({ makeWindowFocusSignal: () => () => true }));
vi.mock("./chat-attachment-slots", () => ({ startChatAttachments: () => () => {} }));
// The open is the real `openDestination`: only the window it looks in for a pane is made up (no panes yet).
vi.mock("@/app/store/global", () => ({
    atoms: { activeTabId: () => "tab-1" },
    lanInstancesAtom: () => [],
    workspace: () => undefined,
    MOS: { makeORef: (type: string, id: string) => `${type}:${id}`, getObjectValue: () => ({ blockids: [] }), getMuxObjectAtom: () => () => undefined },
}));

import { ChatStatus } from "@/app/statusbar/ChatStatus";
import { openChat, startChat } from "./chat-service";
import { chatPaneAsked } from "./chat-visibility";

describe("opening Chat from outside a pane", () => {
    let stop: (() => void) | undefined;
    afterEach(() => {
        cleanup();
        stop?.();
        opened.mockClear();
    });

    it("goes to the People pane from the status bar's count", async () => {
        stop = startChat();
        render(() => <ChatStatus />);
        fireEvent.click(await screen.findByRole("button"));
        await vi.waitFor(() => expect(opened).toHaveBeenCalled());
        expect(opened.mock.calls[0]).toEqual(["people", { meta: { view: "people" } }, {}, { switchTabs: true }]);
    });

    it("shows the conversation a toast is about, in the pane already open or a new one", async () => {
        stop = startChat();
        expect(openChat("c1")).toBe(true);
        await vi.waitFor(() => expect(opened).toHaveBeenCalled());
        const show = { "chat:conversation": "c1", "people:person": null };
        expect(opened.mock.calls[0]).toEqual(["people", { meta: { view: "people", ...show } }, show, { switchTabs: true }]);
        // A pane already on this conversation is asked too: its meta does not change.
        await vi.waitFor(() => expect(chatPaneAsked()).toEqual({ paneId: "block-1" }));
    });
});
