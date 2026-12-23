// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** When reading a conversation marks it read: not before its newest messages have been on the screen. */

import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import { setChatClient } from "./chat-client";
import { conversation, createFakeChat, type FakeChat } from "./chat-fake-client";
import type { ChatPrincipal } from "./chat-model";
import { chatConversations, chatSelf, resetChatStore, retainChat } from "./chat-store";
import { ChatTimeline } from "./chat-timeline";

const jory: ChatPrincipal = { kind: "agent", id: "jory", name: "Jory" };
let fake: FakeChat;
let release: () => void;

/** jsdom lays nothing out: every element is given this height of content in a 500 px window, scrolled to `top`. */
function layout(height: number): { top: number } {
    const at = { top: 0 };
    Object.defineProperty(HTMLElement.prototype, "scrollHeight", { configurable: true, get: () => height });
    Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 500 });
    Object.defineProperty(HTMLElement.prototype, "scrollTop", { configurable: true, get: () => at.top, set: (v: number) => void (at.top = v) });
    HTMLElement.prototype.scrollIntoView = vi.fn();
    return at;
}

/** Opens a channel with `count` messages from someone else, all unread. */
async function open(count: number): Promise<string> {
    const c = conversation({ id: "g1", name: "ops", kind: "channel" });
    fake = createFakeChat([c]);
    let last = "";
    for (let i = 0; i < count; i++) last = fake.arrive({ conversation: c.id, author: jory, body: `message ${i}` }).id;
    c.unread = count;
    setChatClient(fake);
    release = retainChat();
    await vi.waitFor(() => expect(chatSelf()).not.toBeNull());
    await vi.waitFor(() => expect(chatConversations().length).toBe(1));
    render(() => <ChatTimeline conversation={c} active={true} />);
    await screen.findByText(`message ${count - 1}`);
    await new Promise((r) => setTimeout(r, 0));
    return last;
}

afterEach(() => {
    cleanup();
    release?.();
    setChatClient(null);
    resetChatStore();
    for (const key of ["scrollHeight", "clientHeight", "scrollTop", "scrollIntoView"]) delete (HTMLElement.prototype as unknown as Record<string, unknown>)[key];
});

describe("reading a conversation", () => {
    it("is not marked read while the newest messages are below the screen, and is once they are reached", async () => {
        const at = layout(5000);
        const last = await open(60);
        expect(fake.readUpTo.has("g1")).toBe(false);
        at.top = 4500;
        fireEvent.scroll(screen.getByRole("log"));
        await vi.waitFor(() => expect(fake.readUpTo.get("g1")).toBe(last));
    });

    it("is marked read when everything in it is on the screen", async () => {
        layout(400);
        const last = await open(3);
        await vi.waitFor(() => expect(fake.readUpTo.get("g1")).toBe(last));
    });
});
