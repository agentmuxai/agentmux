// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Who a sign-in is for. A harness that fronts several providers (Pi: GitHub Copilot, Claude, ChatGPT) signs the person
 * in to one of them, and the panel says which: "Sign in to GitHub Copilot", never "Sign in to Pi". The pick is known
 * when the login starts and gone when it ends, so it is kept per pane for the panel to read.
 */

import { createSignal, type Accessor } from "solid-js";
import type { LoginChoice } from "../providers";

export interface LoginSubject {
    /** The provider the person signs in to, as they know it. */
    label: string;
    /** The harness that runs the sign-in: secondary detail, never the title. */
    harness: string;
    /** The service an API key for it is kept as, when the harness takes one. */
    apiKeyService?: string;
    /** Who it signs in through when that is the only way ("GitHub"). */
    signInOnlyVia?: string;
    /** It has no sign-in to wait on: the key box is the whole panel. */
    keyOnly?: boolean;
    /** A plain line shown under the panel's own text. */
    note?: string;
}

const subjects = new Map<string, ReturnType<typeof createSignal<LoginSubject | null>>>();

function signalOf(blockId: string) {
    let s = subjects.get(blockId);
    if (!s) {
        s = createSignal<LoginSubject | null>(null);
        subjects.set(blockId, s);
    }
    return s;
}

/** The sign-in under way in the pane `blockId`, or null. */
export function loginSubjectOf(blockId: string): Accessor<LoginSubject | null> {
    return signalOf(blockId)[0];
}

/** Sets the sign-in under way in the pane, or clears it with null. */
export function setLoginSubject(blockId: string, subject: LoginSubject | null): void {
    signalOf(blockId)[1](subject);
}

/** What signing in with `choice` of the harness `harness` is for. */
export function subjectOfChoice(choice: LoginChoice, harness: string): LoginSubject {
    return {
        label: choice.label,
        harness,
        ...(choice.apiKeyService ? { apiKeyService: choice.apiKeyService } : {}),
        ...(choice.signInOnlyVia ? { signInOnlyVia: choice.signInOnlyVia } : {}),
        ...(choice.keyOnly ? { keyOnly: true } : {}),
        ...(choice.note ? { note: choice.note } : {}),
    };
}
