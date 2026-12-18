// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Per-block boolean flags for the pane visibility signals (minimized, magnify-hidden). */

import { createSignal, type Accessor } from "solid-js";

export function createPaneFlag() {
    const signals = new Map<string, [Accessor<boolean>, (v: boolean) => void]>();

    function signalFor(blockId: string): [Accessor<boolean>, (v: boolean) => void] {
        let sig = signals.get(blockId);
        if (!sig) {
            sig = createSignal<boolean>(false);
            signals.set(blockId, sig);
        }
        return sig;
    }

    return {
        get: (blockId: string): Accessor<boolean> => signalFor(blockId)[0],
        set: (blockId: string, value: boolean): void => {
            // Nothing to record for a block that was never set.
            if (!value && !signals.has(blockId)) return;
            signalFor(blockId)[1](value);
        },
    };
}
