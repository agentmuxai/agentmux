// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Something the person asked for did not happen, and the element they asked in has no place to say so: a notice does. */

import { pushNotification } from "@/app/store/flash-notifications";

/** Long enough to read a srv refusal that names a file and a line. */
const SHOWN_MS = 12_000;

export function sayActionFailed(title: string, reason: unknown): void {
    pushNotification({
        icon: "fa-triangle-exclamation",
        title,
        message: reason instanceof Error ? reason.message : String(reason),
        timestamp: new Date().toISOString(),
        type: "error",
        expiration: Date.now() + SHOWN_MS,
    });
}

/** For a start or an open that resolves to why it was refused, or to nothing. */
export function sayIfRefused(title: string, asked: Promise<string | undefined>): void {
    void asked.then(
        (why) => why && sayActionFailed(title, why),
        (e) => sayActionFailed(title, e)
    );
}
