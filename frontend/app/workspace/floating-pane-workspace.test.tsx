// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Characterisation tests for FloatingPaneWorkspace: what the floating window does with the host
 * API when the user drags its header, drags an edge, double-clicks, or empties its tab. They pin
 * today's behaviour (written against the unsplit component) so the component can be split into
 * named pieces without changing it. The host API, the platform checks, the muxobj store and the
 * redock arming state machine are mocked; the DOM events, the edge-band geometry, the header-press
 * rule and the redock guard are real.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => {
    const unresolved = <T,>() => {
        let resolve!: (v: T) => void;
        const promise = new Promise<T>((r) => (resolve = r));
        return { promise, resolve };
    };
    return {
        unresolved,
        platform: { windows: false, mac: true, linux: false, wayland: false },
        maximized: false,
        blockIds: ["b1"] as string[],
        panes: [] as { blockId: string; members: string[]; activeBlockId: string }[],
        listeners: {} as Record<string, (payload: Record<string, unknown>) => void>,
        reapply: vi.fn<(...a: unknown[]) => void>(),
        redockFloaterPane: vi.fn<(...a: unknown[]) => Promise<unknown>>(async () => {}),
        reload: vi.fn<(...a: unknown[]) => Promise<unknown>>(),
        arming: {
            reset: vi.fn(),
            isArmed: vi.fn(() => false),
            target: vi.fn((): string | null => null),
            sample: vi.fn<(s: unknown) => { clearIndicator: boolean }>(() => ({ clearIndicator: false })),
        },
        api: null as unknown as ReturnType<typeof makeApi>,
        // What the Editors answer before a move: false when the person keeps their unsaved text.
        askBeforeMoving: vi.fn<(blockIds: string[]) => Promise<boolean>>(async () => true),
    };
});

function makeApi() {
    return {
        closeWindowByLabel: vi.fn<(label: string) => Promise<void>>(async () => {}),
        focusWindow: vi.fn<(label: string) => Promise<void>>(async () => {}),
        listen: vi.fn<(event: string, handler: (payload: Record<string, unknown>) => void) => Promise<() => void>>(
            async (event, handler) => {
                h.listeners[event] = handler;
                return () => {
                    delete h.listeners[event];
                };
            }
        ),
        windows: {
            getPosition: vi.fn<(label: string) => Promise<{ x: number; y: number }>>(async () => ({ x: 100, y: 200 })),
            isMaximized: vi.fn<(label: string) => Promise<boolean | null>>(async () => false),
            setPosition: vi.fn<(label: string, x: number, y: number) => Promise<void>>(async () => {}),
            getRect: vi.fn<(label: string) => Promise<{ x: number; y: number; width: number; height: number }>>(
                async () => ({ x: 100, y: 200, width: 800, height: 600 })
            ),
            setRect: vi.fn<(label: string, r: unknown) => Promise<void>>(async () => {}),
            startDrag: vi.fn<(label: string) => Promise<void>>(async () => {}),
            toggleFloatingMaximize: vi.fn<(label: string, blockId: string) => Promise<void>>(async () => {}),
            updateFloatingRedockHover: vi.fn<(a: unknown) => Promise<{ target_label: string | null }>>(async () => ({
                target_label: null,
            })),
            clearFloatingRedockHover: vi.fn<() => Promise<void>>(async () => {}),
            getFloatingRedockTarget: vi.fn<(label: string) => Promise<{ block_id: string; dir: number }>>(
                async () => ({ block_id: "ghost-block", dir: 2 })
            ),
            resolveWindowAtCursor: vi.fn<(a: unknown) => Promise<{ label: string | null; window_id: string | null }>>(
                async () => ({ label: null, window_id: null })
            ),
        },
    };
}

vi.mock("@/util/platformutil", () => ({
    isWindows: () => h.platform.windows,
    isMacOS: () => h.platform.mac,
    isLinux: () => h.platform.linux,
}));
vi.mock("@/app/host/window-system", () => ({ isNativeWayland: () => h.platform.wayland }));
vi.mock("@/app/element/errorboundary", () => ({ ErrorBoundary: (p: { children: unknown }) => p.children }));
vi.mock("@/app/element/quickelems", () => ({
    CenteredDiv: (p: { children: unknown }) => {
        const el = document.createElement("div");
        el.className = "centered";
        el.append(String(p.children));
        return el;
    },
}));
vi.mock("@/app/modals/modalsrenderer", () => ({ ModalsRenderer: () => null }));
// Its own tests are in window/pane-media-prompts.test.tsx; here only that a floating window has it.
vi.mock("@/app/window/pane-media-capture-indicator", () => ({
    PaneMediaCaptureIndicator: () => {
        const el = document.createElement("div");
        el.className = "capture-indicator";
        return el;
    },
}));
vi.mock("@/app/window/pane-media-permission-prompt", () => ({
    PaneMediaPermissionPrompt: () => {
        const el = document.createElement("div");
        el.className = "permission-prompt";
        return el;
    },
}));
vi.mock("@/app/tab/tabcontent", () => ({
    TabContent: (p: { tabId: string }) => {
        const el = document.createElement("div");
        el.className = "tab-content";
        el.dataset.tab = p.tabId;
        el.innerHTML =
            '<div data-role="block-header"><button class="hbtn"></button><div class="gap"></div></div><div class="body"></div>';
        return el;
    },
}));
vi.mock("@/store/global", async () => {
    const { createSignal } = await import("solid-js");
    const [activeTabId, setTab] = createSignal<string | null>("tab1");
    const [workspace, setWs] = createSignal<{ oid: string } | null>({ oid: "ws1" });
    return { atoms: { activeTabId, workspace }, getApi: () => h.api, __set: { setTab, setWs } };
});
vi.mock("@/store/mos", async () => {
    const { createSignal } = await import("solid-js");
    const [tab, setTab] = createSignal<{ blockids: string[] } | null>({ blockids: ["b1"] });
    // What a plain read of the tab gives, apart from the reactive signal (the backstop reads it without the graph).
    let plain: string[] = ["b1"];
    return {
        makeORef: (type: string, id: string) => `${type}:${id}`,
        useMuxObjectValue: () => [tab],
        getObjectValue: () => ({ meta: {}, blockids: plain }),
        __setPlain: (v: string[]) => (plain = v),
        reloadMuxObject: (...a: unknown[]) => h.reload(...a),
        __setTab: setTab,
    };
});
vi.mock("@/app/block/floating-maximize", () => ({ isFloatingMaximized: () => h.maximized }));
vi.mock("@/app/block/floating-ontop", () => ({ useReapplyFloatingOnTop: (...a: unknown[]) => h.reapply(...a) }));
vi.mock("./floater-panes", () => ({
    floaterPaneBlockId: (tabId: string) => (tabId ? h.blockIds[0] : undefined),
    floaterPanes: () => h.panes,
    redockFloaterPane: (...a: unknown[]) => h.redockFloaterPane(...a),
}));
vi.mock("./redock-arming", () => ({ createRedockArming: () => h.arming }));
vi.mock("@/app/view/editor/editor-unsaved-reveal", () => ({
    askBeforeMoving: (blockIds: string[]) => h.askBeforeMoving(blockIds),
    blocksOfTab: () => ["b1"],
}));

