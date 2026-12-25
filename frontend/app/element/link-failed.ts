// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A link into AgentMux that didn't open says why on screen. */

import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/global";

export function sayFailed(href: string, err: unknown): void {
    console.warn("[link] couldn't open", href, err);
    if (err && typeof err === "object" && (err as { told?: boolean }).told) return;
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: t("openFailed.link"),
        message: err instanceof Error ? err.message : String(err),
        timestamp: new Date().toISOString(),
        type: "error",
        expiration: Date.now() + 8000,
    });
}

/** For a button with no place of its own to show a refusal: `opening` answers why it was refused, or nothing. */
export function sayIfNotOpened(href: string, opening: Promise<string | undefined>): void {
    void Promise.resolve(opening)
        .then((refused) => {
            if (refused) sayFailed(href, refused);
        })
        .catch((err) => sayFailed(href, err));
}
