// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { onCleanup, onMount } from "solid-js";
import { getApi } from "@/util/app-api";
import { IN_FLIGHT_BLOCKER, registerRecycleBlocker } from "@/app/store/recycle-blockers";
import type { ModalLayerApi } from "@/element/modal-layer";
import type { BrowserViewModel } from "./browser-model";
import { type AuthChallenge, createSignInQueue } from "./browser-auth-queue";
import { logAddress } from "@/util/log-address";

/**
 * Subscribes to CEF's HTTP Basic/Digest auth challenges and wires the
 * browser-auth modal (queue + open/submit/cancel, and taking down a prompt
 * the host says is over). Lives in the view (not
 * the model) because it needs `useModalLayer()` context, which is a SolidJS
 * hook. Phase α of SPEC_BROWSER_PANE_HTTP_BASIC_AUTH_2026_05_18.md.
 */
export function useBrowserAuth(params: {
    model: BrowserViewModel;
    modalLayer: ModalLayerApi;
    diag: (msg: string) => void;
}): void {
    const { model, diag } = params;

    const offs: Array<() => void> = [];
    let authDisposed = false;
    // ESC/backdrop dismiss tears down the modal via `safeClose()` without
    // firing the browser-auth onCancel, so the queue keeps its own set of
    // in-flight requests and cancels what is left on pane unmount.
    const queue = createSignInQueue(params);
    // The queue lives in this page while CEF's callback waits in the host: a
    // reload would leave the browser pane waiting for a prompt never shown.
    const askingForSignIn = () => (queue.asking() ? "a browser pane is asking for a sign-in" : null);
    onCleanup(registerRecycleBlocker(askingForSignIn, IN_FLIGHT_BLOCKER));

    const arm = (subscribed: Promise<() => void>) => {
        // listenEvent's promise can resolve AFTER onCleanup has already
        // run (pane closed before subscription completed). Without this
        // check, the unsub closure is captured post-cleanup and never
        // invoked, leaking the listener until renderer teardown.
        void subscribed.then((unsub) => (authDisposed ? unsub() : offs.push(unsub)));
    };

    onMount(() => {
        arm(
            getApi().listen<{ request_ids: string[] }>("browser-pane-auth-settled", (payload) => {
                queue.settle(Array.isArray(payload?.request_ids) ? payload.request_ids : []);
            })
        );
        // Subscribe to CEF's HTTP Basic/Digest auth challenges.
        arm(
            getApi().listen<AuthChallenge & { block_id: string }>("browser-pane-auth-required", (payload) => {
                if (payload.block_id !== model.blockId) return;
                // Diagnostic stays high-signal: request_id + origin are enough to
                // trace the prompt without logging credentials.
                diag(`auth-required request_id=${payload.request_id} origin=${logAddress(payload.origin, model.identityAtom?.())}`);
                const { block_id: _, ...challenge } = payload;
                queue.add(challenge);
            })
        );
    });

    onCleanup(() => {
        authDisposed = true;
        for (const off of offs.splice(0)) off();
        // The backend also fires `cancel_for_block` from
        // `browser_pane_close` as a safety net, but firing them here
        // ensures each cancel logs against the correct request_id.
        queue.dispose();
    });
}
