// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for `renderPaneChromeShell` — the ONE `ViewModel.renderPaneChrome`
 * every pane type uses. Scoped to THIS file's own wiring — the shared tab
 * model (pane-tab-model.tsx) applied to `blockStack`, rename, and the
 * activate/close/add handlers' delegation to `layoutStack.ts`'s
 * primitives — not re-testing those
 * primitives themselves (see `frontend/layout/tests/layoutStack.test.ts`) or
 * `PaneHeaderTabStrip`'s own rendering rules (see that component's own test
 * file), both of which are mocked here.
 *
 * Spec: docs/specs/SPEC_PANE_TABS_UNIVERSAL_CMUX_REDESIGN_2026_09_17.md §4.1/§4.5.
 * Plan: docs/specs/PLAN_PANE_TABS_UNIVERSAL_IMPLEMENTATION_2026_09_17.md Task
 * Group C — this closes the "not yet for renderPaneChromeShell's own
 * tab-derivation/add/close logic" gap that plan explicitly flags as open.
 */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { slotOf } from "@/app/theme/palette";
import { contrastRatio } from "@/app/block/pane-color-scheme";
import { deltaE, tabPaint } from "@/app/theme/paint";
import { currentTabInk } from "@/app/tab/tab-ink";
import { resolveBackdrop } from "@/app/backdrop/meta";
import { registerPaneScope, releasePaneScope, scopeVars } from "@/app/backdrop/scope";

const headerCalls: any[] = [];
// When set, the header throws for the props it returns true for (a ViewModel that breaks the render).
let headerThrows: ((props: { viewModel: unknown }) => boolean) | undefined;
// Keyed <For>, like the real PaneTabStrip, so DOM-identity assertions hold.
vi.mock("./PaneHeaderTabStrip", async () => {
    const { For } = await import("solid-js");
    return {
        PaneHeaderTabStrip: (props: any) => {
            headerCalls.push(props);
            if (headerThrows?.(props)) throw new Error("header failed");
            return (
                <div data-testid="pane-header-tab-strip">
                    <For each={props.tabs}>
                        {(t: any) => (
                            <span data-testid={`tab-${props.getId(t)}`}>
                                {props.getIcon?.(t)}
                                {props.renderLabel ? props.renderLabel(t) : props.getLabel(t)}
                            </span>
                        )}
                    </For>
                </div>
            );
        },
    };
});

vi.mock("@/element/errorboundary", () => ({
    ErrorBoundary: (props: { children: unknown; fallback: unknown }) => {
        try {
            return props.children;
        } catch {
            return props.fallback;
        }
    },
}));

vi.mock("@/app/block/blockutil", () => ({
    blockViewToName: (view: string | undefined) => (view ? `View:${view}` : "(No View)"),
    blockViewToIcon: (view: string | undefined) => (view ? `icon-${view}` : "square"),
    getBlockHeaderIcon: (icon: string) => <i data-testid="tab-icon">{icon}</i>,
}));

const showPaneTabMenu = vi.fn();
const computeFocusRingBorderColor = vi.fn<(...args: unknown[]) => string | undefined>(() => undefined);
vi.mock("@/app/block/blockframe", () => ({
    showPaneTabMenu: (...args: any[]) => showPaneTabMenu(...args),
    computeFocusRingBorderColor: (...args: unknown[]) => computeFocusRingBorderColor(...args),
    // Meta-driven (not a fixed stub) so tabColors' per-block regression test
    // below can prove each tab's own color survives independently — a fixed
    // stub would pass even with reagent's P1 bug (PR #3484: every pill
    // reading the SAME shared atoms.tabAtom() collapsed every underline to
    // one tab-wide value).
    computeBlockActiveBorderColor: (meta: any) =>
        meta?.["frame:hue"] != null ? `underline-${meta["frame:hue"]}` : undefined,
    // Meta-driven, NOT a fixed stub: the real one returns two different
    // dark-theme colors depending on meta.view, and a fixed stub is exactly
    // what hid reagent's P1 (the tail's neutral was keyed on the ACTIVE
    // block's meta, so it moved between an agent tab and a terminal tab).
    computeBlockTabPillNeutralBg: (meta: any) => `neutral-${meta?.view ?? "none"}`,
    // Meta-driven for the same reason as the two above: headerTailBg's whole
    // job is to compare these resolved values across tabs, so a fixed stub
    // would make every pane look single-colored and pass vacuously.
    // `test:widgethue` stands in for a widget-type color (pane-identity.ts):
    // counted unless the caller asks for identities only.
    computeBlockColorBg: (meta: any, _light: boolean, opts?: { widget?: boolean }) =>
        meta?.["frame:hue"] != null
            ? `color-${meta["frame:hue"]}`
            : opts?.widget !== false && meta?.["test:widgethue"] != null
              ? `color-w${meta["test:widgethue"]}`
              : undefined,
    // Takes no meta at all — that is the fix. Any test asserting this value
    // is asserting "the tail cannot vary with the active tab".
    computeMixedPaneHeaderBg: () => "mixed-default",
}));

// Whether the window's theme is a light one (pane-identity.ts reads it from the window).
let lightTheme = false;
vi.mock("@/app/block/pane-identity", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/block/pane-identity")>()),
    isLightThemeActive: () => lightTheme,
}));

// What the file-drop controller says each pane should draw (the controller has its own tests).
const [dropStates, setDropStates] = createSignal<ReadonlyMap<string, unknown>>(new Map());
vi.mock("@/app/drag/file-drop", async (importOriginal) => ({
    ...(await importOriginal<typeof import("@/app/drag/file-drop")>()),
    paneDropState: (blockId: () => string | undefined) => () => {
        const id = blockId();
        return id ? dropStates().get(id) : undefined;
    },
}));

const showContextMenu = vi.fn();
vi.mock("@/app/store/contextmenu", () => ({
    ContextMenuModel: {
        showContextMenu: (...args: any[]) => showContextMenu(...args),
        // The "+" picker is a live menu; for these tests its first build is the menu.
        showLiveContextMenu: (build: () => unknown[], ev: unknown) => showContextMenu(build(), ev),
    },
}));

// Backed by real Solid signals (not a plain Map) — required to actually prove
// the ReAgent P1 regression fix (every stack member's block data, not just
// the active one, must be read via the reactive getMuxObjectAtom accessor,
// not getObjectValue's non-reactive snapshot). A plain-Map-returning mock
// would pass even with the bug, since it re-reads current state on every
// call regardless of whether Solid actually tracked a dependency.
// `connections.<host>` in settings, for the remote swatch on a tab.
let testConnections: Record<string, any> = {};
const objectSignals = new Map<string, ReturnType<typeof createSignal<any>>>();
function signalFor(oref: string) {
    let sig = objectSignals.get(oref);
    if (!sig) {
        sig = createSignal<any>(undefined);
        objectSignals.set(oref, sig);
    }
    return sig;
}
function setObjectValue(oref: string, value: any) {
    signalFor(oref)[1](value);
}
vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (otype: string, oid: string) => `${otype}:${oid}`,
        getMuxObjectAtom: (oref: string) => signalFor(oref)[0],
        getObjectValue: (oref: string) => signalFor(oref)[0](),
    },
    atoms: {
        fullConfigAtom: () => ({ widgets: {}, settings: {}, connections: testConnections }),
        tabAtom: () => ({ meta: {} }),
    },
    // pane-tab-picker.ts surfaces a failed add as a toast — unused on the
    // success paths here, but the module imports it at load time.
    pushNotification: vi.fn(),
    // tabColors' theme-polarity read (PaneChrome.tsx) — no test here cares
    // about theme, so a fixed "no theme set" accessor is enough.
    getSettingsKeyAtom: () => () => undefined,
}));

// The locate flash's own logic is covered in util/pane-locate.test.ts; here the
// DOM-facing parts are doubled so the test pins how the pane drives them.
let slotWait = 0;
const showLocateFlash = vi.fn((_host: HTMLElement, _opts: unknown) => stopLocateFlash);
const stopLocateFlash = vi.fn();
vi.mock("@/app/util/pane-locate", async (importOriginal) => {
    const real = await importOriginal<typeof import("@/app/util/pane-locate")>();
    return {
        ...real,
        // Seen and still whenever the pane's own conditions hold.
        samplePane: (_el: unknown, holds: boolean) => (holds ? { ok: true, box: "0,0,10,10" } : { ok: false, box: "" }),
        locateSlotWaitMs: () => slotWait,
        recordLocateStart: () => {},
        showLocateFlash: (host: HTMLElement, opts: unknown) => showLocateFlash(host, opts),
    };
});

let capturedOnSelect: ((blockDef: any) => void) | undefined;
const buildPaneWidgetMenuItemsMock = vi.fn((_wmap: any, _settings: any, onSelect: any) => {
    capturedOnSelect = onSelect;
    return [{ label: "Browser", click: () => onSelect({ meta: { view: "browser" } }) }];
});
vi.mock("@/app/window/action-widgets-config", () => ({
    buildPaneWidgetMenuItems: (...args: any[]) => (buildPaneWidgetMenuItemsMock as any)(...args),
}));

const addWidgetAsPaneTab = vi.fn().mockResolvedValue(undefined); // real one is async — the picker chains .catch() on it
const closeBlockInStack = vi.fn();
const setActiveBlockInStack = vi.fn();
const moveBlockInStack = vi.fn();
const moveBlocksInStack = vi.fn();
let mockLayoutModel: any;
// SPEC_PANE_CHROME_LAYOUT_MODEL_TAB_BINDING_2026_09_18.md — the real bug this
// spy exists to catch: `renderPaneChromeShell` used to resolve its own
// `layoutModel` via `getLayoutModelForStaticTab()` (whichever tab is
// GLOBALLY active right now), not via `nodeModel.layoutModel` (the tab THIS
// pane actually lives in). Those two silently diverge whenever a pane's
// chrome first constructs before its own tab becomes active — e.g. every
// new tab's default agent pane, seeded by `applyTabPreset` while the tab is
// still `activate: false` (`tab-actions.ts`'s `createTab()`). The
// production fix removed the import outright; this spy is the regression
// guard — it must never be called again, from any test in this file,
// including every pre-existing one above (none of them mock it a "right"
// answer, so a reintroduced call would immediately return `undefined` and
// throw when dereferenced).
const getLayoutModelForStaticTabSpy = vi.fn();
vi.mock("@/layout/index", () => ({
    addWidgetAsPaneTab: (...args: any[]) => addWidgetAsPaneTab(...args),
    closeBlockInStack: (...args: any[]) => closeBlockInStack(...args),
    setActiveBlockInStack: (...args: any[]) => setActiveBlockInStack(...args),
    moveBlockInStack: (...args: any[]) => moveBlockInStack(...args),
    moveBlocksInStack: (...args: any[]) => moveBlocksInStack(...args),
    moveBlocksToTab: () => {},
    mergeableDocumentPanes: () => [],
    mergeDocumentPanesInStack: () => Promise.resolve(),
    tabOfBlock: () => undefined,
    getLayoutModelForStaticTab: (...args: any[]) => getLayoutModelForStaticTabSpy(...args),
}));

vi.mock("@/layout/lib/layoutNode", () => ({
    findNode: (root: any) => root,
    // Every block is in this layout: none is a pill from another window tab (pane-foreign-tab.test.ts).
    findNodeByBlockId: () => ({}),
}));

