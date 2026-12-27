// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Which of a tab's reads may still show what it brings: several can be under way, and one can take long. */
export class LoadOrder {
    private count = 0;
    /** By tab: the last read shown, and its text. */
    private readonly shown = new Map<string, { load: number; text: string }>();

    /** `text`: what the tab holds now. */
    constructor(private readonly text: (tabId: string) => string | undefined) {}

    /** The number of a read that starts now. */
    begin(): number {
        return ++this.count;
    }

    /** A read that began after this one is already shown. */
    overtaken(tabId: string, load: number): boolean {
        return (this.shown.get(tabId)?.load ?? 0) > load;
    }

    /** The tab's text is not what it was when the read began (`before`), and no other read put it there: it was typed. */
    typedSince(tabId: string, before: string | undefined): boolean {
        const now = this.text(tabId);
        return now !== undefined && now !== before && now !== this.shown.get(tabId)?.text;
    }

    show(tabId: string, load: number, text: string): void {
        this.shown.set(tabId, { load, text });
    }

    /** The tab closed, or shows another file now. */
    forget(tabId: string): void {
        this.shown.delete(tabId);
    }
}
