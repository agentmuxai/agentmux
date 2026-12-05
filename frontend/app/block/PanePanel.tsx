// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * PanePanel: a small DOM panel attached to a corner of a pane, over the pane's native page.
 *
 * A browser pane's page is a native surface that draws above the DOM, so a panel under it is covered. Everything that
 * makes room for it (a strip the page leaves free, or a hole the host cuts) reads the panel from one registry
 * (pane-panel-registry.ts) and one geometry (anchor-rect.ts); a panel built on this needs no platform condition of
 * its own. Which strategy applies is `panePanelMode()`.
 *
 * The panel registers its declared size, not a measured one: a measurement at mount lays the page out once per pane,
 * and every pane of a dragged tab mounts one at the same moment (see PaneSizeBadge).
 * Spec: docs/specs/SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05.md.
 */

import type { PanelAnchor, PanelSize } from "@/app/platform/anchor-rect";
import { setPanePanel } from "@/app/platform/pane-panel-registry";
import { onCleanup, onMount, type JSX } from "solid-js";

interface PanePanelProps {
    /** The pane's block; without one the panel is placed but registers nothing. */
    blockId?: string;
    /** Names the panel among the pane's panels. */
    id: string;
    anchor: PanelAnchor;
    /** The panel's size in CSS px. */
    size: PanelSize;
    /** Distance from the two edges of its corner, in CSS px. */
    inset: number;
    class?: string;
    style?: JSX.CSSProperties;
    /** The panel's element, once made. */
    ref?: (el: HTMLDivElement) => void;
    /** Hidden from assistive technology (a readout that only shows while a pointer drags). */
    ariaHidden?: boolean;
    children?: JSX.Element;
}

/** The inline offsets that put a panel at `anchor`, `inset` CSS px from the two edges of its corner. */
export function anchorStyle(anchor: PanelAnchor, inset: number): JSX.CSSProperties {
    return {
        position: "absolute",
        [anchor.endsWith("left") ? "left" : "right"]: `${inset}px`,
        [anchor.startsWith("top") ? "top" : "bottom"]: `${inset}px`,
    };
}

export const PanePanel = (props: PanePanelProps): JSX.Element => {
    onMount(() => {
        if (props.blockId) setPanePanel(props.blockId, props.id, { anchor: props.anchor, size: props.size, inset: props.inset });
    });
    onCleanup(() => {
        if (props.blockId) setPanePanel(props.blockId, props.id, null);
    });
    return (
        <div class={props.class} style={{ ...anchorStyle(props.anchor, props.inset), ...props.style }} aria-hidden={props.ariaHidden ? "true" : undefined} ref={(el) => props.ref?.(el)}>
            {props.children}
        </div>
    );
};

PanePanel.displayName = "PanePanel";
