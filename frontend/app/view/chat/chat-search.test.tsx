// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setChatClient } from "./chat-client";
import { conversation, createFakeChat, type FakeChat } from "./chat-fake-client";
import type { ChatPrincipal } from "./chat-model";
import { ChatSearch, SEARCH_DEBOUNCE_MS } from "./chat-search";
import { chatJump, CHAT_PAGE, loadMessages, messagesOf, resetChatStore, retainChat, SEARCH_PAGE } from "./chat-store";

const ann: ChatPrincipal = { kind: "person", id: "ann", name: "Ann" };

let fake: FakeChat;
let release: () => void;
const onClose = vi.fn();

async function type(text: string): Promise<void> {
    fireEvent.input(screen.getByLabelText("Search messages", { selector: "input" }), { target: { value: text } });
    await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
}

beforeEach(async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    Element.prototype.scrollIntoView = vi.fn();
    fake = createFakeChat([conversation({ id: "gen", name: "general", kind: "channel" })]);
    setChatClient(fake);
    release = retainChat();
    await vi.advanceTimersByTimeAsync(5);
    onClose.mockClear();
});

afterEach(() => {
    cleanup();
    release();
    setChatClient(null);
    resetChatStore();
    vi.useRealTimers();
});

describe("search in a conversation", () => {
    it("waits for the person to stop typing, then shows the matches newest first with the words marked", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "The build failed on Windows" });
        fake.arrive({ conversation: "gen", author: ann, body: "lunch?" });
        fake.arrive({ conversation: "gen", author: ann, body: "build is green again" });
        const search = vi.spyOn(fake, "search");
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        fireEvent.input(screen.getByLabelText("Search messages", { selector: "input" }), { target: { value: "bui" } });
        fireEvent.input(screen.getByLabelText("Search messages", { selector: "input" }), { target: { value: "build" } });
        expect(search).not.toHaveBeenCalled();
        await vi.advanceTimersByTimeAsync(SEARCH_DEBOUNCE_MS + 10);
        await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(2));
        expect(search).toHaveBeenCalledTimes(1);
        expect(search).toHaveBeenCalledWith({ conversation: "gen", query: "build", before: undefined, limit: SEARCH_PAGE });
        const items = screen.getAllByRole("listitem");
        expect(items[0].textContent).toContain("build is green again");
        expect([...items[1].querySelectorAll("mark")].map((m) => m.textContent)).toEqual(["build"]);
    });

    it("says so when nothing matches, and shows nothing while the box is empty", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "hello" });
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        expect(screen.queryByText("No messages match.")).toBeNull();
        await type("zzz");
        expect(await screen.findByText("No messages match.")).toBeTruthy();
        await type("   ");
        expect(screen.queryByText("No messages match.")).toBeNull();
    });

    it("reads older matches on the button", async () => {
        for (let i = 0; i < SEARCH_PAGE + 3; i++) fake.arrive({ conversation: "gen", author: ann, body: `note ${i}` });
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        await type("note");
        await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(SEARCH_PAGE));
        fireEvent.click(screen.getByRole("button", { name: "Older matches" }));
        await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(SEARCH_PAGE + 3));
        expect(screen.queryByRole("button", { name: "Older matches" })).toBeNull();
    });

    it("says when the search did not run, and runs again on the next words", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "hello world" });
        fake.searchFails = "the store is busy";
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        await type("hello");
        expect((await screen.findByRole("alert")).textContent).toBe("The search did not run.");
        fake.searchFails = null;
        await type("hello w");
        await waitFor(() => expect(screen.getAllByRole("listitem")).toHaveLength(1));
        expect(screen.queryByRole("alert")).toBeNull();
    });

    it("closes on Escape and on the close button", async () => {
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        fireEvent.keyDown(screen.getByLabelText("Search messages", { selector: "input" }), { key: "Escape" });
        expect(onClose).toHaveBeenCalledTimes(1);
        fireEvent.click(screen.getByRole("button", { name: "Close search" }));
        expect(onClose).toHaveBeenCalledTimes(2);
    });

    it("shows a result in the timeline, reading older pages until it is there", async () => {
        const first = fake.arrive({ conversation: "gen", author: ann, body: "the needle is here" });
        for (let i = 0; i < CHAT_PAGE + 5; i++) fake.arrive({ conversation: "gen", author: ann, body: `filler ${i}` });
        await loadMessages("gen");
        expect(messagesOf("gen").some((m) => m.id === first.id)).toBe(false);
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        await type("needle");
        fireEvent.click(await screen.findByRole("button", { name: /Ann/ }));
        await waitFor(() => expect(chatJump()?.id).toBe(first.id));
        expect(messagesOf("gen").some((m) => m.id === first.id)).toBe(true);
        // The mark goes after a moment.
        await vi.advanceTimersByTimeAsync(3000);
        expect(chatJump()).toBeNull();
    });

    it("says so when reading toward the message fails, and does not call it gone; a second click tries again", async () => {
        const first = fake.arrive({ conversation: "gen", author: ann, body: "the needle is here" });
        for (let i = 0; i < CHAT_PAGE + 5; i++) fake.arrive({ conversation: "gen", author: ann, body: `filler ${i}` });
        await loadMessages("gen");
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        await type("needle");
        const hit = await screen.findByRole("button", { name: /Ann/ });
        const read = vi.spyOn(fake, "read").mockRejectedValueOnce(new Error("the store is busy"));
        fireEvent.click(hit);
        expect((await screen.findByRole("alert")).textContent).toBe("That message could not be loaded. Try again.");
        expect(screen.queryByText("That message is not available any more.")).toBeNull();
        expect(chatJump()).toBeNull();
        read.mockRestore();
        fireEvent.click(hit);
        await waitFor(() => expect(chatJump()?.id).toBe(first.id));
        expect(screen.queryByRole("alert")).toBeNull();
    });

    it("says so when the message cannot be shown", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "found once" });
        render(() => <ChatSearch conversation="gen" onClose={onClose} />);
        await type("found");
        const hit = await screen.findByRole("button", { name: /Ann/ });
        // It is gone from the store between the search and the click.
        fake.messages.set("gen", []);
        fireEvent.click(hit);
        expect(await screen.findByText("That message is not available any more.")).toBeTruthy();
        expect(chatJump()).toBeNull();
    });
});