// The meta write behind a tab's remembered name has its own tests (pane-tab-persist.test.ts); here
// it is only recorded.
const persisted: any[] = [];
vi.mock("./pane-tab-persist", () => ({ persistTabInfo: (info: any) => void persisted.push(info) }));

import { fireEvent } from "@solidjs/testing-library";
import { renderPaneChromeShell } from "./PaneChrome";
import { emitPaneLocate, LOCATE_COALESCE_MS, onPaneLocatePlay } from "@/app/util/pane-locate";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { stubPaneTab } from "@/app/block/pane-tab-test-utils";
import type { PaneTabDescriptor } from "./pane-tab-model";
import { paneTabSelection, resetPaneTabSelection, togglePaneTabSelected } from "./pane-tab-selection";
import { registerPaneStrip } from "./pane-strip-registry";
import { beginClosingBlock } from "@/layout/lib/layoutClosing";

// A test view type whose manifest carries only a pane-tab descriptor.
const unregisterTestTabs: (() => void)[] = [];
function registerPaneTabDescriptor(view: string, tab: PaneTabDescriptor): void {
    unregisterTestTabs.push(registerPaneTab(stubPaneTab(view, { tab })));
}
afterEach(() => {
    while (unregisterTestTabs.length) unregisterTestTabs.pop()!();
});

function fakeNodeModel(overrides: Record<string, any> = {}): any {
    return {
        nodeId: "node-1",
        // `renderPaneChromeShell` reads `nodeModel.layoutModel` directly now
        // (not `getLayoutModelForStaticTab()` — see that field's own doc
        // comment, layout/lib/types.ts, and
        // SPEC_PANE_CHROME_LAYOUT_MODEL_TAB_BINDING_2026_09_18.md), so every
        // fake NodeModel must carry whichever `mockLayoutModel` its own test
        // already set up. Every call site below assigns `mockLayoutModel`
        // before calling `fakeNodeModel()`, so this always picks up the
        // right one.
        layoutModel: mockLayoutModel,
        activeBlockId: () => "b1",
        isFocused: () => false,
        numLeafs: () => 1,
        focusNode: vi.fn(),
        activeViewModel: () => null,
        ...overrides,
    };
}

function fakeLayoutModel(blockStack: string[]): any {
    return {
        localTreeStateAtom: () => {},
        treeState: { rootNode: { data: { blockStack } } },
    };
}

beforeEach(() => {
    objectSignals.clear();
    testConnections = {};
    headerCalls.length = 0;
    headerThrows = undefined;
    lightTheme = false;
    setDropStates(new Map());
    computeFocusRingBorderColor.mockClear();
    showContextMenu.mockClear();
    showPaneTabMenu.mockClear();
    buildPaneWidgetMenuItemsMock.mockClear();
    addWidgetAsPaneTab.mockClear();
    closeBlockInStack.mockClear();
    setActiveBlockInStack.mockClear();
    moveBlockInStack.mockReset();
    moveBlocksInStack.mockReset();
    resetPaneTabSelection();
    getLayoutModelForStaticTabSpy.mockClear();
    capturedOnSelect = undefined;
});

afterEach(() => cleanup());

