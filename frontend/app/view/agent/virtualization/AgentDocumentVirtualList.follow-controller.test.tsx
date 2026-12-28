// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The follow state machine wired into the transcript, which it is the only
 * follow code of (SPEC_AGENT_PANE_SCROLL_FOLLOW_STATE_MACHINE_2026_09_24.md
 * §8). Same fake ResizeObserver / rAF / geometry harness as
 * AgentDocumentVirtualList.pin.test.tsx, with the one-way flow pinning.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DocumentNode, DocumentState } from "../../../agent-model/types";
import type { ScrollCommand } from "../hooks/useScrollToNode";
import { AgentDocumentVirtualList } from "./AgentDocumentVirtualList";
import { createAgentViewState } from "./state";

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
/** One ResizeObserver round: every observer watching `el`, in creation order. */
function triggerResize(el: Element): void {
    for (const { callback, targets } of roInstances)
        if (targets.has(el)) callback([{ target: el } as ResizeObserverEntry]);
}

let rafQueue: FrameRequestCallback[] = [];
function flushRaf(): void {
    for (let i = 0; i < 200 && rafQueue.length > 0; i++) {
        const pending = rafQueue;
        rafQueue = [];
        for (const cb of pending) cb(i * 16);
    }
}

interface Geo {
    scrollTop: number;
    scrollHeight: number;
    clientHeight: number;
}

/**
 * Scroller geometry: writes clamp, and a write that moves fires `scroll` like a
 * browser. `scrollHeight` is the content's.
 */
const scrollers = new WeakMap<Element, ReturnType<typeof makeScrollable>>();
function makeScrollable(el: HTMLElement, geo: Geo) {
    let { scrollTop, clientHeight } = geo;
    let content = geo.scrollHeight;
    const sh = (): number => content;
    const clamp = (v: number): number => Math.max(0, Math.min(v, Math.max(0, sh() - clientHeight)));
    const write = (v: number): void => {
        const next = clamp(v);
        if (next === scrollTop) return;
        scrollTop = next;
        el.dispatchEvent(new Event("scroll"));
    };
    Object.defineProperty(el, "scrollTop", { configurable: true, get: () => scrollTop, set: write });
    Object.defineProperty(el, "scrollHeight", { configurable: true, get: sh });
    Object.defineProperty(el, "clientHeight", { configurable: true, get: () => clientHeight });
    el.scrollTo = ((opts?: ScrollToOptions | number) =>
        write(typeof opts === "number" ? opts : (opts?.top ?? scrollTop))) as typeof el.scrollTo;
    const handle = {
        set(g: Partial<Geo>) {
            if (g.scrollHeight !== undefined) content = g.scrollHeight;
            if (g.clientHeight !== undefined) clientHeight = g.clientHeight;
            if (g.scrollTop !== undefined) scrollTop = g.scrollTop;
        },
        get top() {
            return scrollTop;
        },
        get content() {
            return content;
        },
    };
    scrollers.set(el, handle);
    return handle;
}

const emptyDocumentState = (): DocumentState => ({
    collapsedNodes: new Set(),
    pinnedNodes: new Set(),
    heldOpenNodes: new Set(),
    scrollPosition: 0,
    selectedNode: null,
    filter: { showThinking: true } as DocumentState["filter"],
});

const md = (id: string): DocumentNode => ({ type: "markdown", id, content: `text ${id}`, timestamp: 0 });

/** At `px`, or within the 1 px the one-way follower comes to rest at (follower.ts REST_PX). */
function expectAt(top: number, px: number): void {
    expect(top).toBeGreaterThan(px - 1);
    expect(top).toBeLessThanOrEqual(px);
}

let clock = 0;
let info: ReturnType<typeof vi.spyOn>;

beforeEach(() => {
    roInstances = [];
    rafQueue = [];
    clock = 0;
    vi.spyOn(performance, "now").mockImplementation(() => clock);
    vi.stubGlobal("ResizeObserver", FakeResizeObserver);
    vi.stubGlobal("requestAnimationFrame", (cb: FrameRequestCallback) => {
        rafQueue.push(cb);
        return rafQueue.length;
    });
    vi.stubGlobal("cancelAnimationFrame", () => {});
    info = vi.spyOn(console, "info").mockImplementation(() => {});
});

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
    document.getSelection()?.removeAllRanges();
});

