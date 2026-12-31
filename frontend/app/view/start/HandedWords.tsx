// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createSignal, untrack } from "solid-js";

import { takeWords } from "@/app/store/words-for-pane";

/**
 * Words typed for this pane's agent somewhere else (an empty tab's box), sent by the function the composer sends with,
 * so they carry the person's header. Held while the conversation loads or nobody is signed in, as the composer would
 * not send then; a closed pane drops them.
 */
export function HandedWords(props: {
    blockId: string;
    loading: () => boolean;
    signedOut: () => boolean;
    send: (text: string) => unknown;
}): null {
    const [held, setHeld] = createSignal<string[]>([]);
    createEffect(() => {
        const text = takeWords(props.blockId);
        if (text) setHeld((prev) => [...prev, text]);
    });
    createEffect(() => {
        const words = held();
        if (words.length === 0 || props.loading() || props.signedOut()) return;
        setHeld([]);
        untrack(() => words.forEach((text) => void props.send(text)));
    });
    return null;
}