describe("renderPaneChromeShell — tab derivation", () => {
    function labels() {
        const h = headerCalls.at(-1);
        return h.tabs.map((id: string) => h.getLabel(id));
    }
    function iconClasses() {
        return screen.getAllByTestId(/^tab-/).map((el) => el.querySelector("i")?.className ?? "");
    }

    it("a lone tab is still a pill, so the header looks the same at one tab as at many", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        expect(headerCalls[0].tabs).toEqual(["b1"]);
    });

    it("a pane with no stack yet shows its own active block as the one tab", () => {
        mockLayoutModel = fakeLayoutModel([]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);

        expect(headerCalls[0].tabs).toEqual(["b1"]);
    });

    it("a 2+ member stack yields one tab per member, label from frame:title falling back to blockViewToName", () => {
        setObjectValue("block:b1", { meta: { "frame:title": "My Title" } });
        setObjectValue("block:b2", { meta: { view: "browser" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        expect(headerCalls[0].tabs).toEqual(["b1", "b2"]);
        expect(labels()).toEqual(["My Title", "View:browser"]);
        expect(screen.getByText("My Title")).toBeInTheDocument();
        expect(screen.getByText("View:browser")).toBeInTheDocument();
    });

    it("turns the hover card off for a browser tab and keeps it for the others (it sat over the address bar)", () => {
        setObjectValue("block:b1", { meta: { view: "agent" } });
        setObjectValue("block:b2", { meta: { view: "browser" } });
        setObjectValue("block:b3", { meta: { view: "term" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2", "b3"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);
        const h = headerCalls.at(-1);
        expect(h.getTooltipOff("b2")).toBe(true);
        expect(h.getTooltipOff("b1")).toBe(false);
        expect(h.getTooltipOff("b3")).toBe(false);
        // The pill still shows its name.
        expect(screen.getByText("View:browser")).toBeInTheDocument();
    });

    it("gives every tab an icon: frame:icon first, falling back to blockViewToIcon(view)", () => {
        setObjectValue("block:b1", { meta: { "frame:icon": "rocket" } });
        setObjectValue("block:b2", { meta: { view: "browser" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        const classes = iconClasses();
        expect(classes[0]).toContain("fa-rocket");
        expect(classes[1]).toContain("fa-icon-browser");
    });

    it("keeps each tab's icon when another tab is added", () => {
        setObjectValue("block:b1", { meta: { view: "browser" } });
        const [stack, setStack] = createSignal(["b1"]);
        mockLayoutModel = {
            localTreeStateAtom: () => stack(),
            treeState: {
                get rootNode() {
                    return { data: { blockStack: stack() } };
                },
            },
        };
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);
        const before = screen.getByTestId("tab-b1").querySelector("i");
        expect(before?.className).toContain("fa-icon-browser");

        setObjectValue("block:b2", { meta: { view: "sysinfo" } });
        setStack(["b1", "b2"]);

        // Same element, not a rebuilt one: nothing about b1's icon changed.
        expect(screen.getByTestId("tab-b1").querySelector("i")).toBe(before);
        expect(screen.getByTestId("tab-b2").querySelector("i")?.className).toContain("fa-icon-sysinfo");
    });

    it("uses a registered descriptor's label and icon, numbering by position among the same view type", () => {
        registerPaneTabDescriptor("test-shell", {
            label: ({ ordinal }) => `Shell ${ordinal}`,
            icon: () => ({ kind: "fa", name: "terminal" }),
        });
        setObjectValue("block:b1", { meta: { view: "test-shell" } });
        setObjectValue("block:b2", { meta: { view: "browser" } });
        setObjectValue("block:b3", { meta: { view: "test-shell" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2", "b3"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        expect(labels()).toEqual(["Shell 1", "View:browser", "Shell 2"]);
        expect(iconClasses()[2]).toContain("fa-terminal");
    });

    it("remembers the active tab's live name once it's no longer active", () => {
        setObjectValue("block:b1", { meta: { view: "browser" } });
        setObjectValue("block:b2", { meta: { view: "browser" } });
        const [active, setActive] = createSignal("b1");
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() =>
            renderPaneChromeShell(
                fakeNodeModel({
                    activeBlockId: active,
                    activeViewModel: () => (active() === "b1" ? { viewName: () => "Example Domain" } : null),
                }),
                <div>content</div>
            ) as any
        );
        expect(labels()[0]).toBe("Example Domain");

        setActive("b2");

        expect(labels()[0]).toBe("Example Domain");
    });

    it("clicking through a stack that has just mounted leaves every tab's name as its meta holds it", () => {
        for (const [id, name] of [["b1", "Alpha"], ["b2", "Beta"], ["b3", "Gamma"]]) {
            setObjectValue(`block:${id}`, { meta: { view: "browser", "pane:label": name } });
        }
        const [active, setActive] = createSignal("b1");
        mockLayoutModel = fakeLayoutModel(["b1", "b2", "b3"]);
        // A browser tab that becomes active is a fresh ViewModel: stand-in names until its page reports.
        const standIn = (id: string) => ({ blockId: id, viewName: () => "Browser", viewNameIsPlaceholder: () => true });
        render(() =>
            renderPaneChromeShell(
                fakeNodeModel({ activeBlockId: active, activeViewModel: () => standIn(active()) }),
                <div>content</div>
            ) as any
        );
        expect(labels()).toEqual(["Alpha", "Beta", "Gamma"]);

        for (const id of ["b2", "b3", "b1", "b3"]) {
            setActive(id);
            expect(labels()).toEqual(["Alpha", "Beta", "Gamma"]);
        }
    });

    it("hands the active tab's real live name to the meta writer, and not a stand-in", () => {
        persisted.length = 0;
        setObjectValue("block:b1", { meta: { view: "browser" } });
        setObjectValue("block:b2", { meta: { view: "browser" } });
        const [name, setName] = createSignal({ text: "Browser", placeholder: true });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() =>
            renderPaneChromeShell(
                fakeNodeModel({
                    activeBlockId: () => "b1",
                    activeViewModel: () => ({
                        blockId: "b1",
                        viewName: () => name().text,
                        viewNameIsPlaceholder: () => name().placeholder,
                    }),
                }),
                <div>content</div>
            ) as any
        );
        expect(persisted.every((i) => i.persist === undefined)).toBe(true);

        setName({ text: "Example Domain", placeholder: false });

        expect(persisted.filter((i) => i.blockId === "b1" && i.persist?.name === "Example Domain").length).toBeGreaterThan(0);
        expect(persisted.every((i) => i.blockId === "b1" || i.persist === undefined)).toBe(true);
    });

    // ReAgent P1 regression: a BACKGROUND (non-active) tab's own meta must be
    // read reactively (getMuxObjectAtom), not via getObjectValue's
    // non-reactive snapshot — otherwise a rename or icon change on a tab
    // that isn't currently active never updates its pill. b2 here is never
    // the active member (activeBlockId stays "b1" throughout).
    it("reacts to a background tab's own meta changing, without any tree-state change", () => {
        setObjectValue("block:b1", { meta: { "frame:title": "Active" } });
        setObjectValue("block:b2", { meta: { "frame:title": "Original" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);

        expect(screen.getByText("Original")).toBeInTheDocument();

        setObjectValue("block:b2", { meta: { "frame:title": "Renamed" } });

        expect(screen.getByText("Renamed")).toBeInTheDocument();
        expect(screen.queryByText("Original")).not.toBeInTheDocument();
    });
});

// reagent P1, PR #3484: tabColors used to call computeFocusRingBorderColor
// with the SAME shared tab meta for every pill — a tab-wide override (the
// since-removed bg:activebordercolor tier) collapsed every pill's underline
// to one shared value instead of each block's own color. Fixed by switching
// to computeBlockActiveBorderColor, a pure per-block helper.
describe("renderPaneChromeShell — remote swatch on a tab", () => {
    it("a tab on a remote with a colour shows it; a local tab and an uncoloured remote show none", () => {
        testConnections = { db1: { "display:color": "#e5484d" }, web2: {} };
        setObjectValue("block:b1", { meta: { view: "term", connection: "db1" } });
        setObjectValue("block:b2", { meta: { view: "term" } });
        setObjectValue("block:b3", { meta: { view: "term", connection: "web2" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2", "b3"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        const swatch = (id: string) => screen.getByTestId(`tab-${id}`).querySelector<HTMLElement>(".pane-tab-swatch");
        expect(swatch("b1")?.style.background).toBe("rgb(229, 72, 77)");
        expect(swatch("b2")).toBeNull();
        expect(swatch("b3")).toBeNull();
    });
});

describe("renderPaneChromeShell — unseen turns on a tab", () => {
    it("a tab whose turns finished unseen carries the dot on its own pill, whichever tab is active", async () => {
        const { noteTurnLedger, resetTurnAwareness } = await import("@/app/store/turn-awareness");
        resetTurnAwareness();
        setObjectValue("block:b1", { meta: { view: "term" } });
        setObjectValue("block:b2", { meta: { view: "term" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        noteTurnLedger("b2", { turnId: "t1", end: "completed", trigger: { kind: "schedule", external: true } } as any, false);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        const dot = (id: string) => screen.getByTestId(`tab-${id}`).querySelector(".block-frame-unseen-turns");
        expect(dot("b2")).not.toBeNull();
        expect(dot("b1")).toBeNull();
        resetTurnAwareness();
    });
});

describe("renderPaneChromeShell — per-tab pane color", () => {
    it("each stack member's own color survives independently — no collapse to a shared value", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: { "frame:hue": 20 } });
        setObjectValue("block:b3", { meta: {} }); // no color of its own
        mockLayoutModel = fakeLayoutModel(["b1", "b2", "b3"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);

        // What a pill paints is theme/paint.ts's call for the block's own slot, the one a window tab uses.
        const painted = (hue: number) => {
            const p = tabPaint(slotOf(hue)!, false, currentTabInk());
            return { underline: p.bar, background: p.unselected, activeBackground: p.selected, hoverBackground: p.unselectedHover, neutralBackground: "neutral-none" };
        };
        const h = headerCalls.at(-1);
        expect(h.getColor("b1")).toEqual(painted(10));
        expect(h.getColor("b2")).toEqual(painted(20));
        expect(h.getColor("b1")?.underline).not.toBe(h.getColor("b2")?.underline);
        expect(h.getColor("b3")).toEqual({ underline: undefined, background: undefined, activeBackground: undefined, hoverBackground: undefined, neutralBackground: "neutral-none" });
    });

    it("a pill's hover is a tone of its own, one step from its resting fill, never the resting fill", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);

        const c = headerCalls.at(-1).getColor("b1")!;
        expect(c.hoverBackground).toMatch(/^#[0-9a-f]{6}$/);
        expect(c.hoverBackground).not.toBe(c.background);
        expect(deltaE(c.background!, c.hoverBackground!)).toBeLessThan(6);
    });

    it("an uncolored tab still gets an opaque neutral background, so the header's active-tab tint never shows through it", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 180 } });
        setObjectValue("block:b2", { meta: {} });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);

        expect(headerCalls.at(-1).getColor("b2")?.neutralBackground).toBe("neutral-none");
    });
});

// SPEC_PANE_HEADER_TAIL_COLOR_2026_09_21.md: the header row is ONE element
// painted with the active block's color, and the tab strip sits on top of
// it — so the leftover "tail" (the "+" and the bar out to the end icons)
// changed color on every tab switch in a pane whose tabs have different
// colors. A pane with several colors has no single color to be about, so
// the tail goes app-default instead of picking one.
describe("renderPaneChromeShell — a pane with a backdrop", () => {
    const yellow = { kind: "color", hex: "#fff6b0", polarity: "follow", version: 1 };

    afterEach(() => releasePaneScope("b1"));

    it("takes the scope of the tab in front on its root, so the header and strip draw in the pane's colours", () => {
        setObjectValue("block:b1", { meta: { view: "agent", "frame:hue": 270, backdrop: yellow } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        const vars = scopeVars(resolveBackdrop({ backdrop: yellow }, "dark")!.derived);
        registerPaneScope("b1", vars);
        const { container } = render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);
        const root = container.querySelector<HTMLElement>(".pane-stack")!;
        expect(root.hasAttribute("data-backdrop")).toBe(true);
        expect(root.style.getPropertyValue("--surface")).toBe(vars["--surface"]);
        expect(root.style.getPropertyValue("--ink-text")).toBe(vars["--ink-text"]);
        // The theme tokens are non-inherited: the shadow carries the pane's colours down its subtree.
        expect(root.style.getPropertyValue("--lx-surface")).toBe(vars["--surface"]);
        expect(root.style.getPropertyValue("--lx-main-text-color")).toBe(vars["--main-text-color"]);
    });

    it("a pane with no scope keeps the window's colours: no attribute and no properties", () => {
        setObjectValue("block:b1", { meta: { view: "agent", "frame:hue": 270 } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        const { container } = render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);
        const root = container.querySelector<HTMLElement>(".pane-stack")!;
        expect(root.hasAttribute("data-backdrop")).toBe(false);
        expect(root.style.getPropertyValue("--surface")).toBe("");
        expect(root.style.getPropertyValue("--lx-surface")).toBe("");
        expect(root.style.getPropertyValue("--lx-main-text-color")).toBe("");
    });

    it("draws the focused ring in the identity colour moved to read on the pane's layers, and the resting ring as it was", () => {
        setObjectValue("block:b1", { meta: { view: "agent", "frame:hue": 270, backdrop: yellow } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        computeFocusRingBorderColor.mockImplementation(() => "#fa81a4");
        const d = resolveBackdrop({ backdrop: yellow }, "dark")!.derived;
        const ring = (focused: boolean) => {
            const { container, unmount } = render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1", isFocused: () => focused }), <div>content</div>) as any);
            const value = (container.querySelector(".pane-stack") as HTMLElement).style.getPropertyValue("--pane-ring-color");
            unmount();
            return value;
        };
        const focused = ring(true);
        for (const layer of Object.values(d.surfaces)) expect(contrastRatio(focused, layer), `ring on ${layer}`).toBeGreaterThanOrEqual(4.5);
        expect(ring(false)).not.toBe(focused);
        computeFocusRingBorderColor.mockImplementation(() => undefined);
    });

    it("paints a pill for the side of the pane's own surface, with a fill its label reads on", () => {
        setObjectValue("block:b1", { meta: { view: "agent", "frame:hue": 270, backdrop: yellow } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);
        const c = headerCalls.at(-1).getColor("b1")!;
        const d = resolveBackdrop({ backdrop: yellow }, "dark")!.derived;
        const own = tabPaint(slotOf(270)!, d.scheme === "light", { selected: d.ink.text, unselected: d.ink.muted }, d.surfaces.surface);
        expect(c.background).toBe(own.unselected);
        expect(c.activeBackground).toBe(own.selected);
        expect(c.edge).toBe(own.edge);
        expect(c.neutralBackground).toBe(d.surfaces.surface);
        expect(c.background).not.toBe(tabPaint(slotOf(270)!, false, undefined).unselected);
    });
});

describe("renderPaneChromeShell — pills in a pane whose tabs differ", () => {
    const yellow = { kind: "color", hex: "#fff6b0", polarity: "follow", version: 1 };

    it("every pill is fitted to the ink of the tab in front, since the strip's labels are drawn in it", () => {
        setObjectValue("block:b1", { meta: { view: "agent", "frame:hue": 270, backdrop: yellow } });
        setObjectValue("block:b2", { meta: { view: "term", "frame:hue": 10 } }); // takes no backdrop
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);
        const d = resolveBackdrop({ backdrop: yellow }, "dark")!.derived;
        const ink = { selected: d.ink.text, unselected: d.ink.muted };
        const h = headerCalls.at(-1);
        expect(h.getColor("b1").background).toBe(tabPaint(slotOf(270)!, true, ink).unselected);
        expect(h.getColor("b2").background).toBe(tabPaint(slotOf(10)!, true, ink).unselected);
        expect(h.getColor("b2").neutralBackground).toBe(d.surfaces.surface);
    });

    it("with a plain tab in front, a pill of a tab that has a backdrop is painted for the window, as the strip's labels are", () => {
        setObjectValue("block:b1", { meta: { view: "agent", "frame:hue": 270, backdrop: yellow } });
        setObjectValue("block:b2", { meta: { view: "term", "frame:hue": 10 } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b2" }), <div>content</div>) as any);
        expect(headerCalls.at(-1).getColor("b1").background).toBe(tabPaint(slotOf(270)!, false, currentTabInk()).unselected);
    });
});

describe("renderPaneChromeShell — header tail color", () => {
    /** Renders with `activeId` active and returns the headerBgOverride the
     *  shell handed down. The whole point of the rule is that this value
     *  does NOT depend on activeId, so every test below checks it across
     *  every tab rather than trusting one. */
    function tailBgWithActive(stack: string[], activeId: string): string | undefined {
        mockLayoutModel = fakeLayoutModel(stack);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => activeId }), <div>content</div>) as any);
        const bg = headerCalls.at(-1).headerBgOverride;
        cleanup();
        return bg;
    }
    function tailBgAcrossEveryActiveTab(stack: string[]): (string | undefined)[] {
        return stack.map((id) => tailBgWithActive(stack, id));
    }

    // When the tabs AGREE, this memo hands back nothing at all and
    // BlockFrame_Header keeps doing exactly what it always did — that is
    // what makes "single-tab panes are byte-identical to today" true by
    // construction rather than by matching a value.
    it("sends no override when a lone tab has a color of its own", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        expect(tailBgWithActive(["b1"], "b1")).toBeUndefined();
    });

    it("sends no override when a lone tab has no color", () => {
        setObjectValue("block:b1", { meta: {} });
        expect(tailBgWithActive(["b1"], "b1")).toBeUndefined();
    });

    it("sends no override when every tab agrees on one color", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: { "frame:hue": 10 } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual([undefined, undefined]);
    });

    it("sends no override when no tab has a color", () => {
        setObjectValue("block:b1", { meta: {} });
        setObjectValue("block:b2", { meta: {} });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual([undefined, undefined]);
    });

    it("overrides with the fixed default when tabs have different colors, whichever is active", () => {
        // The reported bug: selecting Swarm turned the whole bar teal,
        // selecting Terminal 1 turned it magenta.
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: { "frame:hue": 20 } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual(["mixed-default", "mixed-default"]);
    });

    // REPORT_PANE_TAB_COLOR_BEST_PRACTICES_2026_10_02.md §6 P2: identities, not
    // tabs. An uncoloured tab (Accounts beside AgentX) is not a second identity,
    // so the pane keeps its one agent's tint — the SAME value whichever tab is
    // active, so the tail still never moves on a tab switch.
    it("one colored + one uncolored tab keeps that one identity's tint, whichever is active", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: {} });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual(["color-10", "color-10"]);
    });

    it("an uncoloured tab does not make two identities agree — two colours plus an uncoloured tab stay neutral", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: {} });
        setObjectValue("block:b3", { meta: { "frame:hue": 20 } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2", "b3"])).toEqual(["mixed-default", "mixed-default", "mixed-default"]);
    });

    // SPEC_WIDGET_DEFAULT_PANE_COLORS_2026_10_05.md §3.8: a widget-type color
    // is not an identity, so it never competes with an agent's tint.
    it("a tab colored only by its widget type does not compete with an identity", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: { "test:widgethue": 240 } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual(["color-10", "color-10"]);
    });

    it("tabs sharing one widget color send no override; two widget colors are neutral", () => {
        setObjectValue("block:b1", { meta: { "test:widgethue": 240 } });
        setObjectValue("block:b2", { meta: { "test:widgethue": 240 } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual([undefined, undefined]);
        setObjectValue("block:b2", { meta: { "test:widgethue": 60 } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual(["mixed-default", "mixed-default"]);
    });

    it("two of three tabs agreeing is not agreement", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b3", { meta: { "frame:hue": 20 } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2", "b3"])).toEqual([
            "mixed-default",
            "mixed-default",
            "mixed-default",
        ]);
    });

    // reagent P1, PR #3492. The neutral used to be
    // computeBlockTabPillNeutralBg(ACTIVE block's meta), whose dark-theme
    // return value differs for view:"agent" vs anything else — so in a
    // mixed agent+terminal pane (the spec's own motivating example) the
    // tail changed color on every switch between them, which is the very
    // bug this whole feature removes. The mock is meta-driven so this
    // fails loudly if the active block's meta is ever consulted again.
    it("an agent tab and a non-agent tab give the SAME tail, though their own neutrals differ", () => {
        setObjectValue("block:b1", { meta: { view: "agent", "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: { view: "term", "frame:hue": 20 } });
        const [agentActive, termActive] = tailBgAcrossEveryActiveTab(["b1", "b2"]);
        expect(agentActive).toBe(termActive);
        expect(agentActive).toBe("mixed-default");
    });

    // reagent P1 on #3492: the case that shipped broken and untested.
    //
    // Neither tab has a color, so keying the distinctness set on the color
    // alone collapsed both to `undefined`, read the pane as "agreed", and
    // sent NO override — handing the header back to BlockFrame_Header's own
    // fallback, which branches on `meta.view`. The non-agent tab then got
    // NON_AGENT_DEFAULT_HEADER_BG while the agent tab stayed translucent,
    // so the tail changed colour on every switch: precisely the bug this
    // whole component exists to remove, surviving in the one shape none of
    // the other tests cover.
    //
    // Asserted as "same across every active tab" rather than against a
    // literal, because that invariant IS the feature.
    it("two UNCOLORED tabs of different views still give one stable tail", () => {
        // Agent's uncolored header keeps the theme surface — its manifest's
        // `header: "surface"` capability (Pane Tab contract Phase 5).
        unregisterTestTabs.push(
            registerPaneTab(stubPaneTab("agent", { capabilities: { header: "surface" } }))
        );
        setObjectValue("block:b1", { meta: { view: "agent" } });
        setObjectValue("block:b2", { meta: { view: "term" } });
        const [agentActive, termActive] = tailBgAcrossEveryActiveTab(["b1", "b2"]);
        expect(agentActive).toBe(termActive);
        expect(agentActive).toBe("mixed-default");
    });

    // The counterpart, so the fix above cannot be "always override": tabs
    // that genuinely render the same header must still send nothing.
    it("two UNCOLORED tabs of the SAME view still send no override", () => {
        setObjectValue("block:b1", { meta: { view: "term" } });
        setObjectValue("block:b2", { meta: { view: "term" } });
        expect(tailBgAcrossEveryActiveTab(["b1", "b2"])).toEqual([undefined, undefined]);
    });

    it("recomputes when a tab's own color changes, without a tab switch", () => {
        setObjectValue("block:b1", { meta: { "frame:hue": 10 } });
        setObjectValue("block:b2", { meta: { "frame:hue": 10 } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);
        expect(headerCalls.at(-1).headerBgOverride).toBeUndefined();

        // Recolor the INACTIVE tab: the pane stops agreeing on a color, so
        // the tail must take the override even though nothing about the
        // active tab changed.
        setObjectValue("block:b2", { meta: { "frame:hue": 20 } });
        expect(headerCalls.at(-1).headerBgOverride).toBe("mixed-default");
    });
});

describe("renderPaneChromeShell — selecting a pill on a collapsed pane", () => {
    function collapsedLayoutModel() {
        const model = fakeLayoutModel(["b1", "b2"]);
        model.minimizeNodeToggle = vi.fn();
        return model;
    }

    it("expands a collapsed pane on a click, whether the pill is active or not", () => {
        mockLayoutModel = collapsedLayoutModel();
        render(() =>
            renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1", isMinimized: () => true }), (<div />) as any)
        );
        headerCalls[0].onSelect("b1"); // the active pill: handleActivate never sees this click
        expect(mockLayoutModel.minimizeNodeToggle).toHaveBeenCalledTimes(1);
        expect(mockLayoutModel.minimizeNodeToggle).toHaveBeenCalledWith("node-1");
        headerCalls[0].onSelect("b2");
        expect(mockLayoutModel.minimizeNodeToggle).toHaveBeenCalledTimes(2);
    });

    it("does not expand this pane for a fork pill, which belongs to another pane", () => {
        mockLayoutModel = collapsedLayoutModel();
        render(() => renderPaneChromeShell(fakeNodeModel({ isMinimized: () => true }), (<div />) as any));
        headerCalls[0].onSelect("block-in-another-pane");
        expect(mockLayoutModel.minimizeNodeToggle).not.toHaveBeenCalled();
    });

    it("leaves an expanded pane alone", () => {
        mockLayoutModel = collapsedLayoutModel();
        render(() =>
            renderPaneChromeShell(fakeNodeModel({ isMinimized: () => false }), (<div />) as any)
        );
        headerCalls[0].onSelect("b1");
        expect(mockLayoutModel.minimizeNodeToggle).not.toHaveBeenCalled();
    });

    it("expands an agent pane too, whose own onActivate returns before the ordinary path", () => {
        mockLayoutModel = collapsedLayoutModel();
        render(() =>
            renderPaneChromeShell(
                fakeNodeModel({
                    isMinimized: () => true,
                    activeViewModel: () => ({ paneChromeModel: { onActivate: () => true } }),
                }),
                (<div />) as any
            )
        );
        headerCalls[0].onSelect("b2");
        expect(mockLayoutModel.minimizeNodeToggle).toHaveBeenCalledTimes(1);
    });
});

describe("renderPaneChromeShell — several tabs dropped on this pane", () => {
    function collapsed(minimized: boolean) {
        const model = fakeLayoutModel(["b1", "b2"]);
        model.minimizeNodeToggle = vi.fn();
        mockLayoutModel = model;
        render(() =>
            renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1", isMinimized: () => minimized }), (<div />) as any)
        );
        return model;
    }

    it("drops a picked tab that the layout on screen no longer holds", () => {
        collapsed(false);
        togglePaneTabSelected("gone");
        togglePaneTabSelected("b2");
        // The prune runs on layout changes: a fresh mount sees the stale pick go.
        cleanup();
        collapsed(false);
        expect([...paneTabSelection()]).toEqual(["b2"]);
    });

    it("hands the strip the selection, so pills can be picked", () => {
        collapsed(false);
        expect(headerCalls[0].selection).toBeDefined();
        togglePaneTabSelected("b2");
        expect(headerCalls[0].selection.isSelected("b2")).toBe(true);
    });

    it("accepts a multi-tab drag only when this pane lacks at least one of the tabs", () => {
        collapsed(false);
        expect(headerCalls[0].acceptsForeignTabs(["b1", "b2"])).toBe(false);
        expect(headerCalls[0].acceptsForeignTabs(["b1", "elsewhere"])).toBe(true);
    });

    it("moves them in one call to this pane's visible tab, the grabbed one active, and clears the selection", () => {
        collapsed(false);
        togglePaneTabSelected("b2");
        moveBlocksInStack.mockReturnValue(["x", "y"]);

        const moved = headerCalls[0].onReceiveForeignTabs(["x", "y"], "y");

        expect(moveBlocksInStack).toHaveBeenCalledTimes(1);
        expect(moveBlocksInStack).toHaveBeenCalledWith(mockLayoutModel, ["x", "y"], "b1", "y");
        expect(moveBlockInStack).not.toHaveBeenCalled();
        expect(moved).toEqual(["x", "y"]);
        expect(paneTabSelection().size).toBe(0);
    });

    it("keeps the selection when the move was refused", () => {
        collapsed(false);
        togglePaneTabSelected("b2"); // a tab the layout holds, or pruning would drop it
        moveBlocksInStack.mockReturnValue(false);

        expect(headerCalls[0].onReceiveForeignTabs(["x", "y"], "x")).toBe(false);

        expect(paneTabSelection().has("b2")).toBe(true);
    });

    it("tabs dropped on a collapsed pane leave it collapsed: only a plain click expands a pane", () => {
        moveBlocksInStack.mockReturnValue(["x", "y"]);
        const chip = collapsed(true);
        expect(headerCalls[0].onReceiveForeignTabs(["x", "y"], "x")).toEqual(["x", "y"]);
        expect(chip.minimizeNodeToggle).not.toHaveBeenCalled();
    });

    it("a single tab dropped on a collapsed pane leaves it collapsed too", () => {
        moveBlockInStack.mockReturnValue(true);
        const chip = collapsed(true);
        expect(headerCalls[0].onReceiveForeignTab("x")).toBe(true);
        expect(chip.minimizeNodeToggle).not.toHaveBeenCalled();
    });

    it("a lone picked tab that is dropped is no longer picked; an unpicked one leaves the pick alone", () => {
        moveBlockInStack.mockReturnValue(true);
        collapsed(false);
        togglePaneTabSelected("b2");
        headerCalls[0].onReceiveForeignTab("b2");
        expect(paneTabSelection().size).toBe(0);

        togglePaneTabSelected("b2");
        headerCalls[0].onReceiveForeignTab("x");
        expect(paneTabSelection().has("b2")).toBe(true);
    });

    it("a single tab refused by the move does not expand the pane", () => {
        moveBlockInStack.mockReturnValue(false);
        const chip = collapsed(true);
        headerCalls[0].onReceiveForeignTab("x");
        expect(chip.minimizeNodeToggle).not.toHaveBeenCalled();
    });
});

describe("renderPaneChromeShell — activate/close/add wiring", () => {
    it("onActivate delegates to setActiveBlockInStack with this pane's nodeId, and no-ops when already active", () => {
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div /> as any));

        headerCalls[0].onActivate("b1"); // already active
        expect(setActiveBlockInStack).not.toHaveBeenCalled();

        headerCalls[0].onActivate("b2");
        expect(setActiveBlockInStack).toHaveBeenCalledWith(mockLayoutModel, "node-1", "b2");
    });

    it("onClose delegates to closeBlockInStack with this pane's nodeId", () => {
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div /> as any));

        headerCalls[0].onClose("b2");
        expect(closeBlockInStack).toHaveBeenCalledWith(mockLayoutModel, "node-1", "b2");
    });

    it("a pill's menu in a single-tab pane is left to the header: the event is not stopped", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div /> as any));
        const ev = { preventDefault: vi.fn(), stopPropagation: vi.fn() } as unknown as MouseEvent;
        headerCalls[0].onTabContextMenu("b1", ev);
        expect(ev.preventDefault).not.toHaveBeenCalled();
        expect(showPaneTabMenu).not.toHaveBeenCalled();
    });

    it("a pill's menu in a pane of several tabs is the header menu for that tab, with no 'Open in Its Own Pane'", () => {
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        const nodeModel = fakeNodeModel({ activeBlockId: () => "b1" });
        render(() => renderPaneChromeShell(nodeModel, <div /> as any));
        const ev = { preventDefault: vi.fn(), stopPropagation: vi.fn() } as unknown as MouseEvent;
        headerCalls[0].onTabContextMenu("b1", ev);
        expect(ev.preventDefault).toHaveBeenCalled();
        expect(showPaneTabMenu).toHaveBeenCalledWith(ev, nodeModel, "b1", null, []);
        expect(showContextMenu).not.toHaveBeenCalled();
    });

    it("a fork pill of another pane is left to the header: this pane's Close Pane and magnify are not its own", () => {
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div /> as any));
        const ev = { preventDefault: vi.fn(), stopPropagation: vi.fn() } as unknown as MouseEvent;
        headerCalls[0].onTabContextMenu("fork-in-other-pane", ev);
        expect(ev.preventDefault).not.toHaveBeenCalled();
        expect(showPaneTabMenu).not.toHaveBeenCalled();
    });

    it("a pill that is not in front is brought to the front first, then its menu is shown", () => {
        vi.useFakeTimers();
        try {
            mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
            const nodeModel = fakeNodeModel({ activeBlockId: () => "b1" });
            render(() => renderPaneChromeShell(nodeModel, <div /> as any));
            const ev = { preventDefault: vi.fn(), stopPropagation: vi.fn() } as unknown as MouseEvent;
            headerCalls[0].onTabContextMenu("b2", ev);
            expect(setActiveBlockInStack).toHaveBeenCalledWith(mockLayoutModel, "node-1", "b2");
            expect(showPaneTabMenu).not.toHaveBeenCalled();
            vi.runAllTimers();
            expect(showPaneTabMenu).toHaveBeenCalledWith(ev, nodeModel, "b2", null, []);
        } finally {
            vi.useRealTimers();
        }
    });

    it("onAdd is a no-op without a MouseEvent (context menu needs a position to anchor to)", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div /> as any));

        headerCalls[0].onAdd();
        expect(showContextMenu).not.toHaveBeenCalled();
    });

    it("onAdd opens the same widget picker the widget bar uses, and selecting an item pushes it via addWidgetAsPaneTab", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div /> as any));

        const fakeEvent = { clientX: 1, clientY: 1 } as unknown as MouseEvent;
        headerCalls[0].onAdd(fakeEvent);

        expect(buildPaneWidgetMenuItemsMock).toHaveBeenCalled();
        expect(showContextMenu).toHaveBeenCalledWith(expect.any(Array), fakeEvent);

        // Simulate the user picking the item the mocked picker returned.
        capturedOnSelect!({ meta: { view: "browser" } });
        // 4th arg is the destination pane's own newTabMeta contribution —
        // undefined here, since this pane supplies no PaneChromeModel.
        expect(addWidgetAsPaneTab).toHaveBeenCalledWith(mockLayoutModel, "node-1", { meta: { view: "browser" } }, undefined);
    });
});

