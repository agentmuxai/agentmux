// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * unavailable-projection — the same state in the words the surfaces without a pane show: the Swarm
 * row's chip, its one line, its tooltip, and the runtime chip. They used to be written separately
 * ("Out of quota · until Mon 6 PM", "Out of usage until it resets", "limited"); this is the one place
 * they are worded now, so they cannot disagree with the pane's panel.
 *
 * It takes the `AgentUnavailable` those surfaces already derive from block meta
 * (`store/agent-unavailable.ts`) and returns the projected words; the pane's fuller sentences stay in
 * `agent-unavailable.ts` (they name the provider and the reset exactly). Spec:
 * `docs/specs/SPEC_AGENT_UNAVAILABLE_PANEL_2026_12_12.md` §4.1, §9.
 */

import { t } from "@/app/i18n/i18n";
import { type AgentUnavailable, formatResetTime } from "@/app/store/agent-unavailable";
import { inLabel } from "../failure/failure-verdict";
import { windowWords } from "./agent-unavailable";

interface UnavailableProjection {
    /** The chip's short words, such as `Out of quota · until Sun 7 PM`. */
    chip: string;
    /** The row's one line, such as `Out of quota until Sun 7 PM`. */
    line: string;
    /** The full statement for a tooltip. */
    tooltip: string;
    tone: "warn" | "error";
}

export function projectUnavailable(u: AgentUnavailable, now: number): UnavailableProjection {
    if (u.reason === "signed_out" && u.key) {
        return {
            chip: t("unavailable.chip.keyRejected"),
            line: t("unavailable.line.replaceKey"),
            tooltip: t("unavailable.tooltip.keyRejected", { provider: u.key }),
            tone: "error",
        };
    }
    if (u.reason === "signed_out") {
        return {
            chip: t("unavailable.chip.signedOut"),
            line: t("unavailable.line.signIn"),
            tooltip: t(u.notSignedIn ? "unavailable.tooltip.notSignedIn" : "unavailable.tooltip.signedOut"),
            tone: "error",
        };
    }
    if (u.routeCredits) {
        return {
            chip: t("unavailable.chip.routeCredits"),
            line: t("unavailable.line.routeCredits"),
            tooltip: t("unavailable.tooltip.routeCredits"),
            tone: "warn",
        };
    }
    if (u.providerBusy) {
        if (u.resetsAtMs != null) {
            const time = formatResetTime(u.resetsAtMs, now);
            return {
                chip: t("unavailable.chip.providerBusy", { time }),
                line: t("unavailable.line.providerBusy", { time }),
                tooltip: t("unavailable.tooltip.providerBusy", { time, in: inLabel(u.resetsAtMs, now) }),
                tone: "warn",
            };
        }
        return {
            chip: t("unavailable.chip.providerBusyNoReset"),
            line: t("unavailable.line.providerBusyNoReset"),
            tooltip: t("unavailable.tooltip.providerBusyNoReset"),
            tone: "warn",
        };
    }
    const window = windowWords(u.limitWindow);
    if (u.resetsAtMs != null) {
        const time = formatResetTime(u.resetsAtMs, now);
        return {
            chip: t("unavailable.chip.outOfQuotaUntil", { time }),
            line: t("unavailable.line.outOfQuotaUntil", { time }),
            tooltip: t("unavailable.tooltip.outOfQuota", { window, time, in: inLabel(u.resetsAtMs, now) }),
            tone: "warn",
        };
    }
    return {
        chip: t("unavailable.chip.outOfQuota"),
        line: t("unavailable.line.outOfQuota"),
        tooltip: t("unavailable.tooltip.outOfQuotaNoReset", { window }),
        tone: "warn",
    };
}
