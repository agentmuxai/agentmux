// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Pin to window" — the header thumbtack of a docked pane (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md §8). It is
// the same icon, and the same place in the header, as a floating pane's "Always on top" tack; one control, two
// meanings by pane kind. Highlighted while the pane is pinned; on a pane that is not, it shows when the header is hovered.

import { DeclIconButton } from "@/app/element/ui/DeclIconButton";
import { isPinned } from "@/app/workspace/pin-band";
import { atoms } from "@/app/store/global";
import { togglePin } from "@/app/store/pin-actions";
import type { SignalAtom } from "@/util/util";
import type { JSX } from "solid-js";
import { createMemo } from "solid-js";

export const PIN_TITLE = "Pin to window: keep this pane on screen in every tab";
export const UNPIN_TITLE = "Unpin: leave this pane in the tab you are on";

/** `blockId` is read live: it is the pane's visible block, which changes as the person picks another tab of a stack. */
export function PinToWindowButton(props: { blockId: () => string }): JSX.Element {
    const pinned = createMemo(() => isPinned(atoms.workspace(), props.blockId()));
    // The read tracks the workspace's pin list; the write asks the server, whose update flips the read.
    const active = (() => pinned()) as SignalAtom<boolean>;
    active._set = () => void togglePin(props.blockId());
    const decl: ToggleIconButtonDecl = {
        elemtype: "toggleiconbutton",
        icon: "thumbtack",
        get title() {
            return pinned() ? UNPIN_TITLE : PIN_TITLE;
        },
        active,
    };
    return <DeclIconButton decl={decl} className="block-frame-pin" />;
}
