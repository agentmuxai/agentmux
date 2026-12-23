// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Why a link a person clicked did not open (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R3): the executor's
 * reason and what would work, in a toast. A place on another computer (`host`) is the case that needs it most: the
 * click opens nothing, and the person learns which computer it is on and the link to open there.
 */

import { getApi, pushNotification } from "@/app/store/global";
import type { OpenOutcome } from "./open-types";
import { t } from "@/app/i18n/i18n";

/** How long the notice stays. */
const NOTICE_MS = 10_000;

/** Shows why `out` was refused, when it was; nothing for an open that went through. */
export function showRefusal(out: OpenOutcome, label: string): void {
    if (out.outcome !== "refused" || !out.reason) return;
    pushNotification({
        icon: "fa-triangle-exclamation",
        title: label ? t("openFailed.named", { name: label }) : t("openFailed.link"),
        message: [out.reason.text, out.remedy?.text].filter(Boolean).join(" "),
        timestamp: new Date().toISOString(),
        type: "info",
        expiration: Date.now() + NOTICE_MS,
    });
}

/** Why srv refused a link another program handed over, as the host passes it on after bringing this window forward. */
export interface HostRefusal {
    reason?: string | null;
    remedy?: string | null;
}

/**
 * Shows the host's word that a link from another program was refused. Call it before the window tells srv who it is:
 * the host hands a link to a window that is starting only after that, and a refusal is not held for a later listener.
 * The link itself is not named: it can hold a private place.
 */
export function listenForRefusedLinks(): void {
    void getApi().listen<HostRefusal>("deeplink-refused", (why) => {
        if (!why.reason) return;
        showRefusal({ outcome: "refused", label: "", reason: { code: "not_allowed", text: why.reason }, ...(why.remedy ? { remedy: { text: why.remedy } } : {}) }, "");
    });
}
