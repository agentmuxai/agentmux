// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import { setChatClient } from "./chat-client";
import { ChatComposer } from "./chat-composer";
import { resetComposeState } from "./chat-compose-state";
import { conversation, createFakeChat, ME, type FakeChat } from "./chat-fake-client";
import type { ChatConversation, ChatPrincipal } from "./chat-model";
import { chatConversations, chatSelf, resetChatStore, retainChat } from "./chat-store";
import { ChatTimeline } from "./chat-timeline";

const jory: ChatPrincipal = { kind: "agent", id: "jory", name: "Jory" };
let fake: FakeChat;
let release: () => void;
const onDraft = vi.fn();

const group = (over: Partial<ChatConversation> = {}): ChatConversation =>
    conversation({
        id: "g1",
        name: "ops",
        kind: "group",
        members: [ME, jory].map((principal) => ({ principal, role: "member" as const, joined: 1 })),
        ...over,
    });

async function open(said: { author: ChatPrincipal; body: string }[], c: ChatConversation = group()) {
    fake = createFakeChat([c]);
    for (const m of said) fake.arrive({ conversation: c.id, ...m });
    c.unread = 0; // read already: jsdom cannot scroll to a "new messages" divider
    setChatClient(fake);
    release = retainChat();
    await vi.waitFor(() => expect(chatSelf()).not.toBeNull());
    await vi.waitFor(() => expect(chatConversations().length).toBe(1));
    render(() => (
        <>
            <ChatTimeline conversation={c} active={false} />
            <ChatComposer conversation={c} draft="half written" onDraft={onDraft} />
        </>
    ));
    if (said.length) await screen.findByText(said[0].body);
}

const box = () => screen.getByRole("textbox", { name: "Write a message" }) as HTMLTextAreaElement;
const stored = () => fake.messages.get("g1")!;
function type(value: string): void {
    box().value = value;
    box().setSelectionRange(value.length, value.length);
    fireEvent.input(box());
}

afterEach(() => {
    cleanup();
    release?.();
    setChatClient(null);
    resetChatStore();
    resetComposeState();
    onDraft.mockClear();
});

describe("the actions on a message", () => {
    it("offers edit and delete on your own message only, and nothing in a system conversation", async () => {
        await open([{ author: jory, body: "from jory" }]);
        expect(screen.getByRole("button", { name: "Reply" })).toBeTruthy();
        expect(screen.queryByRole("button", { name: "Edit" })).toBeNull();
        expect(screen.queryByRole("button", { name: "Delete" })).toBeNull();
        cleanup();
        release();
        resetChatStore();
        await open([{ author: ME, body: "mine" }], group({ kind: "system" }));
        expect(screen.queryByRole("button", { name: "Reply" })).toBeNull();
    });

    it("replies: the composer says to whom, the post names the message, and the reply quotes it", async () => {
        await open([{ author: jory, body: "from jory" }]);
        fireEvent.click(screen.getByRole("button", { name: "Reply" }));
        expect(screen.getByText("Replying to Jory")).toBeTruthy();
        type("on it");
        fireEvent.keyDown(box(), { key: "Enter" });
        await waitFor(() => expect(stored().length).toBe(2));
        expect(stored()[1].reply_to).toBe(stored()[0].id);
        expect(screen.queryByText("Replying to Jory")).toBeNull();
        await waitFor(() => expect(document.querySelector(".chat-quote")?.textContent).toContain("from jory"));
    });

    it("edits in the composer without touching the draft, and Escape gives the draft back", async () => {
        await open([{ author: ME, body: "frist" }]);
        fireEvent.click(screen.getByRole("button", { name: "Edit" }));
        await waitFor(() => expect(box().value).toBe("frist"));
        type("first");
        expect(onDraft).not.toHaveBeenCalled();
        fireEvent.keyDown(box(), { key: "Enter" });
        await waitFor(() => expect(stored()[0].body).toBe("first"));
        await waitFor(() => expect(box().value).toBe("half written"));
        fireEvent.click(await screen.findByRole("button", { name: "Edit" }));
        fireEvent.keyDown(box(), { key: "Escape" });
        await waitFor(() => expect(box().value).toBe("half written"));
        expect(stored()[0].body).toBe("first");
    });

    it("the up arrow in an empty box edits your last message", async () => {
        await open([{ author: ME, body: "older" }, { author: ME, body: "newest" }, { author: jory, body: "after" }]);
        type("");
        fireEvent.keyDown(box(), { key: "ArrowUp" });
        await waitFor(() => expect(box().value).toBe("newest"));
    });

    it("deletes only after a panel asks under the message", async () => {
        await open([{ author: ME, body: "oops" }]);
        fireEvent.click(screen.getByRole("button", { name: "Delete" }));
        expect(screen.getByRole("group", { name: "Delete this message?" })).toBeTruthy();
        expect(stored()[0].deleted).toBe(false);
        const buttons = screen.getAllByRole("button", { name: "Delete" });
        fireEvent.click(buttons[buttons.length - 1]);
        await waitFor(() => expect(stored()[0].deleted).toBe(true));
        await screen.findByText("This message was deleted.");
    });

    it("adds a reaction from the row, takes it off from its chip, and says why when srv refuses", async () => {
        await open([{ author: jory, body: "shipped" }]);
        fireEvent.click(screen.getByRole("button", { name: "Add a reaction" }));
        fireEvent.click(screen.getByRole("button", { name: "🎉" }));
        await screen.findByRole("button", { name: "🎉 1: You" });
        // The row is drawn again as the answer and the event land: take the chip once both have.
        await new Promise((r) => setTimeout(r, 20));
        const chip = screen.getByRole("button", { name: "🎉 1: You" });
        expect(chip.getAttribute("aria-pressed")).toBe("true");
        fireEvent.click(chip);
        await waitFor(() => expect(stored()[0].reactions).toEqual([]));
        fake.refuseAction = "not a member";
        fireEvent.click(screen.getByRole("button", { name: "Add a reaction" }));
        fireEvent.click(screen.getByRole("button", { name: "👍" }));
        await screen.findByText("That didn't work: not a member");
    });
});

