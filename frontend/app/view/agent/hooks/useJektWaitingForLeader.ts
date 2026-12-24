// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The note in a pane while a sensitive jekt waits for its agent's leader (jekt-wait-state.ts): one note per pane, kept in this
 * module so a pane that mounts again finds it. It asks nothing of the person and registers no wait: no tone, no badge, no
 * notification. Those come with the person's own card, after a Raise.
 */

import { createEffect, createMemo, untrack } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { waitingForLeader } from "@/app/store/jekt-wait-state";
import { paneRequests, type PaneRequestHandle } from "@/app/store/pane-requests";
import { JektWaitingForLeaderCard } from "../components/JektWaitingForLeaderCard";

/** A pane's note. */
const notes = new Map<string, PaneRequestHandle>();

export function useJektWaitingForLeader(blockId: string): void {
    const count = createMemo(() => waitingForLeader(blockId).count);
    createEffect(() => {
        const waiting = count() > 0;
        untrack(() => {
            const open = notes.get(blockId);
            if (!waiting) {
                open?.close();
                notes.delete(blockId);
                return;
            }
            if (open) return;
            notes.set(
                blockId,
                paneRequests.push(blockId, {
                    source: "jekt-waiting-leader",
                    // Information from AgentMux's own record: nothing in it for an agent to press.
                    operatorOnly: true,
                    waits: false,
                    Component: JektWaitingForLeaderCard,
                    props: { count: () => waitingForLeader(blockId).count, lead: () => waitingForLeader(blockId).lead },
                    summary: t("jektWaitingLeader.summary"),
                    what: t("jektWaitingLeader.summary"),
                })
            );
        });
    });
}

/** Tests only. */
export function __resetJektWaitingNotes(): void {
    for (const h of notes.values()) h.close();
    notes.clear();
}
