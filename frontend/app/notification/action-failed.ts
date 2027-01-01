// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Something the person asked for did not happen, and the element they asked in has no place to say so: a notice does. */

import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/flash-notifications";
import { reasonText, withoutErrorCode } from "@/app/util/error-code";

/** Long enough to read a srv refusal that names a file and a line. */
const SHOWN_MS = 12_000;

export function sayActionFailed(title: string, reason: unknown, id?: string): void {
    pushNotification({
        ...(id ? { id } : {}),
        icon: "fa-triangle-exclamation",
        title,
        message: reasonText(reason),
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

/** A start or an open that srv refused, as a person reads it: without the command's name or `capacity:` in front,
 *  and with what to do when the limit on running agents is what refused. */
export function refusalWords(message: string): string {
    const bare = withoutErrorCode(reasonText(message.replace(/^agent\.(start|open): /, "")));
    if (!bare.startsWith("capacity: ")) return bare;
    const why = bare.slice("capacity: ".length).replace(/\.$/, "");
    const reason = why.charAt(0).toUpperCase() + why.slice(1);
    // Some of srv's refusals already say what to do.
    if (/\b(Stop some agents|Free memory)\b/.test(reason)) return `${reason}.`;
    return t(reason.startsWith("Memory") ? "refusal.memory" : "refusal.agents", { reason });
}
