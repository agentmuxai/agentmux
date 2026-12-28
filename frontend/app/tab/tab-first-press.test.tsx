// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** macOS: the host hears where the window's tabs are, so that a first press on one reaches a page that is not in front. */

import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    mac: true,
    setTabAreas: vi.fn((_label: string, _areas: unknown) => Promise.resolve()),
    setModalOpen: (_on: boolean) => {},
}));

vi.mock("@/util/platformutil", async (original) => ({ ...(await original<object>()), isMacOS: () => h.mac }));
vi.mock("@/store/global", async () => {
    const { createSignal: signal } = await import("solid-js");
    const [modalOpen, setModalOpen] = signal(false);
    h.setModalOpen = setModalOpen;
    return { getApi: () => ({ windows: { setTabAreas: h.setTabAreas } }), modalOpen };
});

import { Modal, PaneModalScope } from "@/app/element/modal";
import { useFirstPressOnTabs } from "./tab-first-press";
import { tabWrapperRefs } from "./tabbar-dnd";

type Box = [left: number, top: number, width: number, height: number];

const placed = ([left, top, width, height]: Box) => ({ left, top, width, height, right: left + width, bottom: top + height }) as DOMRect;

/** The strip and its tabs, where the test puts them. */
let strip: Box;
let boxes: Record<string, Box>;
/** The close buttons that have a place, by tab. */
let closes: Record<string, Box>;
let stripEl: HTMLDivElement;
const [tabIds, setTabIds] = createSignal<string[]>([]);

function Strip() {
    useFirstPressOnTabs(() => stripEl, tabIds);
    return (
        <div ref={(el) => ((stripEl = el), (el.getBoundingClientRect = () => placed(strip)))}>
            {tabIds().map((id) => (
                <div ref={(el) => (tabWrapperRefs.set(id, el), (el.getBoundingClientRect = () => placed(boxes[id])))}>
                    <button class="ui-close" ref={(el) => (el.getBoundingClientRect = () => placed(closes[id] ?? [0, 0, 0, 0]))} />
                </div>
            ))}
        </div>
    );
}

/** The page's size watchers, which a test sets off itself. */
const watchers = new Set<Watcher>();
class Watcher {
    watched = new Set<Element>();
    constructor(private changed: () => void) {
        watchers.add(this);
    }
    observe(el: Element) {
        this.watched.add(el);
    }
    unobserve(el: Element) {
        this.watched.delete(el);
    }
    disconnect() {
        watchers.delete(this);
    }
    static resized(el: Element) {
        for (const watcher of watchers) if (watcher.watched.has(el)) watcher.changed();
    }
}

const frame = () => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve)));
const lastReport = () => h.setTabAreas.mock.calls.at(-1)?.[1];
const page = () => ({ width: window.innerWidth, height: window.innerHeight });

beforeEach(() => {
    h.mac = true;
    h.setTabAreas.mockClear();
    vi.stubGlobal("ResizeObserver", Watcher);
    strip = [80, 0, 600, 36];
    boxes = { a: [80, 4, 200, 32], b: [281, 4, 200, 32], c: [482, 4, 300, 32], d: [783, 4, 200, 32] };
    closes = {};
    setTabIds(["a", "b"]);
});

afterEach(() => {
    cleanup();
    h.setModalOpen(false);
    tabWrapperRefs.clear();
    watchers.clear();
    vi.unstubAllGlobals();
});

