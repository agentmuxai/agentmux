// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Following a list srv keeps and sends two ways: whole, in an event, each time it changes; and on request. A
 * window subscribes, then asks. An event that arrives while the question is on its way is newer than the answer,
 * which is then dropped (it was made before the change the event carries).
 *
 * It asks again after the websocket reconnects: an event sent while it was down is gone, and a srv that restarted has
 * forgotten the requests it held in memory, so a prompt still on screen would be for nothing.
 *
 * The rule was written out in each feed that needs it (the ask cards of the agent pane, the desktop, upgrade and
 * widget-install requests). It is here once.
 */

import { onReconnectRefresh } from "@/app/store/domain-store";

interface SrvListFeed<A> {
    /** The feed's name in the log line of a failed fetch ("pin asks"). */
    name: string;
    /** Subscribes to srv's event; `onAnswer` is given each one's payload. */
    subscribe: (onAnswer: (answer: A) => void) => void;
    /** Asks srv for the list. */
    fetch: () => Promise<A>;
    /** Takes an event's payload, or a fetch's answer when no event came after it was asked. */
    take: (answer: A) => void;
}

/** Follows the list for as long as the window is open. Returns the question itself, for a caller with a reason to doubt its copy. */
export function followSrvList<A>(feed: SrvListFeed<A>): () => Promise<void> {
    // Counts the events and the questions: an answer is taken only when nothing newer has come since it was asked.
    let newest = 0;
    feed.subscribe((answer) => {
        newest++;
        feed.take(answer);
    });
    const ask = async () => {
        const mine = ++newest;
        try {
            const answer = await feed.fetch();
            if (mine === newest) feed.take(answer);
        } catch (e) {
            console.log(`${feed.name}: could not load them`, e);
        }
    };
    void ask();
    onReconnectRefresh(() => void ask());
    return ask;
}
