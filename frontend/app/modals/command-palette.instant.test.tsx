// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The guard on the palette's instant path (docs/reports/REPORT_COMMAND_PALETTE_INSTANT_AUDIT_2026_11_28.md §4.3). The
// real modal, page lock and overlay hook run here; only the host, srv and the layout engine are stood in for. What a
// press, a typed character and Escape do in their own task reads nothing from the layout and calls no host or srv; what
// needs layout, the host or srv follows the frame that draws the result.
//
// `command-palette.fast-path.test.tsx` covers the search's cost with the overlay and the modal's lock replaced by
// nothing; this is the one that sees them.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal, Show, type JSX } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    commands: [] as unknown[],
    ran: [] as { at: string; inertAtRun: boolean }[],
    setClip: vi.fn(() => Promise.resolve()),
    seatsCalls: 0,
    fuses: 0,
    frame: "none" as "none" | "drawn",
}));
// The page lock marks the body's children inert only where the engine has the property, and decides when it loads.
vi.hoisted(() => {
    Object.defineProperty(HTMLElement.prototype, "inert", {
        configurable: true,
        get(this: HTMLElement) {
            return this.hasAttribute("inert");
        },
        set(this: HTMLElement, v: boolean) {
            this.toggleAttribute("inert", v);
        },
    });
});

