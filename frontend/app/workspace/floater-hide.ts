// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A floating window whose last pane the person closes is hidden on the next frame; the layout change, the saves, the
 * view teardown and the srv calls come after, and the window's destruction last. Without it the page empties (a dark,
 * blank frame) and the window waits for a round trip to srv before it closes.
 */

import { invokeCommand } from "@/app/platform/ipc";
import { getApi } from "@/store/global";

/** The label of the floating window this page is, or `null` in any other window. */
export function floaterLabelOfThisPage(): string | null {
    if (typeof window === "undefined") return null;
    const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "";
    return label.startsWith("floating-") ? label : null;
}

/** Hide this page's floating window now. Nothing happens in any other window; a failure is only logged (the close that follows still happens). */
export function hideThisFloater(): void {
    const label = floaterLabelOfThisPage();
    if (!label) return;
    getApi()
        .hideFloater(label)
        .catch((e) => console.error("[floating-pane] could not hide the closing floating window", e));
}

/** Show this page's floating window again: the close it was hidden for did not happen. */
export function showThisFloater(): void {
    const label = floaterLabelOfThisPage();
    if (!label) return;
    invokeCommand("hide_floater", { label, show: true }).catch((e) => console.error("[floating-pane] could not show the floating window again", e));
}