import * as Global from "@/store/global";
import * as MOS from "@/store/mos";
import { FLOATER_RESIZE_CURSORS } from "./floater-resize";
import { FloatingPaneWorkspace } from "./floating-pane-workspace";

const LABEL = "floating-test";
const globalSet = (Global as unknown as { __set: { setTab: (v: string | null) => void; setWs: (v: { oid: string } | null) => void } })
    .__set;
const setTab = globalSet.setTab;
const setWs = globalSet.setWs;
const setTabValue = (MOS as unknown as { __setTab: (v: { blockids: string[] } | null) => void }).__setTab;
const setPlainBlocks = (MOS as unknown as { __setPlain: (v: string[]) => void }).__setPlain;

const flush = () => new Promise<void>((r) => setTimeout(r, 0));

function mount(label: string = LABEL) {
    window.history.replaceState({}, "", label ? `/?windowLabel=${label}` : "/");
    const view = render(() => <FloatingPaneWorkspace />);
    const q = (s: string) => view.container.querySelector<HTMLElement>(s)!;
    return { ...view, gap: q(".gap"), button: q(".hbtn"), body: q(".body") };
}

const mouse = (type: string, init: MouseEventInit = {}) =>
    new MouseEvent(type, { bubbles: true, cancelable: true, button: 0, ...init });

beforeEach(() => {
    h.platform = { windows: false, mac: true, linux: false, wayland: false };
    h.maximized = false;
    h.blockIds = ["b1"];
    h.panes = [{ blockId: "b1", members: ["b1"], activeBlockId: "b1" }];
    h.listeners = {};
    h.api = makeApi();
    h.reapply.mockReset();
    h.redockFloaterPane.mockReset().mockResolvedValue(undefined);
    h.reload.mockReset();
    h.arming.reset.mockReset();
    h.arming.isArmed.mockReset().mockReturnValue(false);
    h.arming.target.mockReset().mockReturnValue(null);
    h.arming.sample.mockReset().mockReturnValue({ clearIndicator: false });
    setTab("tab1");
    setWs({ oid: "ws1" });
    setTabValue({ blockids: ["b1"] });
    setPlainBlocks(["b1"]);
});

afterEach(() => {
    cleanup();
    vi.useRealTimers();
    delete document.documentElement.dataset.floaterEdge;
});

describe("FloatingPaneWorkspace: what it renders", () => {
    it("shows the tab's content once the workspace and tab are known", () => {
        const { container } = mount();
        expect(container.querySelector(".tab-content")?.getAttribute("data-tab")).toBe("tab1");
    });

    it("shows a loading line until there is a workspace and a tab", () => {
        setTab(null);
        const { container } = mount();
        expect(container.querySelector(".tab-content")).toBeNull();
        expect(container.querySelector(".centered")?.textContent).toBe("Loading pane…");
        setTab("tab1");
        expect(container.querySelector(".tab-content")?.getAttribute("data-tab")).toBe("tab1");
    });

    it("listens for a page that asks for the camera or microphone, once", () => {
        const { container } = mount();
        expect(container.querySelectorAll(".permission-prompt")).toHaveLength(1);
    });

    it("has the camera and microphone line, below the pane and not inside it", () => {
        const { container } = mount();
        const line = container.querySelector(".capture-indicator")!;
        expect(line).not.toBeNull();
        expect(line.previousElementSibling?.contains(container.querySelector(".tab-content"))).toBe(true);
        expect(line.nextElementSibling).toBeNull();
    });

    it("re-applies a stored always-on-top tack, with the window label and the pane's first block", () => {
        mount();
        expect(h.reapply).toHaveBeenCalledTimes(1);
        const [label, blockId] = h.reapply.mock.calls[0] as [() => string, () => string | undefined];
        expect(label()).toBe(LABEL);
        expect(blockId()).toBe("b1");
    });
});

describe("FloatingPaneWorkspace: closing when the tab empties", () => {
    it("closes its own window when the tab goes from having blocks to none", () => {
        mount();
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
        setTabValue({ blockids: [] });
        expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL);
    });

    it("does not close on an empty tab that never had a block (the initial load)", () => {
        setTabValue({ blockids: [] });
        mount();
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
    });

    it("does not close while a redock is in flight, and closes when it lets go", async () => {
        const { holdRedock } = await import("./floating-redock-guard");
        mount();
        const gate = h.unresolved<void>();
        const held = holdRedock(() => gate.promise);
        setTabValue({ blockids: [] });
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
        gate.resolve();
        await held;
        expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL);
    });

    it("has no window to close without a label", () => {
        mount("");
        setTabValue({ blockids: [] });
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
    });
});

describe("FloatingPaneWorkspace: closing an empty window when the watcher did not run", () => {
    // The empty-tab effect above is a reactive computation: when the floater's own teardown throws inside Solid the
    // runtime drops the queued effects, so it never runs and the window stays, black. The timer reads the tab plainly.
    const emptyBehindTheGraph = () => setPlainBlocks([]);

    it("closes the window itself after the tab has been empty for two ticks, and says why", () => {
        vi.useFakeTimers();
        const warn = vi.spyOn(console, "log").mockImplementation(() => {});
        mount();
        vi.advanceTimersByTime(1000);
        emptyBehindTheGraph();
        vi.advanceTimersByTime(1000);
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1000);
        expect(h.api.closeWindowByLabel).toHaveBeenCalledTimes(1);
        expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL);
        expect(warn.mock.calls.some((c) => String(c[0]).includes("pane has left it"))).toBe(true);
        vi.advanceTimersByTime(5000);
        expect(h.api.closeWindowByLabel).toHaveBeenCalledTimes(1);
        warn.mockRestore();
    });

    it("does not close while a redock is in flight, and closes after it lets go", async () => {
        vi.useFakeTimers();
        const { holdRedock } = await import("./floating-redock-guard");
        mount();
        vi.advanceTimersByTime(1000);
        emptyBehindTheGraph();
        const gate = h.unresolved<void>();
        const held = holdRedock(() => gate.promise);
        vi.advanceTimersByTime(10_000);
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
        gate.resolve();
        await held;
        vi.advanceTimersByTime(3000);
        expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL);
    });

    it("leaves a window that never had a pane (the initial load) and one that still has one", () => {
        vi.useFakeTimers();
        emptyBehindTheGraph();
        mount();
        vi.advanceTimersByTime(10_000);
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
        cleanup();
        setPlainBlocks(["b1"]);
        mount();
        vi.advanceTimersByTime(10_000);
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
    });

    it("stops with the window, and has nothing to close without a label", () => {
        vi.useFakeTimers();
        mount("");
        vi.advanceTimersByTime(1000);
        emptyBehindTheGraph();
        vi.advanceTimersByTime(10_000);
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
        cleanup();
        setPlainBlocks(["b1"]);
        mount();
        vi.advanceTimersByTime(1000);
        emptyBehindTheGraph();
        cleanup();
        vi.advanceTimersByTime(10_000);
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
    });
});

