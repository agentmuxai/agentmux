// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createEffect, createSignal, For, type JSX, onCleanup, Show, untrack } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { registerRecycleBlocker } from "@/app/store/recycle-blockers";
import { takeWords } from "@/app/store/words-for-pane";

import "./StartColumn.scss";

/**
 * What the person asked of this pane's agent somewhere else (an empty tab): words, sent by the function the composer
 * sends with, so they carry the person's header, and a sign-in. Both wait while the pane loads; words are held, and
 * shown, while nobody is signed in.
 */
export function HandedWords(props: {
    blockId: string;
    loading: () => boolean;
    signedOut: () => boolean;
    signIn: () => unknown;
    send: (text: string) => unknown;
}): JSX.Element {
    const [held, setHeld] = createSignal<string[]>([]);
    const [signInAsked, setSignInAsked] = createSignal(false);
    // A reload would drop them: they live only in this page.
    onCleanup(registerRecycleBlocker(() => (held().length > 0 ? "a message is waiting to be sent" : null)));
    createEffect(() => {
        const offer = takeWords(props.blockId);
        if (!offer) return;
        if (offer.signIn) setSignInAsked(true);
        if (offer.text) setHeld((prev) => [...prev, offer.text]);
    });
    // Before the send below: a sign-in that has begun counts as signed out, which keeps the words held.
    createEffect(() => {
        if (!signInAsked() || props.loading()) return;
        untrack(() => void props.signIn());
        setSignInAsked(false);
    });
    createEffect(() => {
        const words = held();
        if (words.length === 0 || signInAsked() || props.loading() || props.signedOut()) return;
        setHeld([]);
        untrack(() => words.forEach((text) => void props.send(text)));
    });
    return (
        <Show when={held().length > 0 && props.signedOut()}>
            <div class="start-held" role="status">
                {t("emptyTab.held")}
                <For each={held()}>{(text) => <p>{text}</p>}</For>
            </div>
        </Show>
    );
}