/** The `[scroll-follow]` lines logged so far, each joined into one string. */
const followLines = (): string[] =>
    info.mock.calls.filter((c) => c[0] === "[scroll-follow]").map((c) => c.slice(1).join(" "));

function setup(opts: { geo: Geo; hasOlder?: boolean | (() => boolean); loadOlder?: () => Promise<void>; tailPolicy?: "count" }) {
    const [command, setCommand] = createSignal<ScrollCommand | null>(null);
    let pageOlder: (() => boolean) | undefined;
    const [nodes, setNodes] = createSignal<DocumentNode[]>([md("a")]);
    const viewState = createAgentViewState(nodes);
    const [docState] = createSignal(emptyDocumentState());
    const onLoadOlder = vi.fn(opts.loadOlder ?? (() => new Promise<void>(() => {}))); // by default never resolves: one page in flight
    let jump: ((reason?: string) => void) | undefined;
    const utils = render(() => (
        <AgentDocumentVirtualList
            viewState={viewState}
            documentState={docState}
            onToggleCollapse={() => {}}
            onTogglePin={() => {}}
            blockId="abcdef1234567890"
            onLoadOlder={onLoadOlder}
            hasOlderHistory={() => (typeof opts.hasOlder === "function" ? opts.hasOlder() : (opts.hasOlder ?? false))}
            scrollToBottomRef={(fn) => {
                jump = fn;
            }}
            scrollCommand={command}
            tailPolicy={opts.tailPolicy}
            pageOlderRef={(fn) => {
                pageOlder = fn;
            }}
        />
    ));
    const scrollRef = utils.container.querySelector(".agent-document") as HTMLElement;
    const buffer = utils.container.querySelector(".agent-document-streaming-buffer") as HTMLElement;
    const row = document.createElement("div");
    row.textContent = "some transcript text to select";
    buffer.appendChild(row);
    const g = makeScrollable(scrollRef, opts.geo);
    triggerResize(buffer); // first observation: pins
    flushRaf();
    return {
        viewState,
        scrollRef,
        buffer,
        row,
        g,
        onLoadOlder,
        setNodes,
        jump: (r?: string) => jump!(r),
        jumpToTopOf: (nodeId: string, align: "top" | "latest" = "top") => setCommand((c) => ({ nodeId, align, seq: (c?.seq ?? 0) + 1 })),
        pageOlder: () => pageOlder!(),
        /** Content grows: the browser lays it out and runs the ResizeObservers. */
        grow(px: number) {
            g.set({ scrollHeight: g.content + px });
            triggerResize(buffer);
            flushRaf();
        },
        wheel(deltaY: number, target: Element = scrollRef) {
            target.dispatchEvent(new WheelEvent("wheel", { deltaY, bubbles: true }));
        },
        /** The browser scrolls (the gesture's own scroll), then the batch runs. */
        scrollTo(top: number) {
            g.set({ scrollTop: top });
            scrollRef.dispatchEvent(new Event("scroll"));
            flushRaf();
        },
        following: () => viewState.stickToBottom(),
    };
}

