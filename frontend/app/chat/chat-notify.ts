// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What Chat tells the person without the pane open (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.6): the
 * unread total and the mentions among it (the status bar's item, the rail's badges), and one toast for a mention or a
 * direct message.
 *
 * The counts are srv's: `chat.list` gives them once and each `chat:changed` carries the conversation's counts as they
 * are now, so nothing here counts messages. A toast needs more than a count, so this decides it from the event:
 * a message that is new (not an edit, a delete or a reaction, and not one already toasted), from someone else, that
 * mentions the person or is in a direct message, in a conversation that is not muted, not a system one, and not the one in
 * view with the window in front. A message that came in through a bridge (`via`: a repository's channel, a drone)
 * is the system's traffic, and raises none.
 */

import type { ChatChangedEvent } from "@/types/rpc/ChatChangedEvent";
import type { ChatConversation } from "@/types/rpc/ChatConversation";
import type { ChatMessage } from "@/types/rpc/ChatMessage";
import type { ChatPrincipal } from "@/types/rpc/ChatPrincipal";
import { createSignal } from "solid-js";

/** What a conversation counts as for the notices. */
interface Counted {
    kind: ChatConversation["kind"];
    name: string;
    muted: boolean;
    unread: number;
    mentions: number;
}

export interface ChatTotals {
    /** Unread messages in every conversation that is not muted. */
    unread: number;
    /** Mentions among them. */
    mentions: number;
}

/** What shows a toast, so a test needs no window. */
export interface ChatToast {
    conversation: string;
    /** "Jory in #dev" or "Jory". */
    title: string;
    /** The message's first line, cut. */
    preview: string;
    mention: boolean;
}

export interface ChatNotifierDeps {
    toast: (t: ChatToast) => void;
    /** Whether this conversation is the one the person is looking at with the window in front. */
    inViewAndFocused: (conversation: string) => boolean;
}

/** Message ids already toasted that are remembered; older ones can't come back as new. */
const SEEN_MAX = 500;
const PREVIEW_MAX = 120;

export function previewOf(body: string): string {
    const line = body.split("\n").find((l) => l.trim() !== "") ?? "";
    const text = line.trim().replace(/\s+/g, " ");
    return text.length > PREVIEW_MAX ? `${text.slice(0, PREVIEW_MAX - 1)}…` : text;
}

/** "3 unread messages, 1 mention": what the status bar item says and reads out. */
export function chatStatusText(unread: number, mentions: number): string {
    const messages = `${unread} unread ${unread === 1 ? "message" : "messages"}`;
    return mentions > 0 ? `${messages}, ${mentions} ${mentions === 1 ? "mention" : "mentions"}` : messages;
}

export class ChatNotifier {
    private me: ChatPrincipal | null = null;
    private readonly byConversation = new Map<string, Counted>();
    private readonly seen = new Set<string>();
    private readonly deps: ChatNotifierDeps;
    private readonly totalsSignal = createSignal<ChatTotals>({ unread: 0, mentions: 0 });

    constructor(deps: ChatNotifierDeps) {
        this.deps = deps;
    }

    /** The counts now, reactive. */
    totals = (): ChatTotals => this.totalsSignal[0]();

    /** Each conversation's unread count and mentions, for the rail. Not reactive: the rail has its own state. */
    countOf(conversation: string): { unread: number; mentions: number } {
        const c = this.byConversation.get(conversation);
        return { unread: c?.unread ?? 0, mentions: c?.mentions ?? 0 };
    }

    /** `chat.list` answered: replaces everything, and counts as nothing new (no toast for what was waiting). */
    applyList(me: ChatPrincipal, conversations: ChatConversation[]): void {
        this.me = me;
        this.byConversation.clear();
        for (const c of conversations) {
            this.byConversation.set(c.id, { kind: c.kind, name: c.name, muted: c.muted, unread: c.unread, mentions: c.mentions });
        }
        this.publish();
    }

    /** A `chat:changed`. A conversation not known yet is counted from the event and named when the list is read again. */
    applyChanged(event: ChatChangedEvent): void {
        const known = this.byConversation.get(event.conversation);
        const counted: Counted = { kind: known?.kind ?? "channel", name: known?.name ?? "", muted: known?.muted ?? false, unread: event.unread, mentions: event.mentions };
        this.byConversation.set(event.conversation, counted);
        this.publish();
        if (event.message && this.worthToast(event.message, counted)) {
            this.remember(event.message.id);
            this.deps.toast({
                conversation: event.conversation,
                title: this.titleOf(event.message, counted),
                preview: previewOf(event.message.body),
                mention: this.mentionsMe(event.message),
            });
        }
    }

    /** A conversation was removed or left. */
    forget(conversation: string): void {
        if (this.byConversation.delete(conversation)) this.publish();
    }

    private mentionsMe(message: ChatMessage): boolean {
        return this.me !== null && message.mentions.includes(`${this.me.kind}:${this.me.id}`);
    }

    private worthToast(message: ChatMessage, c: Counted): boolean {
        if (!this.me || this.seen.has(message.id)) return false;
        if (message.deleted || message.edited !== null || message.reactions.length > 0) return false; // a change to a message, not a new one
        if (c.muted || c.kind === "system") return false;
        if (message.author.kind === this.me.kind && message.author.id === this.me.id) return false;
        if (message.via !== null) return false; // a bridge's or a drone's post: the system's traffic
        if (!this.mentionsMe(message) && c.kind !== "dm") return false;
        return !this.deps.inViewAndFocused(message.conversation);
    }

    private titleOf(message: ChatMessage, c: Counted): string {
        const who = message.author.name || message.author.id;
        return c.kind === "dm" || !c.name ? who : `${who} in ${c.name}`;
    }

    private remember(id: string): void {
        this.seen.add(id);
        if (this.seen.size > SEEN_MAX) this.seen.delete(this.seen.values().next().value as string);
    }

    private publish(): void {
        let unread = 0;
        let mentions = 0;
        for (const c of this.byConversation.values()) {
            if (c.muted || c.kind === "system") continue; // the total is what asks for the person
            unread += c.unread;
            mentions += c.mentions;
        }
        const [now, set] = this.totalsSignal;
        if (now().unread !== unread || now().mentions !== mentions) set({ unread, mentions });
    }
}
