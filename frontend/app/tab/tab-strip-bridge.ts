// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The window tab strip, as the keyboard and the command palette reach it without importing the component (which would be
// an import cycle through the stores). TabBar registers itself while mounted.

export type TabStrip = {
    /** The tab the strip highlights: ahead of the committed one while a switch is in flight. */
    intended: () => string;
    /** Switch to a tab as a click in the strip does. */
    select: (tabId: string) => void;
};

let strip: TabStrip | null = null;

export function registerTabStrip(next: TabStrip): () => void {
    strip = next;
    return () => {
        if (strip === next) strip = null;
    };
}

export function tabStrip(): TabStrip | null {
    return strip;
}