describe("renderPaneChromeShell — focus ring classList", () => {
    it("applies -focused-alone when focused with a single leaf, -focused when focused with siblings, neither otherwise", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);

        const { container: aloneContainer } = render(() =>
            renderPaneChromeShell(fakeNodeModel({ isFocused: () => true, numLeafs: () => 1 }), <div /> as any)
        );
        const aloneEl = aloneContainer.querySelector(".pane-stack")!;
        expect(aloneEl.classList.contains("pane-stack-focused-alone")).toBe(true);
        expect(aloneEl.classList.contains("pane-stack-focused")).toBe(false);
        cleanup();

        const { container: siblingContainer } = render(() =>
            renderPaneChromeShell(fakeNodeModel({ isFocused: () => true, numLeafs: () => 2 }), <div /> as any)
        );
        const siblingEl = siblingContainer.querySelector(".pane-stack")!;
        expect(siblingEl.classList.contains("pane-stack-focused")).toBe(true);
        expect(siblingEl.classList.contains("pane-stack-focused-alone")).toBe(false);
        cleanup();

        const { container: unfocusedContainer } = render(() =>
            renderPaneChromeShell(fakeNodeModel({ isFocused: () => false, numLeafs: () => 1 }), <div /> as any)
        );
        const unfocusedEl = unfocusedContainer.querySelector(".pane-stack")!;
        expect(unfocusedEl.classList.contains("pane-stack-focused")).toBe(false);
        expect(unfocusedEl.classList.contains("pane-stack-focused-alone")).toBe(false);
    });

    it("sets data-blockid to the active block, and clicking/focusing the container focuses this pane's node", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        const nodeModel = fakeNodeModel({ activeBlockId: () => "b1" });
        const { container } = render(() => renderPaneChromeShell(nodeModel, <div /> as any));

        const el = container.querySelector(".pane-stack")!;
        expect(el.getAttribute("data-blockid")).toBe("b1");

        (el as HTMLElement).click();
        expect(nodeModel.focusNode).toHaveBeenCalled();
    });
});

