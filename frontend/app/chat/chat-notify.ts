// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What Chat tells the person without the pane open (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.6): the
 * unread total and the mentions among it (the status bar's item, the rail's badges), and one toast for a mention or a
 * direct message.
 *
 * The counts are srv's: `chat.list` gives them once and each `chat:changed` carries the conversation's counts as they
 * are now, so nothing here counts messages. The event names a message but carries none of it (a broker event reaches every
 * subscriber), so a toast needs the message read with `chat.message`, and that is done only for a change that could
 * toast: the unread count went up (a message from someone else, not an edit, delete or reaction), the conversation is a
 * direct message or its mentions went up, it is not muted or a system one, and it is not the one in view with the window
 * in front. Then the message itself decides: not the person's own, not deleted, and not one that came in through a
 * bridge (`via`: a repository's channel, a drone), which is the system's traffic.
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
    /** `chat.message`: the message an event names; null when it can't be read. */
    readMessage: (id: string) => Promise<ChatMessage | null>;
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

    /** A `chat:changed`. A conversation not known yet is counted from the event and named when the list is read again.
     *  Resolves when the toast, if any, has been shown. */
    async applyChanged(event: ChatChangedEvent): Promise<void> {
        const known = this.byConversation.get(event.conversation);
        const counted: Counted = { kind: known?.kind ?? "channel", name: known?.name ?? "", muted: known?.muted ?? false, unread: event.unread, mentions: event.mentions };
        this.byConversation.set(event.conversation, counted);
        this.publish();
        const id = event.message_id;
        if (!id || this.seen.has(id) || !this.couldToast(event, known, counted)) return;
        this.remember(id); // before the read, so the same event twice reads it once
        const message = await this.deps.readMessage(id).catch(() => null);
        if (message && this.worthToast(message, counted)) {
            this.deps.toast({ conversation: event.conversation, title: this.titleOf(message, counted), preview: previewOf(message.body), mention: this.mentionsMe(message) });
        }
    }

    /** A conversation was removed or left. */
    forget(conversation: string): void {
        if (this.byConversation.delete(conversation)) this.publish();
    }

    private mentionsMe(message: ChatMessage): boolean {
        return this.me !== null && message.mentions.includes(`${this.me.kind}:${this.me.id}`);
    }

    /** From the counts alone, whether this change could be a message the person should hear about. */
    private couldToast(event: ChatChangedEvent, before: Counted | undefined, now: Counted): boolean {
        if (!this.me || now.muted || now.kind === "system") return false;
        if (now.unread <= (before?.unread ?? 0)) return false; // not a new message from someone else
        if (now.kind !== "dm" && now.mentions <= (before?.mentions ?? 0)) return false; // ordinary channel traffic
        return !this.deps.inViewAndFocused(event.conversation);
    }

    private worthToast(message: ChatMessage, c: Counted): boolean {
        if (!this.me || message.deleted || message.via !== null) return false; // a bridge's or a drone's post: the system's traffic
        if (message.author.kind === this.me.kind && message.author.id === this.me.id) return false;
        return c.kind === "dm" || this.mentionsMe(message);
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
