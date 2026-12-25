// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/agent-names", () => ({
    followAgentNames: () => {},
    agentRoster: () => [
        { id: "uid-1", slug: "jory", name: "Jory" },
        { id: "uid-2", slug: "pell", name: "Pell" },
    ],
}));

import { setChatClient } from "./chat-client";
import { conversation, createFakeChat, ME, type FakeChat } from "./chat-fake-client";
import { ChatMembers } from "./chat-members";
import type { ChatConversation, ChatPrincipal } from "./chat-model";
import { chatConversations, chatSelf, resetChatStore, retainChat } from "./chat-store";

const jory: ChatPrincipal = { kind: "agent", id: "jory", name: "Jory" };
let fake: FakeChat;
let release: () => void;
const onClose = vi.fn();

const group = (over: Partial<ChatConversation> = {}): ChatConversation =>
    conversation({
        id: "g1",
        name: "ops",
        kind: "group",
        members: [
            { principal: ME, role: "owner", joined: 1 },
            { principal: jory, role: "member", joined: 1 },
        ],
        ...over,
    });

/** The conversation as the store holds it, kept once it is gone: the screen above the panel closes it then. */
let lastShown: ChatConversation;
const shown = () => (lastShown = chatConversations().find((c) => c.id === "g1") ?? lastShown);

async function open(c: ChatConversation) {
    fake = createFakeChat([c]);
    setChatClient(fake);
    release = retainChat();
    await vi.waitFor(() => expect(chatSelf()).not.toBeNull());
    await vi.waitFor(() => expect(chatConversations().length).toBe(1));
    return render(() => <ChatMembers conversation={shown()} onClose={onClose} />);
}

beforeEach(() => onClose.mockClear());
afterEach(() => {
    cleanup();
    release?.();
    setChatClient(null);
    resetChatStore();
});

