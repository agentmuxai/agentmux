// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Feeding the layout store costs one pass over the rows, not one per row. Each recompute walks every
 * row, so one per row makes a long History take seconds to open.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { registerPane, snapshot, unregisterPane } from "@/app/store/agent-pane-layout-store";
import type { LayoutView } from "@/app/store/agent-pane-layout/reducer";
import { AgentDocumentVirtualList } from "./AgentDocumentVirtualList";
import { createAgentViewState } from "./state";
import type { DocumentNode, DocumentState } from "../../../agent-model/types";

const rebuilds = vi.hoisted(() => ({ n: 0 }));
vi.mock("@/app/store/agent-pane-layout/reducer", async (importOriginal) => {
    const real = await importOriginal<typeof import("@/app/store/agent-pane-layout/reducer")>();
    return {
        ...real,
        computeLayoutView: (...args: Parameters<typeof real.computeLayoutView>) => {
            rebuilds.n++;
            return real.computeLayoutView(...args);
        },
    };
});

const BID = "blk-layout-feed";
const ROWS = 2_000;

beforeEach(() => {
    vi.stubGlobal(
        "ResizeObserver",
        class {
            observe() {}
            unobserve() {}
            disconnect() {}
        }
    );
    vi.stubGlobal("requestAnimationFrame", () => 0);
    vi.stubGlobal("cancelAnimationFrame", () => {});
    vi.spyOn(console, "info").mockImplementation(() => {});
});
afterEach(() => {
    cleanup();
    unregisterPane(BID);
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const md = (i: number): DocumentNode => ({ type: "markdown", id: `n${i}`, content: `row ${i}`, timestamp: 0 });
const emptyDocumentState = (): DocumentState => ({
    collapsedNodes: new Set(),
    pinnedNodes: new Set(),
    heldOpenNodes: new Set(),
    scrollPosition: 0,
    selectedNode: null,
    filter: { showThinking: true, showSuccessfulTools: true, showFailedTools: true, showIncoming: true, showOutgoing: true },
});

describe("the list's layout feed", () => {
    it("rebuilds the row positions a few times for a whole page of rows, not once per row", () => {
        const [view, setView] = createSignal<LayoutView | null>(null);
        const [nodes, setNodes] = createSignal<DocumentNode[]>([]);
        registerPane(BID, { layout: setView, zoom: () => {} });
        const viewState = createAgentViewState(nodes);
        render(() => (
            <AgentDocumentVirtualList
                viewState={viewState}
                documentState={emptyDocumentState}
                onToggleCollapse={() => {}}
                onTogglePin={() => {}}
                blockId={BID}
                layoutView={view}
            />
        ));
        rebuilds.n = 0;
        setNodes(Array.from({ length: ROWS }, (_, i) => md(i)));

        const rows = snapshot(BID)!.orderedIds.length;
        expect(rows).toBeGreaterThan(ROWS - 100);
        expect(view()!.rows).toHaveLength(rows);
        expect(snapshot(BID)!.estimates.size).toBe(rows);
        expect(rebuilds.n).toBeLessThanOrEqual(4);
    });
});
