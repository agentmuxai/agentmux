// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A terminal gets each piece of dictation as soon as it is heard, so two pieces need a space between them
 * ("git status", "and then"). The space goes before the next piece, so none is left after the last one.
 */
export function createDictationSpacer() {
    let spoke = false;
    return {
        /** What to type for this piece. */
        piece(text: string): string {
            const spaced = spoke && !text.startsWith(" ") ? ` ${text}` : text;
            spoke = true;
            return spaced;
        },
        /** The person typed: the next piece starts where they left the cursor, as it is. */
        typed(): void {
            spoke = false;
        },
    };
}
