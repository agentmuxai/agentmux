// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Who is here and who is typing in a Chat conversation (docs/specs/SPEC_CHAT_COLLABORATIVE_PANE_2026_12_07.md 4.5).
 *
 * srv holds the truth and tells only the members of a conversation: `chat.presence` answers once for a conversation
 * and `chat:presence` follows. A typing hint is not stored anywhere: it shows for a few seconds and lapses by itself, so
 * there is no "stopped typing" to lose. This window's own part is small: it says it is here (`chat.setpresence`, as a
 * heartbeat), says it is away after ten minutes without input, and sends a typing hint at most once every three seconds.
 */

import type { ChatPresenceEntry } from "@/types/rpc/ChatPresenceEntry";
import type { ChatPresenceEvent } from "@/types/rpc/ChatPresenceEvent";
import type { ChatPresenceState } from "@/types/rpc/ChatPresenceState";
import type { ChatPrincipal } from "@/types/rpc/ChatPrincipal";
import { createSignal } from "solid-js";

/** A typing hint shows this long after the last one arrived. */
export const TYPING_SHOW_MS = 5000;
/** The most often this window sends a typing hint for one conversation. */
export const TYPING_SEND_GAP_MS = 3000;
/** No input for this long and the person is away. */
export const IDLE_AWAY_MS = 10 * 60_000;
/** How often this window repeats its state, so srv knows it is still open (srv lets it lapse after three minutes). */
export const HEARTBEAT_MS = 60_000;

const keyOf = (p: ChatPrincipal): string => `${p.kind}:${p.id}`;

interface Typist {
    name: string;
    until: number;
}

export class ChatPresenceStore {
    private readonly states = createSignal<Record<string, Record<string, ChatPresenceState>>>({});
    /** Bumped when a typing hint arrives or lapses, so a line that shows the names redraws. */
    private readonly typingVersion = createSignal(0);
    private readonly typists = new Map<string, Map<string, Typist>>();

    /** `chat.presence` answered for `conversation`. */
    setConversation(conversation: string, entries: ChatPresenceEntry[]): void {
        const next: Record<string, ChatPresenceState> = {};
        for (const e of entries) next[keyOf(e.principal)] = e.state;
        this.states[1]((all) => ({ ...all, [conversation]: next }));
    }

    /** A `chat:presence`. */
    applyEvent(event: ChatPresenceEvent, now: number): void {
        const key = keyOf(event.principal);
        this.states[1]((all) => ({ ...all, [event.conversation]: { ...all[event.conversation], [key]: event.state } }));
        if (event.typing) {
            let here = this.typists.get(event.conversation);
            if (!here) this.typists.set(event.conversation, (here = new Map()));
            here.set(key, { name: event.principal.name || event.principal.id, until: now + TYPING_SHOW_MS });
            this.typingVersion[1]((v) => v + 1);
        }
    }

    /** How `principal` reads in `conversation`: offline when srv has not said. Reactive. */
    stateOf(conversation: string, principal: ChatPrincipal): ChatPresenceState {
        return this.states[0]()[conversation]?.[keyOf(principal)] ?? "offline";
    }

    /** The names typing in `conversation` now, the caller's own left out, in the order they started. Reactive; call
     *  `expire` on a timer while this is not empty. */
    typingNames(conversation: string, self: ChatPrincipal | null, now: number): string[] {
        this.typingVersion[0]();
        const here = this.typists.get(conversation);
        if (!here) return [];
        const mine = self ? keyOf(self) : "";
        return [...here.entries()].filter(([key, t]) => key !== mine && t.until > now).map(([, t]) => t.name);
    }

    /** Drops the hints that have lapsed; returns whether any is left (so the timer can stop). */
    expire(now: number): boolean {
        let left = false;
        let changed = false;
        for (const [conversation, here] of this.typists) {
            for (const [key, t] of here) {
                if (t.until > now) left = true;
                else {
                    here.delete(key);
                    changed = true;
                }
            }
            if (here.size === 0) this.typists.delete(conversation);
        }
        if (changed) this.typingVersion[1]((v) => v + 1);
        return left;
    }

    /** Whether anyone's typing hint shows (or may still show) in `conversation`. */
    hasTyping(conversation: string): boolean {
        return (this.typists.get(conversation)?.size ?? 0) > 0;
    }

    /** A person who posted is not typing any more. */
    stoppedTyping(conversation: string, principal: ChatPrincipal): void {
        if (this.typists.get(conversation)?.delete(keyOf(principal))) this.typingVersion[1]((v) => v + 1);
    }
}

/** "Jory is typing", "Jory and Loap are typing", "Jory, Loap and 2 others are typing"; empty for nobody. */
export function typingText(names: string[]): string {
    if (names.length === 0) return "";
    if (names.length === 1) return `${names[0]} is typing`;
    if (names.length === 2) return `${names[0]} and ${names[1]} are typing`;
    return `${names[0]}, ${names[1]} and ${names.length - 2} ${names.length === 3 ? "other" : "others"} are typing`;
}

/** Sends a typing hint for a conversation at most once every [`TYPING_SEND_GAP_MS`]. */
export class TypingSender {
    private readonly last = new Map<string, number>();

    constructor(private readonly send: (conversation: string) => void) {}

    /** The person typed in `conversation`. */
    hint(conversation: string, now: number): void {
        const before = this.last.get(conversation);
        if (before !== undefined && now - before < TYPING_SEND_GAP_MS) return;
        this.last.set(conversation, now);
        this.send(conversation);
    }

    /** A sent message ends the hint: the next key sends again at once. */
    sent(conversation: string): void {
        this.last.delete(conversation);
    }
}

/** This window's own state: online while the person uses it, away after [`IDLE_AWAY_MS`] without input, and repeated as
 *  a heartbeat. `activity` is cheap enough to call on every key and pointer event. */
export class PresenceReporter {
    private state: "online" | "away" = "online";
    private lastInput: number;
    private lastSent = Number.NEGATIVE_INFINITY;

    constructor(
        private readonly send: (state: "online" | "away") => void,
        start: number
    ) {
        this.lastInput = start;
    }

    /** Input happened. Coming back from away is told at once. */
    activity(now: number): void {
        this.lastInput = now;
        if (this.state === "away") this.say("online", now);
    }

    /** Called on a timer (every half minute is enough): goes away when idle, and repeats the state when it is due.
     *  A window that is not in front and has had no input for the idle time says nothing: another window may be the
     *  one the person is using, and two windows must not take turns saying online and away. */
    tick(now: number, windowInFront: boolean): void {
        if (!windowInFront && now - this.lastInput >= IDLE_AWAY_MS) return;
        if (this.state === "online" && now - this.lastInput >= IDLE_AWAY_MS) this.say("away", now);
        else if (now - this.lastSent >= HEARTBEAT_MS) this.say(this.state, now);
    }

    private say(state: "online" | "away", now: number): void {
        this.state = state;
        this.lastSent = now;
        this.send(state);
    }
}
