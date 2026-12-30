// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What the Editor asks the server, and the page's connection to it. A question the connection took with it when it closed
 * is never answered, and nothing else says so: whoever waits for it would wait for good.
 */

import { addWSCloseHandler, addWSReconnectHandler } from "@/app/store/ws";
import { t } from "@/app/i18n/i18n";

const waiting = new Set<() => void>();

// A failed try to connect again closes too. What was asked for while the connection was down is only sent once it is back.
let connected = true;
const allLost = () => {
    for (const lost of [...waiting]) lost();
};
addWSCloseHandler(() => {
    if (connected) allLost();
    connected = false;
});
addWSReconnectHandler(() => {
    // A new connection and no close before it: a restarted server's address came before the old socket was seen closing.
    if (connected) allLost();
    connected = true;
});

/** Runs `lost` when what was asked so far will not be answered any more, until the returned function is called. */
export function whenLost(lost: () => void): () => void {
    waiting.add(lost);
    return () => void waiting.delete(lost);
}

/** How often a read is asked for before it fails. Not without end: the read itself may be what takes the server down. */
const MAX_ASKS = 3;

/**
 * The answer to a read, asked for again when the connection closes under it: it is sent once the connection is back. Only
 * for what may safely run twice. `wanted`: whether anybody still waits for it.
 */
export async function askThroughCuts<T>(ask: () => Promise<T>, wanted: () => boolean = () => true, maxAsks = MAX_ASKS): Promise<T> {
    for (let asks = 1; ; asks++) {
        let stop = () => {};
        const cut = new Promise<"cut">((resolve) => (stop = whenLost(() => resolve("cut"))));
        const answer = await Promise.race([ask().then((value) => ({ value })), cut]).finally(stop);
        if (answer !== "cut") return answer.value;
        if (asks >= maxAsks || !wanted()) throw new Error(t("editorModel.openNoAnswer"));
    }
}
