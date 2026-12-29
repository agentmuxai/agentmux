// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Chat pane's client over srv's chat.* RPCs and the chat:changed event (the generated types are in frontend/types/rpc).
// The wire and the pane's own types differ in small ways (a missing value is null on the wire and absent in the pane; a
// reaction names its people by key), and this file is where they meet.

import { isConnectionLost } from "@/app/store/connection-lost";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { ChatChangedEvent } from "@/types/rpc/ChatChangedEvent";
import type { ChatConversation as WireConversation } from "@/types/rpc/ChatConversation";
import type { ChatMessage as WireMessage } from "@/types/rpc/ChatMessage";
import type { ChatPrincipal } from "@/types/rpc/ChatPrincipal";
import { ChatRefusal, type ChatClient } from "./chat-client";
import type { ChatChanged, ChatConversation, ChatMessage } from "./chat-model";

/** A principal's key on the wire: `person:local`, `agent:jory`. */
export function principalKey(p: { kind: string; id: string }): string {
    return `${p.kind}:${p.id}`;
}

/** Names the people of a reaction from the key the wire carries; one nobody here knows keeps its id as its name. */
function reactionPeople(keys: string[], known: Map<string, ChatPrincipal>): ChatPrincipal[] {
    return keys.map((key) => {
        const found = known.get(key);
        if (found) return found;
        const at = key.indexOf(":");
        const word = key.slice(0, at);
        const kind = word === "agent" || word === "drone" ? word : "person";
        const id = at >= 0 ? key.slice(at + 1) : key;
        return { kind, id, name: id };
    });
}

/** A stored message as the pane has it; `known` names the people its reactions point to. */
export function messageFromWire(wire: WireMessage, known: Map<string, ChatPrincipal> = new Map()): ChatMessage {
    return {
        id: wire.id,
        conversation: wire.conversation,
        author: wire.author,
        body: wire.body,
        reply_to: wire.reply_to ?? undefined,
        created: wire.created,
        edited: wire.edited ?? undefined,
        deleted: wire.deleted,
        collapsed: wire.collapsed || undefined,
        state: wire.state,
        reactions: wire.reactions.map((r) => ({ emoji: r.emoji, by: reactionPeople(r.by, known) })),
        via: wire.via ?? undefined,
        attachments: wire.attachments?.length ? wire.attachments : undefined,
    };
}

/**
 * The name a conversation shows. A direct message is stored with no name (it is between two) and a group's name is optional,
 * so the pane titles either with the others in it: their names (else ids), in the order they joined, joined by commas. A
 * channel, and any conversation with a name, shows the name it was given.
 */
function titleOfWire(wire: WireConversation, me: ChatPrincipal | null): string {
    if (wire.name || (wire.kind !== "dm" && wire.kind !== "group")) return wire.name;
    const others = wire.members.map((m) => m.principal).filter((p) => !me || principalKey(p) !== principalKey(me));
    return others.length > 0 ? others.map((p) => p.name || p.id).join(", ") : wire.name;
}

function conversationFromWire(wire: WireConversation, me: ChatPrincipal | null = null): ChatConversation {
    return {
        id: wire.id,
        kind: wire.kind,
        name: titleOfWire(wire, me),
        topic: wire.topic || undefined,
        unread: wire.unread,
        mentions: wire.mentions,
        muted: wire.muted,
        last_message_at: wire.last_message_at,
        retention_days: wire.retention_days || undefined,
        system_ref: wire.system_ref ?? undefined,
        members: wire.members.map((m) => ({ principal: m.principal, role: m.role, joined: m.joined })),
    };
}

/** What a failed call's message says when srv turned it down, as opposed to a call that did not get through (EC-TIME and the like). */
function refusalOf(error: unknown): ChatRefusal | null {
    const message = error instanceof Error ? error.message : String(error);
    return /^EC-/.test(message) || isConnectionLost(message) ? null : new ChatRefusal(message);
}

/** Runs a call whose refusal the pane shows: srv's reason comes back as a ChatRefusal, any other failure as it was. */
async function refusing<T>(run: () => Promise<T>): Promise<T> {
    try {
        return await run();
    } catch (e) {
        throw refusalOf(e) ?? e;
    }
}

/** One message by id, or undefined when it cannot be read (the person is no longer a member, or the call failed): the counts still apply. */
async function readMessage(id: string, known: Map<string, ChatPrincipal>): Promise<ChatMessage | undefined> {
    try {
        return messageFromWire(await RpcApi.ChatMessageCommand(TabRpcClient, { message_id: id }), known);
    } catch {
        return undefined;
    }
}

