// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/element/markdown", () => ({ Markdown: (props: { text?: string }) => <span>{props.text}</span> }));
const { createBlockSplitHorizontally, createNewPaneBlock } = vi.hoisted(() => ({
    createBlockSplitHorizontally: vi.fn((..._args: unknown[]) => Promise.resolve("new-block")),
    createNewPaneBlock: vi.fn((..._args: unknown[]) => Promise.resolve("new-block")),
}));
vi.mock("@/app/store/block-layout-actions", () => ({ createBlockSplitHorizontally, createNewPaneBlock }));

import { ChatRefusal, setChatClient } from "../chat/chat-client";
import { conversation, createFakeChat, ME, type FakeChat } from "../chat/chat-fake-client";
import type { ChatPrincipal } from "../chat/chat-model";
import { create } from "./people-instance";
import { registerChatSlots } from "../chat/chat-slots";
import { resetChatStore } from "../chat/chat-store";
import { askChatPane, conversationInViewAndFocused, resetChatViews } from "@/app/chat/chat-visibility";
import { registerPeopleSection, registerPersonPage } from "./people-sections";

const ann: ChatPrincipal = { kind: "person", id: "ann", name: "Ann" };
const bot: ChatPrincipal = { kind: "agent", id: "bot", name: "Builder" };

const [blockMeta, setBlockMeta] = createSignal<Record<string, unknown>>({});
const setMeta = vi.fn((patch: Record<string, unknown>) => {
    const next = { ...blockMeta(), ...patch };
    for (const k of Object.keys(patch)) if (patch[k] === null) delete next[k];
    setBlockMeta(next);
    return Promise.resolve();
});
const host = () => ({ blockId: "chat-block", meta: blockMeta as any, setMeta, isFocused: () => true, visibility: () => "active" as const });

let fake: FakeChat;

function mount() {
    const instance = createRoot(() => create(host()));
    const Component = instance.component;
    const view = render(() => <Component ctx={host()} />);
    return { ...view, instance };
}

beforeEach(() => {
    // jsdom has no layout, so no scrollIntoView: the timeline scrolls to its divider with it.
    Element.prototype.scrollIntoView = vi.fn();
    fake = createFakeChat([
        conversation({ id: "gen", name: "general", kind: "channel", topic: "Everything", last_message_at: 3, members: [{ principal: ann, role: "owner", joined: 1 }, { principal: ME, role: "member", joined: 1 }] }),
        conversation({ id: "ann", name: "Ann", kind: "dm", last_message_at: 2 }),
        conversation({ id: "grp", name: "Build crew", kind: "group", last_message_at: 1 }),
        conversation({ id: "repo", name: "#acme/shop", kind: "system", last_message_at: 0 }),
    ]);
    setChatClient(fake);
});

afterEach(() => {
    cleanup();
    setChatClient(null);
    resetChatStore();
    setBlockMeta({});
    setMeta.mockClear();
    createBlockSplitHorizontally.mockClear();
    createNewPaneBlock.mockClear();
    Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 0 });
});

