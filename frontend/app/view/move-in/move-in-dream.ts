// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The memory-pass state helpers the Move in dreaming panel draws with. */

/** The tag tone for a dreaming pass state: done, waiting/running, or needs a look. */
export function dreamTone(state: string): "ok" | "warn" | "neutral" {
    if (state === "applied" || state === "partly_applied") return "ok";
    if (state === "ready" || state === "queued" || state === "running" || state === "checking") return "warn";
    return "neutral";
}

/** The state's dictionary key: a Dreams state `partly_applied` becomes `partly-applied` (keys allow no underscore). */
export function dreamStateKey(state: string): string {
    return "moveIn.dream.state." + state.replace(/_/g, "-");
}

/** A small icon so a pass state reads without relying on the tag's colour alone, in every theme. */
export function dreamIcon(state: string): string | undefined {
    switch (state) {
        case "applied":
        case "partly_applied":
            return "circle-check";
        case "ready":
            return "hourglass-half";
        case "queued":
            return "clock";
        case "running":
        case "checking":
            return "spinner";
        case "refused":
            return "ban";
        case "rejected":
            return "xmark";
        case "reverted":
            return "rotate-left";
        case "held":
            return "pause";
        case "failed":
            return "triangle-exclamation";
        default:
            return undefined;
    }
}
