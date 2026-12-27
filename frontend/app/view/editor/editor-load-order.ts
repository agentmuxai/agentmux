// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** One read of a tab's file: its number, the file, and the text the tab held when it began. */
export interface Load {
    readonly no: number;
    readonly path: string;
    readonly before: string | undefined;
}

/** Which of a tab's reads may still show what it brings: several can be under way, and one can take long. */
export class LoadOrder {
    private count = 0;
    /** By tab: the last read shown, and its text. */
    private readonly shown = new Map<string, { load: Load; text: string }>();

    /** `text`: what the tab holds now. */
    constructor(private readonly text: (tabId: string) => string | undefined) {}

    begin(tabId: string, path: string): Load {
        return { no: ++this.count, path, before: this.text(tabId) };
    }

    /** A read of the same file that began after this one is already shown. A preview tab may have shown another in between. */
    overtaken(tabId: string, load: Load): boolean {
        const last = this.shown.get(tabId)?.load;
        return last !== undefined && last.path === load.path && last.no > load.no;
    }

    /** The tab's text is not what it was when the read began, and no other read put it there: it was typed. */
    typedSince(tabId: string, load: Load): boolean {
        const now = this.text(tabId);
        return now !== undefined && now !== load.before && now !== this.shown.get(tabId)?.text;
    }

    show(tabId: string, load: Load, text: string): void {
        this.shown.set(tabId, { load, text });
    }

    /** The tab closed. */
    forget(tabId: string): void {
        this.shown.delete(tabId);
    }
}
