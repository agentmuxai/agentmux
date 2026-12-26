// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Rows on screen stay put when rows above them are removed (a live-feed
 * roll-off). Harness as AgentDocumentVirtualList.handoff.test.tsx: jsdom has no
 * layout, row heights come from estimates in the layout store.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { batch, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { dispatch, registerPane, unregisterPane } from "@/app/store/agent-pane-layout-store";
import type { LayoutView } from "@/app/store/agent-pane-layout/reducer";
import { inFlowState, ROW_GAP_PX } from "@/app/store/agent-pane-layout/types";
import { currentExpansion } from "./expansion-source";
import { AgentDocumentVirtualList } from "./AgentDocumentVirtualList";
import { createAgentViewState } from "./state";
import { STREAMING_BUFFER_SIZE } from "../../../agent-model/streaming-buffer";
import type { DocumentNode, DocumentState } from "../../../agent-model/types";

type ROCallback = (entries: ResizeObserverEntry[]) => void;
let roInstances: { callback: ROCallback; targets: Set<Element> }[] = [];
class FakeResizeObserver {
    private targets = new Set<Element>();
    constructor(private callback: ROCallback) {
        roInstances.push({ callback: this.callback, targets: this.targets });
    }
    observe(el: Element): void {
        this.targets.add(el);
    }
    unobserve(el: Element): void {
        this.targets.delete(el);
    }
    disconnect(): void {
        this.targets.clear();
    }
}
/** Deliver one RO callback per observer, for every observed target in `els`. */
function resize(els: Element[]): void {
    for (const { callback, targets } of roInstances) {
        const hit = els.filter((el) => targets.has(el));
        if (hit.length) callback(hit.map((target) => ({ target }) as ResizeObserverEntry));
    }
}

const BID = "blk-keep-on-screen";
const rowPx = new Map<string, number>();

beforeEach(() => {
    roInstances = [];
    rowPx.clear();
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    vi.stubGlobal("requestAnimationFrame", () => 0);
    vi.stubGlobal("cancelAnimationFrame", () => {});
    vi.spyOn(console, "info").mockImplementation(() => {});
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
        const h = rowPx.get((this as HTMLElement).dataset?.nodeId ?? "") ?? 0;
        return { x: 0, y: 0, top: 0, left: 0, bottom: h, right: 400, width: 400, height: h, toJSON: () => ({}) } as DOMRect;
    });
});
afterEach(() => {
    cleanup();
    unregisterPane(BID);
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const emptyDocumentState = (): DocumentState => ({
    collapsedNodes: new Set(),
    pinnedNodes: new Set(),
    heldOpenNodes: new Set(),
    scrollPosition: 0,
    selectedNode: null,
    filter: { showThinking: true } as DocumentState["filter"],
});

const md = (i: number): DocumentNode => ({ type: "markdown", id: `md${i}`, content: `text ${i}`, timestamp: i });

/** A row of a transcript: its id says its line. */
const line = (i: number): DocumentNode => ({ type: "markdown", id: `md_g1_L${i}_0`, content: `text ${i}`, timestamp: i });

function setup(count: number, make: (i: number) => DocumentNode = md) {
    const [view, setView] = createSignal<LayoutView | undefined>(undefined);
    registerPane(BID, { layout: setView, zoom: () => {} });
    const [nodes, setNodes] = createSignal<DocumentNode[]>(Array.from({ length: count }, (_, i) => make(i)));
    const viewState = createAgentViewState(nodes);
    const [docState] = createSignal(emptyDocumentState());
    const utils = render(() => (
        <AgentDocumentVirtualList
            blockId={BID}
            viewState={viewState}
            documentState={docState}
            layoutView={view}
            zoomFactor={() => 1}
            tailPolicy="count"
            onToggleCollapse={() => {}}
            onTogglePin={() => {}}
        />
    ));
    const bufferRows = (): HTMLElement[] =>
        [...utils.container.querySelectorAll(".agent-document-streaming-buffer [data-node-id]")] as HTMLElement[];
    const scroller = () => utils.container.querySelector(".agent-document") as HTMLElement;
    return { view, nodes, setNodes, scroller, viewState };
}

// docs/specs/SPEC_AGENT_PANE_NO_CATCH_UP_MOTION_2026_10_15.md §4.1: rows removed
// above the screen (a live-feed roll-off) must not change which rows are on it.
describe("AgentDocumentVirtualList: rows on screen stay put when rows above are removed", () => {
    it("moves the scroll position with them, in the layout slice and the scroller", () => {
        const HEAD = 40;
        const { view, setNodes, scroller } = setup(STREAMING_BUFFER_SIZE + HEAD); // the first HEAD nodes are the virtualized head
        dispatch(BID, { type: "Scrolled", scrollTop: 900, viewportPx: 300 });
        const onScreen = (v: LayoutView) =>
            v.rows.filter((r) => r.end > snapScrollTop() && r.start < snapScrollTop() + 300).map((r) => r.nodeId);
        let lastTop = 900;
        const snapScrollTop = () => lastTop;
        const before = onScreen(view()!);
        expect(before.length).toBeGreaterThan(0);
        const topRow = view()!.rows.find((r) => r.nodeId === before[0])!;
        const offset = 900 - topRow.start;

        // Roll off the first 10 nodes.
        const removedPx = view()!.rows[10].start - view()!.rows[0].start;
        setNodes((prev) => prev.slice(10));

        const after = view()!;
        lastTop = 900 - removedPx;
        expect(after.rows.find((r) => r.nodeId === before[0])!.start + offset).toBeCloseTo(lastTop);
        expect(onScreen(after)).toEqual(before);
        expect(scroller().scrollTop).toBeCloseTo(lastTop);
        // The window still covers them.
        const ids = after.rows.slice(after.window.startIndex, after.window.endIndex + 1).map((r) => r.nodeId);
        for (const id of before) expect(ids).toContain(id);
    });

    it("does not write the scroll position of a pane at the bottom (the follow flow keeps it there)", () => {
        const { view, setNodes, scroller } = setup(STREAMING_BUFFER_SIZE + 40);
        const viewportPx = 300;
        dispatch(BID, { type: "Scrolled", scrollTop: view()!.totalSize - viewportPx, viewportPx });
        scroller().scrollTop = 123; // where the follow flow has put the scroller: not the slice's position
        setNodes((prev) => prev.slice(10)); // a roll-off above moves every row up
        expect(scroller().scrollTop).toBe(123);
    });

    it("leaves the scroll position alone for an append", () => {
        const { view, setNodes } = setup(STREAMING_BUFFER_SIZE + 40);
        dispatch(BID, { type: "Scrolled", scrollTop: 900, viewportPx: 300 });
        const window = view()!.window;
        setNodes((prev) => [...prev, md(1000), md(1001)]);
        expect(view()!.window.startIndex).toBe(window.startIndex);
    });

    // The reader can be in the turn's tail, which the layout slice has no rows for, and can have jumped there after the
    // page was asked for: the row they are at when it comes in is the one that stays.
    // At the very top nothing scrolled to ask for it ("Show older", a wheel turned up there); it holds there as well.
    it.each([
        ["half past the third row", 250, false],
        ["at the very top", 0, false],
        ["at the very top, below the divider of a day that the page is from too", 0, true],
    ])("keeps the row being read when a page of older rows comes in above it, in the tail too: %s", (_, from, divided) => {
        // The day's divider goes to the day's first row: with the page it is the top row again, and not where it was.
        const day: DocumentNode[] = divided ? [{ type: "day_divider", id: "day-2026-08-10", dayLabel: "Mon, Aug 10, 2026", timestamp: 1 }] : [];
        const { nodes, setNodes, scroller, viewState } = setup(8, (i) => day[i] ?? line(1000 + i));
        const ROW = 100;
        let drawn = nodes(); // what the page has laid out: the old rows until the change is through
        const frames: FrameRequestCallback[] = [];
        vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
        vi.mocked(Element.prototype.getBoundingClientRect).mockImplementation(function (this: Element) {
            const at = drawn.findIndex((n) => n.id === (this as HTMLElement).dataset?.nodeId);
            const top = at < 0 ? 0 : at * ROW - scroller().scrollTop;
            return { top, bottom: top + (at < 0 ? 300 : ROW), height: ROW } as DOMRect;
        });
        viewState.disengageStickToBottom();
        scroller().scrollTop = from;
        dispatch(BID, { type: "Scrolled", scrollTop: from, viewportPx: 300 });
        setNodes((prev) => [...day, ...Array.from({ length: 5 }, (_, i) => line(i)), ...prev.slice(day.length)]);
        drawn = nodes();
        for (let n = 0; n < 6 && frames.length > 0; n++) frames.splice(0).forEach((cb) => cb(0));
        expect(scroller().scrollTop).toBe(from + 5 * ROW);
    });
});
