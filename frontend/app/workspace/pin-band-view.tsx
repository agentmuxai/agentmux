// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The pin band: the panes pinned to the window, drawn once along one edge of the content area above whichever window tab
// is showing (docs/specs/SPEC_PIN_PANE_TO_WINDOW_2026_11_23.md §5.3). It is the pin shelf tab's own layout, so a pinned
// pane has the header, menu, close and magnify of any pane. A tab switch never touches it: it is not one of the tabs.

import { ErrorBoundary } from "@/app/element/errorboundary";
import { TabContent } from "@/app/tab/tabcontent";
import type { JSX } from "solid-js";
import { WindowTabDisplayedProvider, WindowTabIdProvider } from "./window-tab-visibility";
import { atoms } from "@/app/store/global";
import { bandLayout, pinBandOf, type PinBand as PinBandData } from "./pin-band";
import { createMemo, Show } from "solid-js";

/** The divider between the band and the tab area: a line on the band's inner edge. */
function dividerStyle(edge: PinEdge): Record<string, string> {
    const side = { left: "right", right: "left", top: "bottom", bottom: "top" }[edge];
    return { [`border-${side}`]: "1px solid var(--border-color, rgba(255, 255, 255, 0.12))" };
}

/** The flex direction of the box that holds the band and the tab area: a top or bottom band stacks above or below it. */
export function pinDirection(): "row" | "column" {
    return bandLayout(pinBandOf(atoms.workspace())?.edge ?? "left", 0).direction;
}

/** The window's pin band, when anything is pinned; the tabs are laid out in the area it leaves. */
export function PinBand(): JSX.Element {
    const band = createMemo(() => pinBandOf(atoms.workspace()));
    return <Show when={band()}>{(b) => <PinBandBox band={b()} />}</Show>;
}

function PinBandBox(props: { band: PinBandData }): JSX.Element {
    return (
        <div
            class="pin-band flex flex-row min-h-0 min-w-0 overflow-hidden"
            data-pin-band
            style={{ position: "relative", ...bandLayout(props.band.edge, props.band.size).band, ...dividerStyle(props.band.edge) }}
        >
            <WindowTabDisplayedProvider value={() => true}>
                <WindowTabIdProvider value={props.band.shelfTabId}>
                    <ErrorBoundary>
                        <TabContent tabId={props.band.shelfTabId} />
                    </ErrorBoundary>
                </WindowTabIdProvider>
            </WindowTabDisplayedProvider>
        </div>
    );
}