/** The calls that change a conversation: start one, its members, its mute, and who can be asked in. */
function conversationCalls(whoIsMe: () => ChatPrincipal | null): Pick<ChatClient, "create" | "addMember" | "removeMember" | "setMuted" | "people" | "blocked" | "block" | "unblock"> {
    return {
        async create(request) {
            return conversationFromWire(
                await refusing(() =>
                    RpcApi.ChatCreateCommand(TabRpcClient, { kind: request.kind, name: request.name ?? null, topic: request.topic ?? null, members: request.members }),
                ),
                whoIsMe(),
            );
        },
        async addMember(conversation, member) {
            return conversationFromWire(await refusing(() => RpcApi.ChatAddMemberCommand(TabRpcClient, { conversation, member })), whoIsMe());
        },
        async removeMember(conversation, principalKey) {
            const left = await refusing(() => RpcApi.ChatRemoveMemberCommand(TabRpcClient, { conversation, principal: principalKey }));
            return left ? conversationFromWire(left, whoIsMe()) : null;
        },
        async setMuted(conversation, muted) {
            return conversationFromWire(await refusing(() => RpcApi.ChatMuteCommand(TabRpcClient, { conversation, muted })), whoIsMe());
        },
        async people() {
            return (await RpcApi.ChatPeopleCommand(TabRpcClient, {})).people;
        },
        async blocked() {
            return (await RpcApi.ChatBlocksCommand(TabRpcClient, {})).blocked;
        },
        async block(principal) {
            await refusing(() => RpcApi.ChatBlockCommand(TabRpcClient, { principal }));
        },
        async unblock(principal) {
            await refusing(() => RpcApi.ChatUnblockCommand(TabRpcClient, { principal }));
        },
    };
}

/** The calls that change a message; `known` names the people of the reactions in what they answer. */
function messageCalls(known: () => Map<string, ChatPrincipal>): Pick<ChatClient, "edit" | "remove" | "react"> {
    const stored = async (run: () => Promise<WireMessage>) => messageFromWire(await refusing(run), known());
    return {
        edit: (message_id, body) => stored(() => RpcApi.ChatEditCommand(TabRpcClient, { message_id, body })),
        remove: (message_id) => stored(() => RpcApi.ChatDeleteCommand(TabRpcClient, { message_id })),
        react: (message_id, emoji, on) => stored(() => RpcApi.ChatReactCommand(TabRpcClient, { message_id, emoji, on })),
    };
}

export function createRpcChatClient(): ChatClient {
    // Who the people are, by key: the members of the conversations listed last.
    let known = new Map<string, ChatPrincipal>();
    let me: ChatPrincipal | null = null;
    let listing: Promise<{ me: ChatPrincipal; conversations: ChatConversation[] }> | null = null;

    // whoami and list are one call (chat.list answers who the person is), and the pane asks for both at once.
    const fetchList = () => {
        listing ??= RpcApi.ChatListCommand(TabRpcClient, {})
            .then((result) => {
                me = result.me;
                known = new Map(result.conversations.flatMap((c) => c.members.map((m) => [principalKey(m.principal), m.principal] as const)));
                known.set(principalKey(result.me), result.me);
                return { me: result.me, conversations: result.conversations.map((c) => conversationFromWire(c, result.me)) };
            })
            .finally(() => {
                listing = null;
            });
        return listing;
    };

    return {
        async whoami() {
            return me ?? (await fetchList()).me;
        },
        async list() {
            return (await fetchList()).conversations;
        },
        async read(query) {
            const result = await RpcApi.ChatReadCommand(TabRpcClient, {
                conversation: query.conversation,
                before: query.before ?? null,
                after: query.after ?? null,
                limit: query.limit,
            });
            return result.messages.map((m) => messageFromWire(m, known));
        },
        async post(request) {
            try {
                const stored = await RpcApi.ChatPostCommand(TabRpcClient, {
                    conversation: request.conversation,
                    body: request.body,
                    reply_to: request.reply_to ?? null,
                    client_id: request.client_id,
                    mentions: request.mentions ?? [],
                    attachments: request.attachments ?? [],
                });
                return { ...messageFromWire(stored, known), client_id: request.client_id };
            } catch (e) {
                throw refusalOf(e) ?? e;
            }
        },
        async search(query) {
            const result = await RpcApi.ChatSearchCommand(TabRpcClient, {
                conversation: query.conversation,
                query: query.query,
                before: query.before ?? null,
                limit: query.limit,
            });
            return { messages: result.messages.map((m) => messageFromWire(m, known)), has_more: result.has_more };
        },
        async markRead(conversation, upTo) {
            await RpcApi.ChatMarkReadCommand(TabRpcClient, { conversation, up_to: upTo });
        },
        ...conversationCalls(() => me),
        ...messageCalls(() => known),
        subscribe(handler) {
            // The event names a message and carries no text (a broker event reaches every subscriber): the message is read
            // with chat.message. The events are handed on one after another, so a slow read never reorders them.
            let tail: Promise<void> = Promise.resolve();
            let stopped = false;
            const off = onMuxEvent(WpsEvent.ChatChanged, (event: ChatChangedEvent) => {
                tail = tail.then(async () => {
                    const message = event.message_id ? await readMessage(event.message_id, known) : undefined;
                    if (stopped) return;
                    const changed: ChatChanged = {
                        conversation: event.conversation,
                        message,
                        conversation_changed: event.conversation_changed,
                        unread: event.unread,
                        mentions: event.mentions,
                    };
                    handler(changed);
                });
            });
            return () => {
                stopped = true;
                off();
            };
        },
    };
}