describe("FloatingPaneWorkspace: edge resize", () => {
    const down = (el: Element, x: number, y: number, screenX = 1000, screenY = 500) =>
        el.dispatchEvent(mouse("pointerdown", { clientX: x, clientY: y, screenX, screenY }));
    // A move of the drag: the primary button is down (`buttons: 1`), as it is for every move of a real resize.
    const move = (el: Element, screenX: number, screenY: number, x = 2, y = 400, buttons = 1) =>
        el.dispatchEvent(mouse("pointermove", { clientX: x, clientY: y, screenX, screenY, buttons }));
    const up = (el: Element) => el.dispatchEvent(mouse("pointerup", { clientX: 2, clientY: 400 }));

    it("takes a press in the left edge band, reads the window rect, and sends the resized rect on move", async () => {
        const { body } = mount();
        const ev = mouse("pointerdown", { clientX: 2, clientY: 400, screenX: 1000, screenY: 500 });
        body.dispatchEvent(ev);
        expect(ev.defaultPrevented).toBe(true);
        expect(h.api.windows.getRect).toHaveBeenCalledWith(LABEL);
        await flush();
        move(body, 990, 500);
        expect(h.api.windows.setRect).toHaveBeenCalledWith(LABEL, { x: 90, y: 200, width: 810, height: 600 });
    });

    it("keeps the minimum size and pins the opposite edge when a left edge is dragged past it", async () => {
        const { body } = mount();
        down(body, 2, 400);
        await flush();
        move(body, 1700, 500);
        expect(h.api.windows.setRect).toHaveBeenCalledWith(LABEL, { x: 660, y: 200, width: 240, height: 600 });
    });

    it("resizes from the bottom-right corner in both axes", async () => {
        const { body } = mount();
        down(body, 1022, 766);
        await flush();
        move(body, 1030, 520, 1022, 766);
        expect(h.api.windows.setRect).toHaveBeenCalledWith(LABEL, { x: 100, y: 200, width: 830, height: 620 });
    });

    it("sends only the last rect when moves arrive while one is still in flight", async () => {
        const first = h.unresolved<void>();
        const { body } = mount();
        h.api.windows.setRect.mockImplementationOnce(() => first.promise);
        down(body, 2, 400);
        await flush();
        move(body, 990, 500);
        move(body, 980, 500);
        move(body, 970, 500);
        expect(h.api.windows.setRect).toHaveBeenCalledTimes(1);
        first.resolve();
        await flush();
        expect(h.api.windows.setRect).toHaveBeenCalledTimes(2);
        expect(h.api.windows.setRect).toHaveBeenLastCalledWith(LABEL, { x: 70, y: 200, width: 830, height: 600 });
    });

    it("ignores a press away from the edges and a non-primary button", () => {
        const { body } = mount();
        down(body, 500, 400);
        body.dispatchEvent(mouse("pointerdown", { button: 2, clientX: 2, clientY: 400 }));
        expect(h.api.windows.getRect).not.toHaveBeenCalled();
    });

    it("leaves a header control inside the band to the control, and takes the same spot on the pane's body", () => {
        const { body, button } = mount();
        const onControl = mouse("pointerdown", { clientX: 2, clientY: 10, screenX: 1000, screenY: 500 });
        button.dispatchEvent(onControl);
        expect(onControl.defaultPrevented).toBe(false);
        expect(h.api.windows.getRect).not.toHaveBeenCalled();
        const onBody = mouse("pointerdown", { clientX: 2, clientY: 10, screenX: 1000, screenY: 500 });
        body.dispatchEvent(onBody);
        expect(onBody.defaultPrevented).toBe(true);
        expect(h.api.windows.getRect).toHaveBeenCalledWith(LABEL);
    });

    it("shows the edge's cursor on the element under the pointer on hover, and on the document only while resizing", async () => {
        const { body } = mount();
        const root = document.documentElement;
        move(body, 0, 0, 2, 400);
        expect(body.style.getPropertyValue("cursor")).toBe(FLOATER_RESIZE_CURSORS[1]);
        expect(body.style.getPropertyPriority("cursor")).toBe("important");
        expect(root.dataset.floaterEdge).toBeUndefined();
        move(body, 0, 0, 500, 400);
        expect(body.style.getPropertyValue("cursor")).toBe("");
        down(body, 2, 400);
        await flush();
        // A press with no move restyles nothing but the element under it.
        expect(body.style.getPropertyValue("cursor")).toBe(FLOATER_RESIZE_CURSORS[1]);
        expect(root.dataset.floaterEdge).toBeUndefined();
        move(body, 900, 500);
        expect(root.dataset.floaterEdge).toBe(FLOATER_RESIZE_CURSORS[1]);
        body.dispatchEvent(mouse("pointerup", {}));
        expect(root.dataset.floaterEdge).toBeUndefined();
        expect(body.style.getPropertyValue("cursor")).toBe("");
        move(body, 900, 500);
        expect(h.api.windows.setRect).toHaveBeenCalledTimes(1);
    });

    it("sets the cursor again on an element that takes the place under a resting pointer (a live chart's rebuilt overlay)", () => {
        const { body } = mount();
        move(body, 0, 0, 2, 400);
        expect(body.style.getPropertyValue("cursor")).toBe(FLOATER_RESIZE_CURSORS[1]);
        // The element is replaced at the same spot: the browser sends pointerover to the new one, no move.
        const replacement = document.createElement("div");
        body.appendChild(replacement);
        replacement.dispatchEvent(mouse("pointerover", { clientX: 2, clientY: 400 }));
        expect(replacement.style.getPropertyValue("cursor")).toBe(FLOATER_RESIZE_CURSORS[1]);
        expect(replacement.style.getPropertyPriority("cursor")).toBe("important");
        expect(body.style.getPropertyValue("cursor")).toBe("");
        // A pointerover away from the band clears it.
        replacement.dispatchEvent(mouse("pointerover", { clientX: 500, clientY: 400 }));
        expect(replacement.style.getPropertyValue("cursor")).toBe("");
    });

    it("puts back an element's own inline cursor when the pointer leaves the band", () => {
        const { body } = mount();
        body.style.cursor = "text";
        move(body, 0, 0, 2, 400);
        expect(body.style.getPropertyValue("cursor")).toBe(FLOATER_RESIZE_CURSORS[1]);
        move(body, 0, 0, 500, 400);
        expect(body.style.getPropertyValue("cursor")).toBe("text");
    });

    it("does not start a resize for a press that was released before the window's rect came back (#49229)", async () => {
        const rect = h.unresolved<{ x: number; y: number; width: number; height: number }>();
        const { body } = mount();
        h.api.windows.getRect.mockImplementationOnce(() => rect.promise);
        down(body, 2, 400);
        up(body);
        rect.resolve({ x: 100, y: 200, width: 800, height: 600 });
        await flush();
        // The pointer leaves the window with no button down: it must not drag the window's edge along.
        move(body, 100, 500, 2, 400, 0);
        move(body, 50, 500, 2, 400, 1);
        expect(h.api.windows.setRect).not.toHaveBeenCalled();
        expect(document.documentElement.dataset.floaterEdge).toBeUndefined();
    });

    it("ends the resize at a move with no button down: the release never reached the page (#49229)", async () => {
        const { body } = mount();
        down(body, 2, 400);
        await flush();
        move(body, 990, 500);
        expect(h.api.windows.setRect).toHaveBeenCalledTimes(1);
        move(body, 100, 500, 2, 400, 0);
        move(body, 100, 500);
        await flush();
        expect(h.api.windows.setRect).toHaveBeenCalledTimes(1);
        expect(document.documentElement.dataset.floaterEdge).toBeUndefined();
    });

    it("ends the resize when the pointer is cancelled", async () => {
        const { body } = mount();
        down(body, 2, 400);
        await flush();
        body.dispatchEvent(mouse("pointercancel"));
        move(body, 990, 500);
        expect(h.api.windows.setRect).not.toHaveBeenCalled();
    });

    it("keeps resizing while the button is down, and ends at the release", async () => {
        const { body } = mount();
        down(body, 2, 400);
        await flush();
        move(body, 990, 500);
        move(body, 980, 500);
        up(body);
        move(body, 900, 500);
        await flush();
        expect(h.api.windows.setRect).toHaveBeenCalledTimes(2);
    });

    it("gives up when the host returns an empty rect", async () => {
        const { body } = mount();
        h.api.windows.getRect.mockResolvedValueOnce({ x: 0, y: 0, width: 0, height: 0 });
        down(body, 2, 400);
        await flush();
        move(body, 990, 500);
        expect(h.api.windows.setRect).not.toHaveBeenCalled();
    });

    it("does not resize a window whose label is not a floater's", () => {
        const { body } = mount("main-1");
        down(body, 2, 400);
        expect(h.api.windows.getRect).not.toHaveBeenCalled();
    });
});

