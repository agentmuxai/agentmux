// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Whether a right-click menu drawn by the kit (`openMenuAt`) is open. Code that must not act while a
 * context menu is open (the mouse side buttons) asks here, as it asks `isJsContextMenuOpen` for the JS menu.
 */

import { createSignal } from "solid-js";

// A signal, so a tooltip already on screen can give way as a menu opens (the pane header's, blockframe.tsx).
const [close, setClose] = createSignal<(() => void) | null>(null);

/** `openMenuAt` calls this with the close function of the menu it just opened, or null when it closed. */
export function setOpenMenuAt(next: (() => void) | null): void {
    setClose(() => next);
}

export const isMenuAtOpen = (): boolean => close() !== null;

/** Close the open `openMenuAt` menu, if any. */
export const closeMenuAt = (): void => close()?.();

/** What happens to the keyboard as a menu opens (input-owner.ts). What it returns runs when that menu closes, told
 *  whether a row's pick closed it; null when the keyboard was the app's already. */
type Opening = () => ((picked: boolean) => void) | null;
let opening: Opening | null = null;

export const onMenuAtOpening = (next: Opening | null): void => {
    opening = next;
};

export const menuAtOpening = (): ((picked: boolean) => void) | null => opening?.() ?? null;

/** Whether an open menu keeps `el` from showing a tooltip: only what is inside a menu shows one then, so none covers it. */
export const tipHeldByMenu = (el: Element): boolean => close() !== null && el.closest('[role="menu"]') === null;
