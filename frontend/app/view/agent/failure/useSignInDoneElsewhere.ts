// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A sign-in this pane started is not wanted once the agent turns out to be signed in. Signed in from outside, the agent
 * runs a turn while the pane's own sign-in is still starting or waiting, and the browser sign-in must not stay up over
 * an agent that works. A turn that completes with no sign-in failure is the proof; one that merely starts is not, as it
 * starts before any model call. Only a sign-in started while the pane was signed out is ended: "Sign in again" on a
 * working agent is left alone. So is a sign-in started after the turn had ended: the refused turn that "Sign in again"
 * answers also completes, and its failure leaves the pane at the press.
 */

import { addEventListener as addPaneEventListener } from "@/app/store/agent-pane-state-store";
import type { AgentPaneModel } from "@/app/store/agent-pane-registration";
import { isAuthFailure } from "@/app/store/agent-pane-state/types";
import { createEffect, on, onCleanup, untrack, type Accessor } from "solid-js";
import { COMPLETION_GRACE_MS } from "../hooks/useAgentFailure";

export function useSignInDoneElsewhere(opts: {
    blockId: string;
    paneModel: Pick<AgentPaneModel, "state">;
    signedOut: Accessor<boolean>;
    signInPending: Accessor<boolean>;
    onSignedIn: () => void;
}): void {
    let startedSignedOut = false;
    let signIn = 0; // Which sign-in is pending: each start counts.
    createEffect(
        on(opts.signInPending, (pending) => {
            if (pending) signIn++;
            startedSignedOut = pending && untrack(opts.signedOut);
        })
    );

    let grace: ReturnType<typeof setTimeout> | undefined;
    const unsubscribe = addPaneEventListener((blockId, event) => {
        if (blockId !== opts.blockId || event.type !== "turn-ended" || event.outcome !== "completed") return;
        clearTimeout(grace);
        if (!opts.signInPending()) return; // Ended before any sign-in under way now: it says nothing about one.
        const endedDuring = signIn;
        // A turn that failed ends too: its failure has this long to arrive (see COMPLETION_GRACE_MS).
        grace = setTimeout(() => {
            if (signIn === endedDuring && opts.signInPending() && startedSignedOut && !isAuthFailure(opts.paneModel.state.failure)) opts.onSignedIn();
        }, COMPLETION_GRACE_MS);
    });
    onCleanup(() => {
        clearTimeout(grace);
        unsubscribe();
    });
}