describe("the members of a conversation", () => {
    it("lists them, the owner marked, and removes one only after a panel asks inside the row", async () => {
        await open(group());
        expect(screen.getByText("2 members")).toBeTruthy();
        expect(screen.getByText("Owner")).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        const panel = screen.getByRole("group", { name: "Remove Jory from this conversation?" });
        expect(panel).toBeTruthy();
        // Nothing is removed until it is confirmed.
        expect(fake.conversations[0].members.length).toBe(2);
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(screen.queryByRole("group")).toBeNull();
        expect(fake.conversations[0].members.length).toBe(2);
        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        const confirm = screen.getAllByRole("button", { name: "Remove" }).at(-1)!;
        fireEvent.click(confirm);
        await waitFor(() => expect(fake.conversations[0].members.map((m) => m.principal.id)).toEqual(["me"]));
    });

    it("offers no Remove to a member who does not own the conversation", async () => {
        await open(
            group({
                members: [
                    { principal: jory, role: "owner", joined: 1 },
                    { principal: ME, role: "member", joined: 1 },
                ],
            }),
        );
        expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
    });

    it("leaves only after it asks, then closes", async () => {
        await open(group());
        fireEvent.click(screen.getByRole("button", { name: "Leave" }));
        screen.getByRole("group", { name: "Leave ops?" });
        expect(fake.conversations.length).toBe(1);
        fireEvent.click(screen.getAllByRole("button", { name: "Leave" }).at(-1)!);
        await waitFor(() => expect(onClose).toHaveBeenCalledTimes(1));
        expect(fake.conversations.length).toBe(0);
    });

    it("adds someone from the picker, and shows srv's reason when it refuses", async () => {
        await open(group());
        fireEvent.click(screen.getByRole("button", { name: "Add someone" }));
        fake.refuseAction = "only the owner adds";
        fireEvent.click(await screen.findByRole("button", { name: /Pell/ }));
        await screen.findByText("Couldn't do that: only the owner adds");
        expect(fake.conversations[0].members.length).toBe(2);
        fireEvent.click(screen.getByRole("button", { name: /Pell/ }));
        await waitFor(() => expect(fake.conversations[0].members.map((m) => m.principal.id)).toContain("pell"));
    });

    it("blocks someone only after a panel asks, then offers to take the block off", async () => {
        await open(group());
        // Not offered against yourself: the one Block is Jory's.
        expect(screen.getAllByRole("button", { name: "Block" }).length).toBe(1);
        fireEvent.click(screen.getByRole("button", { name: "Block" }));
        // A direct message from someone blocked still arrives, collapsed: the question must not say it can't.
        const asked = screen.getByRole("group", { name: "Block Jory?" }).textContent ?? "";
        expect(asked).toContain("their direct messages are collapsed");
        expect(asked).not.toContain("can't message you");
        expect(fake.blockedKeys.size).toBe(0);
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(screen.queryByRole("group")).toBeNull();
        expect(fake.blockedKeys.size).toBe(0);
        fireEvent.click(screen.getByRole("button", { name: "Block" }));
        fireEvent.click(screen.getAllByRole("button", { name: "Block" }).at(-1)!);
        await waitFor(() => expect([...fake.blockedKeys]).toEqual(["agent:jory"]));
        await screen.findByText("Blocked");
        expect(screen.queryByRole("group")).toBeNull();
        // Taking it off asks nothing, and leaves them in the conversation.
        fireEvent.click(screen.getByRole("button", { name: "Unblock" }));
        await waitFor(() => expect(fake.blockedKeys.size).toBe(0));
        await waitFor(() => expect(screen.queryByText("Blocked")).toBeNull());
        expect(fake.conversations[0].members.length).toBe(2);
    });

    it("shows who is already blocked, and offers a block in a message between two", async () => {
        const c = group({ kind: "dm" });
        fake = createFakeChat([c]);
        fake.blockedKeys.add("agent:jory");
        setChatClient(fake);
        release = retainChat();
        await vi.waitFor(() => expect(chatConversations().length).toBe(1));
        render(() => <ChatMembers conversation={shown()} onClose={onClose} />);
        await screen.findByText("Blocked");
        expect(screen.getByRole("button", { name: "Unblock" })).toBeTruthy();
    });

    it("shows srv's reason when a block is refused, and blocks nothing", async () => {
        await open(group());
        fireEvent.click(screen.getByRole("button", { name: "Block" }));
        fake.refuseAction = "not now";
        fireEvent.click(screen.getAllByRole("button", { name: "Block" }).at(-1)!);
        await screen.findByText("Couldn't do that: not now");
        expect(fake.blockedKeys.size).toBe(0);
    });

    it("brings a question into view when it opens, because the panel scrolls", async () => {
        const scrollIntoView = vi.fn();
        (Element.prototype as unknown as { scrollIntoView: unknown }).scrollIntoView = scrollIntoView;
        await open(group());
        fireEvent.click(screen.getByRole("button", { name: "Block" }));
        await waitFor(() => expect(scrollIntoView).toHaveBeenCalledWith({ block: "nearest" }));
        scrollIntoView.mockClear();
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        fireEvent.click(screen.getByRole("button", { name: "Leave" }));
        await waitFor(() => expect(scrollIntoView).toHaveBeenCalledTimes(1));
        delete (Element.prototype as unknown as { scrollIntoView?: unknown }).scrollIntoView;
    });

    it("mutes with the switch", async () => {
        await open(group());
        fireEvent.click(screen.getByRole("switch"));
        await waitFor(() => expect(fake.conversations[0].muted).toBe(true));
    });

    it("offers only mute for a message between two and for a conversation a system makes", async () => {
        await open(group({ kind: "dm" }));
        expect(screen.queryByRole("button", { name: "Add someone" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Leave" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Remove" })).toBeNull();
        expect(screen.getByRole("switch")).toBeTruthy();
        cleanup();
        release();
        await open(group({ kind: "channel", system_ref: "repo:acme/web" }));
        expect(screen.queryByRole("button", { name: "Add someone" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Leave" })).toBeNull();
        cleanup();
        release();
        await open(group({ kind: "system" }));
        expect(screen.queryByRole("button", { name: "Add someone" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Leave" })).toBeNull();
    });
});
