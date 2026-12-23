// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The live half of `waiting.list` (widget-waiting.ts), loaded only for a widget that was granted `waiting:read`. */

import { createEffect, createRoot, on } from "solid-js";
import type { Summary } from "@/app/statusbar/summary";
import { useSummary } from "@/app/statusbar/use-summary";
import type { WaitingFeed } from "./widget-bridge";
import { onlyFromAClick, showWaitingPlace } from "./widget-waiting-open";

/** What a widget can see of the summary changing: which rows there are, and how many things each stands for. */
const shape = (s: Summary): string => s.parts.map((p) => (p.id === "agents" ? "" : `${p.count}:${p.rows.map((r) => `${r.key}@${r.since}`).join()}`)).join("|");

/** Follows the summary until `dispose`; `changed` is called after each change a widget could see. */
export function followWaiting(changed: () => void): WaitingFeed & { dispose(): void } {
    return createRoot((dispose) => {
        const summary = useSummary({});
        createEffect(on(() => shape(summary()), () => changed(), { defer: true }));
        return { summary, go: (click) => onlyFromAClick("waiting.open moves you", () => showWaitingPlace(click)), dispose };
    });
}
