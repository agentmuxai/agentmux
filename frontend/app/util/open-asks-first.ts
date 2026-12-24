// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The answer of `fs.open` for a file a container agent can write, until the person has said yes: a sentence that
 * starts `[asks-first:<agent id>] `. A window that can ask turns it into a confirm naming the agent; a caller that
 * can't shows the sentence without the marker.
 */

const ASKS_FIRST = /^\[asks-first:([^\]]*)\] /;
/** The same for a file that opening would run: it starts `[asks-first-run] `. */
const ASKS_TO_RUN = /^\[asks-first-run\] /;

function textOf(err: unknown): string {
    return err instanceof Error ? err.message : String(err);
}

/** The id of the container agent a failed open says the person has to be asked about (empty when srv could not name
 *  it), or null for any other failure. */
export function askedFirstAgent(err: unknown): string | null {
    return ASKS_FIRST.exec(textOf(err))?.[1] ?? null;
}

/** Whether a failed open says the person has to be asked whether to run the file. */
export function asksToRun(err: unknown): boolean {
    return ASKS_TO_RUN.test(textOf(err));
}

/** The sentence of a failed open without the marker that goes in front of one that asks first. */
export function withoutAskMarker(text: string): string {
    return text.replace(ASKS_FIRST, "").replace(ASKS_TO_RUN, "");
}