describe("follow controller (one-way flow)", () => {
    const geo = { scrollTop: 0, scrollHeight: 1000, clientHeight: 300 };

    it("follows from the first observation", () => {
        const s = setup({ geo });
        expect(s.following()).toBe(true);
        expect(s.g.top).toBe(700);
        s.grow(200);
        expectAt(s.g.top, 900);
    });

    it("a wheel up detaches at once, before any scroll batch, and content then streams in below without moving it", () => {
        const s = setup({ geo });
        s.wheel(-40);
        expect(s.following()).toBe(false); // synchronous: a same-frame pin can't override it
        s.scrollTo(660);
        clock += 1_000;
        s.grow(500);
        s.grow(500);
        expect(s.g.top).toBe(660);
        expect(s.following()).toBe(false);
    });

    it("scrolling back to the bottom follows again; stopping 30 px short doesn't", () => {
        const s = setup({ geo });
        s.wheel(-100);
        s.scrollTo(600);
        clock += 1_000;
        s.wheel(70);
        s.scrollTo(670); // 30 px above the bottom
        expect(s.following()).toBe(false);
        clock += 1_000;
        s.wheel(20);
        s.scrollTo(690); // within REATTACH_PX
        expect(s.following()).toBe(true);
        expect(s.g.top).toBe(700); // and pinned
        clock += 1_000;
        s.grow(300);
        expect(s.g.top).toBe(1000);
    });

    it("a wheel down never detaches", () => {
        const s = setup({ geo });
        s.wheel(100);
        s.scrollTo(700);
        expect(s.following()).toBe(true);
    });

    it("a wheel up in a pane that doesn't overflow yet doesn't detach (it scrolls nothing)", () => {
        const s = setup({ geo: { scrollTop: 0, scrollHeight: 200, clientHeight: 300 } });
        s.wheel(-100);
        expect(s.following()).toBe(true);
        clock += 1_000;
        s.grow(400); // the first overflow follows
        expectAt(s.g.top, 300);
    });

    it("a wheel up over a nested preview box waits for the scroll it relays", () => {
        const s = setup({ geo });
        const box = document.createElement("div");
        box.className = "scroll-handoff-box";
        s.row.appendChild(box);
        s.wheel(-40, box);
        expect(s.following()).toBe(true); // the box may have used it
        s.scrollTo(660); // it relayed: the transcript moved up
        expect(s.following()).toBe(false);
    });

    it("A: a new pane's first small overflow pins near the top and doesn't detach", () => {
        const s = setup({ geo: { scrollTop: 0, scrollHeight: 312, clientHeight: 300 }, hasOlder: true });
        expectAt(s.g.top, 12);
        expect(s.following()).toBe(true);
        s.grow(400);
        expectAt(s.g.top, 412);
        expect(s.following()).toBe(true);
    });

    it("B1: a click on content is not a gesture; a pin minutes later with a big same-frame flush keeps following", () => {
        const s = setup({ geo });
        s.row.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        window.dispatchEvent(new Event("pointerup"));
        clock += 60_000;
        s.g.set({ scrollHeight: 1400 });
        triggerResize(s.buffer);
        s.g.set({ scrollHeight: 2000 }); // a big tool output lands before the batch
        flushRaf();
        expect(s.following()).toBe(true);
    });

    it("B2: a scroll the browser makes on its own never detaches; the next resize pins back", () => {
        const s = setup({ geo });
        s.scrollTo(150); // anchoring / clamp, no gesture
        expect(s.following()).toBe(true);
        s.grow(100);
        expect(s.g.top).toBe(800);
    });

    it("B3: a pointer whose release was never seen lets go on the next move with no button, so a scroll the browser makes is not the user's", () => {
        const s = setup({ geo });
        s.row.dispatchEvent(new Event("pointerdown", { bubbles: true })); // the button came up over another window: no pointerup here
        s.scrollTo(150);
        expect(s.following()).toBe(false); // while it is held, a scroll counts as the user's (a selection drag autoscrolling)
        s.jump("test");
        document.dispatchEvent(new MouseEvent("pointermove", { buttons: 0 }));
        s.scrollTo(100);
        expect(s.following()).toBe(true);
    });

    it("B4: a blur or the page hiding lets go of a held pointer", () => {
        const s = setup({ geo });
        s.row.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        window.dispatchEvent(new Event("blur"));
        s.scrollTo(150);
        expect(s.following()).toBe(true);
    });

    it("B4b: an element losing focus is not the window blurring: a press on the transcript while the composer has focus keeps its drag", () => {
        const s = setup({ geo });
        const composer = document.createElement("textarea");
        document.body.appendChild(composer);
        s.row.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        composer.dispatchEvent(new Event("blur")); // the press moved focus: the textarea's blur reaches the capturing window listener
        const range = document.createRange();
        range.setStart(s.row.firstChild!, 0);
        range.setEnd(s.row.firstChild!, 4);
        document.getSelection()!.addRange(range);
        document.dispatchEvent(new Event("selectionchange"));
        expect(s.following()).toBe(false); // the selection drag still detaches
        composer.remove();
    });

    it("B4c: the page becoming visible again is not a release", () => {
        const s = setup({ geo });
        s.row.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        document.dispatchEvent(new Event("visibilitychange")); // visible: jsdom's state
        s.scrollTo(150);
        expect(s.following()).toBe(false); // still held, so the scroll is the user's
    });

    it("B5: a sideways wheel (a wide table) is not a gesture, so a scroll the browser makes just after it is not the user's", () => {
        const s = setup({ geo });
        s.scrollRef.dispatchEvent(new WheelEvent("wheel", { deltaX: 60, deltaY: 0, bubbles: true }));
        s.scrollTo(150);
        expect(s.following()).toBe(true);
    });

    it("pages only from a user scroll near the top, once detached", () => {
        const s = setup({ geo, hasOlder: true });
        s.scrollTo(10); // browser-made: nothing
        expect(s.onLoadOlder).not.toHaveBeenCalled();
        s.grow(0);
        s.wheel(-700);
        s.scrollTo(10);
        expect(s.following()).toBe(false);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
        clock += 1_000;
        s.wheel(-5);
        s.scrollTo(5); // the page is still loading: no second request
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
    });

    /** Row `id` sits at `px` in the transcript. */
    const place = (s: ReturnType<typeof setup>, id: string, px: number) =>
        Object.defineProperty(s.scrollRef.querySelector(`[data-node-id="${id}"]`)!, "offsetTop", { configurable: true, get: () => px });
    const scrolledNearTopWhileLoading = () => {
        let land = () => {};
        const s = setup({ geo, hasOlder: true, loadOlder: () => new Promise<void>((r) => (land = r)), tailPolicy: "count" });
        s.grow(0);
        s.wheel(-700);
        s.scrollTo(10);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
        return {
            s,
            /** The page comes in: 500 px of older rows above the one that was there. */
            land: async () => {
                s.setNodes([md("old"), md("a")]);
                s.g.set({ scrollHeight: 1500 });
                place(s, "old", 200);
                place(s, "a", 500);
                land();
                await Promise.resolve();
                await Promise.resolve();
            },
        };
    };

    // The page asked for by Up, or read ahead of it, is to go unnoticed by a reader who has moved on; so is one that failed.
    it.each([
        ["comes in", true],
        ["fails", false],
    ])("leaves a reader who scrolled on while a page was read for Up where they are when it %s", async (_, comes) => {
        let land = () => {};
        const s = setup({ geo, hasOlder: true, loadOlder: () => new Promise<void>((r) => (land = r)), tailPolicy: "count" });
        s.grow(0);
        s.wheel(-300);
        s.scrollTo(400);
        expect(s.pageOlder()).toBe(true);
        clock += 1_000;
        s.wheel(150);
        s.scrollTo(550);
        if (comes) {
            s.setNodes([md("old"), md("a")]);
            s.g.set({ scrollHeight: 1500 });
            place(s, "old", 200);
            place(s, "a", 500);
        }
        land(); // a read that failed ends the same way, with nothing new
        await Promise.resolve();
        await Promise.resolve();
        flushRaf();
        expect(s.g.top).toBe(550);
    });

    /** Scrolled up in 1000 px of rows, then a jump to the newest message, whose row begins at `px`. */
    const jumpedToLatest = (px: number, align?: "top") => {
        const s = setup({ geo, tailPolicy: "count" });
        s.setNodes([md("a"), md("newest")]);
        s.grow(0);
        s.wheel(-700);
        s.scrollTo(10);
        clock += 1_000; // the wheel is over
        place(s, "newest", px);
        s.jumpToTopOf("newest", align ?? "latest");
        expect(s.following()).toBe(false);
        flushRaf();
        return s;
    };

    it("follows again after a jump to the newest message that brings the end into view, also as the answer grows", () => {
        const s = jumpedToLatest(850);
        expect([s.g.top, s.following()]).toEqual([700, true]);
        s.grow(500);
        expect(s.following()).toBe(true);
        expectAt(s.g.top, 1200);
    });

    it("stays on the newest message when what follows it is longer than the view", () => {
        const s = jumpedToLatest(600);
        expect([s.g.top, s.following()]).toEqual([600, false]);
        s.grow(500);
        expect([s.g.top, s.following()]).toEqual([600, false]);
    });

    it("stays on any other message with the end in view", () => {
        const s = jumpedToLatest(850, "top");
        expect([s.g.top, s.following()]).toEqual([700, false]);
    });

    it("leaves a jump made as that page came in where it landed", async () => {
        const { s, land } = scrolledNearTopWhileLoading();
        await land();
        s.jumpToTopOf("old"); // Up was waiting for this page
        expect(s.g.top).toBe(200);
        flushRaf();
        expect(s.g.top).toBe(200);
    });

    it("shows no new activity for older rows coming in above, and does for what arrives below them", async () => {
        const { s, land } = scrolledNearTopWhileLoading();
        await land();
        s.grow(0); // the page's rows are laid out: 500 px more, all above
        expect(s.g.content).toBe(1500);
        expect(s.viewState.newActivity()).toBe(false);
        place(s, "a", 528); // a row of the page is measured a little taller
        s.grow(28);
        expect(s.viewState.newActivity()).toBe(false);
        s.setNodes((prev) => [...prev, md("b")]);
        s.grow(60);
        expect(s.viewState.newActivity()).toBe(true);
    });

    it("still goes by the height when the newest row the reader saw is gone", async () => {
        const { s, land } = scrolledNearTopWhileLoading();
        await land();
        s.grow(0);
        s.setNodes([md("old"), md("c")]);
        s.grow(0);
        expect(s.viewState.newActivity()).toBe(false);
        s.grow(60);
        expect(s.viewState.newActivity()).toBe(true);
    });

    it("pages for its parent one page at a time, and says so when it is busy", () => {
        const s = setup({ geo, hasOlder: true });
        expect(s.pageOlder()).toBe(true);
        expect(s.following()).toBe(true); // a pane at the bottom stays there
        expect(s.pageOlder()).toBe(false);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
    });

    it("never pages without older history", () => {
        const s = setup({ geo, hasOlder: false });
        s.wheel(-700);
        s.scrollTo(0);
        expect(s.onLoadOlder).not.toHaveBeenCalled();
    });

    it("a scrollbar drag up detaches, as the scrollbar's", () => {
        const s = setup({ geo });
        s.scrollRef.dispatchEvent(new Event("pointerdown")); // on the scroller itself: its scrollbar
        clock += 2_000; // a slow drag: the held pointer keeps it the user's
        s.scrollTo(400);
        window.dispatchEvent(new Event("pointerup"));
        expect(s.following()).toBe(false);
        expect(followLines()).toContain("pane=abcdef1 following→detached cause=user-scroll:scrollbar gap=300px input=scrollbar");
    });

    it("a text-selection drag in the transcript detaches", () => {
        const s = setup({ geo });
        s.row.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        const range = document.createRange();
        range.setStart(s.row.firstChild!, 0);
        range.setEnd(s.row.firstChild!, 4);
        document.getSelection()!.addRange(range);
        document.dispatchEvent(new Event("selectionchange"));
        window.dispatchEvent(new Event("pointerup"));
        expect(s.following()).toBe(false);
        expect(followLines()).toContain("pane=abcdef1 following→detached cause=user-escape:selection gap=0px");
    });

    it("scroll keys count only for this transcript", () => {
        const s = setup({ geo });
        const ta = document.createElement("textarea");
        document.body.appendChild(ta);
        ta.dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }));
        expect(s.following()).toBe(true); // typing in an editor
        const elsewhere = document.createElement("div");
        document.body.appendChild(elsewhere);
        elsewhere.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }));
        expect(s.following()).toBe(true); // the last press was in another pane
        s.row.dispatchEvent(new Event("pointerdown", { bubbles: true }));
        window.dispatchEvent(new Event("pointerup"));
        document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "End", bubbles: true }));
        expect(s.following()).toBe(true); // down keys never escape
        document.body.dispatchEvent(new KeyboardEvent("keydown", { key: "PageUp", bubbles: true }));
        expect(s.following()).toBe(false);
        ta.remove();
        elsewhere.remove();
    });

    it("a jump to bottom (send) follows again and pins, logging its reason", () => {
        const s = setup({ geo });
        s.wheel(-300);
        s.scrollTo(400);
        clock += 1_000;
        s.g.set({ scrollHeight: 1500 });
        s.jump("sent");
        expect(s.following()).toBe(true);
        expect(s.g.top).toBe(1200);
        expect(followLines().slice(-1)).toEqual(["pane=abcdef1 detached→following cause=jump-to-bottom:sent"]);
    });

    it("hidden suspends and shown restores, pinning a following pane", () => {
        const s = setup({ geo });
        s.g.set({ clientHeight: 0 });
        triggerResize(s.scrollRef);
        s.scrollTo(0); // a hidden pane's scrollTop reset
        s.g.set({ clientHeight: 300, scrollHeight: 1200 });
        triggerResize(s.scrollRef);
        flushRaf();
        expect(s.following()).toBe(true);
        expect(s.g.top).toBe(900);
        expect(followLines()).toEqual(
            expect.arrayContaining([
                "pane=abcdef1 following→suspended cause=zero-size via=viewport ch=0 sh=1000 top=700",
                "pane=abcdef1 suspended→following cause=sized via=viewport ch=300 sh=1200 top=900",
            ])
        );
    });

    it("/clear follows the new conversation", () => {
        const s = setup({ geo });
        s.wheel(-300);
        s.scrollTo(400);
        expect(s.following()).toBe(false);
        s.setNodes([]);
        expect(s.following()).toBe(true);
        expect(followLines().slice(-1)).toEqual(["pane=abcdef1 detached→following cause=reset"]);
    });

    it("every transition logs exactly one line with its cause (I4)", () => {
        const s = setup({ geo });
        s.wheel(-200);
        s.scrollTo(500);
        clock += 1_000;
        s.wheel(200);
        s.scrollTo(700);
        expect(followLines()).toEqual([
            "pane=abcdef1 mount following",
            "pane=abcdef1 following→detached cause=user-escape:wheel-up gap=0px",
            "pane=abcdef1 detached→following cause=user-scroll-to-bottom gap=0px",
        ]);
        expect(s.scrollRef.dataset.followState).toBe("following");
    });
});

