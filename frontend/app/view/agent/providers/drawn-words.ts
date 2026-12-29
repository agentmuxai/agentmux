// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

type Kind = "text" | "thinking";

/**
 * Words a complete line has drawn that its own fragments may still bring. After a reconnect the line count can be
 * answered ahead of the events for the lines it counted, so a reply's line is read from the transcript and drawn before
 * its fragments arrive. Those are not drawn again.
 *
 * A fragment wrongly taken for one of them is not lost: its own reply's complete line draws the whole of it.
 */
export class DrawnWords {
    private id: string | null = null;
    private left: Partial<Record<Kind, { words: string; at: number }>> = {};

    drawn(id: string | null, kind: Kind, words: string): void {
        if (id !== this.id) this.clear();
        this.id = id;
        this.left[kind] = { words: (this.left[kind]?.words ?? "") + words, at: this.left[kind]?.at ?? 0 };
    }

    /** Whether the fragment is the next of those words, or one further on where some were lost. */
    repeats(kind: Kind, piece: string): boolean {
        const rest = this.left[kind];
        if (!rest) return false;
        const found = rest.words.indexOf(piece, rest.at);
        // The first fragment that is not in them is new, and so is everything after it.
        if (found < 0) delete this.left[kind];
        else rest.at = found + piece.length;
        return found >= 0;
    }

    /** A message began: the words stand only for their own. */
    messageStarted(id: string | null): void {
        if (id !== this.id) this.clear();
    }

    clear(): void {
        this.id = null;
        this.left = {};
    }
}
