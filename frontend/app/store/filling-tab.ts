// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A tab made to hold one pane is empty until the pane lands, and must not show the start screen meanwhile. */

import { createSignal } from "solid-js";

import { workspace } from "./window-identity";

/** For each such tab being made, the tabs that existed before it: its id is not known until srv answers. */
const [fills, setFills] = createSignal<ReadonlySet<string>[]>([]);

export const paneOnItsWay = (tabId: string): boolean => fills().some((before) => !before.has(tabId));

let agentAsked = false;

/** Runs an agent's command. A tab it makes gets its panes as before: only the person can use the start screen. */
export function asAgentsCommand<T>(run: () => T): T {
    const was = agentAsked;
    agentAsked = true;
    try {
        return run();
    } finally {
        agentAsked = was;
    }
}

/** True only while such a command runs, so ask before the first `await`. */
export const forAnAgent = (): boolean => agentAsked;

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