describe("a pane too short to scroll fills itself from older history", () => {
    const short = { scrollTop: 0, scrollHeight: 312, clientHeight: 300 };
    /** Lets a page resolve and the frame that follows it run, `n` times. */
    async function settle(n = 30): Promise<void> {
        for (let i = 0; i < n; i++) {
            await Promise.resolve();
            flushRaf();
        }
    }

    it("loads a page on open, with no scroll to ask for it", () => {
        const s = setup({ geo: short, hasOlder: true });
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
        expect(s.following()).toBe(true);
    });

    it("loads nothing once the content is two viewports tall, or without older history", () => {
        expect(setup({ geo: { ...short, scrollHeight: 600 }, hasOlder: true }).onLoadOlder).not.toHaveBeenCalled();
        cleanup();
        expect(setup({ geo: short, hasOlder: false }).onLoadOlder).not.toHaveBeenCalled();
        cleanup();
        expect(setup({ geo: { ...short, scrollHeight: 599 }, hasOlder: true }).onLoadOlder).toHaveBeenCalledTimes(1);
    });

    it("asks again once the first screen has painted and history turns out to be there", () => {
        const [older, setOlder] = createSignal(false);
        const s = setup({ geo: short, hasOlder: older });
        expect(s.onLoadOlder).not.toHaveBeenCalled();
        setOlder(true);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
    });

    it("keeps loading pages while the content stays short, and stops when it is tall enough", async () => {
        let pages = 0;
        const s = setup({
            geo: short,
            hasOlder: true,
            loadOlder: async () => {
                pages++;
                // The page lands above the rows: the content grows and the browser reports it.
                const el = document.querySelector(".agent-document")!;
                const g = scrollers.get(el)!;
                g.set({ scrollHeight: g.content + 100 });
                triggerResize(el.querySelector(".agent-document-streaming-buffer")!);
            },
        });
        await settle();
        expect(pages).toBe(3); // 312 -> 412 -> 512 -> 612, which is past two viewports
        expect(s.following()).toBe(true);
    });

    it("stops when the history runs out", async () => {
        let left = 2;
        const s = setup({
            geo: short,
            hasOlder: () => left > 0,
            loadOlder: async () => {
                left--;
            },
        });
        await settle();
        expect(s.onLoadOlder).toHaveBeenCalledTimes(2);
    });

    it("gives up after 8 pages that add no height, and offers to load more", async () => {
        const s = setup({ geo: short, hasOlder: true, loadOlder: async () => {} });
        await settle(60);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(8);
        expect(s.scrollRef.querySelector(".agent-load-earlier button")?.textContent).toBe("Load earlier messages");
    });

    it("stays at the bottom when the offer takes its room", async () => {
        const s = setup({ geo: short, hasOlder: true, loadOlder: async () => {} });
        await settle(60);
        expect(s.scrollRef.querySelector(".agent-load-earlier")).not.toBeNull();
        // The box's height joins the content's, with no size observation to say so.
        s.g.set({ scrollHeight: 342 });
        await new Promise((resolve) => setTimeout(resolve, 400));
        flushRaf();
        expectAt(s.g.top, 42);
    });

    it("the button starts another pass; a taller viewport or enough content ends the offer", async () => {
        const s = setup({ geo: short, hasOlder: true, loadOlder: async () => {} });
        await settle(60);
        const button = () => s.scrollRef.querySelector<HTMLButtonElement>(".agent-load-earlier button");
        button()!.click();
        await settle(60);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(17); // the click's page, then 8 more
        expect(button()).not.toBeNull();

        s.g.set({ clientHeight: 400 });
        triggerResize(s.scrollRef);
        flushRaf();
        expect(button()).toBeNull(); // a new pass has started
        await settle(60);
        expect(button()).not.toBeNull();

        s.g.set({ scrollHeight: 900 });
        triggerResize(s.buffer);
        flushRaf();
        expect(button()).toBeNull();
    });

    const scrolledUp = async (opts: Parameters<typeof setup>[0]) => {
        const s = setup(opts);
        await settle(60);
        s.wheel(-300);
        s.scrollTo(100);
        expect(s.following()).toBe(false);
        return s;
    };

    it("stays offered, as part of what scrolls, while the reader is away from the bottom", async () => {
        const s = await scrolledUp({ geo: { ...short, scrollHeight: 500 }, hasOlder: true, loadOlder: async () => {} });
        expect(s.scrollRef.querySelector(".agent-load-earlier button")).not.toBeNull();
    });

    it("keeps a scrolled-up reader's place when they click it", async () => {
        const s = await scrolledUp({ geo: { ...short, scrollHeight: 500 }, hasOlder: true, loadOlder: async () => {} });
        const before = s.onLoadOlder.mock.calls.length;
        s.onLoadOlder.mockImplementation(() => new Promise<void>(() => {})); // still loading
        s.scrollRef.querySelector<HTMLButtonElement>(".agent-load-earlier button")!.click();
        expect(s.onLoadOlder.mock.calls.length).toBe(before + 1);
        expect(s.following()).toBe(false);
    });

    it("goes once no older history is left", async () => {
        const [older, setOlder] = createSignal(true);
        const s = setup({ geo: short, hasOlder: older, loadOlder: async () => {} });
        await settle(60);
        expect(s.scrollRef.querySelector(".agent-load-earlier")).not.toBeNull();
        setOlder(false);
        expect(s.scrollRef.querySelector(".agent-load-earlier")).toBeNull();
    });

    it("asks for no page after the list is gone", async () => {
        let release: () => void = () => {};
        const s = setup({ geo: short, hasOlder: true, loadOlder: () => new Promise<void>((r) => (release = r)) });
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
        cleanup();
        release();
        await settle(60);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(1);
    });

    it("a page request that throws doesn't block the pane's paging", async () => {
        const s = setup({
            geo: short,
            hasOlder: true,
            loadOlder: () => {
                throw new Error("boom");
            },
        });
        await settle(60);
        expect(s.onLoadOlder).toHaveBeenCalledTimes(8); // each failure clears the flag; the pass's cap ends it
    });

    it("never pages a pane the reader has scrolled away from", () => {
        const s = setup({ geo: { scrollTop: 0, scrollHeight: 1000, clientHeight: 300 }, hasOlder: true });
        s.wheel(-700);
        s.scrollTo(400);
        expect(s.following()).toBe(false);
        s.g.set({ scrollHeight: 500 }); // the content shrank below two viewports while detached
        triggerResize(s.buffer);
        flushRaf();
        expect(s.onLoadOlder).not.toHaveBeenCalled();
    });
});
