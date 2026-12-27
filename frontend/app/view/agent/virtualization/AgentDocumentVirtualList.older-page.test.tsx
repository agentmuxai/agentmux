// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A page of older messages comes in above the reader: the row they are at stays where it is, whoever asked for the page
 * and whatever the page brings. The live pane and Agent History show the same list, so this holds for both. jsdom has
 * no layout, so it is played: a row of the virtualized head is where the layout store puts it, on an estimate until it
 * has been drawn for a frame and is measured; the tail's rows follow, and every row is ROW px tall when measured.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { registerPane, unregisterPane } from "@/app/store/agent-pane-layout-store";
import type { LayoutView } from "@/app/store/agent-pane-layout/reducer";
import type { DocumentNode, DocumentState } from "../../../agent-model/types";
import type { ScrollCommand } from "../hooks/useScrollToNode";
import { AgentDocumentVirtualList } from "./AgentDocumentVirtualList";
import { createAgentViewState } from "./state";

const BID = "blk-older-page";
const ROW = 100;
const VIEW = 300;
let frames: FrameRequestCallback[] = [];
/** What the ResizeObservers have to say, right after a frame's callbacks and before it is painted. */
let sizes: (() => void)[] = [];

beforeEach(() => {
    [frames, sizes] = [[], []];
    vi.stubGlobal("ResizeObserver", class {
        private seen = new Set<Element>();
        constructor(private changed: (entries: { target: Element }[]) => void) {}
        observe(el: Element) {
            this.seen.add(el);
            sizes.push(() => this.seen.has(el) && this.changed([{ target: el }]));
        }
        unobserve(el: Element) {
            this.seen.delete(el);
        }
        disconnect() {
            this.seen.clear();
        }
    });
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => frames.push(cb));
    vi.stubGlobal("cancelAnimationFrame", (n: number) => (frames[n - 1] = () => {}));
    vi.spyOn(console, "info").mockImplementation(() => {});
});
afterEach(() => {
    cleanup();
    unregisterPane(BID);
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const said = (line: number): DocumentNode => ({ type: "markdown", id: `node_g1_L${line}_0`, content: `text ${line}`, timestamp: line });
/** A tool row's id is the provider's and says no line. */
const tool = (n: number): DocumentNode =>
    ({ type: "tool", id: `toolu_${n}`, tool: "Read", params: {}, status: "success", collapsed: true, summary: `Read ${n}`, timestamp: n }) as DocumentNode;
/** A row that is estimated much taller than it is. */
const long = (line: number): DocumentNode => ({ ...said(line), content: "a long text ".repeat(300) }) as DocumentNode;
const day = (date: string): DocumentNode => ({ type: "day_divider", id: `day-${date}`, dayLabel: date, timestamp: 1 });
const link: DocumentNode = { type: "history_link", id: "history-link" };
const note: DocumentNode = { type: "resume_preflight", id: "resume-preflight", pending: true, steps: [] };
const run = (ids: string[], open: boolean): DocumentNode => ({ type: "hidden_run", id: `hidden:${ids[0]}`, hiddenIds: ids, open, counts: [], failed: 0 }) as DocumentNode;
const many = (count: number, from: number, make = said): DocumentNode[] => Array.from({ length: count }, (_, i) => make(from + i));

const documentState = (): DocumentState => ({
    collapsedNodes: new Set(), pinnedNodes: new Set(), heldOpenNodes: new Set(), scrollPosition: 0, selectedNode: null,
    filter: { showThinking: true } as DocumentState["filter"],
});

function setup(rows: DocumentNode[], tailPolicy: "count" | "turn" = "count") {
    const [view, setView] = createSignal<LayoutView | undefined>(undefined);
    registerPane(BID, { layout: setView, zoom: () => {} });
    const [nodes, setNodes] = createSignal<DocumentNode[]>(rows);
    const [command, setCommand] = createSignal<ScrollCommand | null>(null);
    const viewState = createAgentViewState(nodes);
    let changing = false; // the rows are being changed: no layout until that is through
    let drawn = rows; // what the page has laid out: the old rows until a change is through
    let land = () => {};
    let pageOlder: (() => boolean) | undefined;
    const onLoadOlder = vi.fn(() => new Promise<void>((r) => (land = r)));
    const { container } = render(() => (
        <AgentDocumentVirtualList
            blockId={BID} viewState={viewState} documentState={documentState} layoutView={view} zoomFactor={() => 1} tailPolicy={tailPolicy}
            onToggleCollapse={() => {}} onTogglePin={() => {}} onLoadOlder={onLoadOlder} hasOlderHistory={() => true}
            pageOlderRef={(fn) => (pageOlder = fn)} scrollCommand={command}
        />
    ));
    const el = container.querySelector(".agent-document") as HTMLElement;
    let top = 0;
    /** Where row `id` starts in the content; null when there is no such row. */
    const startOf = (id: string | undefined): number | null => {
        const head = view()?.rows ?? [];
        const row = head.find((r) => r.nodeId === id);
        if (row) return row.start;
        const at = drawn.findIndex((n) => n.id === id);
        return at < 0 ? null : (view()?.totalSize ?? 0) + (at - head.length) * ROW;
    };
    const height = () => (view()?.totalSize ?? 0) + (drawn.length - (view()?.rows.length ?? 0)) * ROW;
    /** The event of a scroll comes at the start of the next frame. */
    const scrollTo = (to: number) => {
        const before = top;
        top = Math.max(0, Math.min(to, height() - VIEW));
        if (top !== before) frames.push(() => el.dispatchEvent(new Event("scroll")));
    };
    Object.defineProperties(el, {
        clientHeight: { configurable: true, get: () => VIEW },
        scrollHeight: { configurable: true, get: height },
        // Content that got shorter leaves the scroll position no farther than its end.
        scrollTop: { configurable: true, get: () => (changing ? top : (top = Math.max(0, Math.min(top, height() - VIEW)))), set: scrollTo },
    });
    vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
        const start = startOf((this as HTMLElement).dataset?.nodeId);
        const [y, h] = start === null ? [0, this === el ? VIEW : 0] : [start - el.scrollTop, ROW];
        return { x: 0, y, top: y, left: 0, right: 400, width: 400, bottom: y + h, height: h } as DOMRect;
    });
    vi.spyOn(HTMLElement.prototype, "offsetTop", "get").mockImplementation(function (this: HTMLElement) {
        return startOf(this.dataset?.nodeId) ?? 0;
    });
    const painted = new Map<string, (number | null)[]>();
    let runs: number[] = []; // how far the browser goes on scrolling at the start of each of the next frames
    const flush = () => {
        for (let n = 0; n < 30 && frames.length + sizes.length + runs.length > 0; n++) {
            const by = runs.shift();
            if (by) {
                top = Math.max(0, Math.min(top + by, height() - VIEW));
                el.dispatchEvent(new Event("scroll"));
            }
            frames.splice(0).forEach((cb) => cb(0));
            for (let i = 0; i < 9 && sizes.length > 0; i++) sizes.splice(0).forEach((say) => say());
            for (const [id, tops] of painted) tops.push(el.querySelector(`[data-node-id="${id}"]`) ? Math.round(startOf(id)! - el.scrollTop) : null);
        }
    };
    const s = {
        el, onLoadOlder, viewState, flush,
        /** The reader wheels to `to`. */
        wheelTo(to: number) {
            el.dispatchEvent(new WheelEvent("wheel", { deltaY: to - top || -1, bubbles: true }));
            el.scrollTop = to;
            el.dispatchEvent(new Event("scroll"));
            flush();
        },
        /** The reader's last wheel or touch; the browser scrolls on for some frames with no further event. */
        runsOn(input: "wheel" | "touch", by: number[]) {
            if (input === "wheel") el.dispatchEvent(new WheelEvent("wheel", { deltaY: by[0], bubbles: true }));
            else for (const type of ["touchstart", "touchmove", "touchend"]) el.dispatchEvent(new Event(type, { bubbles: true }));
            runs = by;
        },
        jumpTo: (nodeId: string) => setCommand((c) => ({ nodeId, align: "top", seq: (c?.seq ?? 0) + 1 })),
        pageOlder: () => pageOlder!(),
        /** Where the top of row `id` is, from the top of the pane. */
        topOf: (id: string) => startOf(id)! - el.scrollTop,
        /** From here on, where each painted frame shows the top of row `id`; null for a frame without the row. */
        paintsOf: (id: string) => {
            painted.set(id, []);
            return painted.get(id)!;
        },
        /** The first row on screen that is a message of the conversation, and is one of `next` too. */
        reads: (next = drawn) =>
            drawn.find((n) => (n.type === "markdown" || n.type === "tool") && next.some((m) => m.id === n.id) && startOf(n.id)! + ROW > top + 1)!.id,
        /** The rows change to `next`; then the read that brought them ends. */
        async lands(next: DocumentNode[] | null, meanwhile = () => {}) {
            if (next) {
                changing = true;
                setNodes(next);
                drawn = next;
                changing = false;
            }
            meanwhile();
            land();
            await Promise.resolve();
            await Promise.resolve();
            flush();
        },
    };
    flush();
    return s;
}
type List = ReturnType<typeof setup>;

