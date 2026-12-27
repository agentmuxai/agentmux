// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The saves of one Editor tab, one after another. Each save is a request of its own and the server runs requests side
 * by side, so two writes under way at once can reach the disk in the other order.
 *
 * A turn ends when its save does, or when the connection to the server closes: what was asked on that connection is
 * never answered, and the saves after it would wait for good.
 */

import { addWSCloseHandler, addWSReconnectHandler } from "@/app/store/ws";

/** What a save knows of its turn. */
export interface Turn {
    /** It waited for another save of the tab: what it knew of the tab when it was asked for may be old. */
    waited: boolean;
    /** False once the connection closed and the next save may be running: this one changes nothing any more. */
    live(): boolean;
}

/** By tab: the end of the last save asked for. */
const lastTurn = new Map<string, Promise<void>>();
/** What ends each turn that is under way. */
const running = new Set<() => void>();

// A failed try to connect again closes too. What was asked for while the connection was down is only sent once it is back.
let connected = true;
const endAll = () => {
    for (const end of [...running]) end();
};
addWSCloseHandler(() => {
    if (connected) endAll();
    connected = false;
});
addWSReconnectHandler(() => {
    // A new connection and no close before it: a restarted server's address came before the old socket was seen closing.
    if (connected) endAll();
    connected = true;
});

/** Whether a save of `tab` is under way. */
export const hasTurn = (tab: string): boolean => lastTurn.has(tab);

/** Run `save` once the saves of `tab` before it have ended. `lost` is its result when the connection closes under it. */
export function inTurn<T>(tab: string, save: (turn: Turn) => Promise<T>, lost: () => T): Promise<T> {
    const before = lastTurn.get(tab);
    const result = before ? before.then(() => take(true, save, lost)) : take(false, save, lost);
    const ended: Promise<void> = result.then(
        () => {},
        () => {}
    );
    lastTurn.set(tab, ended);
    void ended.then(() => {
        if (lastTurn.get(tab) === ended) lastTurn.delete(tab);
    });
    return result;
}

function take<T>(waited: boolean, save: (turn: Turn) => Promise<T>, lost: () => T): Promise<T> {
    return new Promise<T>((resolve, reject) => {
        let live = true;
        const end = () => {
            live = false;
            running.delete(end);
            // Runs inside the socket's own handlers: an error there would keep the page from connecting again.
            try {
                resolve(lost());
            } catch (e) {
                reject(e);
            }
        };
        running.add(end);
        save({ waited, live: () => live })
            .then(resolve, reject)
            .finally(() => running.delete(end));
    });
}
