// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

type Kind = "text" | "thinking";

/** One complete line's words, and the block of the message they are, once known. */
interface Line {
    words: string;
    at: number;
    block: number | null;
}

/**
 * Words a complete line has drawn that its own fragments may still bring. After a reconnect the line count can be
 * answered ahead of the events for the lines it counted, so a reply's line is read from the transcript and drawn before
 * its fragments arrive. Those are not drawn again.
 *
 * A line holds one block's words, so only that block's fragments can repeat them: a later block of the same message
 * may well say some of them again. Where a line's block is not known yet, a later block's fragment can still be
 * taken for one of its words; it is not lost, because its own complete line draws the whole of it.
 */
export class DrawnWords {
    private id: string | null = null;
    private lines: Partial<Record<Kind, Line[]>> = {};
    /** The block of the last fragment that was new. */
    private streaming: Partial<Record<Kind, number | null>> = {};

    /** A line's words were drawn. `joined`: fragments of its block are shown already, so it is the one streaming. */
    drawn(id: string | null, kind: Kind, words: string, joined = false): void {
        if (id !== this.id) this.lines = {};
        this.id = id;
        (this.lines[kind] ??= []).push({ words, at: 0, block: joined ? (this.streaming[kind] ?? null) : null });
    }

    /** Whether the fragment is the next of those words, or one further on where some were lost. */
    repeats(kind: Kind, piece: string, block: number | null): boolean {
        const lines = this.lines[kind];
        const line = lines?.find((l) => l.block === block) ?? lines?.find((l) => l.block === null);
        const found = line ? line.words.indexOf(piece, line.at) : -1;
        if (line && found >= 0) {
            line.block = block;
            line.at = found + piece.length;
            return true;
        }
        // The first fragment that is not in them is new, and so is everything after it.
        delete this.lines[kind];
        this.streaming[kind] = block;
        return false;
    }

    /** A message began: the words stand only for their own. */
    messageStarted(id: string | null): void {
        if (id !== this.id) this.clear();
    }

    clear(): void {
        this.id = null;
        this.lines = {};
        this.streaming = {};
    }
}