/** Who asks for the page, with the reader at `from`. */
const ASKS: Record<string, { from: number; ask: (s: List) => void }> = {
    "a wheel near the top": { from: 40, ask: () => {} }, // the scroll there asks for it
    "Up, through the list": { from: 250, ask: (s) => expect(s.pageOlder()).toBe(true) },
    // "Show older" and a wheel at the very top in History, and the page read ahead of Up in the live pane.
    "the view itself, at the very top": { from: 0, ask: () => {} },
    "the view itself, further down": { from: 250, ask: () => {} },
};
const D = "2026-08-10";
/** The rows before the page, and with it. `own`: the conversation's rows that were there. */
const PAGES: Record<string, (own: DocumentNode[]) => [DocumentNode[], DocumentNode[]]> = {
    "without dates": (own) => [own, [...many(20, 1), ...own]],
    "of the same day": (own) => [[day(D), ...own], [day(D), ...many(20, 1), ...own]],
    "of the day before": (own) => [[day(D), ...own], [day("2026-08-09"), ...many(20, 1), day(D), ...own]],
    "of tool calls only": (own) => [[day(D), ...own], [day(D), ...many(20, 1, tool), ...own]],
    "of rows that are shorter than estimated": (own) => [[day(D), ...own], [day(D), ...many(20, 1, long), ...own]],
    // The oldest row was the end of a longer text: read whole, it has the id of the line it really starts at.
    "that completes the oldest row": (own) => [[day(D), ...own], [day(D), ...many(20, 1), said(990), ...own.slice(1)]],
    "below the link to Agent History": (own) => [[link, ...own], [link, ...many(20, 1), ...own]],
    "below the note on what a restart continues": (own) => [[note, link, ...own], [note, link, ...many(20, 1), ...own]],
};
const SIZES = { "a short conversation": 8, "a long one": 90 };

