// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// A pane tab's drag measures its layout's container once, as a pane's drag does, and lets go when the drag is over
// however it ends (layout/lib/containerRect.ts).

import { afterEach, describe, expect, it, vi } from "vitest";

const layouts = vi.hoisted(() => new Map<string, { holds: number; releases: number; holdContainerRect: () => void; releaseContainerRect: () => void }>());
vi.mock("@/layout/lib/layoutModelHooks", () => ({ getLayoutModelForTabById: (tabId: string) => layouts.get(tabId) }));

import { endDrag, endReleasedSession, markEscaped } from "./drag-session";
import { releasePaneTabDrag, startPaneTabDrag } from "./pane-tab-drag";

function layoutOf(tabId: string) {
    const l = {
        // No tree: nothing of the tab is lifted, which is not what is under test here.
        treeState: { rootNode: undefined },
        holds: 0,
        releases: 0,
        holdContainerRect: () => void l.holds++,
        releaseContainerRect: () => void l.releases++,
    };
    layouts.set(tabId, l);
    return l;
}

afterEach(() => {
    endDrag("cancel");
    layouts.clear();
});

describe("a pane tab's drag and its layout's container", () => {
    it("holds the container when the drag starts, and releases it when the drag ends with a drop", () => {
        const l = layoutOf("tab-1");
        // Several tabs dragged together hold it too: `blockIds` changes what tears off, not what is measured.
        startPaneTabDrag("b1", "pane-1", "tab-1", ["b1", "b2"]);
        expect(l).toMatchObject({ holds: 1, releases: 0 });
        releasePaneTabDrag();
        expect(l.releases).toBe(0);
        endReleasedSession("dragend");
        expect(l).toMatchObject({ holds: 1, releases: 1 });
    });

    it("releases it when the drag is cancelled", () => {
        const l = layoutOf("tab-1");
        startPaneTabDrag("b1", "pane-1", "tab-1");
        markEscaped();
        endDrag("cancel");
        expect(l).toMatchObject({ holds: 1, releases: 1 });
    });

    it("holds nothing for a tab that has no window tab's layout", () => {
        const l = layoutOf("tab-1");
        startPaneTabDrag("b1", "pane-1");
        startPaneTabDrag("b1", "pane-1", "tab-unknown");
        expect(l).toMatchObject({ holds: 0, releases: 0 });
    });
});
