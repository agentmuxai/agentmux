// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A terminal gets each piece of dictation as soon as it is heard, so two pieces need a space between them
 * ("git status", "and then"). The space goes before the next piece, so none is left after the last one.
 */
// What a terminal sends a program without the person: focus, cursor, device, mode, size and colour answers, and the mouse.
const TERMINAL_REPLY =
    /^\x1b(\[([IO]|M[\s\S]{3}|<[\d;]+[Mm]|\??[\d;]+R|[?>=]?[\d;]*c|\??[\d;]+n|\??[\d;]+\$y|[\d;]+t|\?[\d;]+u)|\][\s\S]*(\x07|\x1b\\)|P[\s\S]*\x1b\\)$/;

export function createDictationSpacer() {
    let spoke = false;
    return {
        /** What to type for this piece. */
        piece(text: string): string {
            const spaced = spoke && !text.startsWith(" ") ? ` ${text}` : text;
            spoke = true;
            return spaced;
        },
        /**
         * Input on its way to the program. When the person typed it, the next piece starts where they left the cursor, as
         * it is; the terminal's own answers change nothing.
         */
        typed(data: string): void {
            if (!TERMINAL_REPLY.test(data)) spoke = false;
        },
    };
}
