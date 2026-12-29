// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Where a History reader stood, for the next one of the same tab: a tab moved to another pane is built anew, and a
 * reload of the window builds every tab anew. Kept here: the conversation shown, the lines loaded and the message Up or
 * Next stands on. The row on screen is the list's part (virtualization/scroll-memo.ts), which waits for `placeReady`:
 * those lines have to be there first. A tab opened at a position goes there instead.
 */

import { batch, createEffect, createSignal, onCleanup, untrack, type Accessor } from "solid-js";
import { registerReloadSaver } from "@/app/store/recycle-savers";
import { readSession, writeSession } from "../reload-persistence";
import { forgetScrollMemo } from "../virtualization/scroll-memo";
import type { HistoryReader } from "./history-reader-state";
import { parseHistoryAt } from "./history-start-at";

interface HistoryPlace {
    mode: ReturnType<HistoryReader["mode"]>;
    zone: string | null;
    /** The first line loaded, and where what is loaded ends. */
    from: number;
    end: number;
    /** The message a jump stands on. */
    marked: string | null;
    /** The reader was opened by Up from the conversation, so Next leads on from its last message. */
    cameFromConversation: boolean;
}

/** The reader's jump, as far as its place is concerned. */
export interface PlaceJump {
    marked: () => string | null;
    cameFromConversation: Accessor<boolean>;
    restore: (marked: string | null, cameFromConversation: boolean) => void;
}

const KEY = "agentmux:history-place:";
/** The most tabs remembered at once: the oldest goes first. */
const MAX = 100;

const left = new Map<string, HistoryPlace>();
const capturers = new Map<string, () => HistoryPlace | undefined>();

function remember(blockId: string, place: HistoryPlace | undefined): void {
    left.delete(blockId);
    if (!place) return;
    left.set(blockId, place);
    if (left.size > MAX) left.delete(left.keys().next().value as string);
}

/** The place the tab's last reader left, once; then forgotten. */
function take(blockId: string): HistoryPlace | undefined {
    const place = left.get(blockId) ?? readSession<HistoryPlace>(KEY + blockId);
    left.delete(blockId);
    writeSession(KEY + blockId, undefined);
    return place && typeof place === "object" && typeof place.from === "number" && typeof place.end === "number" ? place : undefined;
}

function savePlaces(): void {
    for (const [blockId, capture] of capturers) writeSession(KEY + blockId, capture());
}
if (typeof window !== "undefined") window.addEventListener("pagehide", savePlaces);
registerReloadSaver(() => {
    savePlaces();
    return null;
});

/** For tests: forget every place kept in memory. */
export function resetHistoryPlacesForTests(): void {
    left.clear();
}

/** For the list: when it may go back to its row, and when it is there. */
export interface PlaceProgress {
    placeReady: Accessor<boolean>;
    /**
     * False from when a place is gone back to until the list is on its row. Older pages are offered to the list only then:
     * it measures itself when they become available, and with the size of the view that was still empty it took the page
     * for too short to fill the pane and loaded one more, which moved the row.
     */
    inPlace: Accessor<boolean>;
}

/** Sets the reader's first load (`act.open`): the place it had, or the newest page. */
export function useHistoryPlace(s: HistoryReader, jump: PlaceJump): PlaceProgress {
    const { blockId } = s.props;
    const [placeReady, setPlaceReady] = createSignal(false);
    const [opening, setOpening] = createSignal(true);
    const [inPlace, setInPlace] = createSignal(true);
    // The place being gone back to: a reader that goes away before it got there, or that could not load it, leaves it for
    // the next one.
    let pending: HistoryPlace | undefined;
    const capture = (): HistoryPlace | undefined =>
        pending ??
        untrack(() =>
            // Without lines there is no place: what it would say is an empty page.
            placeReady() && !s.loadError() && s.accLines.length > 0
                ? {
                      mode: s.mode(),
                      zone: s.archiveZone(),
                      from: s.historyOffset(),
                      end: s.endLine(),
                      marked: jump.marked(),
                      cameFromConversation: jump.cameFromConversation(),
                  }
                : undefined
        );
    capturers.set(blockId, capture);
    onCleanup(() => {
        if (capturers.get(blockId) === capture) capturers.delete(blockId);
        remember(blockId, capture());
    });

    // Puts the mark back on its message, once that is there.
    let restore: (() => void) | undefined;
    const goBack = async (place: HistoryPlace): Promise<void> => {
        const mine = s.placeSeq;
        if (place.mode === "live") await s.act.load(place.from);
        else {
            batch(() => {
                s.setArchiveZone(place.zone);
                s.setMode(place.mode);
            });
            await s.act.loadStatic(place.end, { stay: true, from: place.from });
        }
        // Another place was chosen meanwhile: the old row is not one of it.
        restore = () => (mine === s.placeSeq ? jump.restore(place.marked, place.cameFromConversation) : forgetScrollMemo(s.layoutKey));
    };
    s.act.open = async () => {
        const place = take(blockId);
        if (parseHistoryAt(untrack(() => s.props.startAt?.()))) {
            forgetScrollMemo(s.layoutKey);
            await s.act.load();
        } else if (place) {
            pending = place;
            setInPlace(false);
            await goBack(place);
        } else await s.act.load();
        if (s.disposed) return;
        setOpening(false);
    };
    createEffect(() => {
        if (opening() || s.loading() || s.landing() || s.loadError()) return;
        // Behind another tab the lines are read, but no rows are made of them until the tab is shown.
        if (s.hidden() || (s.rawNodes().length === 0 && s.parser.nodes.length > 0)) return;
        pending = undefined;
        untrack(() => restore?.());
        restore = undefined;
        setPlaceReady(true);
    });
    createEffect(() => {
        if (!placeReady() || inPlace()) return;
        // Two frames: the list goes to its row in the first.
        requestAnimationFrame(() => requestAnimationFrame(() => !s.disposed && setInPlace(true)));
    });
    return { placeReady, inPlace };
}
