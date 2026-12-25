// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An "ask feed": srv keeps a list of things agents ask the person, and each one is a card in the asking agent's
 * pane for as long as srv's list has it. The folder-overlap asks and the service asks are two of these; what differs
 * between them is the event, the fetch, what makes two asks the same one, and the card.
 */

import { createEffect, createRoot, createSignal, on } from "solid-js";

import { followSrvList } from "@/app/store/srv-list-feed";

/** What `show` returns: the card on screen, which the feed closes when its ask is gone. */
interface ShownAsk {
    close: () => void;
}

interface AskFeedOptions<T, A> {
    /** The feed's name in the log line of a failed fetch. */
    name: string;
    /** Subscribes to srv's event for the list. */
    subscribe: (onAnswer: (answer: A) => void) => void;
    /** Asks srv for the list. */
    fetch: () => Promise<A>;
    /** The asks in an event's payload or the fetch's answer. */
    listOf: (answer: A) => T[];
    /** What makes two entries the same ask: one card per key. */
    keyOf: (ask: T) => string;
    /** Where an ask's card is. An ask whose place changed has its card closed and shown again there. Leave out for asks that never move. */
    placeOf?: (ask: T) => string;
    /** Puts the ask's card on screen. */
    show: (ask: T) => ShownAsk;
}

interface AskFeed {
    start: () => void;
    /** Sends the answer to an ask. When it fails the ask may be one srv no longer has, so the list is asked for again (which
     *  closes the card of one that is gone) and the failure goes on to the card. */
    answer: (send: () => Promise<void>) => Promise<void>;
}

/** A feed that shows nothing until `start`, which is safe to call again: it subscribes and fetches once per window. */
export function createAskFeed<T, A>(opts: AskFeedOptions<T, A>): AskFeed {
    const [asks, setAsks] = createSignal<T[]>([]);
    let started = false;
    let askAgain: () => Promise<void> = async () => {};

    /** One card per ask of the list; `shown` is what is on screen, by key. */
    const follow = () => {
        const shown = new Map<string, { place: string; card: ShownAsk }>();
        createEffect(
            on(asks, (items) => {
                const live = new Set(items.map(opts.keyOf));
                for (const [key, was] of shown) {
                    if (live.has(key)) continue;
                    was.card.close();
                    shown.delete(key);
                }
                for (const ask of items) {
                    const key = opts.keyOf(ask);
                    const place = opts.placeOf?.(ask) ?? "";
                    const was = shown.get(key);
                    if (was && was.place === place) continue;
                    was?.card.close();
                    shown.set(key, { place, card: opts.show(ask) });
                }
            })
        );
    };

    return {
        start: () => {
            if (started) return;
            started = true;
            createRoot(follow);
            askAgain = followSrvList<A>({
                name: opts.name,
                subscribe: opts.subscribe,
                fetch: opts.fetch,
                take: (answer) => setAsks(opts.listOf(answer)),
            });
        },
        answer: async (send) => {
            try {
                await send();
            } catch (e) {
                void askAgain();
                throw e;
            }
        },
    };
}

/**
 * A card's answer on its way to srv: `busy` while it is sent, `error` when it failed (the card stays, to be
 * answered again), and the card closes when it went through.
 */
export function createCardAnswer(close: () => void) {
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal<string | null>(null);
    const answer = async (send: () => Promise<void>) => {
        setBusy(true);
        setError(null);
        try {
            await send();
            close();
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
            setBusy(false);
        }
    };
    return { busy, error, answer };
}
