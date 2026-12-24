// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// An in-memory ChatClient for tests (and for looking at the pane before the store is wired): conversations and messages
// held in arrays, ids in order, a push on every post as the real store does.

import { ChatRefusal, type ChatClient, type ChatCreateRequest, type ChatPostRequest, type ChatReadQuery, type ChatSearchQuery } from "./chat-client";
import { matchesQuery } from "./chat-search-model";
import { CHAT_MAX_BODY, principalKeyOf, type ChatChanged, type ChatConversation, type ChatMessage, type ChatPerson, type ChatPrincipal } from "./chat-model";

export interface FakeChat extends ChatClient {
    conversations: ChatConversation[];
    messages: Map<string, ChatMessage[]>;
    /** The last id the pane marked read, per conversation. */
    readUpTo: Map<string, string>;
    /** What a person or an agent elsewhere does: stores the message, raises unread, pushes the event. */
    arrive(message: Omit<ChatMessage, "id" | "state" | "deleted" | "reactions" | "created"> & Partial<ChatMessage>): ChatMessage;
    /** Set to make the next post fail with this reason. */
    refuseNext: string | null;
    /** Set to make searches fail with this message. */
    searchFails: string | null;
    /** The people of other machines `people()` answers with. */
    peopleList: ChatPerson[];
    /** Set to make the next create, member, mute, block or message change fail with this reason. */
    refuseAction: string | null;
    /** The principal keys (`kind:id`) the signed-in person has blocked. */
    blockedKeys: Set<string>;
    /** How many handlers listen. */
    listeners(): number;
    /** Pushes an event as srv does when it names no message, or says the conversation itself changed. */
    emit(event: ChatChanged): void;
}

export const ME: ChatPrincipal = { kind: "person", id: "me", name: "You" };

let counter = 0;
const nextId = (): string => `01J${String(++counter).padStart(8, "0")}`;

export function conversation(partial: Partial<ChatConversation> & Pick<ChatConversation, "id" | "name" | "kind">): ChatConversation {
    return { unread: 0, mentions: 0, muted: false, last_message_at: 0, members: [], ...partial };
}

/** The fake's calls that change a conversation; `fake` is read when one runs, so it follows the object being built. */
function conversationActions(fake: () => FakeChat): Pick<ChatClient, "create" | "addMember" | "removeMember" | "setMuted" | "people" | "blocked" | "block" | "unblock"> {
    const find = (id: string): ChatConversation => {
        const c = fake().conversations.find((x) => x.id === id);
        if (!c) throw new ChatRefusal("no such conversation");
        return c;
    };
    const refuseIfAsked = (): void => {
        const why = fake().refuseAction;
        if (!why) return;
        fake().refuseAction = null;
        throw new ChatRefusal(why);
    };
    return {
        async create(request: ChatCreateRequest) {
            refuseIfAsked();
            const made = conversation({
                id: `c-${++counter}`,
                kind: request.kind,
                name: request.name ?? "",
                topic: request.topic,
                members: [{ principal: ME, role: "owner", joined: Date.now() }, ...request.members.map((principal) => ({ principal, role: "member" as const, joined: Date.now() }))],
            });
            fake().conversations.push(made);
            return { ...made };
        },
        async addMember(conversation, member) {
            refuseIfAsked();
            const c = find(conversation);
            if (!c.members.some((m) => principalKeyOf(m.principal) === principalKeyOf(member))) c.members.push({ principal: member, role: "member", joined: Date.now() });
            return { ...c };
        },
        async removeMember(conversation, key) {
            refuseIfAsked();
            const c = find(conversation);
            c.members = c.members.filter((m) => principalKeyOf(m.principal) !== key);
            if (key === principalKeyOf(ME)) {
                fake().conversations = fake().conversations.filter((x) => x.id !== conversation);
                return null;
            }
            return { ...c };
        },
        async setMuted(conversation, muted) {
            refuseIfAsked();
            const c = find(conversation);
            c.muted = muted;
            return { ...c };
        },
        async people() {
            return fake().peopleList.map((p) => ({ ...p }));
        },
        async blocked() {
            const known = fake().conversations.flatMap((c) => c.members.map((m) => m.principal));
            return [...fake().blockedKeys].map((key) => known.find((p) => principalKeyOf(p) === key) ?? { kind: key.split(":")[0] as ChatPrincipal["kind"], id: key.slice(key.indexOf(":") + 1), name: key });
        },
        async block(key) {
            refuseIfAsked();
            fake().blockedKeys.add(key);
        },
        async unblock(key) {
            refuseIfAsked();
            fake().blockedKeys.delete(key);
        },
    };
}

