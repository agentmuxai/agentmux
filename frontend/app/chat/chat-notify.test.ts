// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { ChatChangedEvent } from "@/types/rpc/ChatChangedEvent";
import type { ChatConversation } from "@/types/rpc/ChatConversation";
import type { ChatMessage } from "@/types/rpc/ChatMessage";
import type { ChatPrincipal } from "@/types/rpc/ChatPrincipal";
import { describe, expect, it } from "vitest";
import { ChatNotifier, chatStatusText, previewOf, type ChatToast } from "./chat-notify";

const me: ChatPrincipal = { kind: "person", id: "local", name: "You" };
const jory: ChatPrincipal = { kind: "agent", id: "jory", name: "Jory" };

function conversation(over: Partial<ChatConversation> & { id: string }): ChatConversation {
    return { kind: "channel", name: "#dev", topic: "", unread: 0, mentions: 0, muted: false, last_message_at: 0, retention_days: 0, system_ref: null, members: [], ...over };
}

let n = 0;
function message(over: Partial<ChatMessage> & { conversation: string }): ChatMessage {
    n += 1;
    return {
        id: `m${n}`, author: jory, body: "hello there", reply_to: null, created: n, edited: null, deleted: false, state: "delivered",
        reactions: [], attachments: [], mentions: [], via: null, ...over,
    } as ChatMessage;
}

/** The messages `chat.message` can read, and how many reads were made. */
const stored = new Map<string, ChatMessage>();
let reads = 0;

function changed(m: ChatMessage, unread = 1, mentions = 0, conversation_changed = false): ChatChangedEvent {
    stored.set(m.id, m);
    return { conversation: m.conversation, message_id: m.id, conversation_changed, unread, mentions };
}

function setup(inView = false) {
    stored.clear();
    reads = 0;
    const toasts: ChatToast[] = [];
    const notifier = new ChatNotifier({
        toast: (t) => toasts.push(t),
        inViewAndFocused: () => inView,
        readMessage: async (id) => {
            reads += 1;
            return stored.get(id) ?? null;
        },
    });
    notifier.applyList(me, [
        conversation({ id: "dev" }),
        conversation({ id: "dm1", kind: "dm", name: "" }),
        conversation({ id: "quiet", muted: true }),
        conversation({ id: "feed", kind: "system", name: "System" }),
    ]);
    return { notifier, toasts };
}

describe("ChatNotifier totals", () => {
    it("counts what is unread in conversations that are not muted or system", () => {
        const { notifier } = setup();
        notifier.applyList(me, [
            conversation({ id: "a", unread: 3, mentions: 1 }),
            conversation({ id: "b", unread: 2 }),
            conversation({ id: "m", unread: 9, mentions: 4, muted: true }),
            conversation({ id: "s", kind: "system", unread: 7 }),
        ]);
        expect(notifier.totals()).toEqual({ unread: 5, mentions: 1 });
    });

    it("follows the counts a change carries, and a read that empties them", async () => {
        const { notifier } = setup();
        await notifier.applyChanged(changed(message({ conversation: "dev" }), 4, 2));
        expect(notifier.totals()).toEqual({ unread: 4, mentions: 2 });
        await notifier.applyChanged({ conversation: "dev", message_id: null, conversation_changed: false, unread: 0, mentions: 0 });
        expect(notifier.totals()).toEqual({ unread: 0, mentions: 0 });
    });

    it("stops counting a conversation the person left", async () => {
        const { notifier } = setup();
        await notifier.applyChanged(changed(message({ conversation: "dev" }), 4, 0));
        notifier.forget("dev");
        expect(notifier.totals().unread).toBe(0);
    });
});

