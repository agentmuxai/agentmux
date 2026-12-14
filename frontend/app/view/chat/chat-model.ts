// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What the Chat pane reads and shows (the Chat spec §3.2, §4.1). These mirror the types the
// store's RPC returns (chat.list, chat.read, chat:changed); the pane works on these and a client (chat-client.ts) maps the
// wire onto them, so a change in the wire is one file.

export type ChatPrincipalKind = "person" | "agent" | "drone";
export type ChatConversationKind = "channel" | "dm" | "group" | "system";
/** The jekt delivery states: a message never reads as delivered before a tier took it (spec §2.4, §3.4.3). */
export type ChatMessageState = "sending" | "delivered" | "held" | "failed";

export interface ChatPrincipal {
    kind: ChatPrincipalKind;
    id: string;
    name: string;
}

/** A principal's key: `person:local`, `agent:jory`. */
export const principalKeyOf = (p: { kind: string; id: string }): string => `${p.kind}:${p.id}`;

export interface ChatMember {
    principal: ChatPrincipal;
    role: "owner" | "member";
    joined: number;
}

export interface ChatReaction {
    emoji: string;
    by: ChatPrincipal[];
}

export interface ChatMessage {
    /** A ULID: sorts by time and is the cursor for reading and marking read. */
    id: string;
    conversation: string;
    author: ChatPrincipal;
    body: string;
    reply_to?: string;
    created: number;
    edited?: number;
    /** A tombstone: the body is gone and the timeline says so. */
    deleted: boolean;
    /** Written by someone you blocked: the timeline folds it until you ask to see it. */
    collapsed?: boolean;
    state: ChatMessageState;
    reactions: ChatReaction[];
    /** How it came (a bridge, an agent's tool); absent for a message typed in a Chat pane. */
    via?: string;
    /** The sender's own id for a message the pane sent, so the stored one replaces the pending one. */
    client_id?: string;
    /** The files it carries: a picture is drawn inline, anything else is a chip (the attachment slots draw them). */
    attachments?: ChatAttachment[];
}

/** A file on a message, as the store describes it (the store, not the sender, says its type and size). */
export interface ChatAttachment {
    hash: string;
    name: string;
    mime: string;
    size: number;
    kind: "image" | "file";
}

/** A file a post names: the hash of a file already in the attachment store, and the name to show. */
export interface ChatAttachmentRef {
    hash: string;
    name: string;
}

export interface ChatConversation {
    id: string;
    kind: ChatConversationKind;
    name: string;
    topic?: string;
    unread: number;
    /** Unread messages that mention the signed-in person. */
    mentions: number;
    muted: boolean;
    last_message_at: number;
    retention_days?: number;
    system_ref?: string;
    members: ChatMember[];
}

/** A person of another machine who can be put in a conversation (`chat.people`). */
export interface ChatPerson {
    principal: ChatPrincipal;
    /** Their machine is on the network now, so what is said is delivered at once. */
    reachable: boolean;
    /** What is said can be sealed to their machine: only a pairing made with a code can. When it cannot, adding them is refused. */
    can_chat: boolean;
}

/** The one pushed event: a conversation changed (a new or changed message, new counts). Nothing polls. */
export interface ChatChanged {
    conversation: string;
    message?: ChatMessage;
    /** The conversation itself changed (created, renamed, members, mute, removed): list again. */
    conversation_changed?: boolean;
    unread: number;
    mentions: number;
}

/** The text cap of a message (spec §4.4). */
export const CHAT_MAX_BODY = 8 * 1024;

/** The sections of the rail, in order, and the conversation kinds each holds (spec §4.8: "Channels", "Messages", "Groups"). */
export const RAIL_SECTIONS = [
    { id: "channels", labelKey: "chat.rail.channels", kinds: ["channel"] },
    { id: "messages", labelKey: "chat.rail.messages", kinds: ["dm"] },
    { id: "groups", labelKey: "chat.rail.groups", kinds: ["group"] },
    { id: "system", labelKey: "chat.rail.system", kinds: ["system"] },
] as const satisfies readonly { id: string; labelKey: string; kinds: readonly ChatConversationKind[] }[];