describe("FloatingPaneWorkspace: header drag on macOS and Linux (JS-driven)", () => {
    const press = (el: Element, init: MouseEventInit = {}) => {
        const ev = mouse("mousedown", { screenX: 500, screenY: 300, clientX: 50, clientY: 10, ...init });
        el.dispatchEvent(ev);
        return ev;
    };
    const moveTo = (screenX: number, screenY: number, init: MouseEventInit = {}) =>
        document.dispatchEvent(mouse("mousemove", { screenX, screenY, buttons: 1, ...init }));
    const release = (screenX = 700, screenY = 400) => document.dispatchEvent(mouse("mouseup", { screenX, screenY }));

    it("blocks the browser's own drag, asks the host where the window is, and moves it by the cursor's delta", async () => {
        const { gap } = mount();
        const ev = press(gap);
        expect(ev.defaultPrevented).toBe(true);
        expect(h.api.windows.getPosition).toHaveBeenCalledWith(LABEL);
        expect(h.api.windows.isMaximized).toHaveBeenCalledWith(LABEL);
        await flush();
        moveTo(510, 330);
        expect(h.api.windows.setPosition).toHaveBeenCalledWith(LABEL, 110, 230);
    });

    it("works the same on Linux", async () => {
        h.platform = { windows: false, mac: false, linux: true, wayland: false };
        const { gap } = mount();
        press(gap);
        await flush();
        moveTo(490, 280);
        expect(h.api.windows.setPosition).toHaveBeenCalledWith(LABEL, 90, 180);
    });

    it("leaves a press on a header control, a press outside the header, and a non-primary press alone", async () => {
        const { button, body, gap } = mount();
        const onButton = press(button);
        const onBody = press(body);
        const rightClick = press(gap, { button: 2 });
        await flush();
        expect(onButton.defaultPrevented).toBe(false);
        expect(onBody.defaultPrevented).toBe(false);
        expect(rightClick.defaultPrevented).toBe(false);
        expect(h.api.windows.getPosition).not.toHaveBeenCalled();
    });

    it("sends one position at a time and only the last of those that arrived meanwhile", async () => {
        const first = h.unresolved<void>();
        const { gap } = mount();
        press(gap);
        await flush();
        h.api.windows.setPosition.mockImplementationOnce(() => first.promise);
        moveTo(510, 300);
        moveTo(520, 300);
        moveTo(530, 300);
        expect(h.api.windows.setPosition).toHaveBeenCalledTimes(1);
        first.resolve();
        await flush();
        expect(h.api.windows.setPosition).toHaveBeenCalledTimes(2);
        expect(h.api.windows.setPosition).toHaveBeenLastCalledWith(LABEL, 130, 200);
    });

    it("drops a position left waiting from an earlier drag when a new press starts", async () => {
        const first = h.unresolved<void>();
        const { gap } = mount();
        press(gap);
        await flush();
        h.api.windows.setPosition.mockImplementationOnce(() => first.promise);
        moveTo(510, 300);
        moveTo(520, 300);
        release();
        press(gap);
        first.resolve();
        await flush();
        expect(h.api.windows.setPosition).toHaveBeenCalledTimes(1);
    });

    it("catches up with the cursor's motion during the position request", async () => {
        const pos = h.unresolved<{ x: number; y: number }>();
        const { gap } = mount();
        h.api.windows.getPosition.mockImplementationOnce(() => pos.promise);
        press(gap);
        moveTo(520, 310);
        expect(h.api.windows.setPosition).not.toHaveBeenCalled();
        pos.resolve({ x: 100, y: 200 });
        await flush();
        expect(h.api.windows.setPosition).toHaveBeenCalledWith(LABEL, 120, 210);
    });

    it("asks the host for the drop target under the cursor and feeds the answer to the arming state", async () => {
        const { gap } = mount();
        h.api.windows.updateFloatingRedockHover.mockResolvedValue({ target_label: "main-1" });
        press(gap);
        await flush();
        moveTo(510, 330);
        expect(h.api.windows.updateFloatingRedockHover).toHaveBeenCalledWith({
            source_label: LABEL,
            x: 510,
            y: 330,
        });
        await flush();
        expect(h.arming.sample).toHaveBeenCalledWith(expect.objectContaining({ target: "main-1", x: 510, y: 330 }));
    });

    it("clears the drop indicator when the arming state says to", async () => {
        const { gap } = mount();
        h.arming.sample.mockReturnValue({ clearIndicator: true });
        press(gap);
        await flush();
        moveTo(510, 330);
        await flush();
        expect(h.api.windows.clearFloatingRedockHover).toHaveBeenCalled();
    });

    it("on release tells the panes the drag ended, clears the hover, and does not redock a plain click", async () => {
        const { gap } = mount();
        const ended = vi.fn();
        window.addEventListener("floating-pane-js-drag-ended", ended);
        h.arming.isArmed.mockReturnValue(true);
        press(gap);
        await flush();
        release();
        window.removeEventListener("floating-pane-js-drag-ended", ended);
        expect(ended).toHaveBeenCalledTimes(1);
        expect((ended.mock.calls[0][0] as CustomEvent).detail).toEqual({ label: LABEL });
        expect(h.api.windows.clearFloatingRedockHover).toHaveBeenCalled();
        await flush();
        expect(h.api.windows.resolveWindowAtCursor).not.toHaveBeenCalled();
    });

    it("on release after a move, does not look for a window to dock into unless the arming state is armed", async () => {
        const { gap } = mount();
        press(gap);
        await flush();
        moveTo(510, 330);
        release();
        await flush();
        expect(h.api.windows.resolveWindowAtCursor).not.toHaveBeenCalled();
        expect(h.redockFloaterPane).not.toHaveBeenCalled();
    });

    describe("an armed release after a move", () => {
        const armedDrag = async () => {
            h.arming.isArmed.mockReturnValue(true);
            h.arming.target.mockReturnValue("main-1");
            h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: "main-1", window_id: "w1" });
            h.reload.mockImplementation(async (oref: string) =>
                oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "tab9" }
            );
            const { gap } = mount();
            press(gap);
            await flush();
            moveTo(510, 330);
            return gap;
        };

        it("docks the pane into the armed window's active tab, with the ghost captured before the hover was cleared", async () => {
            await armedDrag();
            release(700, 400);
            expect(h.api.windows.getFloatingRedockTarget).toHaveBeenCalledWith("main-1");
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(1));
            expect(h.api.windows.resolveWindowAtCursor).toHaveBeenCalledWith({
                x: 700,
                y: 400,
                exclude_label: LABEL,
            });
            expect(h.redockFloaterPane).toHaveBeenCalledWith(
                { blockId: "b1", members: ["b1"], activeBlockId: "b1" },
                { tabId: "tab1", workspaceId: "ws1" },
                { tabId: "tab9", workspaceId: "ws2" },
                { blockId: "ghost-block", dir: 2, asTab: false }
            );
            const order = (m: { mock: { invocationCallOrder: number[] } }) => m.mock.invocationCallOrder[0];
            expect(order(h.api.windows.getFloatingRedockTarget)).toBeLessThan(
                order(h.api.windows.clearFloatingRedockHover)
            );
        });

        const second = { blockId: "b2", members: ["b2"], activeBlockId: "b2" };
        const ghosts = () => h.redockFloaterPane.mock.calls.map((c) => [(c[0] as { blockId: string }).blockId, c[3]]);

        it("docks every pane of a split floater, the next beside the one before, on the drop's axis", async () => {
            h.panes = [h.panes[0], second, { blockId: "b3", members: ["b3"], activeBlockId: "b3" }];
            await armedDrag();
            release(700, 400);
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(3));
            expect(ghosts()).toEqual([
                ["b1", { blockId: "ghost-block", dir: 2, asTab: false }],
                ["b2", { blockId: "b1", dir: 2, asTab: false }],
                ["b3", { blockId: "b2", dir: 2, asTab: false }],
            ]);
        });

        it("keeps the panes' order when they are dropped to the left of a pane", async () => {
            h.panes = [h.panes[0], second];
            h.api.windows.getFloatingRedockTarget.mockResolvedValue({ block_id: "ghost-block", dir: 3 });
            await armedDrag();
            release(700, 400);
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(2));
            expect(ghosts()[1]).toEqual(["b2", { blockId: "b1", dir: 1, asTab: false }]);
        });

        it("adds every pane of a split floater to the pane's tabs when dropped on its middle", async () => {
            h.panes = [h.panes[0], second];
            h.api.windows.getFloatingRedockTarget.mockResolvedValue({ block_id: "ghost-block", dir: 8 });
            await armedDrag();
            release(700, 400);
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(2));
            expect(ghosts()).toEqual([
                ["b1", { blockId: "ghost-block", dir: 8, asTab: true }],
                ["b2", { blockId: "ghost-block", dir: 8, asTab: true }],
            ]);
        });

        it("floats on when the window holds no drop for it: the pointer was on none of its landing guides", async () => {
            await armedDrag();
            h.api.windows.getFloatingRedockTarget.mockResolvedValue({} as { block_id: string; dir: number });
            release(700, 400);
            await vi.waitFor(() => expect(h.api.windows.getFloatingRedockTarget).toHaveBeenCalledWith("main-1"));
            await flush();
            expect(h.redockFloaterPane).not.toHaveBeenCalled();
            // Nothing docked, so no window is raised over what the person is doing.
            expect(h.api.focusWindow).not.toHaveBeenCalled();
        });

        it("aborts when the cursor resolves to a different window than the armed target", async () => {
            await armedDrag();
            h.arming.target.mockReturnValue("other-window");
            const log = vi.spyOn(console, "log").mockImplementation(() => {});
            release();
            await vi.waitFor(() => expect(h.api.windows.resolveWindowAtCursor).toHaveBeenCalledTimes(1));
            await flush();
            expect(log).toHaveBeenCalledWith(
                "[floating-pane] redock aborted: cursor left the armed target",
                { expectedTarget: "other-window", resolved: "main-1" }
            );
            log.mockRestore();
            expect(h.redockFloaterPane).not.toHaveBeenCalled();
        });

        it("floats on where it was released when no landing guide was under the pointer", async () => {
            await armedDrag();
            h.arming.target.mockReturnValue(null);
            release();
            await flush();
            expect(h.api.windows.getFloatingRedockTarget).not.toHaveBeenCalled();
            expect(h.redockFloaterPane).not.toHaveBeenCalled();
        });

        it("does nothing when the cursor is over no window", async () => {
            await armedDrag();
            h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: null, window_id: null });
            release();
            await flush();
            await flush();
            expect(h.api.windows.resolveWindowAtCursor).toHaveBeenCalled();
            expect(h.redockFloaterPane).not.toHaveBeenCalled();
        });

        it("does nothing when the target window has no active tab", async () => {
            await armedDrag();
            h.reload.mockImplementation(async (oref: string) =>
                oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "" }
            );
            const warn = vi.spyOn(console, "log").mockImplementation(() => {});
            release();
            await flush();
            await flush();
            warn.mockRestore();
            expect(h.redockFloaterPane).not.toHaveBeenCalled();
        });

        it("logs and leaves the floater where it is when the redock call fails", async () => {
            await armedDrag();
            h.redockFloaterPane.mockRejectedValue(new Error("boom"));
            const error = vi.spyOn(console, "error").mockImplementation(() => {});
            release();
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(1));
            await flush();
            expect(error).toHaveBeenCalledWith("[floating-pane] RedockFloatingPane failed", expect.any(Error));
            error.mockRestore();
        });

        it("keeps the redock guard held while it docks, so the emptied tab does not close the window early", async () => {
            await armedDrag();
            const gate = h.unresolved<void>();
            h.redockFloaterPane.mockImplementation(() => gate.promise);
            release();
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(1));
            setTabValue({ blockids: [] });
            expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
            gate.resolve();
            await vi.waitFor(() => expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL));
        });
    });

    it("an Esc-cancel from the host before the position arrives stops the drag from starting", async () => {
        const { gap } = mount();
        await flush();
        press(gap);
        h.listeners["window_drag_cancelled"]({ label: LABEL });
        await flush();
        moveTo(510, 330);
        expect(h.api.windows.setPosition).not.toHaveBeenCalled();
        expect(h.arming.reset).toHaveBeenCalled();
    });

    it("ignores a cancel for another window", async () => {
        const { gap } = mount();
        await flush();
        press(gap);
        h.listeners["window_drag_cancelled"]({ label: "other" });
        await flush();
        moveTo(510, 330);
        expect(h.api.windows.setPosition).toHaveBeenCalledWith(LABEL, 110, 230);
    });

    describe("of a maximized floater", () => {
        // The restore waits for the window to resize, or 300 ms: a test that leaves it waiting would let that timer fire
        // after the file's environment is gone, where `window` no longer exists (an unhandled error that failed the nightly).
        afterEach(() => {
            window.dispatchEvent(new Event("resize"));
        });

        it("restores it on the first move, then holds the cursor's place on the restored header", async () => {
            h.api.windows.isMaximized.mockResolvedValue(true);
            const { gap } = mount();
            press(gap);
            await flush();
            expect(h.api.windows.toggleFloatingMaximize).not.toHaveBeenCalled();
            moveTo(510, 330);
            expect(h.api.windows.toggleFloatingMaximize).toHaveBeenCalledWith(LABEL, "b1");
            await flush();
            window.dispatchEvent(new Event("resize"));
            await vi.waitFor(() => expect(h.api.windows.setPosition).toHaveBeenCalledTimes(1));
            // x: 510 - (50 / 1024) * 800 rect width; y: 330 - 10 (the grab offset in the header).
            expect(h.api.windows.setPosition).toHaveBeenCalledWith(LABEL, 471, 320);
        });

        it("does not restore on a plain click", async () => {
            h.api.windows.isMaximized.mockResolvedValue(true);
            const { gap } = mount();
            press(gap);
            await flush();
            release();
            await flush();
            expect(h.api.windows.toggleFloatingMaximize).not.toHaveBeenCalled();
            expect(h.api.windows.setPosition).not.toHaveBeenCalled();
        });

        it("goes by the stored placement when the host cannot say", async () => {
            h.api.windows.isMaximized.mockResolvedValue(null);
            h.maximized = true;
            const { gap } = mount();
            press(gap);
            await flush();
            moveTo(510, 330);
            expect(h.api.windows.toggleFloatingMaximize).toHaveBeenCalledWith(LABEL, "b1");
        });
    });
});

