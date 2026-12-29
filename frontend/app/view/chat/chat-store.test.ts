// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { setChatClient, type ChatPostRequest } from "./chat-client";
import { conversation, createFakeChat, ME, type FakeChat } from "./chat-fake-client";
import type { ChatMessage, ChatPrincipal } from "./chat-model";
import {
    CHAT_PAGE,
    chatConversations,
    chatFailures,
    chatStatus,
    firstUnreadId,
    hasOlder,
    isLocalOnly,
    loadMessages,
    loadOlder,
    markRead,
    messagesOf,
    resendMessage,
    resetChatStore,
    retainChat,
    sendMessage,
} from "./chat-store";

/** What the store asked to have run after the websocket reconnects. */
const reconnect = vi.hoisted(() => new Set<() => void>());
vi.mock("@/app/store/domain-store", () => ({
    onReconnectRefresh: (refresh: () => void) => {
        reconnect.add(refresh);
        return () => void reconnect.delete(refresh);
    },
}));

const ann: ChatPrincipal = { kind: "person", id: "ann", name: "Ann" };
const settle = () => new Promise((r) => setTimeout(r, 0));

let fake: FakeChat;
let release: () => void;

beforeEach(async () => {
    fake = createFakeChat([conversation({ id: "gen", name: "general", kind: "channel" }), conversation({ id: "dm1", name: "Ann", kind: "dm" })]);
    setChatClient(fake);
    release = retainChat();
    await settle();
});

afterEach(() => {
    release();
    setChatClient(null);
    resetChatStore();
});

