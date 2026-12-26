// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A window closed from another page (the status bar panel, a workspace switch) gets no say, and the messages its panes
 * hold as "Queued" live only in its page. So whichever page closes a window asks that window first to send or keep
 * them (agent/hooks/held-on-leaving.ts), over a channel every window of the app hears. The host's two close calls do
 * this (host/cef-api.ts), so no caller has to.
 */

import { keepsRunningSetting } from "@/app/view/agent/shutdown/keeps-running-text";
import { settleHeldForClose } from "@/app/view/agent/hooks/held-on-leaving";
import { settingsAtom } from "@/store/config-signals";

const CHANNEL = "agentmux:held-before-close";
/** How long a window's page has to say it heard: one that is still loading, or hung, is closed without it. */
const HEARD_MS = 300;
/** How long it then has. Its own wait for the backend ends sooner (held-on-leaving.ts). */
const DONE_MS = 6_000;

interface Note {
    kind: "close" | "heard" | "done" | "stays";
    id: string;
    /** `close`: the window to be closed. */
    label?: string;
}

/** Asked by another window, or for a floating pane: a window stays open, so the agents go on unless they end with
 *  their panes. */
const settle = () =>
    settleHeldForClose(keepsRunningSetting((settingsAtom() as Record<string, unknown> | null)?.["agents:always_available"]));

/**
 * Listen, as the page of this window, for another page about to close it. `label` is read at each close, not once: a
 * floating pane from the warm pool listens under its pool name and is renamed when it is promoted (app/init/pool.ts).
 * Returns what stops listening.
 */
export function answerCloses(label: () => string): () => void {
    const channel = new BroadcastChannel(CHANNEL);
    const undo = new Map<string, () => Promise<void>>();
    channel.onmessage = async ({ data }: MessageEvent<Note>) => {
        if (data.kind === "stays") {
            await undo.get(data.id)?.();
            undo.delete(data.id);
        }
        if (data.kind !== "close" || data.label !== label()) return;
        channel.postMessage({ kind: "heard", id: data.id } satisfies Note);
        undo.set(data.id, await settle());
        channel.postMessage({ kind: "done", id: data.id } satisfies Note);
    };
    return () => channel.close();
}

/**
 * Before the page of window `own` asks the host to close window `label`: what that window's panes hold is dealt with.
 * Call what this returns if the close then fails, to have it back.
 */
export async function settleBeforeClosing(label: string, own: string): Promise<() => void> {
    if (label === own) {
        // A main window deals with it on its own way out (window-close.ts). A floating pane has no such way.
        if (!label.startsWith("floating-")) return () => {};
        const undo = await settle();
        return () => void undo();
    }
    const id = `${own}:${Date.now()}:${Math.random().toString(36).slice(2)}`;
    const channel = new BroadcastChannel(CHANNEL);
    await new Promise<void>((resolve) => {
        let timer = setTimeout(resolve, HEARD_MS);
        channel.onmessage = ({ data }: MessageEvent<Note>) => {
            if (data.id !== id) return;
            clearTimeout(timer);
            if (data.kind === "done") resolve();
            else timer = setTimeout(resolve, DONE_MS);
        };
        channel.postMessage({ kind: "close", id, label } satisfies Note);
    });
    channel.close();
    return () => {
        const after = new BroadcastChannel(CHANNEL);
        after.postMessage({ kind: "stays", id } satisfies Note);
        after.close();
    };
}
