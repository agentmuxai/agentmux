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

function changed(m: ChatMessage, unread = 1, mentions = 0, conversation_changed = false): ChatChangedEvent {
    return { conversation: m.conversation, message: m, conversation_changed, unread, mentions };
}

function setup(inView = false) {
    const toasts: ChatToast[] = [];
    const notifier = new ChatNotifier({ toast: (t) => toasts.push(t), inViewAndFocused: () => inView });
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
        const notifier = new ChatNotifier({ toast: () => {}, inViewAndFocused: () => false });
        notifier.applyList(me, [
            conversation({ id: "a", unread: 3, mentions: 1 }),
            conversation({ id: "b", unread: 2 }),
            conversation({ id: "m", unread: 9, mentions: 4, muted: true }),
            conversation({ id: "s", kind: "system", unread: 7 }),
        ]);
        expect(notifier.totals()).toEqual({ unread: 5, mentions: 1 });
    });

    it("follows the counts a change carries, and a read that empties them", () => {
        const { notifier } = setup();
        notifier.applyChanged(changed(message({ conversation: "dev" }), 4, 2));
        expect(notifier.totals()).toEqual({ unread: 4, mentions: 2 });
        notifier.applyChanged({ conversation: "dev", message: null, conversation_changed: false, unread: 0, mentions: 0 });
        expect(notifier.totals()).toEqual({ unread: 0, mentions: 0 });
    });

    it("stops counting a conversation the person left", () => {
        const { notifier } = setup();
        notifier.applyChanged(changed(message({ conversation: "dev" }), 4, 0));
        notifier.forget("dev");
        expect(notifier.totals().unread).toBe(0);
    });
});

describe("ChatNotifier toasts", () => {
    it("toasts a mention of the person once, with who and where", () => {
        const { notifier, toasts } = setup();
        const m = message({ conversation: "dev", mentions: ["person:local"], body: "can you look at\nthe PR?" });
        notifier.applyChanged(changed(m, 1, 1));
        notifier.applyChanged(changed(m, 1, 1)); // the same message again
        expect(toasts).toEqual([{ conversation: "dev", title: "Jory in #dev", preview: "can you look at", mention: true }]);
    });

    it("toasts a direct message by its sender name", () => {
        const { notifier, toasts } = setup();
        notifier.applyChanged(changed(message({ conversation: "dm1" })));
        expect(toasts).toHaveLength(1);
        expect(toasts[0]).toMatchObject({ title: "Jory", mention: false });
    });

    it("does not toast ordinary channel traffic", () => {
        const { notifier, toasts } = setup();
        notifier.applyChanged(changed(message({ conversation: "dev" })));
        expect(toasts).toEqual([]);
    });

    it("does not toast a muted conversation, a system one, or the own message of the person", () => {
        const { notifier, toasts } = setup();
        notifier.applyChanged(changed(message({ conversation: "quiet", mentions: ["person:local"] })));
        notifier.applyChanged(changed(message({ conversation: "feed", mentions: ["person:local"] })));
        notifier.applyChanged(changed(message({ conversation: "dm1", author: me })));
        expect(toasts).toEqual([]);
    });

    it("does not toast the conversation in view with the window in front", () => {
        const { notifier, toasts } = setup(true);
        notifier.applyChanged(changed(message({ conversation: "dm1" })));
        expect(toasts).toEqual([]);
        expect(notifier.totals().unread).toBe(1); // it still counts until it is read
    });

    it("does not toast a bridge or drone post, an edit, a delete or a reaction", () => {
        const { notifier, toasts } = setup();
        notifier.applyChanged(changed(message({ conversation: "dm1", via: "chat" })));
        notifier.applyChanged(changed(message({ conversation: "dm1", edited: 5 })));
        notifier.applyChanged(changed(message({ conversation: "dm1", deleted: true })));
        notifier.applyChanged(changed(message({ conversation: "dm1", reactions: [{ emoji: "+1", by: ["person:local"] }] })));
        expect(toasts).toEqual([]);
    });

    it("toasts nothing for what was waiting when the list was read", () => {
        const toasts: ChatToast[] = [];
        const notifier = new ChatNotifier({ toast: (t) => toasts.push(t), inViewAndFocused: () => false });
        notifier.applyList(me, [conversation({ id: "dm1", kind: "dm", name: "", unread: 5, mentions: 2 })]);
        expect(toasts).toEqual([]);
        expect(notifier.totals()).toEqual({ unread: 5, mentions: 2 });
    });

    it("is silent until it knows who the person is", () => {
        const toasts: ChatToast[] = [];
        const notifier = new ChatNotifier({ toast: (t) => toasts.push(t), inViewAndFocused: () => false });
        notifier.applyChanged(changed(message({ conversation: "dm1", mentions: ["person:local"] })));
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
