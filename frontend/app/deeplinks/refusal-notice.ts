// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Why a link a person clicked did not open (docs/specs/SPEC_DEEP_LINKS_ONE_FRAMEWORK_2026_11_20.md R3): the executor's
 * reason and what would work, in a toast. A place on another computer (`host`) is the case that needs it most: the
 * click opens nothing, and the person learns which computer it is on and the link to open there.
 */

import { pushNotification } from "@/app/store/global";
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
