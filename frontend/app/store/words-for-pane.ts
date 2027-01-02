// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Words typed outside a pane, for that pane to send as if typed in it (SPEC_FRIENDLY_START_2026_12_31.md §2). The pane
 * may be in another window, so the offer also goes over a channel every window of the app hears.
 */

import { createSignal } from "solid-js";

const CHANNEL = "agentmux:words-for-pane";
/** A pane that mounts after the first offer hears a later one. */
const REPEAT_MS = 500;
/** How long a pane has to take the words before they count as not delivered. */
const WAIT_MS = 60_000;

export interface Offer {
    /** Empty when all that is asked is a sign-in. */
    text: string;
    /** The person asked to sign in. */
    signIn: boolean;
}

interface Words extends Offer {
    id: string;
}

type Note =
    | { kind: "give"; blockId: string; words: Words }
    | { kind: "taken" | "drop"; blockId: string; id: string };

const [offered, setOffered] = createSignal<ReadonlyMap<string, Words>>(new Map());
/** Taken in this window: a repeat of one is answered, never sent twice. */
const taken = new Set<string>();
/** What this window offered and still waits on, by id. */
const givers = new Map<string, () => void>();
let channel: BroadcastChannel | undefined;

function hold(blockId: string, words: Words): void {
    setOffered((prev) => (prev.get(blockId)?.id === words.id ? prev : new Map(prev).set(blockId, words)));
}

function drop(blockId: string, id: string): void {
    setOffered((prev) => {
        if (prev.get(blockId)?.id !== id) return prev;
        const next = new Map(prev);
        next.delete(blockId);
        return next;
    });
}

function listen(): BroadcastChannel {
    if (channel) return channel;
    const heard = new BroadcastChannel(CHANNEL);
    heard.onmessage = ({ data }: MessageEvent<Note>) => {
        if (data.kind === "give") {
            if (taken.has(data.words.id)) heard.postMessage({ kind: "taken", blockId: data.blockId, id: data.words.id } satisfies Note);
            else hold(data.blockId, data.words);
            return;
        }
        drop(data.blockId, data.id);
        if (data.kind === "taken") givers.get(data.id)?.();
    };
    return (channel = heard);
}

/** Offer `text` to the pane `blockId`, in whichever window shows it. Resolves whether the pane took it. */
export function giveWords(blockId: string, text: string, signIn = false): Promise<boolean> {
    const words = { id: crypto.randomUUID(), text, signIn };
    const out = listen();
    return new Promise((resolve) => {
        const offer = () => {
            hold(blockId, words);
            out.postMessage({ kind: "give", blockId, words } satisfies Note);
        };
        const end = (ok: boolean) => {
            clearInterval(again);
            clearTimeout(giveUp);
            givers.delete(words.id);
            if (!ok) {
                drop(blockId, words.id);
                out.postMessage({ kind: "drop", blockId, id: words.id } satisfies Note);
            }
            resolve(ok);
        };
        givers.set(words.id, () => end(true));
        const again = setInterval(offer, REPEAT_MS);
        const giveUp = setTimeout(() => end(false), WAIT_MS);
        offer();
    });
}

/** What is offered to `blockId`, once. Reactive: an effect that calls it runs again when an offer arrives. */
export function takeWords(blockId: string): Offer | undefined {
    const out = listen();
    const words = offered().get(blockId);
    if (!words) return undefined;
    taken.add(words.id);
    drop(blockId, words.id);
    out.postMessage({ kind: "taken", blockId, id: words.id } satisfies Note);
    givers.get(words.id)?.();
    return { text: words.text, signIn: words.signIn };
}
