// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// How a conversation's messages are laid out (spec §3.3): grouped by day, then by author run, with the "new messages"
// divider before the first unread one. Pure, so the layout is tested without a pane.

import type { ChatMessage, ChatPrincipal } from "./chat-model";

/** Messages by one author within this long of each other, on one day, read as one run under one name. */
export const RUN_GAP_MS = 5 * 60 * 1000;

export type TimelineItem =
    | { kind: "day"; key: string; day: number }
    | { kind: "unread"; key: string }
    | { kind: "run"; key: string; author: ChatPrincipal; messages: ChatMessage[] };

/** The local midnight a time falls in. */
export function dayOf(time: number): number {
    const d = new Date(time);
    d.setHours(0, 0, 0, 0);
    return d.getTime();
}

function samePrincipal(a: ChatPrincipal, b: ChatPrincipal): boolean {
    return a.kind === b.kind && a.id === b.id;
}

/** `unreadFrom` is the id of the first unread message (or null); the divider goes before it and always starts a new run. */
export function buildTimeline(list: readonly ChatMessage[], unreadFrom: string | null): TimelineItem[] {
    const items: TimelineItem[] = [];
    let day = -1;
    let run: Extract<TimelineItem, { kind: "run" }> | null = null;
    let last: ChatMessage | null = null;
    for (const message of list) {
        const d = dayOf(message.created);
        if (d !== day) {
            day = d;
            items.push({ kind: "day", key: `day-${d}`, day: d });
            run = null;
        }
        if (unreadFrom !== null && message.id === unreadFrom) {
            items.push({ kind: "unread", key: `unread-${message.id}` });
            run = null;
        }
        const continues = run !== null && last !== null && samePrincipal(last.author, message.author) && message.created - last.created <= RUN_GAP_MS;
        if (continues && run) {
            run.messages.push(message);
        } else {
            run = { kind: "run", key: `run-${message.client_id ?? message.id}`, author: message.author, messages: [message] };
            items.push(run);
        }
        last = message;
    }
    return items;
}