describe("renderPaneChromeShell — error isolation", () => {
    it("wraps the header in an ErrorBoundary so a throwing ViewModel doesn't take the whole pane down", () => {
        // The real ErrorBoundary is mocked to a passthrough above (this
        // file's own render logic, not SolidJS's ErrorBoundary internals,
        // is under test) — this just confirms the header render path is
        // actually routed through it rather than rendered bare.
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div /> as any));
        expect(screen.getByTestId("pane-header-tab-strip")).toBeInTheDocument();
    });
});

// The trait-like opt-in surface (a manifest's `chrome`, Pane Tab contract
// Phase 4) — what makes ONE chrome able to serve every view type instead of
// agent/term keeping their own components. Nothing here is
// view-type-specific: these same hooks are available to any pane.
describe("renderPaneChromeShell — PaneChromeModel capabilities", () => {
    /** Registers a view type whose manifest contributes `model`, and makes b1
     *  (the active tab) that view type, keeping any meta a test already set. */
    function renderWithModel(model: any, stack = ["b1", "b2"], nodeOverrides: Record<string, any> = {}) {
        unregisterTestTabs.push(registerPaneTab(stubPaneTab("test-chrome", { chrome: () => model })));
        setObjectValue("block:b1", { meta: { ...(signalFor("block:b1")[0]()?.meta ?? {}), view: "test-chrome" } });
        mockLayoutModel = fakeLayoutModel(stack);
        const nodeModel = fakeNodeModel(nodeOverrides);
        const res = render(() => renderPaneChromeShell(nodeModel, <div data-testid="content">content</div>) as any);
        return { ...res, nodeModel };
    }

    it("extraTabs are appended after the stack, deduped against it, with their own label", () => {
        setObjectValue("block:b1", { meta: { "frame:title": "One" } });
        setObjectValue("block:b2", { meta: { "frame:title": "Two" } });
        setObjectValue("block:x", { meta: { view: "browser" } });
        renderWithModel({
            extraTabs: () => [
                { blockId: "b2", label: "Ignored: already in this pane" },
                { blockId: "x", label: "Elsewhere" },
            ],
        });
        const h = headerCalls.at(-1);
        expect(h.tabs).toEqual(["b1", "b2", "x"]);
        expect(h.getLabel("b2")).toBe("Two");
        expect(screen.getByText("Elsewhere")).toBeInTheDocument();
    });

    it("onActivate returning true means handled — the default stack switch is skipped", () => {
        const onActivate = vi.fn().mockReturnValue(true);
        renderWithModel({ onActivate });

        headerCalls[0].onActivate("b2");

        expect(onActivate).toHaveBeenCalledWith("b2");
        expect(setActiveBlockInStack).not.toHaveBeenCalled();
    });

    it("onActivate returning nothing falls through to the default stack switch", () => {
        const onActivate = vi.fn();
        renderWithModel({ onActivate });

        headerCalls[0].onActivate("b2");

        expect(onActivate).toHaveBeenCalledWith("b2");
        expect(setActiveBlockInStack).toHaveBeenCalledWith(mockLayoutModel, "node-1", "b2");
    });

    it("onClose returning true means handled — the default stack close is skipped", () => {
        const onClose = vi.fn().mockReturnValue(true);
        renderWithModel({ onClose });

        headerCalls[0].onClose("b2");

        expect(onClose).toHaveBeenCalledWith("b2");
        expect(closeBlockInStack).not.toHaveBeenCalled();
    });

    it("renderBelowHeader is mounted between the header and the content region", () => {
        const { container } = renderWithModel({
            renderBelowHeader: () => <div data-testid="below-header" />,
        });

        const root = container.querySelector(".pane-stack")!;
        const kids = Array.from(root.children).map((el) => el.getAttribute("data-testid") ?? el.className);
        expect(kids).toEqual(["pane-header-tab-strip", "below-header", "pane-progress-bar-slot", "pane-stack-body"]);
    });

    it("bodyClass and renderBehindContent decorate the body, for a surface spanning more than the content box", () => {
        const { container } = renderWithModel({
            bodyClass: "my-body",
            renderBehindContent: () => <div data-testid="bg-layer" />,
        });

        const body = container.querySelector(".pane-stack-body.my-body")!;
        expect(body).toBeTruthy();
        expect(Array.from(body.children).map((el) => el.getAttribute("data-testid") ?? el.className)).toEqual([
            "bg-layer",
            "pane-stack-content",
        ]);
    });

    // Phase 4 (spec §2.4 #2): the model follows the ACTIVE tab's view type —
    // it used to be the pane's FIRST tab's, forever.
    it("reads the chrome model of the active tab's view type, and keeps the content's DOM node", () => {
        unregisterTestTabs.push(
            registerPaneTab(stubPaneTab("plain-view")),
            registerPaneTab(
                stubPaneTab("decorated-view", {
                    chrome: () => ({ rootClass: "decorated", bodyClass: "decorated-body" }),
                })
            )
        );
        setObjectValue("block:b1", { meta: { view: "plain-view" } });
        setObjectValue("block:b2", { meta: { view: "decorated-view" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        const [active, setActive] = createSignal("b1");
        const { container, getByTestId } = render(
            () => renderPaneChromeShell(fakeNodeModel({ activeBlockId: active }), <div data-testid="content">content</div>) as any
        );
        const root = container.querySelector(".pane-stack")!;
        const contentEl = getByTestId("content");
        expect(root.classList.contains("decorated")).toBe(false);

        setActive("b2");
        expect(root.classList.contains("decorated")).toBe(true);
        expect(container.querySelector(".pane-stack-body")!.classList.contains("decorated-body")).toBe(true);
        expect(getByTestId("content")).toBe(contentEl);

        setActive("b1");
        expect(root.classList.contains("decorated")).toBe(false);
        expect(getByTestId("content")).toBe(contentEl);
    });

    it("builds a view type's chrome model once per pane, however often the tabs switch", () => {
        const build = vi.fn(() => ({ rootClass: "x" }));
        unregisterTestTabs.push(
            registerPaneTab(stubPaneTab("once-view", { chrome: build })),
            registerPaneTab(stubPaneTab("other-view"))
        );
        setObjectValue("block:b1", { meta: { view: "once-view" } });
        setObjectValue("block:b2", { meta: { view: "other-view" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        const [active, setActive] = createSignal("b1");
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: active }), <div />) as any);
        setActive("b2");
        setActive("b1");
        setActive("b2");
        setActive("b1");
        expect(build).toHaveBeenCalledTimes(1);
    });

    it("rootClass is applied alongside the chrome's own classes, not instead of them", () => {
        const { container } = renderWithModel(
            { rootClass: "term-pane-stack" },
            ["b1", "b2"],
            { isFocused: () => true, numLeafs: () => 2 }
        );

        const root = container.querySelector(".pane-stack")!;
        expect(root.classList.contains("term-pane-stack")).toBe(true);
        expect(root.classList.contains("pane-stack-focused")).toBe(true);
    });

    it("newTabMeta reaches the add path, so a pane can carry context into the new tab", () => {
        // Terminal's cwd inheritance rides on this: the picker stays
        // view-agnostic and the destination pane contributes the params.
        renderWithModel({
            newTabMeta: (view: string) => (view === "term" ? { "cmd:cwd": "/tmp/here" } : undefined),
        });

        headerCalls[0].onAdd({ clientX: 1, clientY: 1 } as unknown as MouseEvent);
        capturedOnSelect!({ meta: { view: "term" } });

        expect(addWidgetAsPaneTab).toHaveBeenCalledWith(mockLayoutModel, "node-1", { meta: { view: "term" } }, { "cmd:cwd": "/tmp/here" });
    });

    it("contributes nothing for a view type the pane doesn't recognise", () => {
        renderWithModel({
            newTabMeta: (view: string) => (view === "term" ? { "cmd:cwd": "/tmp/here" } : undefined),
        });

        headerCalls[0].onAdd({ clientX: 1, clientY: 1 } as unknown as MouseEvent);
        capturedOnSelect!({ meta: { view: "browser" } });

        expect(addWidgetAsPaneTab).toHaveBeenCalledWith(mockLayoutModel, "node-1", { meta: { view: "browser" } }, undefined);
    });

    it("a view type whose manifest has no chrome keeps every default", () => {
        setObjectValue("block:b1", { meta: { "frame:title": "One" } });
        setObjectValue("block:b2", { meta: { "frame:title": "Two" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        expect(headerCalls[0].addTitle).toBe("Add tab");
        expect(headerCalls[0].tabs).toEqual(["b1", "b2"]);
        expect(screen.getByText("One")).toBeInTheDocument();
        expect(screen.getByText("Two")).toBeInTheDocument();
    });
});

describe("renderPaneChromeShell — rename", () => {
    function startRename(id: string) {
        headerCalls.at(-1).onTabDoubleClick(id);
        return screen.getByTestId(`tab-${id}`).querySelector("input") as HTMLInputElement;
    }

    it("only tabs whose descriptor offers a renamer can be renamed", () => {
        setObjectValue("block:b1", { meta: { view: "browser" } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        expect(startRename("b1")).toBeNull();
    });

    it("shows the new name immediately and calls the descriptor's rename", async () => {
        const rename = vi.fn().mockResolvedValue(undefined);
        registerPaneTabDescriptor("test-renamable", { label: () => "Old", renamer: () => rename });
        setObjectValue("block:b1", { meta: { view: "test-renamable" } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        const input = startRename("b1");
        fireEvent.input(input, { target: { value: "New" } });
        fireEvent.keyDown(input, { key: "Enter" });

        expect(rename).toHaveBeenCalledWith("New");
        expect(headerCalls.at(-1).getLabel("b1")).toBe("New");
    });

    it("rolls the name back when the rename fails", async () => {
        const rename = vi.fn().mockRejectedValue(new Error("nope"));
        registerPaneTabDescriptor("test-failing", { label: () => "Old", renamer: () => rename });
        setObjectValue("block:b1", { meta: { view: "test-failing" } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        const input = startRename("b1");
        fireEvent.input(input, { target: { value: "New" } });
        fireEvent.keyDown(input, { key: "Enter" });
        await Promise.resolve();
        await Promise.resolve();

        expect(headerCalls.at(-1).getLabel("b1")).toBe("Old");
    });
});

// SPEC_PANE_CHROME_LAYOUT_MODEL_TAB_BINDING_2026_09_18.md — regression
// coverage for a real, live bug: opening a brand-new tab and trying to add
// a pane tab to its default agent pane was a silent no-op. Root cause: this
// pane's chrome constructed while `applyTabPreset` was still seeding the new
// tab's default layout — BEFORE `setActiveTab` ever ran (`tab-actions.ts`'s
// `createTab()` deliberately keeps a new tab `activate: false` until its
// preset finishes, per SPEC_TAB_CREATION_REVEAL_ARCHITECTURE_2026_09_16.md).
// `renderPaneChromeShell` used to resolve its own `layoutModel` via
// `getLayoutModelForStaticTab()` (whichever tab is GLOBALLY active at that
// moment — the OLD tab), latched forever per the chrome-stability design
// (SPEC_PANE_TAB_SWITCH_CHROME_STABILITY_2026_09_07.md) — so every
// subsequent "+"/close/switch on that exact pane silently targeted the
// wrong tab's tree: `pane.open` created a real block server-side every
// time, but the pane's own `findNode` lookup could never find it (wrong
// tree), so it went straight to the "orphaned, delete it" cleanup path
// with no error surfaced to the user. Fixed by giving `NodeModel` its own
// `layoutModel` field (layout/lib/types.ts), populated at construction from
// whichever `LayoutModel` actually built it (`getNodeModel`,
// layoutNodeModels.ts) — correct by construction, no timing dependency.
describe("renderPaneChromeShell — resolves the OWNING tab's LayoutModel, never the globally-active one", () => {
    // The direct repro: the node's own tab (`nodeModel.layoutModel`) is a
    // DIFFERENT object than whatever "globally active tab" lookup would
    // return — simulating a pane whose chrome constructed before its own
    // tab became active. Every mutating action must operate on the node's
    // own tab regardless.
    function distinctWrongModel(): any {
        return {
            localTreeStateAtom: () => {},
            treeState: { rootNode: { data: { blockStack: ["WRONG-TAB-BLOCK"] } } },
        };
    }

    it("never calls getLayoutModelForStaticTab at all — not on render, not on add/close/activate", () => {
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        getLayoutModelForStaticTabSpy.mockReturnValue(distinctWrongModel());
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        headerCalls[0].onActivate("b2");
        headerCalls[0].onClose("b2");
        headerCalls[0].onAdd({ clientX: 1, clientY: 1 } as unknown as MouseEvent);
        capturedOnSelect!({ meta: { view: "browser" } });

        expect(getLayoutModelForStaticTabSpy).not.toHaveBeenCalled();
    });

    it("onActivate targets the node's own layoutModel even when the global lookup would return a different one", () => {
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        const wrongModel = distinctWrongModel();
        getLayoutModelForStaticTabSpy.mockReturnValue(wrongModel);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1" }), <div>content</div>) as any);

        headerCalls[0].onActivate("b2");

        expect(setActiveBlockInStack).toHaveBeenCalledWith(mockLayoutModel, "node-1", "b2");
        // Direct identity check against the exact sentinel the global lookup
        // was configured to return — captured in its own variable rather
        // than read back off the spy, since the whole point of the OTHER
        // test in this suite is that the spy is never even called (so
        // `.mock.results` would be empty). An `objectContaining({ treeState:
        // ... })` shape check would be useless here regardless: both the
        // right and wrong model have a `treeState`, so it could never
        // actually distinguish them.
        expect(setActiveBlockInStack.mock.calls[0][0]).not.toBe(wrongModel);
    });

    it("onClose targets the node's own layoutModel even when the global lookup would return a different one", () => {
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        getLayoutModelForStaticTabSpy.mockReturnValue(distinctWrongModel());
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        headerCalls[0].onClose("b2");

        expect(closeBlockInStack).toHaveBeenCalledWith(mockLayoutModel, "node-1", "b2");
    });

    it("onAdd (the '+' widget picker) targets the node's own layoutModel even when the global lookup would return a different one — the exact user-facing bug", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        getLayoutModelForStaticTabSpy.mockReturnValue(distinctWrongModel());
        render(() => renderPaneChromeShell(fakeNodeModel(), <div>content</div>) as any);

        headerCalls[0].onAdd({ clientX: 1, clientY: 1 } as unknown as MouseEvent);
        capturedOnSelect!({ meta: { view: "agent" } });

        expect(addWidgetAsPaneTab).toHaveBeenCalledWith(mockLayoutModel, "node-1", { meta: { view: "agent" } }, undefined);
    });
});

// RETRO_AGENT_PANE_BUSY_RING_MISSING_IN_NON_AGENT_FIRST_STACK_2026_09_25.md:
// the chrome's `model` is latched from whichever view was active when the
// pane first hoisted, so the busy-indicator slot must not depend on it. An
// agent tab added to a pane that started as Swarm used to get no slot, and
// its busy ring never rendered.
describe("renderPaneChromeShell — progress-bar slot follows the ACTIVE view model", () => {
    function renderSwitchable(initialVm: any) {
        mockLayoutModel = fakeLayoutModel(["swarm-1", "agent-1"]);
        const [activeVm, setActiveVm] = createSignal<any>(initialVm);
        const nodeModel = fakeNodeModel({ activeViewModel: activeVm });
        const res = render(() => renderPaneChromeShell(nodeModel, <div>content</div>) as any);
        const slot = res.container.querySelector(".pane-progress-bar-slot");
        return { ...res, slot, setActiveVm };
    }

    it("renders the slot even when the latched view model has no PaneChromeModel", () => {
        const swarmVm = {}; // Swarm: no chrome model, no setProgressBarMount
        const { slot } = renderSwitchable(swarmVm);

        expect(slot).toBeTruthy();
    });

    it("hands the slot to an agent tab activated in a Swarm-first pane", () => {
        const swarmVm = {};
        const agentVm = { setProgressBarMount: vi.fn() };
        const { slot, setActiveVm } = renderSwitchable(swarmVm);

        setActiveVm(agentVm);

        expect(agentVm.setProgressBarMount).toHaveBeenLastCalledWith(slot);
    });

    it("takes the slot back when the agent tab stops being active", () => {
        const swarmVm = {};
        const agentVm = { setProgressBarMount: vi.fn() };
        const { setActiveVm } = renderSwitchable(agentVm);

        setActiveVm(swarmVm);

        expect(agentVm.setProgressBarMount).toHaveBeenLastCalledWith(null);
    });

    it("moves the slot between two agent tabs on a switch", () => {
        const first = { setProgressBarMount: vi.fn() };
        const second = { setProgressBarMount: vi.fn() };
        const { slot, setActiveVm } = renderSwitchable(first);
        expect(first.setProgressBarMount).toHaveBeenLastCalledWith(slot);

        setActiveVm(second);

        expect(first.setProgressBarMount).toHaveBeenLastCalledWith(null);
        expect(second.setProgressBarMount).toHaveBeenLastCalledWith(slot);
    });
});

describe("renderPaneChromeShell — locate flash", () => {
    const settle = () => new Promise((r) => setTimeout(r, 80));
    let played: string[];
    let offPlay: () => void;
    beforeEach(() => {
        showLocateFlash.mockClear();
        stopLocateFlash.mockClear();
        slotWait = 0;
        played = [];
        offPlay = onPaneLocatePlay((id, paneKey) => played.push(`${id}@${paneKey}`));
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
    });
    afterEach(() => offPlay());

    it("flashes the focused pane once a reveal of its active block is on screen, and lights the pills", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        emitPaneLocate("b1");
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        const [host, opts] = showLocateFlash.mock.calls[0];
        expect(host.classList.contains("pane-stack")).toBe(true);
        expect(opts).toEqual({ light: false, reduced: false });
        // Told which pane is flashing, so only its pills light up.
        expect(played).toEqual(["b1@node-1"]);
    });

    it("waits while the pane is not the focused one showing that block", async () => {
        let focused = false;
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => focused }), <div>content</div>) as any);
        emitPaneLocate("b1");
        await settle();
        expect(showLocateFlash).not.toHaveBeenCalled();
        focused = true;
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));

        // A block that is in the pane but not the one it shows: not yet.
        showLocateFlash.mockClear();
        emitPaneLocate("b2");
        await settle();
        expect(showLocateFlash).not.toHaveBeenCalled();
    });

    it("ignores a reveal of a block this pane doesn't hold", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        emitPaneLocate("elsewhere");
        await settle();
        expect(showLocateFlash).not.toHaveBeenCalled();
        expect(played).toEqual([]);
    });

    it("a reveal elsewhere ends the flash running here, so only the newest pane flashes", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        emitPaneLocate("b1");
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        expect(stopLocateFlash).not.toHaveBeenCalled();
        emitPaneLocate("elsewhere");
        expect(stopLocateFlash).toHaveBeenCalledTimes(1);
    });

    it("a flash that comes within the gap of the last waits its turn instead of being dropped", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        slotWait = 150;
        emitPaneLocate("b1");
        await new Promise((r) => setTimeout(r, 100));
        expect(showLocateFlash).not.toHaveBeenCalled();
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        expect(played).toEqual(["b1@node-1"]);
    });

    it("a flash that waited for its turn is dropped if the pane has moved on to another tab", async () => {
        let active = "b1";
        render(
            () =>
                renderPaneChromeShell(
                    fakeNodeModel({ isFocused: () => true, activeBlockId: () => active }),
                    <div>content</div>
                ) as any
        );
        slotWait = 200;
        emitPaneLocate("b1");
        await new Promise((r) => setTimeout(r, 80));
        active = "b2";
        await new Promise((r) => setTimeout(r, 300));
        expect(showLocateFlash).not.toHaveBeenCalled();
        expect(played).toEqual([]);
    });

    it("a newer reveal replaces one that is still waiting for its turn", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        slotWait = 200;
        emitPaneLocate("b1");
        await new Promise((r) => setTimeout(r, 80));
        emitPaneLocate("elsewhere");
        await new Promise((r) => setTimeout(r, 300));
        expect(showLocateFlash).not.toHaveBeenCalled();
    });

    it("a pane that is closed before it is ready never flashes", async () => {
        const { unmount } = render(
            () => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any
        );
        emitPaneLocate("b1");
        unmount();
        await settle();
        expect(showLocateFlash).not.toHaveBeenCalled();
    });

    it("a pane shown without taking focus flashes where it is, and the focus staying elsewhere does not end it", async () => {
        const [focused, setFocused] = createSignal(false);
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: focused }), <div>content</div>) as any);
        emitPaneLocate("b1", { focus: false });
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        expect(played).toEqual(["b1@node-1"]);
        // Focus coming and going is not what this flash is about.
        setFocused(true);
        setFocused(false);
        expect(stopLocateFlash).not.toHaveBeenCalled();
    });

    it("a flash that waited for focus ends when the pane loses it", async () => {
        const [focused, setFocused] = createSignal(true);
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: focused }), <div>content</div>) as any);
        emitPaneLocate("b1");
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        setFocused(false);
        expect(stopLocateFlash).toHaveBeenCalledTimes(1);
    });

    it("a second request for the block still waiting is the same flash", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        slotWait = 150;
        emitPaneLocate("b1", { focus: false });
        await new Promise((r) => setTimeout(r, 40));
        // An open asks twice: when it queues the file, and when the pane drains the queue.
        emitPaneLocate("b1", { focus: false });
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        await settle();
        expect(showLocateFlash).toHaveBeenCalledTimes(1);
        expect(stopLocateFlash).not.toHaveBeenCalled();
    });

    it("a repeat request just after the flash started adds nothing; one after the window starts it again", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        emitPaneLocate("b1");
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        emitPaneLocate("b1");
        await settle();
        expect(showLocateFlash).toHaveBeenCalledTimes(1);
        expect(stopLocateFlash).not.toHaveBeenCalled();
        await new Promise((r) => setTimeout(r, LOCATE_COALESCE_MS));
        emitPaneLocate("b1");
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(2));
    });

    it("a click replays the flash while the last is still on screen, which fades on until the new one starts", async () => {
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div>content</div>) as any);
        emitPaneLocate("b1", { again: true });
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        // The next click comes mid-flash and has to wait for its turn (three flashes a second at most).
        slotWait = 120;
        emitPaneLocate("b1", { again: true });
        await new Promise((r) => setTimeout(r, 40));
        expect(showLocateFlash).toHaveBeenCalledTimes(1);
        expect(stopLocateFlash).not.toHaveBeenCalled();
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(2));
        expect(stopLocateFlash).toHaveBeenCalledTimes(1);
        // And again, with no wait at all.
        slotWait = 0;
        emitPaneLocate("b1", { again: true });
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(3));
        expect(stopLocateFlash).toHaveBeenCalledTimes(2);
    });

    it("a click while the pane is still waiting to be seen is the same flash", async () => {
        const [focused, setFocused] = createSignal(false);
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: focused }), <div>content</div>) as any);
        emitPaneLocate("b1", { again: true });
        emitPaneLocate("b1", { again: true });
        setFocused(true);
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        await settle();
        expect(showLocateFlash).toHaveBeenCalledTimes(1);
    });

    it("a replay the pane is left before it starts leaves the old flash to end by itself", async () => {
        const [focused, setFocused] = createSignal(true);
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: focused }), <div>content</div>) as any);
        emitPaneLocate("b1", { again: true });
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
        slotWait = 200;
        emitPaneLocate("b1", { again: true });
        setFocused(false);
        // The pane lost focus: nothing marks it, and the flash that was carrying on is stopped with the rest.
        expect(stopLocateFlash).toHaveBeenCalled();
        await new Promise((r) => setTimeout(r, 250));
        expect(showLocateFlash).toHaveBeenCalledTimes(1);
    });

    it("a pane that never became visible lets the next request start afresh", async () => {
        const [focused, setFocused] = createSignal(false);
        render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: focused }), <div>content</div>) as any);
        emitPaneLocate("b1");
        await settle();
        emitPaneLocate("b1");
        setFocused(true);
        await vi.waitFor(() => expect(showLocateFlash).toHaveBeenCalledTimes(1));
    });
});

