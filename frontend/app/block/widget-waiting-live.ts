// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The live half of `waiting.list` (widget-waiting.ts), loaded only for a widget that was granted `waiting:read`. */

import { createEffect, createMemo, createRoot, on } from "solid-js";
import { useSummary } from "@/app/statusbar/use-summary";
import { waitingShape } from "./widget-waiting";
import type { WaitingFeed } from "./widget-bridge";
import { onlyFromAClick, showWaitingPlace } from "./widget-waiting-open";

/** Follows the summary until `dispose`; `changed` is called after each change a widget could see. */
export function followWaiting(changed: () => void): WaitingFeed & { dispose(): void } {
    return createRoot((dispose) => {
        const summary = useSummary({});
        // The summary is made anew every few seconds, whatever changed. The memo passes on only what differs.
        const shape = createMemo(() => waitingShape(summary()));
        createEffect(on(shape, () => changed(), { defer: true }));
        return { summary, go: (click) => onlyFromAClick("waiting.open moves you", () => showWaitingPlace(click)), dispose };
    });
}
