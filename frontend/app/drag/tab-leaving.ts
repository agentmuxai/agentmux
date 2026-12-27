// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A window tab goes to another window only when the window it is in lets it go. Text that an Editor holds unsaved lives
 * in that window's page alone, and is lost with the move, so only that page can put the question to the person. The
 * window that takes the tab asks over a channel every window of the app hears, and moves nothing until the answer. The
 * person may take as long as they like.
 */

import { askBeforeMoving, blocksOfTab } from "@/app/view/editor/editor-unsaved-reveal";

const CHANNEL = "agentmux:tab-leaving";

interface Note {
    kind: "ask" | "goes" | "stays";
    id: string;
    tabId: string;
    /** `ask`: the window the tab is in. */
    label?: string;
    /** `goes`: it is that window's only tab. */
    isLastTab?: boolean;
}

/** How a tab leaves its window, as things are when it goes: tabs can open and close while the question is up. */
export interface Leaving {
    isLastTab: boolean;
}

const newId = (): string => `${Date.now()}:${Math.random().toString(36).slice(2)}`;

/** By tab, the release that counts: the last one. */
const lastRelease = new Map<string, string>();

/**
 * Puts the question about the tab's unsaved text. True when the tab may go for the release `id`. A tab dragged again
 * while the question is up has one answer for two releases, and only the last of them moves it.
 */
async function mayGo(tabId: string, id: string): Promise<boolean> {
    lastRelease.set(tabId, id);
    const agreed = await askBeforeMoving(blocksOfTab(tabId)).catch(() => false);
    if (lastRelease.get(tabId) !== id) return false;
    lastRelease.delete(tabId);
    return agreed;
}

/** Whether a tab of this window that no other window takes may be torn off. */
export const mayTearOff = (tabId: string): Promise<boolean> => mayGo(tabId, newId());

/**
 * Listen, as the page of window `label`, for a window that a tab of this one was dropped on. `leaving` says how the tab
 * leaves, or null when it is not here to go. Returns what stops listening.
 */
export function letTabsLeave(label: string, leaving: (tabId: string) => Leaving | null): () => void {
    const channel = new BroadcastChannel(CHANNEL);
    channel.onmessage = async ({ data }: MessageEvent<Note>) => {
        if (data.kind !== "ask" || data.label !== label) return;
        const { id, tabId } = data;
        const how = (await mayGo(tabId, id)) ? leaving(tabId) : null;
        channel.postMessage((how ? { kind: "goes", id, tabId, ...how } : { kind: "stays", id, tabId }) satisfies Note);
    };
    return () => channel.close();
}

/** Ends the ask that is still open: this window waits for one tab at a time, the last one dropped on it. */
let endOpenAsk = (): void => {};

/** Ask window `label` for its tab `tabId`: how it leaves, or null when it stays. */
export function askForTab(tabId: string, label: string): Promise<Leaving | null> {
    endOpenAsk();
    const id = newId();
    const channel = new BroadcastChannel(CHANNEL);
    return new Promise((resolve) => {
        const end = (how: Leaving | null) => {
            channel.close();
            resolve(how);
        };
        endOpenAsk = () => end(null);
        channel.onmessage = ({ data }: MessageEvent<Note>) => {
            if (data.id !== id || data.kind === "ask") return;
            end(data.kind === "goes" ? { isLastTab: data.isLastTab === true } : null);
        };
        channel.postMessage({ kind: "ask", id, tabId, label } satisfies Note);
    });
}
