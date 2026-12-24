// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The Kanban's place in the window's trail (store/pane-history.ts): its board and open card are what Back and
// Forward put back. What the person clicks records a step; a link's request, a restore and data arriving do not.
// SPEC_BACK_FORWARD_FOLLOW_THE_WHOLE_TRAIL_2026_11_26.md.

import { mergeProps, onCleanup } from "solid-js";

import { recordLinkedPlace, recordPlaceMove } from "@/app/store/pane-history";
import { registerPlaceSource } from "@/app/store/place-sources";

import { boardSlugOf, defaultSlugOf, taskForOpenRequestAnywhere } from "./kanban-boards";
import type { KanbanSectionState, SectionProps } from "./kanban-section-state";
import type { KanbanTask } from "./kanban-types";

/**
 * `props` with the end of a link's request noted for the trail: the card a link opens is shown after the
 * link's gesture has recorded its place, and belongs to that step.
 */
export function placedProps(props: SectionProps): SectionProps {
    const blockId = props.placeBlockId;
    if (!blockId) return props;
    return mergeProps(props, {
        onOpenHandled: () => {
            props.onOpenHandled?.();
            // The card is shown once the effect that took the request is done.
            setTimeout(() => recordLinkedPlace(blockId), 0);
        },
    });
}

/**
 * The section's state with its place joined to the window's trail: the pane's place source is registered, and the
 * setters the person's clicks use (open or close a card, pick a board) move the view and then record the step.
 * The raw setters stay what a link's request and a restore use, so those record nothing.
 */
export function withKanbanPlace(base: KanbanSectionState, props: SectionProps): KanbanSectionState {
    const blockId = props.placeBlockId;
    if (!blockId) return base;
    const moved = () => recordPlaceMove(blockId);
    const openCard = (id: string | null) => {
        // Opening a card clears a failed-open message; a close is the raw close. Both are steps in the trail.
        if (id !== null) base.openById(id);
        else base.setOpenId(null);
        moved();
    };
    const pickBoard = (slug: string) => {
        base.selectBoard(slug);
        moved();
    };
    onCleanup(
        registerPlaceSource(blockId, {
            read: () => ({ board: base.selectedSlug() || undefined, task: base.openTask()?.id }),
            settled: () => !props.openRequest,
            restore: (place) => {
                const board = typeof place.board === "string" ? place.board : undefined;
                const task = typeof place.task === "string" ? place.task : undefined;
                if (board && board !== base.selectedSlug()) base.selectBoard(board);
                if (!task) {
                    base.setOpenId(null);
                    return true;
                }
                // Loaded and the task is on no listed board (it may be an older finished one, or gone): open it by
                // id; the section fetches it and says so if it isn't there. On the board it is on now: it may have
                // been moved since the place was recorded.
                const everything = base.model.everything();
                const found = everything ? taskForOpenRequestAnywhere(everything, task) : undefined;
                if (everything && found) base.selectBoard(boardSlugOf(found, defaultSlugOf(everything)));
                base.setOpenId(task);
                return true;
            },
        })
    );
    // What the views read of these three is that they open, pick and answer nothing the person's click needs.
    const clicks = { setOpenId: openCard, openById: openCard, selectBoard: pickBoard, open: (t: KanbanTask) => openCard(t.id) };
    return { ...base, ...(clicks as unknown as Pick<KanbanSectionState, keyof typeof clicks>) };
}