describe("FloatingPaneWorkspace: header drag on Windows (host-side move loop)", () => {
    beforeEach(() => {
        h.platform = { windows: true, mac: false, linux: false, wayland: false };
    });
    const press = (el: Element, init: MouseEventInit = {}) =>
        el.dispatchEvent(mouse("mousedown", { screenX: 500, screenY: 300, clientX: 50, clientY: 10, ...init }));

    it("hands the move to the host and does not poll the window position", async () => {
        const { gap } = mount();
        press(gap);
        expect(h.api.windows.startDrag).toHaveBeenCalledWith(LABEL);
        expect(h.api.windows.getPosition).not.toHaveBeenCalled();
        document.dispatchEvent(mouse("mousemove", { screenX: 510, screenY: 330, buttons: 1 }));
        expect(h.api.windows.setPosition).not.toHaveBeenCalled();
    });

    it("waits for real movement before starting the host loop on a maximized floater", () => {
        h.maximized = true;
        const { gap } = mount();
        press(gap);
        expect(h.api.windows.startDrag).not.toHaveBeenCalled();
        document.dispatchEvent(mouse("mousemove", { clientX: 52, clientY: 11, buttons: 1 }));
        expect(h.api.windows.startDrag).not.toHaveBeenCalled();
        document.dispatchEvent(mouse("mousemove", { clientX: 60, clientY: 10, buttons: 1 }));
        expect(h.api.windows.startDrag).toHaveBeenCalledTimes(1);
    });

    it("drops the pending maximized press when the button came up unseen", () => {
        h.maximized = true;
        const { gap } = mount();
        press(gap);
        document.dispatchEvent(mouse("mousemove", { clientX: 80, clientY: 10, buttons: 0 }));
        document.dispatchEvent(mouse("mousemove", { clientX: 90, clientY: 10, buttons: 1 }));
        expect(h.api.windows.startDrag).not.toHaveBeenCalled();
    });

    describe("when the host says the drag ended", () => {
        const ended = (payload: Record<string, unknown>) =>
            h.listeners["window_drag_ended"]({ label: LABEL, moved: true, ...payload });

        it("docks at the host's cursor position when it moved and the arming state is armed", async () => {
            h.arming.isArmed.mockReturnValue(true);
            h.arming.target.mockReturnValue("main-1");
            h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: "main-1", window_id: "w1" });
            h.reload.mockImplementation(async (oref: string) =>
                oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "tab9" }
            );
            const { gap } = mount();
            await flush();
            press(gap);
            ended({ cursor_x: 700, cursor_y: 400 });
            expect(h.api.windows.getFloatingRedockTarget).toHaveBeenCalledWith("main-1");
            expect(h.api.windows.clearFloatingRedockHover).toHaveBeenCalled();
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(1));
            expect(h.api.windows.resolveWindowAtCursor).toHaveBeenCalledWith({
                x: 700,
                y: 400,
                exclude_label: LABEL,
            });
        });

        it("does not dock when the drag did not move, or was not armed", async () => {
            mount();
            await flush();
            h.arming.isArmed.mockReturnValue(true);
            ended({ moved: false, cursor_x: 700, cursor_y: 400 });
            h.arming.isArmed.mockReturnValue(false);
            ended({ cursor_x: 700, cursor_y: 400 });
            await flush();
            expect(h.api.windows.resolveWindowAtCursor).not.toHaveBeenCalled();
            expect(h.api.windows.clearFloatingRedockHover).toHaveBeenCalledTimes(2);
        });

        it("ignores the end of another window's drag", async () => {
            mount();
            await flush();
            h.arming.isArmed.mockReturnValue(true);
            h.listeners["window_drag_ended"]({ label: "other", moved: true, cursor_x: 1, cursor_y: 1 });
            await flush();
            expect(h.api.windows.clearFloatingRedockHover).not.toHaveBeenCalled();
            expect(h.api.windows.resolveWindowAtCursor).not.toHaveBeenCalled();
        });

        it("docks at the position the DOM mouseup recorded, when the DOM release came first and carried the arm decision", async () => {
            h.arming.isArmed.mockReturnValue(true);
            h.arming.target.mockReturnValue("main-1");
            h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: "main-1", window_id: "w1" });
            h.reload.mockImplementation(async (oref: string) =>
                oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "tab9" }
            );
            const { gap } = mount();
            await flush();
            press(gap);
            document.dispatchEvent(mouse("mouseup", { screenX: 640, screenY: 360 }));
            // The release only recorded the decision on Windows: the host's event commits the redock.
            expect(h.api.windows.resolveWindowAtCursor).not.toHaveBeenCalled();
            ended({});
            await vi.waitFor(() => expect(h.redockFloaterPane).toHaveBeenCalledTimes(1));
            expect(h.api.windows.resolveWindowAtCursor).toHaveBeenCalledWith({
                x: 640,
                y: 360,
                exclude_label: LABEL,
            });
        });
    });

    it("closes the floater itself once a drag redock has returned and its tab is empty, without waiting for the watcher", async () => {
        h.arming.isArmed.mockReturnValue(true);
        h.arming.target.mockReturnValue("main-1");
        h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: "main-1", window_id: "w1" });
        h.reload.mockImplementation(async (oref: string) =>
            oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "tab9" }
        );
        // The saga takes the pane out of the floater's tab; the reactive watcher is lost (the plain read sees it, the graph does not).
        h.redockFloaterPane.mockImplementation(async () => {
            setPlainBlocks([]);
        });
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        const { gap } = mount();
        await flush();
        press(gap);
        document.dispatchEvent(mouse("mouseup", { screenX: 640, screenY: 360 }));
        h.listeners["window_drag_ended"]({ label: LABEL, moved: true });
        await vi.waitFor(() => expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL));
        expect(h.api.closeWindowByLabel).toHaveBeenCalledTimes(1);
        log.mockRestore();
    });

    it("brings the window that took the pane forward after a drag redock, before this one closes", async () => {
        h.arming.isArmed.mockReturnValue(true);
        h.arming.target.mockReturnValue("main-1");
        h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: "main-1", window_id: "w1" });
        h.reload.mockImplementation(async (oref: string) =>
            oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "tab9" }
        );
        h.redockFloaterPane.mockImplementation(async () => {
            setPlainBlocks([]);
        });
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        const { gap } = mount();
        await flush();
        press(gap);
        document.dispatchEvent(mouse("mouseup", { screenX: 640, screenY: 360 }));
        h.listeners["window_drag_ended"]({ label: LABEL, moved: true });
        await vi.waitFor(() => expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL));
        expect(h.api.focusWindow).toHaveBeenCalledWith("main-1");
        expect(h.api.focusWindow.mock.invocationCallOrder[0]).toBeLessThan(
            h.api.closeWindowByLabel.mock.invocationCallOrder[0]
        );
        log.mockRestore();
    });

    it("asks about unsaved text before a drag redock, and leaves the pane floating when the person keeps it", async () => {
        h.arming.isArmed.mockReturnValue(true);
        h.arming.target.mockReturnValue("main-1");
        h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: "main-1", window_id: "w1" });
        h.reload.mockImplementation(async (oref: string) =>
            oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "tab9" }
        );
        h.askBeforeMoving.mockResolvedValueOnce(false);
        const { gap } = mount();
        await flush();
        press(gap);
        document.dispatchEvent(mouse("mouseup", { screenX: 640, screenY: 360 }));
        h.listeners["window_drag_ended"]({ label: LABEL, moved: true });
        await vi.waitFor(() => expect(h.askBeforeMoving).toHaveBeenCalledWith(["b1"]));
        await flush();
        expect(h.redockFloaterPane).not.toHaveBeenCalled();
        expect(h.api.closeWindowByLabel).not.toHaveBeenCalled();
        expect(h.api.focusWindow).not.toHaveBeenCalled();
    });

    it("closes the floater after a drag redock even when this window's copy of the tab has not emptied yet, by reading the tab again", async () => {
        h.arming.isArmed.mockReturnValue(true);
        h.arming.target.mockReturnValue("main-1");
        h.api.windows.resolveWindowAtCursor.mockResolvedValue({ label: "main-1", window_id: "w1" });
        h.reload.mockImplementation(async (oref: string) => {
            if (oref.startsWith("tab:")) return { blockids: [] };
            return oref === "window:w1" ? { workspaceid: "ws2" } : { oid: "ws2", activetabid: "tab9" };
        });
        // The redock replied; the event stream has not delivered the emptied tab: the plain copy still lists the pane.
        h.redockFloaterPane.mockImplementation(async () => {});
        const log = vi.spyOn(console, "log").mockImplementation(() => {});
        const { gap } = mount();
        await flush();
        press(gap);
        document.dispatchEvent(mouse("mouseup", { screenX: 640, screenY: 360 }));
        h.listeners["window_drag_ended"]({ label: LABEL, moved: true });
        await vi.waitFor(() => expect(h.api.closeWindowByLabel).toHaveBeenCalledWith(LABEL));
        expect(h.api.closeWindowByLabel).toHaveBeenCalledTimes(1);
        log.mockRestore();
    });

    describe("the host's hover samples", () => {
        const hover = (payload: Record<string, unknown>) => h.listeners["floating-redock:hover-state"](payload);

        it("feeds them to the arming state while a drag is on, in CSS px", async () => {
            const { gap } = mount();
            await flush();
            press(gap);
            hover({ target_label: "main-1", cursor_x: 700, cursor_y: 400 });
            expect(h.arming.sample).toHaveBeenCalledWith(
                expect.objectContaining({ target: "main-1", x: 700, y: 400 })
            );
        });

        it("passes no position when the sample has none, and clears the indicator when told to", async () => {
            const { gap } = mount();
            await flush();
            press(gap);
            h.arming.sample.mockReturnValue({ clearIndicator: true });
            hover({ target_label: null });
            expect(h.arming.sample).toHaveBeenCalledWith(
                expect.objectContaining({ target: null, x: undefined, y: undefined })
            );
            expect(h.api.windows.clearFloatingRedockHover).toHaveBeenCalled();
        });

        it("ignores them when no drag is on", async () => {
            mount();
            await flush();
            hover({ target_label: "main-1", cursor_x: 1, cursor_y: 1 });
            expect(h.arming.sample).not.toHaveBeenCalled();
        });
    });

    it("does not listen for hover samples on other platforms", async () => {
        h.platform = { windows: false, mac: true, linux: false, wayland: false };
        mount();
        await flush();
        expect(h.listeners["floating-redock:hover-state"]).toBeUndefined();
        expect(h.listeners["window_drag_ended"]).toBeDefined();
        expect(h.listeners["window_drag_cancelled"]).toBeDefined();
    });
});

