// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The layout container's rect in the viewport, for a handler that turns a pointer into a place in the layout
 * while a gesture runs. During a drag that holds the container (`LayoutModel.holdContainerRect`) it is the rect
 * measured when the hold began: a drag does not change the container, and a fresh measure after the gesture's
 * own writes lays the whole page out again, once per pointer sample. With nothing held it is a fresh measure,
 * as each handler made for itself before.
 */

import type { LayoutModel } from "./layoutModel";

export type ContainerRect = Pick<DOMRect, "x" | "y" | "left" | "top" | "width" | "height">;

export function containerRectOf(model: LayoutModel, container: Element): ContainerRect {
    // A model stood in for by a test may have no such method.
    const held = typeof model.heldContainerClientRect === "function" ? model.heldContainerClientRect() : undefined;
    if (!held) return container.getBoundingClientRect();
    return { x: held.left, y: held.top, left: held.left, top: held.top, width: held.width, height: held.height };
}
