// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What is in hand on a message: what the composer is replying to or editing, per conversation, and which message has its
// delete question or its emoji row open. Kept outside the timeline's rows, which are drawn again as messages arrive.

import { createSignal } from "solid-js";
import { principalKeyOf, type ChatConversation, type ChatMessage, type ChatPrincipal } from "./chat-model";

export interface ComposeTarget {
    mode: "reply" | "edit";
    message: ChatMessage;
}

export type RowPanel = "delete" | "react";

const [targets, setTargets] = createSignal<Record<string, ComposeTarget>>({});
const [panel, setPanel] = createSignal<{ id: string; what: RowPanel } | null>(null);
const [errors, setErrors] = createSignal<Record<string, string>>({});

export const composeTarget = (conversation: string): ComposeTarget | null => targets()[conversation] ?? null;

export function startCompose(mode: ComposeTarget["mode"], message: ChatMessage): void {
    setTargets((all) => ({ ...all, [message.conversation]: { mode, message } }));
}

export function clearCompose(conversation: string): void {
    setTargets((all) => {
        const { [conversation]: _gone, ...rest } = all;
        return rest;
    });
}

export const rowPanel = (id: string): RowPanel | null => (panel()?.id === id ? panel()!.what : null);

/** Opens a message's delete question or emoji row (one at a time); the same one again closes it. */
export function toggleRowPanel(id: string, what: RowPanel): void {
    setPanel((now) => (now?.id === id && now.what === what ? null : { id, what }));
}

export const closeRowPanel = (): void => void setPanel(null);

/** Why a delete or a reaction did not happen, under its message. */
export const actionError = (id: string): string | undefined => errors()[id];

export function setActionError(id: string, reason: string | null): void {
    setErrors((all) => {
        const { [id]: _gone, ...rest } = all;
        return reason === null ? rest : { ...rest, [id]: reason };
    });
}

export interface MessageActions {
    reply: boolean;
    react: boolean;
    edit: boolean;
    remove: boolean;
}

const NOTHING: MessageActions = { reply: false, react: false, edit: false, remove: false };

/**
 * What the signed-in person can do with a message, as the store's rules say it: nothing with one that is deleted, not
 * stored yet or in a system conversation; edit their own; delete their own, or any in a channel they own.
 */
export function actionsFor(conversation: ChatConversation, message: ChatMessage, self: ChatPrincipal | null): MessageActions {
    if (!self || conversation.kind === "system" || message.deleted || message.state === "sending" || message.state === "failed") return NOTHING;
    const me = principalKeyOf(self);
    const own = principalKeyOf(message.author) === me;
    const owner = conversation.kind === "channel" && conversation.members.some((m) => m.role === "owner" && principalKeyOf(m.principal) === me);
    return { reply: true, react: true, edit: own, remove: own || owner };
}

const [unfolded, setUnfolded] = createSignal<ReadonlySet<string>>(new Set<string>());

/** A message from someone you blocked is folded until you ask to see it, and again when you say so. */
export const isFolded = (message: ChatMessage): boolean => !!message.collapsed && !message.deleted && !unfolded().has(message.id);

export function toggleFolded(id: string): void {
    setUnfolded((ids) => {
        const next = new Set(ids);
        if (!next.delete(id)) next.add(id);
        return next;
    });
}

/** For tests: forgets everything. */
export function resetComposeState(): void {
    setTargets({});
    setPanel(null);
    setErrors({});
    setUnfolded(new Set<string>());
}