// SPEC_PANE_TAB_PROGRESS_LINE_2026_10_24.md §3.4: a collapsed pane shows no border animation,
// and its pills carry the progress lines.
describe("renderPaneChromeShell — progress lines and the collapsed pane", () => {
    it("tells the strip whether the pane is collapsed, and where each pill's progress comes from", () => {
        const [minimized, setMinimized] = createSignal(false);
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() =>
            renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1", isMinimized: minimized }), (<div />) as any)
        );
        const props = headerCalls[headerCalls.length - 1];
        expect(typeof props.useProgress).toBe("function");
        expect(props.collapsed()).toBe(false);
        setMinimized(true);
        expect(props.collapsed()).toBe(true);
    });

    it("marks a collapsed pane, whose stylesheet hides the border animation, and not an expanded one", () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        const [minimized, setMinimized] = createSignal(true);
        const { container } = render(() =>
            renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1", isMinimized: minimized }), (<div />) as any)
        );
        const pane = container.querySelector(".pane-stack")!;
        expect(pane.classList.contains("pane-stack-collapsed")).toBe(true);
        expect(pane.querySelector(".pane-progress-bar-slot")).not.toBeNull(); // hidden by CSS, so the handoff still has a slot
        setMinimized(false);
        expect(pane.classList.contains("pane-stack-collapsed")).toBe(false);
    });
});

