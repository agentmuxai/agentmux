// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A pinned pane is on screen whichever window tab shows (pin-layer.tsx), so for everything inside it "my window tab is
// displayed" is true while it is pinned: its agent keeps rendering, its browser page keeps its place and its overlays
// cut their holes. The pane's place in the component tree does not change when its DOM node moves to the pin layer, so
// the answer is given here, around the pane, and not by the tab it was rendered in.

import { paneIsPinned } from "@/app/store/pin-state";
import type { JSX } from "solid-js";
import { useWindowTabDisplayed, WindowTabDisplayedProvider } from "./window-tab-visibility";

export function PinnedPaneDisplayed(props: { blockId: string; children: JSX.Element }): JSX.Element {
    const tabDisplayed = useWindowTabDisplayed();
    return <WindowTabDisplayedProvider value={() => tabDisplayed() || paneIsPinned(props.blockId)}>{props.children}</WindowTabDisplayedProvider>;
}
