// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Chat pane's way to the store: five calls and one event. The pane and its store (chat-store.ts) know only this
// interface; an RPC client maps it onto srv's chat.* RPCs and the chat:changed event, and the tests give it an
// in-memory one (chat-fake-client.ts). Until a client is set the pane says Chat is not available, never shows made-up data.

import type { ChatAttachmentRef, ChatChanged, ChatConversation, ChatConversationKind, ChatMessage, ChatPerson, ChatPrincipal } from "./chat-model";

export interface ChatReadQuery {
    conversation: string;
    /** Messages older than this id, newest of them first in the answer's order (the page above the one shown). */
    before?: string;
    /** Messages newer than this id (catching up after a gap). */
    after?: string;
    limit: number;
}

export interface ChatPostRequest {
    conversation: string;
    body: string;
    reply_to?: string;
    /** The principals (`kind:id`) the text mentions: srv does not read the text. */
    mentions?: string[];
    /** Files already in the attachment store, named by hash. */
    attachments?: ChatAttachmentRef[];
    /** The pane's id for the message, echoed back so the stored message replaces the pending one. */
    client_id: string;
}

export interface ChatSearchQuery {
    conversation: string;
    /** What the person typed: every word must be in the message, the last may be the start of one. */
    query: string;
    /** The page after the one that ended with this message id. */
    before?: string;
    limit: number;
}

export interface ChatSearchPage {
    /** Newest first. */
    messages: ChatMessage[];
    /** There are older matches than the last of these. */
    has_more: boolean;
}

export interface ChatCreateRequest {
    /** A direct message (one other member), a group (two or more others) or a channel (named). */
    kind: Exclude<ChatConversationKind, "system">;
    name?: string;
    topic?: string;
    /** The others: the signed-in person is always a member, and the owner of a channel. */
    members: ChatPrincipal[];
}

export interface ChatClient {
    /** The signed-in person on this instance: whose messages are "yours". */
    whoami(): Promise<ChatPrincipal>;
    list(): Promise<ChatConversation[]>;
    /** Oldest first within the page. */
    read(query: ChatReadQuery): Promise<ChatMessage[]>;
    post(request: ChatPostRequest): Promise<ChatMessage>;
    /** The messages of one conversation that hold the words, from the time you joined it. */
    search(query: ChatSearchQuery): Promise<ChatSearchPage>;
    /** Marks the conversation read up to and including this message. */
    markRead(conversation: string, upTo: string): Promise<void>;
    /** Makes a conversation; refused (ChatRefusal) when srv turns it down (a name taken, a member that cannot be sealed to). */
    create(request: ChatCreateRequest): Promise<ChatConversation>;
    addMember(conversation: string, member: ChatPrincipal): Promise<ChatConversation>;
    /** `principalKey` is `kind:id`; the signed-in person's own key leaves the conversation. Null when the conversation is gone for this person (they left). */
    removeMember(conversation: string, principalKey: string): Promise<ChatConversation | null>;
    setMuted(conversation: string, muted: boolean): Promise<ChatConversation>;
    /** Who the signed-in person has blocked. A block is theirs alone: nobody is told, and nobody leaves a conversation. */
    blocked(): Promise<ChatPrincipal[]>;
    /** `principalKey` is `kind:id`. */
    block(principalKey: string): Promise<void>;
    unblock(principalKey: string): Promise<void>;
    /** The people of paired machines, for the member picker. */
    people(): Promise<ChatPerson[]>;
    /** Replaces the text of your own message. */
    edit(messageId: string, body: string): Promise<ChatMessage>;
    /** Deletes your own message, or any in a channel you own: a tombstone stays. */
    remove(messageId: string): Promise<ChatMessage>;
    /** Puts your reaction on a message (`on`), or takes it off. */
    react(messageId: string, emoji: string, on: boolean): Promise<ChatMessage>;
    /** Calls back for every chat:changed; returns the way to stop. */
    subscribe(handler: (event: ChatChanged) => void): () => void;
}

/** What a client throws when the store refuses a message (the credential guard, the size cap, a removed member). */
export class ChatRefusal extends Error {
    constructor(message: string) {
        super(message);
        this.name = "ChatRefusal";
    }
}

let current: ChatClient | null = null;
const listeners = new Set<() => void>();

/** The client in use, or null when this build has none (the pane then says so). */
export function getChatClient(): ChatClient | null {
    return current;
}

/** Sets the client (the app's startup, or a test's). Panes already open pick it up. */
export function setChatClient(client: ChatClient | null): void {
    current = client;
    for (const listener of [...listeners]) listener();
}

/** Calls back when the client is set or removed. */
export function onChatClientChange(listener: () => void): () => void {
    listeners.add(listener);
    return () => listeners.delete(listener);
}
