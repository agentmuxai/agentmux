// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * useNodePeek — shared hover-to-peek timer/state.
 *
 * Factored out of ToolBlock.tsx/MarkdownBlock.tsx/UserMessageBlock.tsx,
 * which each hand-rolled an identical isPeeking signal + enter-delay timer
 * before SPEC_TRANSCRIPT_NODE_HOVER_PEEK_ALL_KINDS_2026_08_25 extended the
 * peek overlay to every document-node kind — three (soon many more)
 * near-identical copies of this exact logic was the point where drift
 * (a delay changed in one file but not the others, the exact bug this
 * feature just went through) becomes a real risk rather than a
 * hypothetical one.
 *
 * `rowEl` is a signal (not a plain `let` closure var, unlike the original
 * three copies) so it can be handed straight to `<PeekOverlay rowEl={rowEl}>`
 * without each caller re-deriving its own accessor wrapper.
 *
 * Entry (mount) no-ops while the mouse's primary button is held (see
 * `pointer-drag-state.ts`): a header row's mouseenter still fires normally
 * while the user is dragging out a text selection (native selection-drag
 * does not suppress hover events), and mounting the Portal-rendered
 * `PeekOverlay` under the cursor mid-drag was intermittently breaking the
 * browser's native selection-extend hit-testing — see
 * docs/plans/PLAN_AGENT_PANE_TEXT_SELECTION_DRAG_FLICKER_2026_09_20.md.
 * Leave (unmount) is deliberately NOT gated: removing an overlay from
 * under the cursor doesn't reintroduce that hit-testing problem, and
 * freezing it too — reagentx P1 on PR #3470 — left a peek stuck open
 * indefinitely whenever its row's mouseleave fired mid-drag but the mouse
 * button was later released somewhere else, since no further
 * mouseenter/mouseleave would ever fire for a row the cursor had already
 * left.
 *
 * Entry also waits when the row came to be under a pointer still resting
 * where it last pressed (`isRestingAtPress`): a menu that closed on the
 * click uncovered the row, or the click put this row where another was.
 * The browser reports the row as entered, but nobody pointed at it. The
 * peek opens once the pointer moves on the row, as the tooltips do
 * (tooltip-state.ts, title-tooltip.ts).
 *
 * It also gives way to a menu (`openMenuAt`): a peek goes, or does not come, as one is open, and stays away until
 * the pointer has left the row and come back.
 */