describe("FloatingPaneWorkspace: header drag on native Wayland (compositor move)", () => {
    beforeEach(() => {
        h.platform = { windows: false, mac: false, linux: true, wayland: true };
    });
    const press = (el: Element) =>
        el.dispatchEvent(mouse("mousedown", { screenX: 500, screenY: 300, clientX: 50, clientY: 10 }));
    const moveBy = (dx: number, buttons = 1) =>
        document.dispatchEvent(mouse("mousemove", { clientX: 50 + dx, clientY: 10, buttons }));

    it("starts the compositor's move once the press has moved, and does not poll the position", () => {
        const { gap } = mount();
        const ev = mouse("mousedown", { clientX: 50, clientY: 10 });
        gap.dispatchEvent(ev);
        expect(ev.defaultPrevented).toBe(true);
        expect(h.api.windows.getPosition).not.toHaveBeenCalled();
        moveBy(2);
        expect(h.api.windows.startDrag).not.toHaveBeenCalled();
        moveBy(10);
        expect(h.api.windows.startDrag).toHaveBeenCalledWith(LABEL);
        moveBy(20);
        expect(h.api.windows.startDrag).toHaveBeenCalledTimes(1);
    });

    it("forgets the press when the button came up unseen, or on a release", () => {
        const { gap } = mount();
        press(gap);
        moveBy(10, 0);
        moveBy(10);
        press(gap);
        document.dispatchEvent(mouse("mouseup", {}));
        moveBy(10);
        expect(h.api.windows.startDrag).not.toHaveBeenCalled();
    });
});

