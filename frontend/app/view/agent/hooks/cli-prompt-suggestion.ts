// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One CLI `prompt_suggestion` per pane, for the turn that is open now.
 *
 * The line can arrive after the turn-end edge. When the launch asked for it
 * and none has arrived, the hook waits `CLI_SUGGESTION_WAIT_MS` and then uses
 * our own suggestion. The CLI's docs do not say how long the line takes, and
 * this wait was not measured.
 */

import { getMuxObjectAtom, makeORef } from "@/app/store/mos";
import { PROMPT_SUGGESTIONS_FLAG } from "../prompt-suggestions";

export const CLI_SUGGESTION_WAIT_MS = 1500;
const CLI_POLL_MS = 50;

interface Slot {
    text: string | null;
    closed: boolean;
}

const slots = new Map<string, Slot>();

export function beginCliSuggestionTurn(blockId: string): void {
    slots.set(blockId, { text: null, closed: false });
}

export function noteCliPromptSuggestion(blockId: string, text: string): void {
    const trimmed = text.trim();
    if (!trimmed) return;
    const slot = slots.get(blockId);
    if (slot?.closed) return;
    slots.set(blockId, { text: trimmed, closed: false });
}

export function takeCliPromptSuggestion(blockId: string): string | null {
    const slot = slots.get(blockId);
    if (!slot || slot.closed) return null;
    const text = slot.text;
    slot.text = null;
    return text;
}

export function closeCliPromptSuggestion(blockId: string): void {
    const slot = slots.get(blockId) ?? { text: null, closed: false };
    slot.text = null;
    slot.closed = true;
    slots.set(blockId, slot);
}

/** True when this pane's argv asked the CLI for a suggestion. A missing store read is not armed. */
export function cliSuggestionsArmed(blockId: string): boolean {
    // A test mock that omits this export throws on the read itself, which is "not armed".
    try {
        if (typeof getMuxObjectAtom !== "function") return false;
        const obj = getMuxObjectAtom(makeORef("block", blockId))?.();
        const args = obj?.meta?.["cmd:args"];
        return Array.isArray(args) && args.includes(PROMPT_SUGGESTIONS_FLAG);
    } catch {
        return false;
    }
}

/**
 * The CLI's suggestion for this turn, or null when ours should run.
 * Not armed: null at once, and the slot stays open until the caller closes it.
 * Armed and still empty: wait, then close so a late line cannot also show.
 */
export function cliCandidateForTurn(blockId: string, stillCurrent: () => boolean): Promise<string | null> {
    const ready = takeCliPromptSuggestion(blockId);
    if (ready) {
        closeCliPromptSuggestion(blockId);
        return Promise.resolve(ready);
    }
    if (!cliSuggestionsArmed(blockId)) return Promise.resolve(null);
    const started = Date.now();
    return new Promise((resolve) => {
        const check = (): void => {
            if (!stillCurrent()) {
                resolve(null);
                return;
            }
            const text = takeCliPromptSuggestion(blockId);
            if (text) {
                closeCliPromptSuggestion(blockId);
                resolve(text);
                return;
            }
            if (Date.now() - started >= CLI_SUGGESTION_WAIT_MS) {
                closeCliPromptSuggestion(blockId);
                resolve(null);
                return;
            }
            setTimeout(check, CLI_POLL_MS);
        };
        check();
    });
}
