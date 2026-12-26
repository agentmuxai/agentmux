// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The references of a History row split into the picture a sign-in step left, why it has none, and the rest
 *  (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §4.4). */

const SHOT = "shot:";
const NO_SHOT = "noshot:";

export interface RowRefs {
    /** The stored picture's file name (`<sha256>.png`), when the row has one. */
    file: string;
    /** Why the step has no picture, when it says. */
    noShot: string;
    /** Every other reference, as the row has always shown them. */
    others: string[];
}

/** `shot:<64 hex digits>` as a file name the host reads back, else nothing: a malformed reference is never a path. */
function fileOf(ref: string): string {
    const hash = ref.slice(SHOT.length);
    return /^[0-9a-f]{64}$/.test(hash) ? `${hash}.png` : "";
}

/** What srv records as the reason is written for the agent that asked, and may be cut off: these are its causes, by a
 *  piece of each that is early enough to survive the cut, each with the words for the person. */
const CAUSES: [string, string][] = [
    ["couldn't check this page", "vault.history.noShotUnchecked"],
    ["couldn't black out", "vault.history.noShotMask"],
    ["took longer than", "vault.history.noShotSlow"],
    ["returned no image", "vault.history.noShotEmpty"],
    ["not on screen", "vault.history.noShotHidden"],
];

/** The message key that says why a step has no picture; an unknown cause says only that it couldn't be taken. */
export function noShotKey(why: string): string {
    return CAUSES.find(([piece]) => why.includes(piece))?.[1] ?? "vault.history.noShotOther";
}

export function splitRefs(refs: string[]): RowRefs {
    const out: RowRefs = { file: "", noShot: "", others: [] };
    for (const ref of refs) {
        if (ref.startsWith(SHOT) && !out.file && fileOf(ref)) out.file = fileOf(ref);
        else if (ref.startsWith(NO_SHOT) && !out.noShot) out.noShot = ref.slice(NO_SHOT.length);
        else out.others.push(ref);
    }
    return out;
}