import { createEffect, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { PEEK_ENTER_DELAY_MS } from "../components/hover-anchor";
import { peekBridgeRow, peekPanelOpenAfterLeaveRow } from "../components/peek-bridge";
import { hoverPanelMayOpen, onHoverPanelsBlocked } from "@/app/drag/drag-session";
import { isMenuAtOpen } from "@/app/util/menu-at-open";
import { isPrimaryButtonDown, isRestingAtPress, onPrimaryButtonRelease } from "@/app/util/pointer-drag-state";

export interface NodePeek {
    /** The row is hovered (after the enter delay). Drives the overlay's `show`. */
    isPeeking: Accessor<boolean>;
    /**
     * The peek panel is on screen: the row is hovered, OR its panel is still open
     * after the row was left (a tall panel lingers, and stays while the pointer is
     * on it). Gate the panel's CONTENT on this, not on `isPeeking`, or the content
     * (time, token estimate) vanishes the moment the pointer moves onto the panel.
     * Still false for every row whose panel isn't showing, so per-row tickers stay
     * idle.
     */
    panelVisible: Accessor<boolean>;
    rowEl: Accessor<HTMLElement | undefined>;
    setRowEl: (el: HTMLElement) => void;
    /** The row's `onMouseEnter`. Hand it the event: it says where the pointer is. */
    handlePeekEnter: (e?: PointerPlace) => void;
    handlePeekLeave: () => void;
}

/** Where a pointer event happened. */
type PointerPlace = { clientX: number; clientY: number };

/**
 * A row that came under a resting pointer waits here for the pointer to move on it. `start` begins the wait,
 * `cancel` ends it, and `onMoved` gets the first move that is away from where the pointer pressed.
 */
function createMoveWait(rowEl: Accessor<HTMLElement | undefined>, onMoved: (e: PointerEvent) => void) {
    let stop: (() => void) | undefined;
    const cancel = () => {
        stop?.();
        stop = undefined;
    };
    const start = () => {
        const row = rowEl();
        if (!row || stop) return;
        const onMove = (e: PointerEvent) => {
            if (isRestingAtPress(e)) return;
            cancel();
            onMoved(e);
        };
        row.addEventListener("pointermove", onMove, { passive: true });
        stop = () => row.removeEventListener("pointermove", onMove);
    };
    return { start, cancel, waiting: () => stop !== undefined };
}

/**
 * A row whose enter delay elapsed while another row's panel was bridging waits here (`start`) for that to end, and
 * then `open`s. `cancel` ends the wait.
 */
function createBridgeWait(open: () => void) {
    let waiting = false;
    // The other panel's bridge ended without the pointer reaching it, and the
    // pointer is still on this row (no leave since): open now. If the pointer
    // did reach that panel, it left this row on the way, so nothing opens.
    createEffect(
        on(
            peekBridgeRow,
            (bridging) => {
                if (bridging === null && waiting) {
                    waiting = false;
                    // A selection drag may have started while it waited: never
                    // mount mid-drag (the reason for the checks in
                    // handlePeekEnter). The release resync in useNodePeek reopens
                    // it if the row is still hovered when the button comes up.
                    if (isPrimaryButtonDown() || !hoverPanelMayOpen()) return;
                    open();
                }
            },
            { defer: true },
        ),
    );
    return {
        start: () => void (waiting = true),
        cancel: () => void (waiting = false),
    };
}

/**
 * The drag mode of a pane or a tab (drag-session.ts) ends with the pointer where it is: when it is still on the row, no
 * enter will come for it, so the row asks again through its own enter (its delay and its button check stay).
 */
function resyncAfterDragMode(pointerIsOnRow: () => boolean, enter: () => void): void {
    createEffect(on(hoverPanelMayOpen, (mayOpen) => mayOpen && pointerIsOnRow() && enter(), { defer: true }));
}

/**
 * A menu over the row the pointer is on: `drop` takes the peek and its timer away, and `keeps` says to leave the row
 * without one until the pointer has left (`left`) and entered again.
 */
function createMenuGivesWay(drop: () => void) {
    let pointerOn = false;
    let sentAway = false;
    const sendAway = () => {
        sentAway = true;
        drop();
    };
    createEffect(on(isMenuAtOpen, (open) => open && pointerOn && sendAway(), { defer: true }));
    return {
        keeps: (): boolean => {
            pointerOn = true;
            if (!sentAway && isMenuAtOpen()) sendAway();
            return sentAway;
        },
        left: () => {
            pointerOn = false;
            sentAway = false;
        },
    };
}

export function useNodePeek(delayMs: number = PEEK_ENTER_DELAY_MS): NodePeek {
    const [isPeeking, setIsPeeking] = createSignal(false);
    const [rowEl, setRowEl] = createSignal<HTMLElement>();
    let timer: ReturnType<typeof setTimeout> | undefined;
    // The enter delay elapsed while ANOTHER row's peek panel was bridging (the
    // pointer crossing to it, peek-bridge.ts), so this peek is waiting for that
    // to end. Cancelled when the pointer leaves this row.
    const bridgeWait = createBridgeWait(() => setIsPeeking(true));
    // The row came under a pointer resting where it pressed: a move on the row is then its enter.
    const moveWait = createMoveWait(rowEl, (e) => handlePeekEnter(e));

    const menu = createMenuGivesWay(() => {
        moveWait.cancel();
        clearTimeout(timer);
        bridgeWait.cancel();
        setIsPeeking(false);
    });

    const handlePeekEnter = (e?: PointerPlace) => {
        if (menu.keeps()) return;
        if (e && isRestingAtPress(e)) {
            clearTimeout(timer);
            moveWait.start();
            return;
        }
        if (isPrimaryButtonDown() || !hoverPanelMayOpen()) return;
        clearTimeout(timer);
        // Re-checked when the delay elapses, not just at call time: the
        // primary button can go down during the delay window (enter fired
        // just before mousedown), and without this check the timeout would
        // still mount the overlay mid-drag.
        timer = setTimeout(() => {
            if (isPrimaryButtonDown() || !hoverPanelMayOpen()) return;
            const bridging = peekBridgeRow();
            // A bridge whose row has left the DOM is stale: ignore it.
            if (bridging && bridging !== rowEl() && bridging.isConnected) {
                bridgeWait.start();
                return;
            }
            setIsPeeking(true);
        }, delayMs);
    };
    const handlePeekLeave = () => {
        menu.left();
        moveWait.cancel();
        clearTimeout(timer);
        bridgeWait.cancel();
        setIsPeeking(false);
    };

    // A pane or a tab is dragged (drag-session.ts): the peek and its timers go now, as on a leave (a drag sends none).
    onCleanup(onHoverPanelsBlocked(handlePeekLeave));
    resyncAfterDragMode(() => !moveWait.waiting() && !!rowEl()?.matches(":hover"), handlePeekEnter);

    // `handlePeekEnter` drops the enter that arrives mid-drag. If the drag
    // then ends with the cursor still on this row, no further enter ever
    // fires for it and the peek stays shut until the user leaves and comes
    // back. Re-check the real hover state when the button is released
    // (reagentx P2 on PR #3470).
    //
    // Routed back through `handlePeekEnter` rather than setting
    // `isPeeking` directly, so the enter delay and its own
    // `isPrimaryButtonDown()` re-check still apply — releasing the button
    // should behave exactly like arriving on the row now, not like having
    // already waited.
    onCleanup(
        onPrimaryButtonRelease(() => {
            // Not for a row the press itself uncovered: it is still waiting for the pointer to move.
            if (moveWait.waiting()) return;
            if (rowEl()?.matches(":hover")) handlePeekEnter();
        }),
    );

    onCleanup(() => clearTimeout(timer));
    onCleanup(moveWait.cancel);

    const panelVisible = () => {
        if (isPeeking()) return true;
        const row = rowEl();
        return row !== undefined && peekPanelOpenAfterLeaveRow() === row;
    };

    return { isPeeking, panelVisible, rowEl, setRowEl, handlePeekEnter, handlePeekLeave };
}