describe("FloatingPaneWorkspace: double-click on the header", () => {
    it("maximizes or restores the floater and keeps the header's own double-click from running", () => {
        const { gap } = mount();
        const ev = mouse("dblclick", {});
        const stop = vi.spyOn(ev, "stopPropagation");
        gap.dispatchEvent(ev);
        expect(h.api.windows.toggleFloatingMaximize).toHaveBeenCalledWith(LABEL, "b1");
        expect(stop).toHaveBeenCalled();
    });

    it("leaves a double-click on a header control, outside the header, or with another button alone", () => {
        const { button, body, gap } = mount();
        button.dispatchEvent(mouse("dblclick", {}));
        body.dispatchEvent(mouse("dblclick", {}));
        gap.dispatchEvent(mouse("dblclick", { button: 2 }));
        expect(h.api.windows.toggleFloatingMaximize).not.toHaveBeenCalled();
    });

    it("does nothing while the tab has no block yet", () => {
        h.blockIds = [];
        const { gap } = mount();
        gap.dispatchEvent(mouse("dblclick", {}));
        expect(h.api.windows.toggleFloatingMaximize).not.toHaveBeenCalled();
    });
});

describe("FloatingPaneWorkspace: unmounting", () => {
    it("removes its document listeners and unlistens from the host events", async () => {
        const { unmount } = mount();
        await flush();
        expect(Object.keys(h.listeners).sort()).toEqual(["window_drag_cancelled", "window_drag_ended"]);
        unmount();
        const header = document.createElement("div");
        header.dataset.role = "block-header";
        const edge = document.createElement("div");
        document.body.append(header, edge);
        header.dispatchEvent(mouse("mousedown", { screenX: 5, screenY: 5 }));
        header.dispatchEvent(mouse("dblclick", {}));
        edge.dispatchEvent(mouse("pointerdown", { clientX: 2, clientY: 400 }));
        expect(h.api.windows.getPosition).not.toHaveBeenCalled();
        expect(h.api.windows.toggleFloatingMaximize).not.toHaveBeenCalled();
        expect(h.api.windows.getRect).not.toHaveBeenCalled();
        expect(Object.keys(h.listeners)).toEqual([]);
    });

    it("unlistens at once when it unmounts before the host answers the listen", async () => {
        const resolvers: Array<(u: () => void) => void> = [];
        const unlisten = vi.fn();
        h.api.listen = vi.fn(() => new Promise<() => void>((r) => resolvers.push(r)));
        const { unmount } = mount();
        expect(resolvers.length).toBe(2);
        unmount();
        resolvers.forEach((r) => r(unlisten));
        await flush();
        expect(unlisten).toHaveBeenCalledTimes(2);
    });

    it("does not dock after it was unmounted mid-redock", async () => {
        h.arming.isArmed.mockReturnValue(true);
        h.arming.target.mockReturnValue("main-1");
        const resolve = h.unresolved<{ label: string; window_id: string }>();
        h.api.windows.resolveWindowAtCursor.mockImplementation(() => resolve.promise);
        const { gap, unmount } = mount();
        gap.dispatchEvent(mouse("mousedown", { screenX: 500, screenY: 300, clientX: 50, clientY: 10 }));
        await flush();
        document.dispatchEvent(mouse("mousemove", { screenX: 510, screenY: 330, buttons: 1 }));
        document.dispatchEvent(mouse("mouseup", { screenX: 700, screenY: 400 }));
        await vi.waitFor(() => expect(h.api.windows.resolveWindowAtCursor).toHaveBeenCalledTimes(1));
        unmount();
        resolve.resolve({ label: "main-1", window_id: "w1" });
        await flush();
        expect(h.reload).not.toHaveBeenCalled();
        expect(h.redockFloaterPane).not.toHaveBeenCalled();
    });
});