describe.each(Object.entries(SIZES))("a page of older rows, %s", (_size, count) => {
    describe.each(Object.keys(ASKS))("asked for by %s", (who) => {
        const start = (rows: DocumentNode[]) => {
            const s = setup(rows);
            s.viewState.disengageStickToBottom();
            s.wheelTo(ASKS[who].from);
            ASKS[who].ask(s);
            return s;
        };

        it.each(Object.keys(PAGES))("%s: the row being read stays", async (page) => {
            const [before, after] = PAGES[page](many(count, 1000));
            const s = start(before);
            const [row, at] = [s.reads(after), s.topOf(s.reads(after))];
            const paints = s.paintsOf(row);
            await s.lands(after);
            expect([...new Set(paints)]).toEqual([Math.round(at)]); // on every frame, not only in the end
        });

        it("in a conversation with nothing but tool rows on screen", async () => {
            const own = many(count, 1000, tool);
            const s = start([day(D), ...own]);
            const [row, at] = [s.reads(), s.topOf(s.reads())];
            const paints = s.paintsOf(row);
            await s.lands([day(D), ...many(20, 1, tool), ...own]);
            expect([...new Set(paints)]).toEqual([Math.round(at)]);
        });

        it("that fails: nothing moves, also when the reader scrolled on", async () => {
            const own = [day(D), ...many(count, 1000)];
            const s = start(own);
            const at = s.el.scrollTop;
            await s.lands(null);
            expect(s.el.scrollTop).toBe(at);
            ASKS[who].ask(s);
            s.wheelTo(at + 170);
            await s.lands(null);
            expect(s.el.scrollTop).toBe(at + 170);
        });

        it("the reader scrolls on during the read: the row they are at then stays", async () => {
            const [before, after] = PAGES["of the same day"](many(count, 1000));
            const s = start(before);
            s.wheelTo(ASKS[who].from + 170);
            const [row, at] = [s.reads(), s.topOf(s.reads())];
            const paints = s.paintsOf(row);
            await s.lands(after);
            expect([...new Set(paints)]).toEqual([Math.round(at)]);
        });

        it("the reader is scrolling as it lands: they go on from where they were", async () => {
            const [before, after] = PAGES["of the same day"](many(count, 1000));
            const s = start(before);
            const [row, at] = [s.reads(), s.topOf(s.reads())];
            await s.lands(after, () => {
                s.el.dispatchEvent(new WheelEvent("wheel", { deltaY: 30, bubbles: true }));
                s.el.scrollTop += 30;
            });
            expect(s.topOf(row)).toBeCloseTo(at - 30, 0);
        });

        it.each(["wheel", "touch"] as const)("the scroll of a %s before it landed is still running: the row goes along, evenly", async (input) => {
            const [before, after] = PAGES["of the same day"](many(count, 1000));
            const s = start(before);
            const [row, at] = [s.reads(), s.topOf(s.reads())];
            const by = ASKS[who].from > 0 ? -15 : 15; // at the very top there is no way up yet as the first frame begins
            const paints = s.paintsOf(row);
            s.runsOn(input, Array<number>(8).fill(by));
            await s.lands(after);
            expect(paints.slice(0, 8)).toEqual(Array.from({ length: 8 }, (_, i) => Math.round(at) - by * (i + 1)));
            expect([...new Set(paints.slice(8))]).toEqual(paints.length > 8 ? [Math.round(at) - by * 8] : []);
        });

        it("a jump is still landing as it comes in: the jump lands", async () => {
            const [before, after] = PAGES["of the same day"](many(count, 1000));
            const s = start(before);
            s.jumpTo("node_g1_L1003_0"); // written, and not yet settled
            const paints = s.paintsOf("node_g1_L1003_0");
            await s.lands(after);
            expect(s.topOf("node_g1_L1003_0")).toBeCloseTo(0, 0);
            expect(new Set(paints).size).toBe(1);
        });

        it("the reader jumps during the read, or as it lands: the jump stays", async () => {
            const [before, after] = PAGES["of the same day"](many(count, 1000));
            const s = start(before);
            s.jumpTo("node_g1_L1004_0");
            s.flush();
            const at = s.topOf("node_g1_L1004_0");
            const paints = s.paintsOf("node_g1_L1004_0");
            await s.lands(after);
            expect([...new Set(paints)]).toEqual([Math.round(at)]);

            cleanup();
            unregisterPane(BID);
            const other = start(before);
            await other.lands(after, () => other.jumpTo("node_g1_L3_0"));
            expect(Math.abs(other.topOf("node_g1_L3_0"))).toBeLessThanOrEqual(ROW);
        });
    });

    it("a pane that follows the bottom is not held", async () => {
        const [before, after] = PAGES["of the same day"](many(count, 1000));
        const s = setup(before);
        s.el.scrollTop = s.el.scrollHeight;
        const at = s.el.scrollTop;
        await s.lands(after);
        expect(s.viewState.stickToBottom()).toBe(true);
        expect(s.el.scrollTop).toBeGreaterThanOrEqual(at);
    });

    it("a pane back at the bottom goes on showing the rows above the last turn", async () => {
        const last: DocumentNode = { type: "user_message", id: "user_g1_L2000_0", message: "the last question", timestamp: 2000 } as DocumentNode;
        const own = [...many(count, 1000), last, said(2001)];
        const s = setup([day(D), ...own], "turn");
        s.el.scrollTop = s.el.scrollHeight;
        s.el.dispatchEvent(new Event("scroll"));
        s.flush();
        const [row, at] = [s.reads(), s.topOf(s.reads())];
        expect(row).toBe(own[count - 1].id); // of the virtualized head, not of the tail
        const paints = s.paintsOf(row);
        await s.lands([day(D), ...many(20, 1), ...own]);
        expect(s.viewState.stickToBottom()).toBe(true);
        expect([...new Set(paints)]).toEqual([Math.round(at)]);
    });

    it("a reader close to the end keeps their row when the page is shorter than estimated and the content ends sooner", async () => {
        const last: DocumentNode = { type: "user_message", id: "user_g1_L2000_0", message: "the last question", timestamp: 2000 } as DocumentNode;
        const own = [...many(4, 1000), last, said(2001)];
        const s = setup([day(D), ...own], "turn");
        s.viewState.disengageStickToBottom();
        s.wheelTo(s.el.scrollHeight - VIEW - 120);
        const [row, at] = [s.reads(), s.topOf(s.reads())];
        const paints = s.paintsOf(row);
        await s.lands([day(D), ...many(3, 1, long), ...own]);
        expect([...new Set(paints)]).toEqual([Math.round(at)]);
    });

    it("a run of hidden rows that opens at the top is no page: its rows open below its place", async () => {
        const hidden = many(5, 900, tool);
        const own = many(count, 1000);
        const ids = hidden.map((n) => n.id);
        const s = setup([run(ids, false), ...own]);
        s.viewState.disengageStickToBottom();
        s.wheelTo(0);
        await s.lands([run(ids, true), ...hidden, ...own]);
        expect(s.topOf(run(ids, true).id)).toBeCloseTo(0, 0);
    });
});
