// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Following a list srv keeps and sends two ways: whole, in an event, each time it changes; and on request. A
 * window subscribes, then asks once. An event is newer than that first fetch: once one has arrived, the fetch's
 * answer is stale (it was made before the change the event carries) and is dropped.
 *
 * The rule was written out in each feed that needs it (the ask cards of the agent pane, the desktop, upgrade and
 * widget-install requests). It is here once.
 */

export interface SrvListFeed<A> {
    /** The feed's name in the log line of a failed first fetch ("pin asks"). */
    name: string;
    /** Subscribes to srv's event; `onAnswer` is given each one's payload. */
    subscribe: (onAnswer: (answer: A) => void) => void;
    /** The first fetch. */
    fetch: () => Promise<A>;
    /** Takes an event's payload, or the first fetch's answer when no event came before it. */
    take: (answer: A) => void;
}

export function followSrvList<A>(feed: SrvListFeed<A>): void {
    let sawEvent = false;
    feed.subscribe((answer) => {
        sawEvent = true;
        feed.take(answer);
    });
    void feed
        .fetch()
        .then((answer) => {
            if (!sawEvent) feed.take(answer);
        })
        .catch((e) => console.log(`${feed.name}: could not load them`, e));
}