describe("the People pane", () => {
    it("says Chat is not available when there is no store, and shows no made-up conversation", async () => {
        setChatClient(null);
        mount();
        expect(await screen.findByText("Chat isn't available yet")).toBeTruthy();
        expect(screen.queryByText("general")).toBeNull();
    });

    it("lists the conversations in the sections Channels, Messages, Groups and System", async () => {
        mount();
        await screen.findByText("general");
        const headings = screen.getAllByRole("heading", { level: 3 }).map((h) => h.textContent);
        expect(headings).toEqual(["Channels", "Messages", "Groups", "System"]);
        expect(screen.getByText("Build crew")).toBeTruthy();
    });

    it("shows a conversation's messages by day and author, marks your own, and badges an agent", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "morning", created: Date.now() - 1000 });
        fake.arrive({ conversation: "gen", author: bot, body: "built it", created: Date.now() });
        fake.arrive({ conversation: "gen", author: ME, body: "thanks", created: Date.now() });
        fake.conversations[0].unread = 0;
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        await screen.findByText("morning");
        expect(screen.getByText("Today")).toBeTruthy();
        expect(screen.getByText("Builder")).toBeTruthy();
        expect(screen.getByText("Agent")).toBeTruthy();
        // Your own run is headed "You", not your name.
        expect(screen.getAllByText("You").length).toBeGreaterThan(0);
        expect(screen.getByRole("log").getAttribute("aria-label")).toBe("general");
    });

    it("puts the new-messages divider before the first unread message", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "old", created: Date.now() - 5000 });
        fake.conversations[0].unread = 0;
        fake.arrive({ conversation: "gen", author: ann, body: "fresh", created: Date.now() - 4000_000 + 4000_000 });
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        await screen.findByText("fresh");
        expect(screen.getByRole("separator", { name: "New messages" })).toBeTruthy();
    });

    it("opens a conversation read before every pane closed at its first unread message, and does not mark the rest read", async () => {
        // jsdom lays nothing out: 5000 px of content in a 500 px window, so the newest message is not on screen at the top.
        const at = { top: 0 };
        Object.defineProperty(HTMLElement.prototype, "scrollHeight", { configurable: true, get: () => 5000 });
        Object.defineProperty(HTMLElement.prototype, "clientHeight", { configurable: true, get: () => 500 });
        Object.defineProperty(HTMLElement.prototype, "scrollTop", { configurable: true, get: () => at.top, set: (v: number) => void (at.top = v) });
        try {
            fake.arrive({ conversation: "gen", author: ann, body: "seen" });
            fake.conversations[0].unread = 0;
            setBlockMeta({ "chat:conversation": "gen" });
            let close!: () => void;
            const instance = createRoot((dispose) => {
                close = dispose;
                return create(host());
            });
            const first = render(() => <instance.component ctx={host()} />);
            await screen.findByText("seen");
            first.unmount();
            close();
            for (let i = 1; i <= 40; i++) fake.arrive({ conversation: "gen", author: ann, body: `line ${i}` });
            at.top = 0;

            mount();
            await screen.findByText("line 40");
            await new Promise((r) => setTimeout(r, 0));
            const divider = screen.getByRole("separator", { name: "New messages" });
            expect(divider.compareDocumentPosition(screen.getByText("line 1")) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
            expect(divider.compareDocumentPosition(screen.getByText("seen")) & Node.DOCUMENT_POSITION_PRECEDING).toBeTruthy();
            expect(fake.readUpTo.has("gen")).toBe(false);
        } finally {
            for (const key of ["scrollHeight", "clientHeight", "scrollTop"]) delete (HTMLElement.prototype as unknown as Record<string, unknown>)[key];
        }
    });

    it("leaves a narrow pane's list when asked for the conversation it already had", async () => {
        Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 300 });
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        fireEvent.click(await screen.findByRole("button", { name: "Conversations" }));
        expect(screen.queryByRole("log")).toBeNull();
        askChatPane("another-pane");
        expect(screen.queryByRole("log")).toBeNull();
        askChatPane("chat-block");
        expect(await screen.findByRole("log")).toBeTruthy();
    });

    it("picks a conversation from the rail and keeps it in the pane's meta", async () => {
        mount();
        fireEvent.click(await screen.findByRole("button", { name: /^Ann/ }));
        expect(setMeta).toHaveBeenCalledWith({ "chat:conversation": "ann", "people:person": null });
        await screen.findByRole("log");
    });

    it("sends on Enter, breaks the line on Shift+Enter, and clears the box", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        const box = (await screen.findByLabelText("Write a message")) as HTMLTextAreaElement;
        fireEvent.input(box, { target: { value: "hello" } });
        fireEvent.keyDown(box, { key: "Enter", shiftKey: true });
        expect(fake.messages.get("gen")).toBeUndefined();
        fireEvent.keyDown(box, { key: "Enter" });
        await waitFor(() => expect(fake.messages.get("gen")?.[0].body).toBe("hello"));
        expect(box.value).toBe("");
        await screen.findByText("hello");
    });

    it("does not send on Enter while an input method is composing", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        const box = (await screen.findByLabelText("Write a message")) as HTMLTextAreaElement;
        fireEvent.input(box, { target: { value: "にほん" } });
        fireEvent.keyDown(box, { key: "Enter", isComposing: true, keyCode: 229 });
        expect(fake.messages.get("gen")).toBeUndefined();
    });

    it("keeps the text and says why when the store refuses it", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        const box = (await screen.findByLabelText("Write a message")) as HTMLTextAreaElement;
        fake.refuseNext = "it holds a credential";
        fireEvent.input(box, { target: { value: "key sk-123" } });
        fireEvent.keyDown(box, { key: "Enter" });
        expect(await screen.findByText("Not sent: it holds a credential")).toBeTruthy();
        expect(box.value).toBe("key sk-123");
    });

    it("keeps each conversation's draft in the pane's meta and restores it", async () => {
        vi.useFakeTimers();
        try {
            setBlockMeta({ "chat:conversation": "gen" });
            const { instance } = mount();
            const box = (await screen.findByLabelText("Write a message")) as HTMLTextAreaElement;
            fireEvent.input(box, { target: { value: "half a thought" } });
            vi.advanceTimersByTime(600);
            expect(blockMeta()["chat:drafts"]).toEqual({ gen: "half a thought" });
            cleanup();
            const again = createRoot(() => create(host()));
            const Component = again.component;
            render(() => <Component ctx={host()} />);
            await vi.waitFor(() => expect((screen.getByLabelText("Write a message") as HTMLTextAreaElement).value).toBe("half a thought"));
            void instance;
        } finally {
            vi.useRealTimers();
        }
    });

    it("opens a conversation in a new pane beside this one, from the rail's button", async () => {
        mount();
        await screen.findByText("general");
        fireEvent.click(screen.getAllByRole("button", { name: "Open in a new pane" })[0]);
        await waitFor(() => expect(createBlockSplitHorizontally).toHaveBeenCalled());
        expect(createBlockSplitHorizontally).toHaveBeenCalledWith({ meta: { view: "people", "chat:conversation": "gen" } }, "chat-block", "after");
    });

    it("opens a conversation in a new pane on a middle click", async () => {
        mount();
        const item = await screen.findByRole("button", { name: /^general/ });
        fireEvent(item, new MouseEvent("auxclick", { bubbles: true, cancelable: true, button: 1 }));
        await waitFor(() => expect(createBlockSplitHorizontally).toHaveBeenCalled());
    });

    it("hides the rail on request and remembers it", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        fireEvent.click(await screen.findByRole("button", { name: "Hide the conversation list" }));
        expect(setMeta).toHaveBeenCalledWith({ "chat:rail": false });
        await waitFor(() => expect(screen.queryByRole("navigation", { name: "Conversations" })).toBeNull());
    });

    it("is two screens when narrow: the list first, the conversation after a pick, and Back to the list", async () => {
        Object.defineProperty(HTMLElement.prototype, "clientWidth", { configurable: true, value: 360 });
        mount();
        await screen.findByText("general");
        expect(screen.queryByRole("log")).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: /^general/ }));
        await screen.findByRole("log");
        expect(screen.queryByRole("navigation", { name: "Conversations" })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Conversations" }));
        await screen.findByRole("navigation", { name: "Conversations" });
    });

    it("has a composer in a repository's channel, where the person can post", async () => {
        fake.conversations.find((c) => c.id === "repo")!.system_ref = "repo:acme/shop";
        setBlockMeta({ "chat:conversation": "repo" });
        mount();
        expect(await screen.findByLabelText("Write a message")).toBeTruthy();
    });

    it("offers no files in a repository's channel, which takes words only", async () => {
        fake.conversations.find((c) => c.id === "repo")!.system_ref = "repo:acme/shop";
        const onFiles = vi.fn(() => true);
        const off = registerChatSlots({ composerExtras: () => <button type="button">Attach</button>, onFiles });
        setBlockMeta({ "chat:conversation": "repo" });
        mount();
        const box = await screen.findByLabelText("Write a message");
        expect(screen.queryByRole("button", { name: "Attach" })).toBeNull();
        fireEvent.paste(box, { clipboardData: { files: [new File(["x"], "a.png")] } });
        fireEvent.drop(box, { dataTransfer: { files: [new File(["x"], "a.png")], types: ["Files"] } });
        expect(onFiles).not.toHaveBeenCalled();
        off();
    });

    it("has no composer in the read-only system feed", async () => {
        fake.conversations.find((c) => c.id === "repo")!.system_ref = "feed:system";
        setBlockMeta({ "chat:conversation": "repo" });
        mount();
        await screen.findByRole("log");
        expect(screen.queryByLabelText("Write a message")).toBeNull();
    });

    it("draws what other parts of Chat put in the slots, and nothing when they are empty", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        fake.arrive({ conversation: "gen", author: ann, body: "see attached", created: Date.now() });
        const off = registerChatSlots({
            typingLine: (c) => <p data-testid="typing">{c} is quiet</p>,
            messageExtras: (m) => <i data-testid="extras">{m.author.name}</i>,
            presence: (p) => <b data-testid="dot">{p.id}</b>,
        });
        mount();
        await screen.findByText("see attached");
        expect(screen.getByTestId("typing").textContent).toBe("gen is quiet");
        expect(screen.getByTestId("extras").textContent).toBe("Ann");
        expect(screen.getByTestId("dot").textContent).toBe("ann");
        off();
    });

    it("heads the rail with its sections: Conversations is built in, People and Messengers come from what registers them, in order", async () => {
        const offs = [
            registerPeopleSection({ id: "messengers", labelKey: "people.title.plain", order: 30, render: () => <p data-testid="messengers">bridges</p> }),
            registerPeopleSection({ id: "people", labelKey: "people.title.plain", order: 10, render: (host) => <button onClick={() => host.selectPerson("rafe")}>Rafe</button> }),
        ];
        try {
            mount();
            await screen.findByText("general");
            const sections = [...document.querySelectorAll(".people-section")].map((e) => (e as HTMLElement).dataset.section);
            expect(sections).toEqual(["people", "conversations", "messengers"]);
            expect(screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent)).toContain("Conversations");
        } finally {
            offs.forEach((off) => off());
        }
    });

    it("opens a person's page when a section picks one, and a conversation takes the page's place", async () => {
        const offs = [
            registerPeopleSection({ id: "people", labelKey: "people.title.plain", order: 10, render: (host) => <button onClick={() => host.selectPerson("rafe")}>Rafe</button> }),
            registerPersonPage((id) => <div data-testid="page">page of {id}</div>),
        ];
        try {
            mount();
            fireEvent.click(await screen.findByRole("button", { name: "Rafe" }));
            expect(setMeta).toHaveBeenCalledWith({ "people:person": "rafe" });
            expect((await screen.findByTestId("page")).textContent).toBe("page of rafe");
            fireEvent.click(screen.getByRole("button", { name: /^general/ }));
            expect(setMeta).toHaveBeenCalledWith({ "chat:conversation": "gen", "people:person": null });
            await waitFor(() => expect(screen.queryByTestId("page")).toBeNull());
        } finally {
            offs.forEach((off) => off());
        }
    });

    it("is titled People, with the conversation shown", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        const instance = createRoot(() => create(host()));
        render(() => <instance.component ctx={host()} />);
        await screen.findByRole("log");
        expect(instance.liveTitle?.().text).toBe("People · general");
    });

    it("keeps the new-messages divider on the first message that was unread when it opened, as more arrive", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "read already", created: Date.now() - 9000 });
        fake.conversations[0].unread = 0;
        fake.arrive({ conversation: "gen", author: ann, body: "first unread", created: Date.now() - 8000 });
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        await screen.findByText("first unread");
        const before = () => screen.getByRole("separator", { name: "New messages" }).nextElementSibling?.textContent ?? "";
        expect(before()).toContain("first unread");
        fake.arrive({ conversation: "gen", author: ann, body: "arrived later", created: Date.now() });
        await screen.findByText("arrived later");
        expect(before()).toContain("first unread");
    });

    it("puts a refused message back in the conversation it was written in, even when another is shown by then", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        const box = (await screen.findByLabelText("Write a message")) as HTMLTextAreaElement;
        let refuse!: () => void;
        const slow = new Promise<void>((r) => (refuse = r));
        fake.post = async () => {
            await slow;
            throw new ChatRefusal("it holds a credential");
        };
        fireEvent.input(box, { target: { value: "key sk-123" } });
        fireEvent.keyDown(box, { key: "Enter" });
        // While it is out, the person moves to another conversation.
        fireEvent.click(screen.getByRole("button", { name: /^Ann/ }));
        await screen.findByLabelText("Write a message");
        refuse();
        await waitFor(() => expect(blockMeta()["chat:drafts"] ?? {}).toHaveProperty("gen", "key sk-123"));
        expect((screen.getByLabelText("Write a message") as HTMLTextAreaElement).value).toBe("");
    });
});

