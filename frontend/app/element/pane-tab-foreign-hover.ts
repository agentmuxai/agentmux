// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The hover state of a pane tab strip while a tab from another pane is dragged over its drop zone.

import { batch, createSignal } from "solid-js";

interface ForeignHoverOptions {
    /** The ghost pill's text for a dragged payload: none when the drop would add nothing here. */
    incomingOf: (data: Record<string | symbol, unknown>) => string | null;
}

export function createForeignHover(options: ForeignHoverOptions) {
    const [foreignHover, setForeignHover] = createSignal(false);
    // What the hovering drag would add to this strip, shown as a ghost pill where it lands (at the end).
    const [incoming, setIncoming] = createSignal<string | null>(null);
    const begin = (source?: { data: Record<string | symbol, unknown> }) => {
        batch(() => {
            setIncoming(source ? options.incomingOf(source.data) : null);
            setForeignHover(true);
        });
    };
    const end = () => {
        batch(() => {
            setIncoming(null);
            setForeignHover(false);
        });
    };
    return { foreignHover, incoming, begin, end };
}
