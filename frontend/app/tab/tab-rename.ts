// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Renaming a window tab, in one place. Every way to start it (a double-click on the tab, its context panel, the
 * "tab:rename" shortcut) goes through `requestTabRename` (tab-rename-request.ts) to the tab's own `beginRename`, and
 * every way to finish it goes through `commitTabRename`. The backend then applies the same rule to every caller, this
 * one, an agent's `tab/name` call and a restore (`reducer/tab.rs`).
 *
 * Why the keys are taken first: a browser pane is a native view that holds the window's keyboard, and the page's own
 * focus does not move it. A tab with a browser pane in it (one the person dragged in, say) leaves the keyboard with
 * that pane when its name is double-clicked, so the name opens for editing but the keys and the blur go elsewhere and
 * nothing is ever saved. The same call the address bar and the command palette make hands the keyboard back first.
 */

import { getApi } from "@/app/store/global";
import { ObjectService } from "@/app/store/services";

/** The longest tab name, in characters. The backend holds the same limit. */
export const TAB_NAME_MAX = 128;

/** What a typed name comes to: trimmed and cut at the limit, or `current` when nothing is left. */
export function cleanTabName(raw: string, current: string): string {
    const name = Array.from(raw.trim()).slice(0, TAB_NAME_MAX).join("");
    return name || current;
}

/** Gives the window's keyboard back to the page, so a name being edited can take it. Never throws. */
export async function takeKeysForRename(): Promise<void> {
    const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
    try {
        await getApi().reclaimWindowFocus(label);
    } catch {
        // The host does not track the keyboard here (or is busy): the page's own focus is all there is.
    }
}

/**
 * Puts the caret in a name just opened for editing: at once, before the keys are asked for, since the tab's menu closing
 * over a web page would otherwise find nothing with the caret and hand the page the keyboard; and again once they are
 * here. False when the name was closed meanwhile.
 */
export async function focusForRename(name: HTMLElement | undefined, stillOpen: () => boolean): Promise<boolean> {
    name?.focus();
    await takeKeysForRename();
    if (!stillOpen()) return false;
    name?.focus();
    return true;
}

interface RenameDeps {
    save: (tabId: string, name: string) => Promise<unknown>;
}

const defaults: RenameDeps = { save: (tabId, name) => ObjectService.UpdateTabName(tabId, name) };

/** Ends a rename: saves `typed` as the name of `tabId` unless it comes to what the tab already has. Returns the name
 *  the tab shows now, which is what to put back in the box (an emptied box reverts). */
export async function commitTabRename(tabId: string, typed: string, current: string, deps: RenameDeps = defaults): Promise<string> {
    const name = cleanTabName(typed, current);
    if (name !== current) await deps.save(tabId, name);
    return name;
}