describe("the chat store", () => {
    it("keeps the older messages read so far over a reconnect", async () => {
        for (let n = 0; n < CHAT_PAGE + 10; n++) fake.arrive({ conversation: "gen", author: ann, body: `m${n}` });
        await loadMessages("gen");
        await loadOlder("gen");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 10);
        const missed = { id: "01J99999999", conversation: "gen", author: ann, body: "while down", state: "delivered" as const, deleted: false, reactions: [], created: Date.now() };
        const [first, ...rest] = fake.messages.get("gen")!;
        fake.messages.set("gen", [{ ...first, body: "m0, edited meanwhile" }, ...rest, missed]);
        for (const run of reconnect) run();
        await settle();
        const bodies = messagesOf("gen").map((m) => m.body);
        expect(bodies).toHaveLength(CHAT_PAGE + 11);
        expect([bodies[0], bodies[bodies.length - 1]]).toEqual(["m0, edited meanwhile", "while down"]);
        expect(hasOlder("gen")).toBe(false);
    });

    it("keeps the older messages when a conversation is opened while a reconnect is still reading it", async () => {
        for (let n = 0; n < CHAT_PAGE + 10; n++) fake.arrive({ conversation: "gen", author: ann, body: `m${n}` });
        await loadMessages("gen");
        await loadOlder("gen");
        const real = fake.read;
        let answer!: () => void;
        const held = new Promise<void>((r) => (answer = r));
        fake.read = async (q) => {
            const page = await real(q);
            if (q.before) await held;
            return page;
        };
        for (const run of reconnect) run();
        const opened = loadMessages("gen");
        await settle();
        answer();
        await opened;
        await settle();
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 10);
        expect(hasOlder("gen")).toBe(false);
    });

    it("keeps a change pushed to a page already read while the pages before it are read after a reconnect", async () => {
        for (let n = 0; n < CHAT_PAGE + 10; n++) fake.arrive({ conversation: "gen", author: ann, body: `m${n}`, created: 1_700_000_000_000 + n });
        await loadMessages("gen");
        await loadOlder("gen");
        const newest = messagesOf("gen").at(-1)!;
        const real = fake.read;
        let answer!: () => void;
        const held = new Promise<void>((r) => (answer = r));
        fake.read = async (q) => {
            const page = await real(q);
            if (q.before) await held;
            return page;
        };
        for (const run of reconnect) run();
        await settle();
        await fake.edit(newest.id, "edited meanwhile");
        answer();
        await settle();
        fake.read = real;
        expect(messagesOf("gen").at(-1)?.body).toBe("edited meanwhile");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 10);
    });

    it("still reads as far back after the read a reconnect started has failed", async () => {
        for (let n = 0; n < CHAT_PAGE + 10; n++) fake.arrive({ conversation: "gen", author: ann, body: `m${n}` });
        await loadMessages("gen");
        await loadOlder("gen");
        const real = fake.read;
        fake.read = async () => {
            throw new Error("not back yet");
        };
        for (const run of reconnect) run();
        await settle();
        fake.read = real;
        await loadMessages("gen");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 10);
    });

    it("takes nothing from a read that a later reconnect has replaced", async () => {
        await loadMessages("gen");
        const real = fake.read;
        const answers: (() => void)[] = [];
        fake.read = async (q) => {
            const page = await real(q);
            await new Promise<void>((r) => answers.push(r));
            return page;
        };
        for (const run of reconnect) run();
        fake.messages.set("gen", [...(fake.messages.get("gen") ?? []), { id: "01J99999999", conversation: "gen", author: ann, body: "between", state: "delivered" as const, deleted: false, reactions: [], created: Date.now() }]);
        for (const run of reconnect) run();
        await settle();
        for (const answer of answers) {
            answer();
            await settle();
        }
        expect(messagesOf("gen").map((m) => m.body)).toContain("between");
    });

    it("reads what was posted while the connection was down, without the pane closing", async () => {
        await loadMessages("gen");
        // Stored by srv, but its event never reached this window.
        const missed = { id: "01J99999999", conversation: "gen", author: ann, body: "while down", state: "delivered" as const, deleted: false, reactions: [], created: Date.now() };
        fake.messages.set("gen", [...(fake.messages.get("gen") ?? []), missed]);
        for (const run of reconnect) run();
        await settle();
        expect(messagesOf("gen").map((m) => m.body)).toContain("while down");
        release();
        expect(reconnect.size).toBe(0);
    });

    it("says it is unavailable with no client, and loads the conversations and who you are with one", async () => {
        expect(chatStatus()).toBe("ready");
        expect(chatConversations().map((c) => c.id)).toEqual(["gen", "dm1"]);
        release();
        resetChatStore();
        setChatClient(null);
        release = retainChat();
        await settle();
        expect(chatStatus()).toBe("unavailable");
        expect(chatConversations()).toEqual([]);
    });

    it("listens once while any pane holds it and stops when the last lets go", () => {
        expect(fake.listeners()).toBe(1);
        const second = retainChat();
        expect(fake.listeners()).toBe(1);
        second();
        expect(fake.listeners()).toBe(1);
        release();
        expect(fake.listeners()).toBe(0);
        release = retainChat();
    });

    it("reads the newest page and offers older ones only when a full page came", async () => {
        for (let i = 0; i < CHAT_PAGE + 5; i++) fake.arrive({ conversation: "gen", author: ann, body: `m${i}`, created: 1_700_000_000_000 + i });
        await loadMessages("gen");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE);
        expect(messagesOf("gen")[CHAT_PAGE - 1].body).toBe(`m${CHAT_PAGE + 4}`);
        expect(hasOlder("gen")).toBe(true);
        await loadOlder("gen");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 5);
        expect(hasOlder("gen")).toBe(false);
        expect(messagesOf("gen")[0].body).toBe("m0");
    });

    it("leaves a late, older message to load-older while there is history it has not loaded", async () => {
        for (let i = 0; i < CHAT_PAGE + 5; i++) fake.arrive({ conversation: "gen", author: ann, body: `m${i}`, created: 1_700_000_000_000 + i });
        await loadMessages("gen");
        // A computer that was away catches up: written before everything here, arrived after it.
        fake.arrive({ conversation: "gen", id: "!late", author: ann, body: "late" });
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE);
        await loadOlder("gen");
        expect(messagesOf("gen").map((m) => m.body).slice(0, 3)).toEqual(["late", "m0", "m1"]);
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 6);
    });

    it("keeps a late message that arrives while the page it belongs in is being read", async () => {
        for (let i = 0; i < CHAT_PAGE + 5; i++) fake.arrive({ conversation: "gen", id: `m${String(i).padStart(3, "0")}`, author: ann, body: `m${i}`, created: 1_700_000_000_000 + i });
        await loadMessages("gen");
        const read = fake.read.bind(fake);
        fake.read = async (q) => {
            const page = await read(q);
            // Written among the older ones, and arriving after their page was read.
            fake.arrive({ conversation: "gen", id: "m002a", author: ann, body: "late", created: 1_700_000_000_002 });
            return page;
        };
        await loadOlder("gen");
        expect(messagesOf("gen").map((m) => m.body).slice(2, 5)).toEqual(["m2", "late", "m3"]);
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 6);
    });

    it("reads a conversation again after every pane closed, for what arrived meanwhile", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "before" });
        await loadMessages("gen");
        release();
        fake.arrive({ conversation: "gen", author: ann, body: "while closed" });
        release = retainChat();
        expect(messagesOf("gen").map((m) => m.body)).toEqual(["before"]);
        await loadMessages("gen");
        expect(messagesOf("gen").map((m) => m.body)).toEqual(["before", "while closed"]);
    });

    it("keeps an edit, deletion or reaction pushed while a cached conversation is read again", async () => {
        const edited = fake.arrive({ conversation: "gen", author: ann, body: "before" });
        const removed = fake.arrive({ conversation: "gen", author: ann, body: "gone" });
        const reacted = fake.arrive({ conversation: "gen", author: ann, body: "react" });
        await loadMessages("gen");
        release();
        release = retainChat();
        const real = fake.read;
        let answer!: () => void;
        const held = new Promise<void>((r) => (answer = r));
        fake.read = async (q) => {
            const page = await real(q);
            await held;
            return page;
        };
        const loading = loadMessages("gen");
        await settle();
        await fake.edit(edited.id, "after");
        await fake.remove(removed.id);
        await fake.react(reacted.id, "👍", true);
        answer();
        await loading;
        fake.read = real;
        expect(messagesOf("gen").map((m) => [m.id, m.body, m.deleted, m.reactions])).toEqual([
            [edited.id, "after", false, []],
            [removed.id, "", true, []],
            [reacted.id, "react", false, [{ emoji: "👍", by: [ME] }]],
        ]);
    });

    it("keeps a message pushed just as the read resolves", async () => {
        let resolveRead!: (page: ChatMessage[]) => void;
        const real = fake.read;
        fake.read = () => new Promise<ChatMessage[]>((resolve) => (resolveRead = resolve));
        const loading = loadMessages("gen");
        await settle();
        resolveRead([]);
        queueMicrotask(() => {
            fake.arrive({ conversation: "gen", author: ann, body: "just in time" });
        });
        await loading;
        fake.read = real;
        expect(messagesOf("gen").map((m) => m.body)).toEqual(["just in time"]);
    });

    it("does not insert an older edited message while a full cached page is read again", async () => {
        let old: ReturnType<FakeChat["arrive"]> | undefined;
        for (let i = 0; i < CHAT_PAGE + 5; i++) {
            const m = fake.arrive({ conversation: "gen", author: ann, body: `m${i}`, created: 1_700_000_000_000 + i });
            if (i === 0) old = m;
        }
        await loadMessages("gen");
        expect(hasOlder("gen")).toBe(true);
        release();
        release = retainChat();
        const real = fake.read;
        let answer!: () => void;
        const held = new Promise<void>((r) => (answer = r));
        fake.read = async (q) => {
            const page = await real(q);
            await held;
            return page;
        };
        const loading = loadMessages("gen");
        await settle();
        await fake.edit(old!.id, "m0 edited");
        answer();
        await loading;
        fake.read = real;
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE);
        expect(messagesOf("gen").some((m) => m.id === old!.id)).toBe(false);
        await loadOlder("gen");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 5);
        expect(messagesOf("gen").find((m) => m.id === old!.id)?.body).toBe("m0 edited");
    });

    it("does not insert an older pushed change while a full page is shown", async () => {
        let old: ReturnType<FakeChat["arrive"]> | undefined;
        for (let i = 0; i < CHAT_PAGE + 5; i++) {
            const m = fake.arrive({ conversation: "gen", author: ann, body: `m${i}`, created: 1_700_000_000_000 + i });
            if (i === 0) old = m;
        }
        await loadMessages("gen");
        expect(hasOlder("gen")).toBe(true);
        await fake.edit(old!.id, "m0 edited");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE);
        expect(messagesOf("gen").some((m) => m.id === old!.id)).toBe(false);
        await loadOlder("gen");
        expect(messagesOf("gen")).toHaveLength(CHAT_PAGE + 5);
        expect(messagesOf("gen").find((m) => m.id === old!.id)?.body).toBe("m0 edited");
    });

    it("keeps a message that failed to send when it reads the conversation again", async () => {
        await loadMessages("gen");
        fake.post = async () => {
            throw new Error("offline");
        };
        await sendMessage("gen", "unsent");
        release();
        fake.arrive({ conversation: "gen", author: ann, body: "while closed" });
        release = retainChat();
        await loadMessages("gen");
        expect(messagesOf("gen").map((m) => [m.body, m.state])).toEqual([
            ["while closed", "delivered"],
            ["unsent", "failed"],
        ]);
    });

    it("forgets the list when every pane closes, so a later one is never shown old counts", async () => {
        release();
        fake.arrive({ conversation: "gen", author: ann, body: "while closed" });
        release = retainChat();
        expect(chatConversations()).toEqual([]);
        await settle();
        expect(chatConversations().find((c) => c.id === "gen")?.unread).toBe(1);
    });

    it("reads again a conversation whose first read was under way when the last pane closed", async () => {
        fake.arrive({ conversation: "gen", author: ann, body: "before" });
        const real = fake.read;
        let answer!: () => void;
        const held = new Promise<void>((r) => (answer = r));
        fake.read = async (q) => {
            const page = await real(q);
            await held;
            return page;
        };
        const loading = loadMessages("gen");
        release();
        fake.arrive({ conversation: "gen", author: ann, body: "while closed" });
        answer();
        await loading;
        fake.read = real;
        release = retainChat();
        await loadMessages("gen");
        expect(messagesOf("gen").map((m) => m.body)).toEqual(["before", "while closed"]);
    });

    it("takes a pushed message into a conversation that was read, with its counts", async () => {
        await loadMessages("gen");
        fake.arrive({ conversation: "gen", author: ann, body: "hello" });
        expect(messagesOf("gen").map((m) => m.body)).toEqual(["hello"]);
        expect(chatConversations().find((c) => c.id === "gen")?.unread).toBe(1);
    });

    it("shows a sent message at once as sending and replaces it with the stored one", async () => {
        await loadMessages("gen");
        // The store answers a moment later, as a real one does.
        const real = fake.post;
        let answer!: () => void;
        const slow = new Promise<void>((r) => (answer = r));
        fake.post = async (r) => {
            await slow;
            return real(r);
        };
        const sent = sendMessage("gen", "  hi there ");
        expect(messagesOf("gen").map((m) => [m.body, m.state])).toEqual([["hi there", "sending"]]);
        answer();
        expect(await sent).toEqual({ ok: true });
        const list = messagesOf("gen");
        expect(list).toHaveLength(1);
        expect(list[0].state).toBe("delivered");
        expect(list[0].author.id).toBe(ME.id);
    });

    it("does not double a sent message whose event arrives before the answer to the send", async () => {
        await loadMessages("gen");
        let answer!: () => void;
        const slow = new Promise<void>((r) => (answer = r));
        let stored!: ReturnType<FakeChat["arrive"]>;
        // The wire's message carries no client id, so the event cannot say which pending copy it replaces.
        fake.post = async () => {
            stored = fake.arrive({ conversation: "gen", author: ME, body: "hi" });
            await slow;
            return stored;
        };
        const sent = sendMessage("gen", "hi");
        await settle();
        expect(messagesOf("gen")).toHaveLength(2);
        answer();
        await sent;
        expect(messagesOf("gen").map((m) => [m.id, m.state])).toEqual([[stored.id, "delivered"]]);
    });

    it("leaves nothing behind when the store refuses a message, and says why", async () => {
        await loadMessages("gen");
        fake.refuseNext = "it holds a credential";
        expect(await sendMessage("gen", "token abc")).toEqual({ ok: false, refused: "it holds a credential" });
        expect(messagesOf("gen")).toEqual([]);
    });

    it("sends files named by hash, even with no text, and still refuses nothing at all", async () => {
        await loadMessages("gen");
        const real = fake.post;
        const seen: ChatPostRequest[] = [];
        fake.post = (r) => (seen.push(r), real({ ...r, body: r.body || "(files)" }));
        const refs = [{ hash: "a".repeat(64), name: "shot.png" }];
        expect(await sendMessage("gen", "  ", undefined, refs)).toEqual({ ok: true });
        expect(seen[0]).toMatchObject({ body: "", attachments: refs });
        expect(await sendMessage("gen", "  ", undefined, [])).toEqual({ ok: false, refused: "empty" });
        expect(seen).toHaveLength(1);
    });

    it("keeps a message that could not be sent as failed, and sends it again as the same message", async () => {
        await loadMessages("gen");
        const real = fake.post;
        fake.post = () => Promise.reject(new Error("offline"));
        expect(await sendMessage("gen", "hello")).toEqual({ ok: true });
        const [failed] = messagesOf("gen");
        expect(failed.state).toBe("failed");
        expect(chatFailures()[failed.client_id!]).toBe("offline");
        fake.post = real;
        await resendMessage(failed);
        expect(messagesOf("gen")).toHaveLength(1);
        expect(messagesOf("gen")[0].state).toBe("delivered");
        expect(chatFailures()[failed.client_id!]).toBeUndefined();
    });

    it("sends the files of a failed message again with it", async () => {
        await loadMessages("gen");
        const real = fake.post;
        const refs = [{ hash: "b".repeat(64), name: "notes.pdf" }];
        fake.post = () => Promise.reject(new Error("offline"));
        await sendMessage("gen", "", undefined, refs);
        const [failed] = messagesOf("gen");
        const seen: ChatPostRequest[] = [];
        fake.post = (r) => (seen.push(r), real({ ...r, body: r.body || "(files)" }));
        await resendMessage(failed);
        expect(seen[0]).toMatchObject({ attachments: refs });
        expect(messagesOf("gen")[0].state).toBe("delivered");
    });

    it("sends a stored message that failed again, naming it by its own id", async () => {
        // As after a reload, or once a message has waited too long: it comes from srv and carries no client id.
        const mine = fake.arrive({ conversation: "gen", author: ME, body: "hello", state: "failed" });
        await loadMessages("gen");
        const seen: ChatPostRequest[] = [];
        fake.post = (r) => (seen.push(r), Promise.resolve({ ...mine, state: "sending" as const }));
        await resendMessage(messagesOf("gen")[0]);
        expect(seen).toEqual([expect.objectContaining({ conversation: "gen", body: "hello", client_id: mine.id })]);
        expect(messagesOf("gen")).toHaveLength(1);
        expect(messagesOf("gen")[0].state).toBe("sending");
    });

    it("does not send an empty or an over-long message", async () => {
        expect(await sendMessage("gen", "   ")).toEqual({ ok: false, refused: "empty" });
        expect(await sendMessage("gen", "x".repeat(8 * 1024 + 1))).toEqual({ ok: false, refused: "too-long" });
    });

    it("marks read: the counts fall at once and the store is told the last message", async () => {
        await loadMessages("gen");
        fake.arrive({ conversation: "gen", author: ann, body: "a" });
        const last = fake.arrive({ conversation: "gen", author: ann, body: "b" });
        expect(chatConversations().find((c) => c.id === "gen")?.unread).toBe(2);
        await markRead("gen", last.id);
        expect(chatConversations().find((c) => c.id === "gen")?.unread).toBe(0);
        expect(fake.readUpTo.get("gen")).toBe(last.id);
    });

    it("puts the divider before the first of the other people's unread messages", () => {
        const m = (id: string, by: ChatPrincipal) => ({ id, conversation: "c", author: by, body: "", created: 0, deleted: false, state: "delivered" as const, reactions: [] });
        const list = [m("1", ann), m("2", ME), m("3", ann), m("4", ann)];
        expect(firstUnreadId(list, 2, ME.id)).toBe("3");
        expect(firstUnreadId(list, 3, ME.id)).toBe("1");
        expect(firstUnreadId(list, 0, ME.id)).toBeNull();
        expect(firstUnreadId([m("1", ME)], 1, ME.id)).toBeNull();
    });

    it("never takes a message that failed to send as a read cursor or an older-page start", async () => {
        await loadMessages("gen");
        const last = fake.arrive({ conversation: "gen", author: ann, body: "from ann" });
        const real = fake.post;
        fake.post = () => Promise.reject(new Error("offline"));
        await sendMessage("gen", "mine");
        fake.post = real;
        expect(messagesOf("gen").map((m) => m.state)).toEqual(["delivered", "failed"]);
        await markRead("gen", messagesOf("gen")[1].id);
        // The cursor handed to the store was never the pane's own id: the counts did not drop on a made-up cursor.
        expect(isLocalOnly(messagesOf("gen")[1])).toBe(true);
        await markRead("gen", last.id);
        expect(fake.readUpTo.get("gen")).toBe(last.id);
        expect(chatConversations().find((c) => c.id === "gen")?.unread).toBe(0);
    });

    it("keeps a failed message after the stored ones when a later message arrives", async () => {
        await loadMessages("gen");
        const real = fake.post;
        fake.post = () => Promise.reject(new Error("offline"));
        await sendMessage("gen", "mine");
        fake.post = real;
        fake.arrive({ conversation: "gen", author: ann, body: "later" });
        expect(messagesOf("gen").map((m) => m.body)).toEqual(["later", "mine"]);
    });
});

describe("the System feed", () => {
    it("is read again when srv says it changed, so a replaced bulletin leaves it", async () => {
        release();
        resetChatStore();
        fake = createFakeChat([conversation({ id: "sys", name: "System", kind: "system", system_ref: "feed:system" })]);
        setChatClient(fake);
        release = retainChat();
        await settle();
        const old = fake.arrive({ conversation: "sys", author: ann, body: "old notice" });
        await loadMessages("sys");
        expect(messagesOf("sys").map((m) => m.body)).toEqual(["old notice"]);
        // The same key replaced it: srv stores the new one and the old one is gone; the event names only the new one.
        fake.messages.set("sys", fake.messages.get("sys")!.filter((m) => m.id !== old.id));
        const fresh = fake.arrive({ conversation: "sys", author: ann, body: "new notice" });
        fake.emit({ conversation: "sys", message: fresh, unread: 1, mentions: 0, conversation_changed: true });
        await settle();
        expect(messagesOf("sys").map((m) => m.body)).toEqual(["new notice"]);
    });
});
