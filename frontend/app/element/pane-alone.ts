// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Whether a pane is alone: the one pane of its layout, so its focus ring says nothing and it is drawn without the gap
// a split pane keeps. A pinned pane is never alone: it is drawn over the other tabs' panes too, so it keeps its ring and
// its gap whatever is left beside it in its own tab.

import { paneIsPinned } from "@/app/store/pin-state";

/** `nodeModel` is the pane's node in its layout. Reactive when called in a memo or an effect. */
export function paneIsAlone(nodeModel: { numLeafs: () => number; blockId: string }): boolean {
    return nodeModel.numLeafs() <= 1 && !paneIsPinned(nodeModel.blockId);
}
