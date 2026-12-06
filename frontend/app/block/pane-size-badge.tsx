// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * PaneSizeBadge — small `<width>×<height>` overlay rendered at the
 * bottom-left of a pane while a splitter is being dragged.
 *
 * Lifetime is gated by the caller (see `blockframe.tsx` — wraps the
 * mount in `<Show when={nodeModel.isSplitterDragging()}>`), so this
 * component only exists during a splitter drag — NOT during window
 * or container resize. The ResizeObserver attaches on mount
 * (drag start) and detaches on unmount (drag end); zero work runs in
 * the idle steady state. Codex P2 rounds 1 + 2 on PR #1057.
 *
 * Both the seed measurement and the observer callback read the **border
 * box** so the displayed value never jumps when the first ResizeObserver
 * tick lands — `getBoundingClientRect()` and `entry.borderBoxSize[0]`
 * agree, while `entry.contentRect` would report ~2px smaller because
 * `.block-frame-default` has `padding: 1px`. Codex P2 on PR #1057.
 *
 * Spec: docs/specs/SPEC_PANE_RESIZE_DIMENSION_OVERLAY_2026_05_26.md.
 */

import { isViewsPanesOnWindows } from "@/app/platform/pane-backend";
import type { PanePanelSpec } from "@/app/platform/pane-panel-registry";
import { PanePanel } from "./PanePanel";
import { getPaneRect } from "@/app/platform/pane-rect-registry";
import { getApi } from "@/util/app-api";
import { createEffect, createSignal, onCleanup, onMount, type JSX } from "solid-js";

/** The size tag as a pane panel: bottom-left, 8 CSS px in (`--space-2`), about 21 CSS px tall (a 12px mono line with
 *  its padding and border). The strip a browser page leaves free during a drag derives from this one declaration. */
export const SIZE_TAG_PANEL: PanePanelSpec = { anchor: "bottom-left", size: { w: 60, h: 21 }, inset: 8 };

interface PaneSizeBadgeProps {
    /** Accessor for the pane's outer frame. Measured via ResizeObserver. */
    target: () => HTMLElement | undefined;
    /** The block, for a browser pane whose page is a Views overlay: the badge is drawn inside it. */
    blockId?: string;
}

export const PaneSizeBadge = (props: PaneSizeBadgeProps): JSX.Element => {
    const [size, setSize] = createSignal<{ w: number; h: number }>({ w: 0, h: 0 });
    let ro: ResizeObserver | null = null;
    let badgeEl: HTMLDivElement | undefined;
    // A Views pane (Windows) covers this badge, so its page draws one of its own, with these colours.
    const inPage = (): boolean => !!props.blockId && isViewsPanesOnWindows() && getPaneRect(props.blockId) != null;
    createEffect(() => {
        const { w, h } = size();
        if (w === 0 || !inPage() || !badgeEl) return;
        const css = getComputedStyle(badgeEl);
        void getApi().browserPanes.setBadge?.(props.blockId!, { text: `${w}×${h}`, color: css.color, background: css.backgroundColor, border: css.borderTopColor });
    });
    onCleanup(() => {
        if (inPage()) void getApi().browserPanes.setBadge?.(props.blockId!, null);
    });

    onMount(() => {
        const el = props.target();
        if (!el) return;
        // No synchronous seed: every pane mounts a badge in the same moment a drag begins, and a
        // measurement after each mount made the browser lay the page out once per pane. The observer's
        // first callback (before the first paint, with the layout already done) gives the size, and
        // the badge stays invisible until it has it, so it never shows 0×0.
        ro = new ResizeObserver((entries) => {
            for (const entry of entries) {
                // borderBoxSize matches getBoundingClientRect (border-box).
                // contentRect excludes padding and would show a 2px jump
                // on the first tick against the seed value.
                const box = entry.borderBoxSize?.[0];
                if (box) {
                    setSize({ w: Math.round(box.inlineSize), h: Math.round(box.blockSize) });
                } else {
                    // Safari < 17 / older Chromium fallback — borderBoxSize
                    // missing from the entry payload. Re-read the element
                    // directly to keep the same box model.
                    const rr = el.getBoundingClientRect();
                    setSize({ w: Math.round(rr.width), h: Math.round(rr.height) });
                }
            }
        });
        ro.observe(el);
    });

    onCleanup(() => {
        ro?.disconnect();
        ro = null;
    });

    return (
        <PanePanel
            id="size-tag"
            blockId={props.blockId}
            {...SIZE_TAG_PANEL}
            class="pane-size-badge"
            ariaHidden
            ready={size().w !== 0}
            ref={(el) => (badgeEl = el)}
            style={size().w === 0 ? { visibility: "hidden" } : undefined}
        >
            {size().w}×{size().h}
        </PanePanel>
    );
};

PaneSizeBadge.displayName = "PaneSizeBadge";