// SPEC_PANE_CLOSING_INDICATOR_AND_FASTER_CLOSE_2026_10_28.md §2: a closing pane is dimmed and inert.
describe("renderPaneChromeShell — a closing pane", () => {
    it("marks the pane and makes its body inert while the close runs, and live again when it is kept", () => {
        const [closing, setClosing] = createSignal(false);
        mockLayoutModel = fakeLayoutModel(["b1"]);
        const { container } = render(() =>
            renderPaneChromeShell(fakeNodeModel({ activeBlockId: () => "b1", isClosing: closing }), (<div />) as any)
        );
        const pane = container.querySelector(".pane-stack")!;
        const body = container.querySelector<HTMLElement>(".pane-stack-body")!;
        expect(pane.classList.contains("pane-stack-closing")).toBe(false);
        expect(body.inert).toBe(false);
        setClosing(true);
        expect(pane.classList.contains("pane-stack-closing")).toBe(true);
        expect(body.inert).toBe(true);
        expect(headerCalls[headerCalls.length - 1].isClosing("b1")).toBe(true);
        setClosing(false);
        expect(pane.classList.contains("pane-stack-closing")).toBe(false);
        expect(body.inert).toBe(false);
    });
});

// What the shell draws and hands the strip, pinned whole. A refactor of the shell must leave the
// committed snapshots as they are; regenerate with `vitest -u` only for a change meant to look different.
describe("renderPaneChromeShell — markup and strip props", () => {
    const markup = (el: Element | null): string => (el ? el.outerHTML : "(absent)").replace(/></g, ">\n<") + "\n";
    const snap = (name: string, ext = "html") => `./__snapshots__/PaneChrome.${name}.${ext}`;

    /** What the strip reads for every tab, resolved, with the callbacks and the model left out. */
    function stripProps(): string {
        const h = headerCalls.at(-1);
        const perTab = Object.fromEntries(
            h.tabs.map((id: string) => [
                id,
                {
                    label: h.getLabel(id),
                    tooltipDetail: h.getTooltipDetail(id),
                    tooltipSeat: h.getTooltipSeat(id),
                    color: h.getColor(id),
                    closing: h.isClosing(id),
                },
            ])
        );
        return (
            JSON.stringify(
                {
                    keys: Object.keys(h).sort(),
                    tabs: h.tabs,
                    activeId: h.activeId,
                    collapsed: h.collapsed(),
                    headerBgOverride: h.headerBgOverride,
                    addTitle: h.addTitle,
                    perTab,
                },
                null,
                2
            ) + "\n"
        );
    }

    it("a focused pane of coloured tabs on a remote, with an agent tab, a swatch and a view model's own chrome", async () => {
        testConnections = { "dev@box": { "display:color": "#33aa66" } };
        setObjectValue("block:b1", { meta: { view: "term", "frame:hue": 200, connection: "dev@box" } });
        setObjectValue("block:b2", { meta: { view: "agent", "frame:title": "Korp", "frame:hue": 30, "agent:seat": "Specialist" } });
        setObjectValue("block:b3", { meta: { view: "browser" } });
        unregisterTestTabs.push(
            registerPaneTab(stubPaneTab("term", { chrome: () => ({ rootClass: "root-term", bodyClass: "body-term", addTitle: "New terminal", contentClass: "term-content" }) as any }))
        );
        mockLayoutModel = fakeLayoutModel(["b1", "b2", "b3"]);
        const { container } = render(() =>
            renderPaneChromeShell(fakeNodeModel({ isFocused: () => true, numLeafs: () => 3 }), <div data-testid="content">content</div>) as any
        );
        await expect(markup(container.querySelector(".pane-stack"))).toMatchFileSnapshot(snap("focused-coloured"));
        await expect(stripProps()).toMatchFileSnapshot(snap("focused-coloured-strip", "json"));
    });

    it("a collapsed lone pane that is closing", async () => {
        mockLayoutModel = fakeLayoutModel(["b1"]);
        const { container } = render(() =>
            renderPaneChromeShell(fakeNodeModel({ isMinimized: () => true, isClosing: () => true, isFocused: () => true }), <div>content</div>) as any
        );
        await expect(markup(container.querySelector(".pane-stack"))).toMatchFileSnapshot(snap("collapsed-closing"));
        await expect(stripProps()).toMatchFileSnapshot(snap("collapsed-closing-strip", "json"));
    });
});