describe("starting a conversation and its members, in the People pane", () => {
    it("starts a conversation from the rail's button, in place of the one shown, and opens it when it is made", async () => {
        fake.peopleList = [{ principal: { kind: "person", id: "acct_kit", name: "Kit Lee" }, reachable: true, can_chat: true }];
        mount();
        await screen.findByText("general");
        fireEvent.click(screen.getByRole("button", { name: "New conversation" }));
        expect(await screen.findByRole("heading", { name: "New conversation" })).toBeTruthy();
        fireEvent.click(await screen.findByRole("button", { name: /Kit Lee/ }));
        fireEvent.click(screen.getByRole("button", { name: "Create" }));
        await waitFor(() => expect(setMeta).toHaveBeenCalledWith(expect.objectContaining({ "chat:conversation": expect.stringMatching(/^c-/) })));
        expect(fake.conversations.at(-1)).toMatchObject({ kind: "dm" });
        await waitFor(() => expect(screen.queryByRole("heading", { name: "New conversation" })).toBeNull());
    });

    it("leaves the new-conversation screen on Cancel, and when another conversation is picked", async () => {
        mount();
        await screen.findByText("general");
        fireEvent.click(screen.getByRole("button", { name: "New conversation" }));
        await screen.findByRole("heading", { name: "New conversation" });
        fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
        expect(screen.queryByRole("heading", { name: "New conversation" })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "New conversation" }));
        await screen.findByRole("heading", { name: "New conversation" });
        fireEvent.click(screen.getByRole("button", { name: /^general/ }));
        await waitFor(() => expect(screen.queryByRole("heading", { name: "New conversation" })).toBeNull());
    });

    it("opens the members of the conversation shown from its head, and closes them on another conversation", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        mount();
        await screen.findByText("Everything");
        fireEvent.click(screen.getByRole("button", { name: "2 members" }));
        expect(await screen.findByRole("region", { name: "Members" })).toBeTruthy();
        fireEvent.click(screen.getByRole("button", { name: /^Build crew/ }));
        await waitFor(() => expect(screen.queryByRole("region", { name: "Members" })).toBeNull());
    });
});

describe("the conversation the People pane is showing", () => {
    const inView = (id: string) => conversationInViewAndFocused(id, () => true);
    afterEach(() => resetChatViews());

    it("is reported, so its messages raise no toast, and taken back when the pane closes", async () => {
        setBlockMeta({ "chat:conversation": "gen" });
        const { unmount, instance } = mount();
        await screen.findByRole("log");
        expect(inView("gen")).toBe(true);
        expect(inView("ann")).toBe(false);
        setBlockMeta({ "chat:conversation": "ann" });
        expect(inView("ann")).toBe(true);
        expect(inView("gen")).toBe(false);
        unmount();
        void instance;
    });

    it("is none while a person's page is in its place", async () => {
        const off = registerPersonPage((id) => <div>page of {id}</div>);
        setBlockMeta({ "chat:conversation": "gen", "people:person": "p1" });
        mount();
        await screen.findByText("page of p1");
        expect(inView("gen")).toBe(false);
        off();
    });
});