describe("where the tabs are, for a first press on a window that is not in front", () => {
    it("is told once the strip shows, with the page's size", async () => {
        render(() => <Strip />);
        await frame();
        expect(h.setTabAreas.mock.calls).toEqual([["main", { ...page(), tabs: [boxes.a, boxes.b] }]]);
    });

    it("leaves out a tab's close button, shown or not: a click that brings the window forward closes nothing", async () => {
        closes = { a: [256, 12, 16, 16], b: [457, 12, 16, 16] };
        render(() => <Strip />);
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [[80, 4, 176, 32], [281, 4, 176, 32]] });

        // All but the close button of the first one is scrolled away.
        boxes.a = [-110, 4, 200, 32];
        closes.a = [66, 12, 16, 16];
        stripEl.dispatchEvent(new Event("scroll"));
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [[281, 4, 176, 32]] });
    });

    it("leaves out what is scrolled out of the strip", async () => {
        setTabIds(["a", "b", "c", "d"]);
        render(() => <Strip />);
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [boxes.a, boxes.b, [482, 4, 198, 32]] });

        boxes = { a: [-220, 4, 200, 32], b: [-19, 4, 200, 32], c: [182, 4, 300, 32], d: [483, 4, 197, 32] };
        stripEl.dispatchEvent(new Event("scroll"));
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [[80, 4, 101, 32], boxes.c, boxes.d] });
    });

    it("is told again when a tab closes, moves or grows, and only then", async () => {
        render(() => <Strip />);
        await frame();
        setTabIds(["b"]);
        boxes.b = [80, 4, 232, 32];
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [[80, 4, 232, 32]] });
        expect(h.setTabAreas).toHaveBeenCalledTimes(2);

        // The tabs slide to their places: the look comes when they are there.
        boxes.b = [90, 4, 232, 32];
        stripEl.firstElementChild!.dispatchEvent(new Event("transitionend", { bubbles: true }));
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [[90, 4, 232, 32]] });

        window.dispatchEvent(new Event("blur"));
        await frame();
        expect(h.setTabAreas).toHaveBeenCalledTimes(3);
    });

    it("is looked at when the window goes to the back, and when its size changes", async () => {
        render(() => <Strip />);
        await frame();
        for (const event of ["blur", "resize"]) {
            boxes.a = [80, 4, boxes.a[2] - 10, 32];
            window.dispatchEvent(new Event(event));
            await frame();
            expect(lastReport()).toEqual({ ...page(), tabs: [boxes.a, boxes.b] });
        }
    });

    it("is nowhere while a modal covers the window, and when the strip goes", async () => {
        const { unmount } = render(() => <Strip />);
        await frame();
        h.setModalOpen(true);
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [] });
        h.setModalOpen(false);
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [boxes.a, boxes.b] });
        unmount();
        expect(lastReport()).toEqual({ ...page(), tabs: [] });
    });

    it("is nowhere while a dialog of the page's own covers the window, whoever opened it", async () => {
        const [asks, setAsks] = createSignal(false);
        const [scope, setScope] = createSignal<"window" | "pane">("window");
        render(() => (
            <>
                <Strip />
                <PaneModalScope.Provider value={() => document.body}>
                    <Modal open={asks()} onClose={() => setAsks(false)} scope={scope()}>
                        Close the tab?
                    </Modal>
                </PaneModalScope.Provider>
            </>
        ));
        await frame();
        setAsks(true);
        await frame();
        expect(lastReport()).toEqual({ ...page(), tabs: [] });
        setAsks(false);
        await vi.waitFor(() => expect(lastReport()).toEqual({ ...page(), tabs: [boxes.a, boxes.b] }));

        // One inside a pane leaves the strip free.
        h.setTabAreas.mockClear();
        setScope("pane");
        setAsks(true);
        await frame();
        expect(h.setTabAreas).not.toHaveBeenCalled();
    });

    it("is told again when a tab gets another width by itself, a new tab too", async () => {
        render(() => <Strip />);
        await frame();
        boxes.c = [482, 4, 190, 32];
        setTabIds(["a", "b", "c"]);
        await frame();
        for (const id of ["a", "c"]) {
            boxes[id] = [boxes[id][0], 4, 90, 32];
            Watcher.resized(tabWrapperRefs.get(id)!);
            await frame();
            expect(lastReport()).toEqual({ ...page(), tabs: [boxes.a, boxes.b, boxes.c] });
        }
        const gone = tabWrapperRefs.get("c")!;
        tabWrapperRefs.delete("c");
        setTabIds(["a", "b"]);
        await frame();
        expect([...watchers].some((watcher) => watcher.watched.has(gone))).toBe(false);
    });

    it("is told again after the host didn't take it", async () => {
        h.setTabAreas.mockRejectedValueOnce(new Error("not now"));
        render(() => <Strip />);
        await frame();
        window.dispatchEvent(new Event("blur"));
        await frame();
        expect(h.setTabAreas).toHaveBeenCalledTimes(2);
    });

    it("is told on macOS only", async () => {
        h.mac = false;
        render(() => <Strip />);
        await frame();
        expect(h.setTabAreas).not.toHaveBeenCalled();
    });
});