/** The fake's calls that change a message; each pushes the changed message as srv's event does. */
function messageActions(fake: () => FakeChat): Pick<ChatClient, "edit" | "remove" | "react"> {
    const change = (id: string, apply: (m: ChatMessage) => ChatMessage): ChatMessage => {
        const why = fake().refuseAction;
        if (why) {
            fake().refuseAction = null;
            throw new ChatRefusal(why);
        }
        for (const list of fake().messages.values()) {
            const at = list.findIndex((m) => m.id === id);
            if (at < 0) continue;
            list[at] = apply(list[at]);
            const c = fake().conversations.find((x) => x.id === list[at].conversation);
            fake().emit({ conversation: list[at].conversation, message: { ...list[at] }, unread: c?.unread ?? 0, mentions: c?.mentions ?? 0 });
            return { ...list[at] };
        }
        throw new ChatRefusal("no such message");
    };
    return {
        async edit(id, body) {
            return change(id, (m) => ({ ...m, body, edited: Date.now() }));
        },
        async remove(id) {
            return change(id, (m) => ({ ...m, body: "", deleted: true, reactions: [], edited: Date.now() }));
        },
        async react(id, emoji, on) {
            return change(id, (m) => {
                const mine = principalKeyOf(ME);
                const by = (m.reactions.find((r) => r.emoji === emoji)?.by ?? []).filter((p) => principalKeyOf(p) !== mine);
                const next = { emoji, by: on ? [...by, ME] : by };
                const rest = m.reactions.filter((r) => r.emoji !== emoji);
                return { ...m, reactions: next.by.length ? [...rest, next] : rest };
            });
        },
    };
}

export function createFakeChat(conversations: ChatConversation[] = []): FakeChat {
    const handlers = new Set<(e: ChatChanged) => void>();
    const fake: FakeChat = {
        conversations,
        messages: new Map(),
        readUpTo: new Map(),
        refuseNext: null,
        searchFails: null,
        peopleList: [],
        refuseAction: null,
        blockedKeys: new Set(),
        async whoami() {
            return ME;
        },
        async list() {
            return fake.conversations.map((c) => ({ ...c }));
        },
        async read(q: ChatReadQuery) {
            // As the store: a page is in the order written (by id), however the messages arrived.
            const all = [...(fake.messages.get(q.conversation) ?? [])].sort((a, b) => (a.id < b.id ? -1 : a.id > b.id ? 1 : 0));
            let page = all;
            if (q.before) page = all.filter((m) => m.id < q.before!);
            if (q.after) page = all.filter((m) => m.id > q.after!);
            return page.slice(q.before || !q.after ? -q.limit : 0, q.after ? q.limit : undefined).map((m) => ({ ...m }));
        },
        async post(r: ChatPostRequest) {
            if (fake.refuseNext) {
                const why = fake.refuseNext;
                fake.refuseNext = null;
                throw new ChatRefusal(why);
            }
            if (r.body.length > CHAT_MAX_BODY) throw new ChatRefusal("too long");
            return fake.arrive({ conversation: r.conversation, author: ME, body: r.body, reply_to: r.reply_to, client_id: r.client_id, state: "delivered" });
        },
        async search(q: ChatSearchQuery) {
            if (fake.searchFails) throw new Error(fake.searchFails);
            const hits = (fake.messages.get(q.conversation) ?? [])
                .filter((m) => !m.deleted && matchesQuery(m.body, q.query) && (!q.before || m.id < q.before))
                .reverse();
            return { messages: hits.slice(0, q.limit).map((m) => ({ ...m })), has_more: hits.length > q.limit };
        },
        async markRead(conversation, upTo) {
            fake.readUpTo.set(conversation, upTo);
            const c = fake.conversations.find((x) => x.id === conversation);
            if (c) {
                const list = fake.messages.get(conversation) ?? [];
                c.unread = list.filter((m) => m.id > upTo && m.author.id !== ME.id).length;
                c.mentions = Math.min(c.mentions, c.unread);
            }
        },
        ...conversationActions(() => fake),
        ...messageActions(() => fake),
        subscribe(handler) {
            handlers.add(handler);
            return () => handlers.delete(handler);
        },
        arrive(partial) {
            const message: ChatMessage = { id: nextId(), state: "delivered", deleted: false, reactions: [], created: Date.now(), ...partial };
            const list = fake.messages.get(message.conversation) ?? [];
            list.push(message);
            fake.messages.set(message.conversation, list);
            const c = fake.conversations.find((x) => x.id === message.conversation);
            if (c) {
                c.last_message_at = message.created;
                if (message.author.id !== ME.id) c.unread += 1;
            }
            const event: ChatChanged = { conversation: message.conversation, message: { ...message }, unread: c?.unread ?? 0, mentions: c?.mentions ?? 0 };
            for (const h of [...handlers]) h(event);
            return { ...message };
        },
        listeners: () => handlers.size,
        emit(event) {
            for (const h of [...handlers]) h(event);
        },
    };
    return fake;
}