vi.mock("@/app/store/command-registry", () => ({
    commandRegistry: { all: () => h.commands },
    isCommandAvailable: () => true,
}));
vi.mock("./palette-destinations", () => ({ destinationEntries: () => [] }));
vi.mock("./palette-tasks", () => ({ usePaletteTasks: () => () => [] }));
vi.mock("./palette-files", () => ({ FILES_GROUP: "WorkspaceFiles", usePaletteFiles: () => () => [] }));
vi.mock("./palette-vault", () => ({ usePaletteVault: () => () => [] }));
vi.mock("./palette-history", () => ({ usePaletteHistory: () => () => [] }));
vi.mock("./palette-settings", () => ({ peekSettingsEntries: () => [], loadSettingsEntries: async () => {} }));
vi.mock("@/app/store/keymodel", () => ({ disableGlobalKeybindings: () => {}, enableGlobalKeybindings: () => {} }));
vi.mock("@/app/keybindings", () => ({ shortcutFor: () => "", isKeyFor: () => false }));
vi.mock("@/app/store/focusManager", () => ({
    focusManager: { blockFocusAtom: () => null, ensureSelectionFocused: () => {} },
}));
vi.mock("@/util/app-api", () => ({
    getApi: () => ({ browserPanes: { setOverlayClip: h.setClip }, getWindowLabel: () => "main" }),
}));
vi.mock("@/app/platform/pane-rect-registry", async (importOriginal) => ({
    ...(await importOriginal<object>()),
    paneCount: () => 12,
    anyPaneIntersects: () => true,
    getPaneRect: () => undefined,
}));
vi.mock("@/app/tab/pane-stack-member", () => ({ usePaneStackMemberActive: () => () => true }));
vi.mock("@/app/workspace/window-tab-visibility", () => ({ useWindowTabDisplayed: () => () => true }));
// The agents' side: the runtime rows are in memory, the seats come from srv and never answer.
vi.mock("@/app/store/agent-runtime-live", () => ({
    sharedAgentRuntime: () => ({ rows: () => [] }),
    openAgentInActiveTab: async () => undefined,
}));
vi.mock("@/app/store/agent-pane-state-store", () => ({ getOpenDefinitionMap: () => new Map() }));
vi.mock("@/app/store/global", () => ({ pushNotification: () => {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/mps-events", () => ({ WpsEvent: { AgentsChanged: "agents:changed" } }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListAgentDefinitionsCommand: () => {
            h.seatsCalls++;
            return new Promise(() => {});
        },
        AgentOpenPanesCommand: () => new Promise(() => {}),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/view/agent/open-agent-panes", () => ({ mergeOpenDefinitions: () => new Map() }));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: async () => {} }));
vi.mock("fuse.js", async (importOriginal) => {
    const real = await importOriginal<{ default: new (...a: unknown[]) => object }>();
    return {
        default: class CountingFuse extends real.default {
            constructor(...a: unknown[]) {
                super(...a);
                h.fuses++;
            }
        },
    };
});

import { CommandPaletteModal } from "./command-palette";

// ── The page's layout, stood in for: every read of it is counted while `watching` is set ───────────────────────────────

const READS = ["getBoundingClientRect", "getComputedStyle", "offsetWidth", "offsetHeight", "clientWidth", "clientHeight", "scrollWidth", "scrollHeight", "scrollIntoView"] as const;
let watching = false;
let reads: string[] = [];
const restore: (() => void)[] = [];

function watchReads(): void {
    const count = (name: string) => {
        if (watching) reads.push(name);
    };
    const wrapMethod = (target: object, name: string, fallback?: () => unknown) => {
        const own = Object.getOwnPropertyDescriptor(target, name);
        // The stand-in wins where one is given: jsdom lays nothing out, so its own rectangle is empty and an empty one is no clip.
        const original = fallback ?? (own?.value as (...a: unknown[]) => unknown);
        Object.defineProperty(target, name, {
            configurable: true,
            writable: true,
            value: function (this: unknown, ...a: unknown[]) {
                count(name);
                return original?.apply(this, a);
            },
        });
        restore.push(() => (own ? Object.defineProperty(target, name, own) : delete (target as Record<string, unknown>)[name]));
    };
    const wrapGetter = (target: object, name: string) => {
        const own = Object.getOwnPropertyDescriptor(target, name);
        Object.defineProperty(target, name, {
            configurable: true,
            get(this: unknown) {
                count(name);
                return own?.get ? own.get.call(this) : 0;
            },
        });
        restore.push(() => (own ? Object.defineProperty(target, name, own) : delete (target as Record<string, unknown>)[name]));
    };
    wrapMethod(Element.prototype, "getBoundingClientRect", () => ({ x: 0, y: 0, left: 0, top: 0, right: 600, bottom: 300, width: 600, height: 300 }));
    wrapMethod(Element.prototype, "scrollIntoView", () => undefined);
    wrapMethod(window, "getComputedStyle", () => ({ visibility: "visible", getPropertyValue: () => "" }));
    for (const g of ["offsetWidth", "offsetHeight"]) wrapGetter(HTMLElement.prototype, g);
    for (const g of ["clientWidth", "clientHeight", "scrollWidth", "scrollHeight"]) wrapGetter(Element.prototype, g);
}

// ── The frame: animation frames, then the resize observers' first answers, then the tasks that follow the draw ─────────

let rafQueue: (() => void)[] = [];
const observers = new Set<{ cb: () => void; fired: boolean }>();

/** Draws one frame; returns the layout reads made in it, which are after the layout and so allowed. */
function drawFrame(): string[] {
    reads = [];
    watching = true;
    const run = rafQueue;
    rafQueue = [];
    for (const cb of run) cb();
    for (const o of observers) {
        if (!o.fired) {
            o.fired = true;
            o.cb();
        }
    }
    vi.advanceTimersByTime(0);
    h.frame = "drawn";
    watching = false;
    return reads.slice();
}

beforeEach(() => {
    vi.useFakeTimers();
    vi.stubGlobal("MessageChannel", undefined);
    vi.stubGlobal("requestAnimationFrame", (cb: () => void) => rafQueue.push(cb));
    vi.stubGlobal("cancelAnimationFrame", () => {});
    vi.stubGlobal(
        "ResizeObserver",
        class {
            entry: { cb: () => void; fired: boolean };
            constructor(cb: () => void) {
                this.entry = { cb, fired: false };
            }
            observe() {
                observers.add(this.entry);
            }
            disconnect() {
                observers.delete(this.entry);
            }
            unobserve() {}
        }
    );
    watchReads();
    h.frame = "none";
    h.ran = [];
    h.fuses = 0;
    h.seatsCalls = 0;
    h.setClip.mockClear();
    reads = [];
    rafQueue = [];
    observers.clear();
    h.commands = Array.from({ length: 80 }, (_, i) => ({
        id: `cmd:${i}`,
        label: `Command ${i}`,
        category: ["Open", "Tab", "Pane", "Window"][i % 4],
        execute: () => h.ran.push({ at: h.frame, inertAtRun: !!document.querySelector("[inert]") }),
    }));
});

afterEach(() => {
    cleanup();
    drawFrame(); // the page lock of a palette closed in the test is released by the frame that follows it
    for (const undo of restore.splice(0).reverse()) undo();
    vi.useRealTimers();
    vi.unstubAllGlobals();
    document.body.removeAttribute("style");
});

function Host(props: { children: (close: () => void) => JSX.Element }): JSX.Element {
    const [open, setOpen] = createSignal(true);
    return <Show when={open()}>{props.children(() => setOpen(false))}</Show>;
}

/** Runs `fn` with the layout reads counted, and returns what it read. */
async function readsDuring(fn: () => void): Promise<string[]> {
    reads = [];
    watching = true;
    try {
        fn();
        await Promise.resolve();
    } finally {
        watching = false;
    }
    return reads.slice();
}

const open = () => render(() => <Host>{(close) => <CommandPaletteModal close={close} />}</Host>);
const input = (): HTMLInputElement => document.querySelector<HTMLInputElement>(".command-palette-input")!;

describe("the palette's open, in the key's own task", () => {
    it("reads nothing from the layout, and calls neither the host nor srv", async () => {
        const seen = await readsDuring(() => void open());
        expect(seen).toEqual([]);
        expect(h.setClip).not.toHaveBeenCalled();
        expect(h.seatsCalls).toBe(0);
        expect(document.querySelector(".command-palette-item")).not.toBeNull();
    });

    it("has its rows in the document before the frame is drawn, and its clip and seats follow the frame", async () => {
        await readsDuring(() => void open());
        expect(document.querySelectorAll(".command-palette-item").length).toBeGreaterThan(0);
        // The overlay's rectangle is read in the frame, after layout, and goes to the host from there.
        expect(drawFrame()).toContain("getBoundingClientRect");
        await vi.advanceTimersByTimeAsync(0);
        drawFrame();
        await vi.advanceTimersByTimeAsync(0);
        expect(h.setClip).toHaveBeenCalled();
        expect(h.seatsCalls).toBe(1);
    });
});

describe("a typed character and the arrow keys", () => {
    it("a character reads nothing from the layout, and a no-match query builds the fuzzy index once", async () => {
        open();
        drawFrame();
        const letter = await readsDuring(() => {
            fireEvent.keyDown(input(), { key: "z" });
            fireEvent.input(input(), { target: { value: "zzq" } });
        });
        expect(letter).toEqual([]);
        await readsDuring(() => void fireEvent.input(input(), { target: { value: "zzqx" } }));
        await readsDuring(() => void fireEvent.input(input(), { target: { value: "zzqxy" } }));
        expect(h.fuses).toBe(1);
    });

    it("an arrow key asks the layout for the one thing it needs, the selected row's place, and nothing else", async () => {
        open();
        drawFrame();
        const seen = await readsDuring(() => void fireEvent.keyDown(input(), { key: "ArrowDown" }));
        expect(seen.filter((r) => r !== "scrollIntoView")).toEqual([]);
    });
});

describe("the page behind the palette", () => {
    // Setting `inert` on the window's content makes the browser work out the style of all of it again, on the open and
    // on the close: hundreds of milliseconds on a window of tens of thousands of elements, inside the press.
    it("is left as it was: not made inert and not scroll-locked, when it opens and when it closes", async () => {
        const page = document.createElement("main");
        document.body.append(page);
        const { unmount } = open();
        drawFrame();
        expect(page.hasAttribute("inert")).toBe(false);
        expect(document.body.style.overflow).not.toBe("hidden");
        expect(document.querySelector(".command-palette-input")).not.toBeNull();
        fireEvent.keyDown(document.querySelector(".modal-root")!, { key: "Escape" });
        drawFrame();
        expect(page.hasAttribute("inert")).toBe(false);
        unmount();
        page.remove();
    });

    it("keeps the caret: a field behind that takes focus while it is open is sent back to the search line", () => {
        const behind = document.createElement("textarea");
        document.body.append(behind);
        const { unmount } = open();
        drawFrame();
        input().focus();
        behind.focus();
        expect(document.activeElement).toBe(input());
        unmount();
        behind.remove();
    });

    it("lets the caret go once it is closed", () => {
        const behind = document.createElement("textarea");
        document.body.append(behind);
        open();
        drawFrame();
        fireEvent.keyDown(document.querySelector(".modal-root")!, { key: "Escape" });
        drawFrame();
        behind.focus();
        expect(document.activeElement).toBe(behind);
        behind.remove();
    });

    it("still takes a press outside the panel, which closes it and lands on nothing else", () => {
        const page = document.createElement("main");
        const behind = vi.fn();
        page.onclick = behind;
        document.body.append(page);
        const { unmount } = open();
        drawFrame();
        const backdrop = document.querySelector<HTMLElement>(".modal-backdrop")!;
        fireEvent.pointerDown(backdrop);
        fireEvent.click(backdrop);
        expect(document.querySelector(".command-palette-input")).toBeNull();
        expect(behind).not.toHaveBeenCalled();
        unmount();
        page.remove();
    });
});

describe("closing, in the key's own task", () => {
    it("Escape reads nothing, and the palette is gone in the key's task", async () => {
        open();
        drawFrame();
        const seen = await readsDuring(() => void fireEvent.keyDown(document.querySelector(".modal-root")!, { key: "Escape" }));
        expect(seen).toEqual([]);
        expect(document.querySelector(".command-palette-input")).toBeNull();
    });

    it("Enter runs the command after the page is live again, not in the key's task", async () => {
        open();
        drawFrame();
        const seen = await readsDuring(() => void fireEvent.keyDown(input(), { key: "Enter" }));
        expect(seen).toEqual([]);
        expect(h.ran).toEqual([]);
        drawFrame();
        expect(h.ran).toEqual([{ at: "drawn", inertAtRun: false }]);
    });
});
