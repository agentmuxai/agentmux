// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A tab made to hold one pane is empty until the pane lands, and must not show the start screen meanwhile. */

import { createSignal } from "solid-js";

import { workspace } from "./window-identity";

/** For each such tab being made, the tabs that existed before it: its id is not known until srv answers. */
const [fills, setFills] = createSignal<ReadonlySet<string>[]>([]);

export const paneOnItsWay = (tabId: string): boolean => fills().some((before) => !before.has(tabId));

/** Runs `fill`, which makes a tab and then its pane. */
export async function fillingNewTab<T>(fill: () => Promise<T>): Promise<T> {
    const ws = workspace();
    const before: ReadonlySet<string> = new Set([...(ws?.pinnedtabids ?? []), ...(ws?.tabids ?? [])]);
    setFills((prev) => [...prev, before]);
    try {
        return await fill();
    } finally {
        setFills((prev) => prev.filter((other) => other !== before));
    }
}