describe("ChatNotifier toasts", () => {
    it("toasts a mention of the person once, with who and where, reading the message by its id", async () => {
        const { notifier, toasts } = setup();
        const m = message({ conversation: "dev", mentions: ["person:local"], body: "can you look at" + String.fromCharCode(10) + "the PR?" });
        await notifier.applyChanged(changed(m, 1, 1));
        await notifier.applyChanged(changed(m, 2, 2)); // the same message named again
        expect(toasts).toEqual([{ conversation: "dev", title: "Jory in #dev", preview: "can you look at", mention: true }]);
        expect(reads).toBe(1);
    });

    it("toasts a direct message by its sender name", async () => {
        const { notifier, toasts } = setup();
        await notifier.applyChanged(changed(message({ conversation: "dm1" })));
        expect(toasts).toHaveLength(1);
        expect(toasts[0]).toMatchObject({ title: "Jory", mention: false });
    });

    it("does not toast, or even read, ordinary channel traffic", async () => {
        const { notifier, toasts } = setup();
        await notifier.applyChanged(changed(message({ conversation: "dev" })));
        expect(toasts).toEqual([]);
        expect(reads).toBe(0);
    });

    it("does not toast a muted conversation, a system one, or the own message of the person", async () => {
        const { notifier, toasts } = setup();
        await notifier.applyChanged(changed(message({ conversation: "quiet", mentions: ["person:local"] }), 1, 1));
        await notifier.applyChanged(changed(message({ conversation: "feed", mentions: ["person:local"] }), 1, 1));
        await notifier.applyChanged(changed(message({ conversation: "dm1", author: me })));
        expect(toasts).toEqual([]);
    });

    it("does not toast the conversation in view with the window in front", async () => {
        const { notifier, toasts } = setup(true);
        await notifier.applyChanged(changed(message({ conversation: "dm1" })));
        expect(toasts).toEqual([]);
        expect(reads).toBe(0);
        expect(notifier.totals().unread).toBe(1); // it still counts until it is read
    });

    it("does not toast a bridge or drone post or a deleted message", async () => {
        const { notifier, toasts } = setup();
        await notifier.applyChanged(changed(message({ conversation: "dm1", via: "chat" })));
        await notifier.applyChanged(changed(message({ conversation: "dm1", deleted: true }), 2));
        expect(toasts).toEqual([]);
    });

    it("reads nothing for an edit, a delete or a reaction: the unread count did not go up", async () => {
        const { notifier, toasts } = setup();
        await notifier.applyChanged(changed(message({ conversation: "dm1" }), 1));
        toasts.length = 0;
        reads = 0;
        await notifier.applyChanged(changed(message({ conversation: "dm1", edited: 5 }), 1));
        await notifier.applyChanged(changed(message({ conversation: "dm1", deleted: true }), 1));
        await notifier.applyChanged(changed(message({ conversation: "dm1", reactions: [{ emoji: "+1", by: ["person:local"] }] }), 0));
        expect(toasts).toEqual([]);
        expect(reads).toBe(0);
    });

    it("toasts nothing for what was waiting when the list was read", () => {
        const { notifier, toasts } = setup();
        notifier.applyList(me, [conversation({ id: "dm1", kind: "dm", name: "", unread: 5, mentions: 2 })]);
        expect(toasts).toEqual([]);
        expect(notifier.totals()).toEqual({ unread: 5, mentions: 2 });
    });

    it("toasts nothing when the message cannot be read", async () => {
        const { notifier, toasts } = setup();
        await notifier.applyChanged({ conversation: "dm1", message_id: "gone", conversation_changed: false, unread: 1, mentions: 0 });
        expect(toasts).toEqual([]);
    });

    it("is silent until it knows who the person is", async () => {
        const toasts: ChatToast[] = [];
        const notifier = new ChatNotifier({ toast: (t) => toasts.push(t), inViewAndFocused: () => false, readMessage: async () => null });
        await notifier.applyChanged(changed(message({ conversation: "dm1", mentions: ["person:local"] }), 1, 1));
        expect(toasts).toEqual([]);
    });
});

describe("previewOf", () => {
    it("takes the first non-empty line, squeezes blanks, and cuts a long one", () => {
        expect(previewOf("\n\n  one   two \nthree")).toBe("one two");
        const cut = previewOf("x".repeat(300));
        expect(cut.length).toBe(120);
        expect(cut.endsWith("…")).toBe(true);
    });
});

describe("chatStatusText", () => {
    it("says the unread count and the mentions in words", () => {
        expect(chatStatusText(1, 0)).toBe("1 unread message");
        expect(chatStatusText(3, 1)).toBe("3 unread messages, 1 mention");
        expect(chatStatusText(5, 2)).toBe("5 unread messages, 2 mentions");
    });
});
