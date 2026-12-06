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
 * In `hole` mode the panel follows its own painted box, a frame at a time, and registers that box as an overlay, so
 * the host cuts exactly it out of the page and the page keeps the pane's full height. The box is the one the browser
 * paints (each edge rounded to the device grid, `paintBox`), never a rounded origin plus a ceiled size: a hole wider
 * than the panel shows the pane's background beside it.
 *
 * The panel registers its declared size, not a measured one: a measurement at mount lays the page out once per pane,
 * and every pane of a dragged tab mounts one at the same moment (see PaneSizeBadge).
 * Spec: docs/specs/SPEC_PANE_ATTACHED_PANEL_SIZE_TAG_2026_12_05.md.
 */

import { paintBox, type PanelAnchor, type PanelSize } from "@/app/platform/anchor-rect";
import { panePanelMode } from "@/app/platform/pane-backend";
import { usePaneOverlayRect, type OverlayRect } from "@/app/platform/pane-overlay";
import { setPanePanel } from "@/app/platform/pane-panel-registry";
import { createEffect, createSignal, onCleanup, onMount, type JSX } from "solid-js";

interface PanePanelProps {
    /** The pane's block; without one the panel is placed but registers nothing and cuts nothing. */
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
    /** False while the panel is not drawn yet (it has nothing to show): then it cuts no hole. Default true. */
    ready?: boolean;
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

/** An overlay rect (CSS px, which the registry sends as `round(css * dpr)`) for the device box `box`: the exact box
 *  comes back out of that rounding. */
export function overlayForDeviceBox(box: { x: number; y: number; width: number; height: number }, dpr: number): OverlayRect {
    return { x: box.x / dpr, y: box.y / dpr, w: box.width / dpr, h: box.height / dpr };
}

export const PanePanel = (props: PanePanelProps): JSX.Element => {
    let el: HTMLDivElement | undefined;
    const [hole, setHole] = createSignal<OverlayRect | undefined>();
    const cuts = (): boolean => !!props.blockId && (props.ready ?? true) && panePanelMode() === "hole";
    usePaneOverlayRect(hole);

    onMount(() => {
        if (props.blockId) setPanePanel(props.blockId, props.id, { anchor: props.anchor, size: props.size, inset: props.inset });
    });
    onCleanup(() => {
        if (props.blockId) setPanePanel(props.blockId, props.id, null);
    });

    // The hole follows the panel's painted box. The panel is placed by CSS inside its pane, so it moves with the
    // pane at once; the hole is read each frame, and only while the panel is up (the length of a drag).
    createEffect(() => {
        if (!cuts()) {
            setHole(undefined);
            return;
        }
        let frame = 0;
        const follow = () => {
            frame = requestAnimationFrame(follow);
            if (!el) return;
            const r = el.getBoundingClientRect();
            const dpr = window.devicePixelRatio || 1;
            const next = overlayForDeviceBox(paintBox({ x: r.x, y: r.y, width: r.width, height: r.height }, dpr), dpr);
            const was = hole();
            if (!was || was.x !== next.x || was.y !== next.y || was.w !== next.w || was.h !== next.h) setHole(next);
        };
        frame = requestAnimationFrame(follow);
        onCleanup(() => {
            cancelAnimationFrame(frame);
            setHole(undefined);
        });
    });

    return (
        <div
            class={props.class}
            style={{ ...anchorStyle(props.anchor, props.inset), ...props.style }}
            aria-hidden={props.ariaHidden ? "true" : undefined}
            ref={(e) => {
                el = e;
                props.ref?.(e);
            }}
        >
            {props.children}
        </div>
    );
};

PanePanel.displayName = "PanePanel";
