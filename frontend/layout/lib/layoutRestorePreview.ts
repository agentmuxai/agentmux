// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The restored layout, drawn in the frame of the Restore click, before the layout change that makes it real.
 *
 * A maximized pane's Restore used to make that whole change inside the click (the tree, every pane's new visibility), so the
 * page showed nothing new until it was done, which the control timing line (controlTiming.ts) reported as a long handler and a
 * late first frame. Now the click only sets this flag. While it is set, the maximized pane's overlay and its backdrop are not drawn, and every tile that is not
 * a chip draws its own frame with the blank loading logo (`PaneLoadingCover`), at the place the pane is about to take. That
 * is class changes and a small cover per tile: no layout read, no pane's content touched. The real change follows the
 * frame that draws it (controls/paneControls.ts) and ends the flag, and the panes' own content, which was only hidden and
 * stayed mounted, shows then.
 *
 * Kept beside the model like the control mark (layoutControlMark.ts), created on first use. A signal, so the tiles follow it.
 */

import { createSignal, type Accessor } from "solid-js";
import type { LayoutModel } from "./layoutModel";

interface PreviewState {
    on: Accessor<boolean>;
    set(on: boolean): void;
}

const states = new WeakMap<LayoutModel, PreviewState>();

function stateOf(model: LayoutModel): PreviewState {
    let state = states.get(model);
    if (!state) {
        const [on, set] = createSignal(false);
        state = { on, set: (v) => void set(v) };
        states.set(model, state);
    }
    return state;
}

/** From this frame on the restored layout is drawn as frames with the loading logo. Idempotent. */
export function beginRestorePreview(model: LayoutModel): void {
    stateOf(model).set(true);
}

/** The layout change has been made (or there is none to make): the panes' own content shows. */
export function endRestorePreview(model: LayoutModel): void {
    states.get(model)?.set(false);
}

/** Whether the restored layout is being previewed. Reactive. */
export function isRestorePreview(model: LayoutModel): boolean {
    return stateOf(model).on();
}
