// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What is typed in each empty tab's box, and the keys pressed before a new tab's box is there to take them. */

import { createSignal } from "solid-js";

import { registerRecycleBlocker } from "./recycle-blockers";
import { workspace } from "./window-identity";

const [drafts, setDrafts] = createSignal<ReadonlyMap<string, string>>(new Map());

/** Words not yet delivered, by tab: kept while the window is open, gone with a restart. */
export const draftOf = (tabId: string): string => drafts().get(tabId) ?? "";

export function setDraft(tabId: string, words: string): void {
    setDrafts((prev) => new Map(prev).set(tabId, words));
}

/** A reload would drop them: they live only in this page. Those of a closed tab went with it. */
registerRecycleBlocker(() => {
    const ws = workspace();
    const open = new Set([...(ws?.pinnedtabids ?? []), ...(ws?.tabids ?? [])]);
    return [...drafts()].some(([tabId, words]) => words.trim() && open.has(tabId)) ? "words are typed on an empty tab and not sent" : null;
});

/** A switch that never lands must not keep swallowing keys. */
const GIVE_UP_MS = 3000;

let endCurrent: (() => void) | undefined;

/** The box has the keyboard: keys go to it by themselves from here. */
export const endTyping = (): void => endCurrent?.();

/** Whether a tab the person just asked for is still taking their keys. */
export const catchingTyping = (): boolean => endCurrent !== undefined;

const typed = (words: string, key: string): string => (key === "Backspace" ? words.slice(0, -1) : words + key);

/**
 * Takes plain keys from the pane still on screen, until `over`, `endTyping` or a press of the pointer, and types them into the
 * draft of the tab `into` names (held until it is named). Shortcuts pass, so a second new tab still works.
 */
export function catchTyping(over: () => boolean): { into: (tabId: string) => void; end: () => void } {
    endCurrent?.();
    let target: string | undefined;
    const held: string[] = [];
    const write = (key: string) => (target ? setDraft(target, typed(draftOf(target), key)) : void held.push(key));
    const onKey = (e: KeyboardEvent) => {
        if (over()) return end();
        // AltGr arrives as Ctrl+Alt and types a character.
        if (!e.getModifierState("AltGraph") && (e.ctrlKey || e.metaKey || e.altKey)) return;
        if (e.isComposing || (e.key.length !== 1 && e.key !== "Backspace" && e.key !== "Enter")) return;
        e.preventDefault();
        e.stopImmediatePropagation();
        // Enter is dropped: nothing is sent that the person has not seen.
        if (e.key !== "Enter") write(e.key);
    };
    const end = () => {
        window.removeEventListener("keydown", onKey, true);
        window.removeEventListener("pointerdown", end, true);
        clearTimeout(giveUp);
        if (endCurrent === end) endCurrent = undefined;
    };
    const giveUp = setTimeout(end, GIVE_UP_MS);
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("pointerdown", end, true);
    endCurrent = end;
    return {
        into: (tabId) => {
            target = tabId;
            held.splice(0).forEach(write);
        },
        end,
    };
}