describe("mention completion", () => {
    it("completes a member's name with the keyboard and sends their key", async () => {
        await open([]);
        const post = vi.spyOn(fake, "post");
        type("@jo");
        expect(screen.getByRole("listbox", { name: "People and agents to mention" })).toBeTruthy();
        fireEvent.keyDown(box(), { key: "Enter" });
        expect(box().value).toBe("@Jory ");
        expect(screen.queryByRole("listbox")).toBeNull();
        expect(post).not.toHaveBeenCalled();
        fireEvent.keyDown(box(), { key: "Enter" });
        await waitFor(() => expect(post).toHaveBeenCalled());
        expect(post.mock.calls[0][0].mentions).toEqual(["agent:jory"]);
    });

    it("closes on Escape and leaves the text", async () => {
        await open([]);
        type("@");
        fireEvent.keyDown(box(), { key: "Escape" });
        expect(screen.queryByRole("listbox")).toBeNull();
        expect(box().value).toBe("@");
    });
});

describe("Escape on an open emoji row", () => {
    it("closes it from the button that opened it, and the pane does not also hear the key", async () => {
        await open([{ author: jory, body: "from jory" }]);
        const react = screen.getByRole("button", { name: "Add a reaction" });
        fireEvent.click(react);
        expect(screen.getByRole("group", { name: "Add a reaction" })).toBeTruthy();
        const pane = vi.fn();
        window.addEventListener("keydown", pane);
        fireEvent.keyDown(react, { key: "Escape" });
        await waitFor(() => expect(screen.queryByRole("group", { name: "Add a reaction" })).toBeNull());
        expect(pane).not.toHaveBeenCalled();
        fireEvent.keyDown(react, { key: "Escape" });
        expect(pane).toHaveBeenCalledTimes(1);
        window.removeEventListener("keydown", pane);
    });
});

describe("a message from someone you blocked", () => {
    it("is one line until you ask to see it, in the timeline and where a reply quotes it", async () => {
        await open([{ author: ME, body: "mine" }]);
        const theirs = fake.arrive({ conversation: "g1", author: jory, body: "from jory", collapsed: true });
        fake.arrive({ conversation: "g1", author: ME, body: "answering", reply_to: theirs.id });
        await screen.findByText("answering");
        expect(screen.queryByText("from jory")).toBeNull();
        // Once for the message, once in the quote above the reply.
        expect(screen.getAllByText("Hidden: you blocked this sender")).toHaveLength(2);
        fireEvent.click(screen.getByRole("button", { name: "Show" }));
        await waitFor(() => expect(screen.getAllByText("from jory")).toHaveLength(2));
        fireEvent.click(screen.getByRole("button", { name: "Hide" }));
        await waitFor(() => expect(screen.queryByText("from jory")).toBeNull());
    });

    it("folds and unfolds what is already shown when a block changes", async () => {
        await open([{ author: jory, body: "from jory" }]);
        const block = (collapsed: boolean) => {
            fake.messages.set("g1", stored().map((m) => ({ ...m, collapsed })));
            fake.emit({ conversation: "g1", conversation_changed: true, unread: 0, mentions: 0 });
        };
        block(true);
        await waitFor(() => expect(screen.queryByText("from jory")).toBeNull());
        expect(screen.getByText("Hidden: you blocked this sender")).toBeTruthy();
        block(false);
        await screen.findByText("from jory");
        expect(screen.queryByText("Hidden: you blocked this sender")).toBeNull();
    });
});

describe("messages arriving while you pick an emoji", () => {
    it.each([
        ["someone else", ME],
        ["the same author, joining the run", jory],
    ])("leaves what you typed where it is, when the new one is by %s", async (_who, author) => {
        await open([{ author: jory, body: "from jory" }]);
        fireEvent.click(screen.getByRole("button", { name: "Add a reaction" }));
        const other = screen.getByRole("textbox", { name: "Other emoji" }) as HTMLInputElement;
        fireEvent.input(other, { target: { value: "ok" } });
        fake.arrive({ conversation: "g1", author, body: "and another" });
        await screen.findByText("and another");
        expect(screen.getByRole("textbox", { name: "Other emoji" })).toBe(other);
        expect(other.value).toBe("ok");
    });
});