// Paths through the shell that the groups above leave open: what it hands the strip and the pane's
// own element for a badge, a closing tab, a rename in progress, a missing active block, a view model
// that breaks the header, the focus ring and the file-drop outline.
describe("renderPaneChromeShell — paths the other groups leave open", () => {
    const pane = (container: Element) => container.querySelector<HTMLElement>(".pane-stack")!;

    it("draws a tab's badge on its own icon, and none on a tab without one", () => {
        registerPaneTabDescriptor("test-badged", { badge: () => ({ color: "rgb(1, 2, 3)", label: "Busy" }) });
        setObjectValue("block:b1", { meta: { view: "test-badged" } });
        setObjectValue("block:b2", { meta: { view: "browser" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel(), <div />));

        const badge = (id: string) => screen.getByTestId(`tab-${id}`).querySelector<HTMLElement>(".pane-tab-icon-badge");
        expect(badge("b1")?.style.background).toBe("rgb(1, 2, 3)");
        expect(badge("b2")).toBeNull();
    });

    it("tells the strip a tab is closing when its own close is under way, or when the whole pane's is", () => {
        const [paneClosing, setPaneClosing] = createSignal(false);
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ isClosing: paneClosing }), <div />));
        const props = headerCalls.at(-1);
        expect([props.isClosing("b1"), props.isClosing("b2")]).toEqual([false, false]);
        beginClosingBlock(mockLayoutModel, "b2");
        expect([props.isClosing("b1"), props.isClosing("b2")]).toEqual([false, true]);
        setPaneClosing(true);
        expect([props.isClosing("b1"), props.isClosing("b2")]).toEqual([true, true]);
    });

    describe("a rename in progress", () => {
        function startRename(id: string) {
            headerCalls.at(-1).onTabDoubleClick(id);
            return screen.getByTestId(`tab-${id}`).querySelector("input") as HTMLInputElement;
        }
        const renamer = vi.fn().mockResolvedValue(undefined);
        beforeEach(() => renamer.mockClear());
        const renamable = () => {
            registerPaneTabDescriptor("test-renamable", { label: () => "Old", renamer: () => renamer });
            setObjectValue("block:b1", { meta: { view: "test-renamable" } });
            mockLayoutModel = fakeLayoutModel(["b1"]);
            render(() => renderPaneChromeShell(fakeNodeModel(), <div />));
        };

        it("starts from the tab's current name", () => {
            renamable();
            expect(startRename("b1").value).toBe("Old");
        });

        it("goes back to the label on Escape, with nothing renamed", () => {
            renamable();
            const input = startRename("b1");
            fireEvent.keyDown(input, { key: "Escape" });
            expect(screen.getByTestId("tab-b1").querySelector("input")).toBeNull();
            expect(screen.getByText("Old")).toBeInTheDocument();
            expect(renamer).not.toHaveBeenCalled();
        });
    });

    it("falls back to the node's own block when it has no active block of its own", () => {
        mockLayoutModel = fakeLayoutModel([]);
        const { container } = render(
            () => renderPaneChromeShell(fakeNodeModel({ activeBlockId: undefined, blockId: "own-block" }), <div />)
        );
        expect(pane(container).getAttribute("data-blockid")).toBe("own-block");
        expect(headerCalls.at(-1).activeId).toBe("own-block");
    });

    it("hands the strip the node's view model, and a null one when it has none", () => {
        const vm = { viewType: "term" };
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeViewModel: () => vm }), <div />));
        expect(headerCalls.at(-1).viewModel).toBe(vm);
        cleanup();
        headerCalls.length = 0;
        render(() => renderPaneChromeShell(fakeNodeModel({ activeViewModel: () => undefined }), <div />));
        expect(headerCalls.at(-1).viewModel).toBeNull();
    });

    it("draws the header again without the view model when the view model breaks it", () => {
        const vm = { viewType: "broken" };
        headerThrows = (props) => props.viewModel !== null;
        mockLayoutModel = fakeLayoutModel(["b1"]);
        render(() => renderPaneChromeShell(fakeNodeModel({ activeViewModel: () => vm }), <div />));
        expect(headerCalls.map((c) => c.viewModel)).toEqual([vm, null]);
        expect(screen.getByTestId("pane-header-tab-strip")).toBeInTheDocument();
    });

    it("builds a view type's chrome model for the block that was active, with the node", () => {
        const build = vi.fn(() => ({}));
        unregisterTestTabs.push(registerPaneTab(stubPaneTab("anchored-view", { chrome: build })));
        setObjectValue("block:b2", { meta: { view: "anchored-view" } });
        mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
        const nodeModel = fakeNodeModel({ activeBlockId: () => "b2", blockId: "node-block" });
        render(() => renderPaneChromeShell(nodeModel, <div />));
        expect(build).toHaveBeenCalledWith("b2", nodeModel);
    });

    describe("the focus ring", () => {
        it("asks for its color with the focus, the active block's meta and the theme, and sets it on the pane", () => {
            computeFocusRingBorderColor.mockImplementation((...args) => `ring-${args[0]}-${args[2]}`);
            setObjectValue("block:b1", { meta: { view: "term", "frame:hue": 7 } });
            mockLayoutModel = fakeLayoutModel(["b1"]);
            const [focused, setFocused] = createSignal(false);
            lightTheme = true;
            const { container } = render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: focused }), <div />));
            expect(computeFocusRingBorderColor).toHaveBeenLastCalledWith(false, { view: "term", "frame:hue": 7 }, true);
            expect(pane(container).style.getPropertyValue("--pane-ring-color")).toBe("ring-false-true");
            setFocused(true);
            expect(computeFocusRingBorderColor).toHaveBeenLastCalledWith(true, { view: "term", "frame:hue": 7 }, true);
            expect(pane(container).style.getPropertyValue("--pane-ring-color")).toBe("ring-true-true");
        });

        it("asks with a dark theme when the window's is not a light one", () => {
            mockLayoutModel = fakeLayoutModel(["b1"]);
            render(() => renderPaneChromeShell(fakeNodeModel({ isFocused: () => true }), <div />));
            expect(computeFocusRingBorderColor.mock.calls.at(-1)![2]).toBe(false);
        });

        it("marks a pane with siblings as focused only while it is focused", () => {
            mockLayoutModel = fakeLayoutModel(["b1"]);
            const [focused, setFocused] = createSignal(false);
            const { container } = render(
                () => renderPaneChromeShell(fakeNodeModel({ isFocused: focused, numLeafs: () => 2 }), <div />)
            );
            expect(pane(container).classList.contains("pane-stack-focused")).toBe(false);
            setFocused(true);
            expect(pane(container).classList.contains("pane-stack-focused")).toBe(true);
        });

        it("focuses the node when focus moves into the pane, as well as on a click", () => {
            mockLayoutModel = fakeLayoutModel(["b1"]);
            const nodeModel = fakeNodeModel();
            const { container } = render(() => renderPaneChromeShell(nodeModel, <div />));
            fireEvent.focusIn(pane(container));
            expect(nodeModel.focusNode).toHaveBeenCalledTimes(1);
        });
    });

    it("draws the remote's colour on the pane when the active tab is on a coloured remote", () => {
        testConnections = { db1: { "display:color": "#e5484d" } };
        setObjectValue("block:b1", { meta: { view: "term", connection: "db1" } });
        mockLayoutModel = fakeLayoutModel(["b1"]);
        const { container } = render(() => renderPaneChromeShell(fakeNodeModel(), <div />));
        expect(pane(container).classList.contains("pane-stack-remote-color")).toBe(true);
        expect(pane(container).style.getPropertyValue("--pane-remote-color")).toBe("#e5484d");
    });

    describe("a file dragged over the window", () => {
        it("draws the state of the active tab's block on the pane, and the indicator over it", () => {
            mockLayoutModel = fakeLayoutModel(["b1", "b2"]);
            const [active, setActive] = createSignal("b1");
            const { container } = render(() => renderPaneChromeShell(fakeNodeModel({ activeBlockId: active }), <div />));
            expect(pane(container).hasAttribute("data-file-drop")).toBe(false);
            expect(container.querySelector(".drop-indicator")).toBeNull();

            setDropStates(new Map([["b1", { state: "target", message: "Drop to attach" }]]));
            expect(pane(container).getAttribute("data-file-drop")).toBe("target");
            expect(container.querySelector(".drop-indicator--target")?.textContent).toBe("Drop to attach");

            setActive("b2");
            expect(pane(container).hasAttribute("data-file-drop")).toBe(false);
            expect(container.querySelector(".drop-indicator")).toBeNull();
        });

        it("follows the state as it moves from armed to blocked", () => {
            mockLayoutModel = fakeLayoutModel(["b1"]);
            const { container } = render(() => renderPaneChromeShell(fakeNodeModel(), <div />));
            setDropStates(new Map([["b1", { state: "armed" }]]));
            expect(container.querySelector(".drop-indicator--armed")).not.toBeNull();
            setDropStates(new Map([["b1", { state: "blocked", reason: "Not a folder" }]]));
            expect(pane(container).getAttribute("data-file-drop")).toBe("blocked");
            expect(container.querySelector(".drop-indicator--blocked")?.textContent).toBe("Not a folder");
        });
    });

    describe("the pane's strips", () => {
        function withStrip(isFocused: () => boolean) {
            mockLayoutModel = fakeLayoutModel(["b1"]);
            const result = render(
                () => renderPaneChromeShell(fakeNodeModel({ isFocused }), <div data-testid="strip" />)
            );
            const revealSelected = vi.fn();
            registerPaneStrip(result.getByTestId("strip"), { revealSelected, contains: () => false });
            return { ...result, revealSelected };
        }

        it("asks them to reveal their selected tab when the pane gains focus, and not when it loses it", () => {
            const [focused, setFocused] = createSignal(false);
            const { revealSelected } = withStrip(focused);
            expect(revealSelected).not.toHaveBeenCalled();
            setFocused(true);
            expect(revealSelected).toHaveBeenCalledTimes(1);
            expect(revealSelected).toHaveBeenCalledWith("focus");
            setFocused(false);
            expect(revealSelected).toHaveBeenCalledTimes(1);
        });

        it("asks them to reveal on a click in the pane", () => {
            const { revealSelected, container } = withStrip(() => false);
            fireEvent.pointerDown(container.querySelector(".pane-stack-body")!);
            expect(revealSelected).toHaveBeenCalledWith("interaction");
        });
    });
});
