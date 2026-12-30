// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Regression coverage: a drag-preview thumbnail (`tabcontent.tsx`'s
 * `renderPreview`, `<Block preview>` with the RAW leaf nodeModel) and the
 * real, non-preview mount of the SAME blockId used to share one
 * ViewModel instance via `block-component-registry.ts`'s blockId-only-keyed
 * "last writer wins" adoption. Reproduced live: the preview mount's effect
 * ran first, so the real mount adopted a ViewModel whose cached `nodeModel`
 * was the preview's own raw leaf model — permanently missing
 * `paneChromeHoisted`, so `noHeader()` stayed stuck `false` and the real
 * pane showed a double header forever. Fixed by never letting a preview
 * mount touch the shared registry at all. Every view is a native pane tab
 * now (its instance gets a host context, not the nodeModel), so these tests
 * assert the same invariant through the context: whichever mount's effect
 * runs first, the one live instance is bound to the REAL mount.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { createMemo, createSignal, onCleanup } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import { PANE_REVEAL_BOUND_MS } from "@/app/store/pane-readiness";
import type { NodeModel } from "@/layout/index";
import { registerPaneTab, type PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { useModalLayer } from "@/element/modal-layer";
import { deferToAfterPaint } from "@/layout/lib/controls/controlPath";
import { WindowTabDisplayedProvider } from "@/app/workspace/window-tab-visibility";

const blockMetaSignals = new Map<string, ReturnType<typeof createSignal<{ meta?: { view?: string } }>>>();
function setBlockView(blockId: string, view: string | undefined) {
    if (!blockMetaSignals.has(blockId)) {
        blockMetaSignals.set(blockId, createSignal<{ meta?: { view?: string } }>({ meta: { view } }));
    } else {
        blockMetaSignals.get(blockId)![1]({ meta: { view } });
    }
}

// Pane colours read the window's theme; this window has the default one.
vi.mock("@/app/store/window-appearance", () => ({ currentWindowTheme: () => "default", settledWindowTheme: () => "default" }));
vi.mock("@/store/mos", () => ({
    getMuxObjectAtom: (oid: string) => {
        if (!blockMetaSignals.has(oid)) {
            blockMetaSignals.set(oid, createSignal<{ meta?: { view?: string } }>({ meta: {} }));
        }
        return blockMetaSignals.get(oid)![0];
    },
    makeORef: (_otype: string, oid: string) => oid,
    useMuxObjectValue: (oid: string) => {
        if (!blockMetaSignals.has(oid)) {
            blockMetaSignals.set(oid, createSignal<{ meta?: { view?: string } }>({ meta: {} }));
        }
        return [blockMetaSignals.get(oid)![0], () => {}];
    },
}));

vi.mock("@/app/store/block-layout-actions", () => ({}));
vi.mock("@/app/store/tab-actions", () => ({}));
const registry = new Map<string, unknown>();
// Undefined keeps inactive window tabs laid out (the default). A test sets false
// for the content-visibility mode, whose show has no after-frame focus of its own.
let tabsKeptLaidOut: boolean | undefined;
vi.mock("@/store/global", () => ({
    atoms: {},
    counterInc: () => {},
    getSettingsKeyAtom: () => () => tabsKeptLaidOut,
}));
vi.mock("@/app/store/block-component-models", () => ({ blockComponentModelMap: registry }));
vi.mock("@/app/store/block-component-registry", () => ({
    getBlockComponentModel: (blockId: string) => registry.get(blockId),
    registerBlockComponentModel: (blockId: string, bcm: unknown) => {
        registry.set(blockId, bcm);
    },
    unregisterBlockComponentModel: (blockId: string, owner?: unknown) => {
        if (owner !== undefined && registry.get(blockId) !== owner) return;
        registry.delete(blockId);
    },
}));

// Records every instance this test's "agent" view creates, with the host
// context it was given, so a test can check which mount it is bound to.
const constructedViewModels: { blockId: string; ctx: PaneTabHostContext; disposed: boolean }[] = [];
registerPaneTab({
    apiVersion: 1,
    view: "agent",
    label: "Agent",
    icon: "a",
    create: (ctx) => {
        const rec = { blockId: ctx.blockId, ctx, disposed: false };
        constructedViewModels.push(rec);
        return {
            component: () => null as any,
            liveTitle: () => ({ text: `live name of ${ctx.blockId}` }),
            dispose: () => (rec.disposed = true),
        };
    },
});
// Mirrors what the sysinfo view does when it's created: a memo over the
// block's meta, and a direct read of it while building (sysinfo's
// loadInitialData -> numPoints()). The plot type is the pane's title.
const memoVmDisposals: string[] = [];
registerPaneTab({
    apiVersion: 1,
    view: "memo",
    label: "Memo",
    icon: "m",
    create: (ctx) => {
        void ctx.meta()?.["plot"];
        const plotType = createMemo(() => ctx.meta()?.["plot"] as string | undefined);
        onCleanup(() => memoVmDisposals.push(ctx.blockId));
        return { component: () => null as any, liveTitle: () => ({ text: plotType() ?? "" }) };
    },
});
// The one visibility signal (Phase 3), per block, driven by the tests.
const visibilitySignals = new Map<string, ReturnType<typeof createSignal<"active" | "dormant" | "windowHidden">>>();
function visibilityOf(id: string) {
    if (!visibilitySignals.has(id)) visibilitySignals.set(id, createSignal<"active" | "dormant" | "windowHidden">("active"));
    return visibilitySignals.get(id)!;
}
vi.mock("@/app/block/pane-tab-visibility", () => ({ usePaneTabVisibility: (id: string) => visibilityOf(id)[0] }));

// Records a native tab's lifecycle hooks (Phase 3b).
const lifecycle: string[] = [];
registerPaneTab({
    apiVersion: 1,
    view: "lifecycle",
    label: "Lifecycle",
    icon: "l",
    create: (ctx) => ({
        component: () => null as any,
        onActivate: () => lifecycle.push(`activate ${ctx.blockId}`),
        onDeactivate: () => lifecycle.push(`deactivate ${ctx.blockId}`),
        focus: () => (lifecycle.push(`focus ${ctx.blockId}`), true),
    }),
});

// A widget whose create(ctx) throws (Pane Tab contract Phase 6).
registerPaneTab({
    apiVersion: 1,
    view: "ext:broken",
    label: "Broken",
    icon: "b",
    create: () => {
        throw new Error("widget exploded");
    },
});

// A native pane tab (Pane Tab contract Phase 2b): `create(ctx)`, no class.
// Real registry, not mocked — block.tsx looks the manifest up there.
const nativeCreates: { blockId: string; disposed: boolean }[] = [];
registerPaneTab({
    apiVersion: 1,
    view: "native",
    label: "Native",
    icon: "n",
    create: (ctx) => {
        const rec = { blockId: ctx.blockId, disposed: false };
        nativeCreates.push(rec);
        return { component: () => null as any, liveTitle: () => ({ text: `native ${ctx.blockId}` }), dispose: () => (rec.disposed = true) };
    },
});
// A view of any kind that asks for its pane's modal layer.
registerPaneTab({
    apiVersion: 1,
    view: "layerprobe",
    label: "Layer probe",
    icon: "p",
    create: () => ({
        component: () => {
            useModalLayer(); // throws outside every <ModalLayer>
            return (<div data-testid="probe-content" />) as any;
        },
    }),
});
// The built-ins are not registered here; each test view registers itself.
vi.mock("@/app/block/block-registry", () => ({}));

// The ViewModel each preview mount handed its BlockFrame, by blockId.
const previewViewModels = new Map<string, any>();
vi.mock("./blockframe", () => ({
    BlockFrame: (props: { nodeModel: NodeModel; viewModel: any; preview: boolean; children?: any }) => {
        if (props.preview) previewViewModels.set(props.nodeModel.blockId, props.viewModel);
        return (
            <div data-testid={`blockframe-${props.preview ? "preview" : "real"}-${props.nodeModel.blockId}`}>
                {props.children}
            </div>
        );
    },
}));

// The real hook's `settled` is RE-ENTRANT — it calls setSettled(false) on every
// "started" event, including one long after the first cycle settled. A mock
// that returns a constant `true` cannot exercise that, which is exactly how a
// one-way gate silently swallowing the re-cover got through review (P1 on
// #3464). `backfillSettled` is a real signal so a test can flip it.
//
// NOTE the default here is `true`, while the REAL hook initialises `settled` to
// `false` (useSubagentBackfillGate.ts's `useSubagentBackfillGate`) and, when
// a backfill is pending, only flips it when the async
// backfill completes. That divergence is deliberate — most tests in this file
// are about ViewModel/cover concerns and want a pane with nothing outstanding —
// but it is also load-bearing: defaulting to the convenient value is what hid
// the phase-tracking race below (P2 on #3466). Any test that cares about the
// backfill window must set it false BEFORE rendering, as `covers a fast pane
// whose backfill is still outstanding` does.
const [backfillSettled, setBackfillSettled] = createSignal(true);
vi.mock("@/app/view/agent/hooks/useSubagentBackfillGate", () => ({
    useSubagentBackfillGate: () => () => backfillSettled(),
}));

// The pane's request modals (and the store they read) are covered in pane-requests.test.tsx and
// block-pane-modal-host.test.tsx; here the host only has to mount.
vi.mock("@/app/view/agent/pane-requests/PaneRequestDock", () => ({ PaneRequestModals: () => null }));
// The real layer pulls in every modal panel; this one keeps its context and its mount node, the two things the host provides.
vi.mock("@/element/ModalLayer", async () => {
    const { ModalLayerContext } = await import("@/element/modal-layer");
    return {
        ModalLayer: (p: { fill?: boolean; children: any }) => (
            <ModalLayerContext.Provider value={{} as any}>
                <div class={p.fill ? "modal-layer-mount modal-layer-mount--fill" : "modal-layer-mount"}>{p.children}</div>
            </ModalLayerContext.Provider>
        ),
    };
});

vi.mock("@/layout/index", () => ({
    useDebouncedNodeInnerRect: () => () => undefined,
}));

vi.mock("@/app/platform/ipc", () => ({
    invokeCommand: () => Promise.resolve(),
}));

vi.mock("@/util/focusutil", () => ({
    focusedBlockId: () => null,
    userCaretInBlock: () => false,
    caretInEditableOutsidePanes: () => false,
}));

async function loadBlock() {
    const mod = await import("./block");
    return mod.Block;
}

function makeNodeModel(overrides: Partial<NodeModel> & { blockId: string }): NodeModel {
    return {
        isFocused: () => false,
        disablePointerEvents: () => false,
        focusNode: () => {},
        ...overrides,
    } as unknown as NodeModel;
}

afterEach(() => {
    cleanup();
    blockMetaSignals.clear();
    registry.clear();
    constructedViewModels.length = 0;
    memoVmDisposals.length = 0;
    previewViewModels.clear();
    nativeCreates.length = 0;
    lifecycle.length = 0;
    visibilitySignals.clear();
    setBackfillSettled(true);
    tabsKeptLaidOut = undefined;
});

/**
 * block.tsx builds a ViewModel inside a reactive effect. A constructor's memos
 * used to belong to that effect run, and its reads subscribed the effect to the
 * block — so the first meta change re-ran the effect, disposed the run, and
 * with it every memo of the (cached, reused) ViewModel. Sysinfo's plot type
 * changed once, then froze (REPORT_SYSINFO_PLOT_TYPE_AND_BROWSER_PREVIEW_VM_2026_09_25.md §3).
 */
describe("Block — a ViewModel's own reactive state outlives meta changes", () => {
    function setMeta(blockId: string, meta: Record<string, unknown>) {
        const sig = blockMetaSignals.get(blockId);
        if (sig) sig[1]({ meta } as any);
        else blockMetaSignals.set(blockId, createSignal<{ meta?: any }>({ meta }));
    }

    it("a constructor memo keeps tracking the block across repeated meta changes", async () => {
        setMeta("m1", { view: "memo", plot: "CPU" });
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "m1" })} preview={false} />);
        const vm = (registry.get("m1") as { viewModel: ViewModel }).viewModel;
        expect(vm.viewName!()).toBe("CPU");

        setMeta("m1", { view: "memo", plot: "CPU + Mem" });
        expect(vm.viewName!()).toBe("CPU + Mem");
        setMeta("m1", { view: "memo", plot: "Mem" });
        expect(vm.viewName!()).toBe("Mem");
        expect(memoVmDisposals).toEqual([]);
        // A longer limit: it takes seconds, and over the default five on a busy Mac.
    }, 30_000);

    it("disposes the ViewModel's own reactive state when the mount that created it unmounts", async () => {
        setMeta("m2", { view: "memo", plot: "CPU" });
        const Block = await loadBlock();
        const { unmount } = render(() => <Block nodeModel={makeNodeModel({ blockId: "m2" })} preview={false} />);
        expect(memoVmDisposals).toEqual([]);
        unmount();
        expect(memoVmDisposals).toEqual(["m2"]);
    });

    it("the pane unmounts in the click and its ViewModel is disposed after the frame, one to a task", async () => {
        vi.useFakeTimers();
        try {
            setMeta("m3", { view: "memo", plot: "CPU" });
            const Block = await loadBlock();
            const { unmount } = render(() => <Block nodeModel={makeNodeModel({ blockId: "m3" })} preview={false} />);
            expect(memoVmDisposals).toEqual([]);
            deferToAfterPaint(() => unmount());
            expect(memoVmDisposals).toEqual([]); // gone from the screen, teardown not yet run
            await vi.advanceTimersByTimeAsync(300);
            expect(memoVmDisposals).toEqual(["m3"]);
        } finally {
            vi.useRealTimers();
        }
    });
});

describe("Block — preview/real ViewModel isolation", () => {
    // The two mounts are told apart by the focus their node models report:
    // the instance's context reads it from the mount that created it.
    it("the one live instance is bound to the real mount, even when the preview mount runs first", async () => {
        setBlockView("b1", "agent");
        const Block = await loadBlock();

        const previewNodeModel = makeNodeModel({ blockId: "b1" }); // raw leaf model
        const realNodeModel = makeNodeModel({ blockId: "b1", isFocused: () => true });

        // Preview mounts FIRST — the exact ordering that reproduced the bug.
        render(() => <Block nodeModel={previewNodeModel} preview={true} />);
        render(() => <Block nodeModel={realNodeModel} preview={false} />);

        // Only the real mount created an instance — a preview never builds
        // a live one (see "a preview never builds a live ViewModel").
        expect(constructedViewModels).toHaveLength(1);
        expect(constructedViewModels[0].ctx.isFocused()).toBe(true);

        // The registry holds only the REAL mount's registration.
        const registered = registry.get("b1") as { viewModel: ViewModel } | undefined;
        expect(registered?.viewModel.viewName!()).toBe("live name of b1");
    });

    it("the one live instance is bound to the real mount, even when the preview mount runs second", async () => {
        setBlockView("b1", "agent");
        const Block = await loadBlock();

        const previewNodeModel = makeNodeModel({ blockId: "b1" });
        const realNodeModel = makeNodeModel({ blockId: "b1", isFocused: () => true });

        // Real mounts FIRST this time — the ordering that happened to work
        // by luck before this fix; must still work after it.
        render(() => <Block nodeModel={realNodeModel} preview={false} />);
        render(() => <Block nodeModel={previewNodeModel} preview={true} />);

        expect(constructedViewModels).toHaveLength(1);
        expect(constructedViewModels[0].ctx.isFocused()).toBe(true);
    });
});

/**
 * Every tile keeps a drag-preview `<Block preview>` mounted (TileLayout.core.tsx's
 * `previewElement`). It used to construct its own ViewModel of the view's class,
 * whose constructor can have global side effects: BrowserViewModel registers
 * itself in the block-id-keyed browser-pane store (replacing the real pane's
 * projections) and its dispose unregisters that slot — a split left the real
 * browser pane black
 * (REPORT_SYSINFO_PLOT_TYPE_AND_BROWSER_PREVIEW_VM_2026_09_25.md §2).
 */
describe("Block — a preview never builds a live ViewModel", () => {
    it("constructs nothing for a preview mount on its own", async () => {
        setBlockView("p1", "agent");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "p1" })} preview={true} />);
        expect(constructedViewModels).toHaveLength(0);
        expect(previewViewModels.get("p1")).toBeDefined();
    });

    it("unmounting a preview leaves the real ViewModel alive and registered", async () => {
        setBlockView("p2", "agent");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "p2" })} preview={false} />);
        const preview = render(() => <Block nodeModel={makeNodeModel({ blockId: "p2" })} preview={true} />);
        preview.unmount();

        expect(constructedViewModels).toHaveLength(1);
        expect(constructedViewModels[0].disposed).toBe(false);
        expect(registry.get("p2")).toBeDefined();
    });

    it("the preview's header shows the live ViewModel's name", async () => {
        setBlockView("p3", "agent");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "p3" })} preview={false} />);
        render(() => <Block nodeModel={makeNodeModel({ blockId: "p3" })} preview={true} />);
        expect(previewViewModels.get("p3").viewName()).toBe("live name of p3");
    });
});

/**
 * Pane Tab contract Phase 3b: the host fires onActivate/onDeactivate from the
 * one visibility signal — on BOTH paths (a remount tab activates by mounting,
 * a kept-alive one by leaving dormancy) — and a tab that becomes active in a
 * focused pane gets focus, whatever tab type the pane started with.
 */
describe("Block — the host fires a tab's activation hooks", () => {
    it("activates on mount, deactivates when it goes dormant, activates again when it comes back", async () => {
        setBlockView("l1", "lifecycle");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "l1" })} preview={false} />);
        expect(lifecycle).toEqual(["activate l1"]);

        visibilityOf("l1")[1]("dormant");
        visibilityOf("l1")[1]("windowHidden");
        visibilityOf("l1")[1]("active");
        expect(lifecycle).toEqual(["activate l1", "deactivate l1", "activate l1"]);
    });

    it("gives the newly active tab focus only when its pane is focused", async () => {
        setBlockView("l2", "lifecycle");
        const [paneFocused, setPaneFocused] = createSignal(false);
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "l2", isFocused: paneFocused })} preview={false} />);
        visibilityOf("l2")[1]("dormant");
        setPaneFocused(true);
        visibilityOf("l2")[1]("active");
        expect(lifecycle).toEqual(["activate l2", "deactivate l2", "activate l2", "focus l2"]);
    });

    it("does not focus when a kept-laid-out window tab is shown: that focus belongs after the frame", async () => {
        setBlockView("l4", "lifecycle");
        const [paneFocused, setPaneFocused] = createSignal(true);
        const [displayed, setDisplayed] = createSignal(true);
        const frames: Array<() => void> = [];
        const raf = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb: FrameRequestCallback) => {
            frames.push(() => cb(0));
            return 1;
        });
        try {
            const Block = await loadBlock();
            render(() => (
                <WindowTabDisplayedProvider value={displayed}>
                    <Block nodeModel={makeNodeModel({ blockId: "l4", isFocused: paneFocused })} preview={false} />
                </WindowTabDisplayedProvider>
            ));
            lifecycle.length = 0;
            setDisplayed(false);
            setDisplayed(true);
            expect(lifecycle).toEqual(["deactivate l4", "activate l4"]);
            for (const run of frames) run();
            await new Promise((resolve) => setTimeout(resolve, 0));
            expect(lifecycle).toEqual(["deactivate l4", "activate l4"]);
            setPaneFocused(false);
        } finally {
            raf.mockRestore();
        }
    });

    it("focuses after the frame when a window tab is shown and nothing else will focus it", async () => {
        tabsKeptLaidOut = false;
        setBlockView("l5", "lifecycle");
        const [paneFocused, setPaneFocused] = createSignal(true);
        const [displayed, setDisplayed] = createSignal(true);
        const frames: Array<() => void> = [];
        const raf = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb: FrameRequestCallback) => {
            frames.push(() => cb(0));
            return 1;
        });
        const hasFocus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
        try {
            const Block = await loadBlock();
            render(() => (
                <WindowTabDisplayedProvider value={displayed}>
                    <Block nodeModel={makeNodeModel({ blockId: "l5", isFocused: paneFocused })} preview={false} />
                </WindowTabDisplayedProvider>
            ));
            lifecycle.length = 0;
            frames.length = 0;
            setDisplayed(false);
            setDisplayed(true);
            expect(lifecycle).toEqual(["deactivate l5", "activate l5"]);
            for (const run of frames) run();
            expect(lifecycle).toEqual(["deactivate l5", "activate l5"]);
            await new Promise((resolve) => setTimeout(resolve, 0));
            expect(lifecycle).toEqual(["deactivate l5", "activate l5", "focus l5"]);
            setPaneFocused(false);
        } finally {
            hasFocus.mockRestore();
            raf.mockRestore();
        }
    });

    it("does not focus a window tab that was hidden again, or whose window blurred, before that timer", async () => {
        tabsKeptLaidOut = false;
        setBlockView("l6", "lifecycle");
        const [paneFocused, setPaneFocused] = createSignal(true);
        const [displayed, setDisplayed] = createSignal(true);
        const frames: Array<() => void> = [];
        const raf = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb: FrameRequestCallback) => {
            frames.push(() => cb(0));
            return 1;
        });
        const hasFocus = vi.spyOn(document, "hasFocus").mockReturnValue(true);
        try {
            const Block = await loadBlock();
            const shown = render(() => (
                <WindowTabDisplayedProvider value={displayed}>
                    <Block nodeModel={makeNodeModel({ blockId: "l6", isFocused: paneFocused })} preview={false} />
                </WindowTabDisplayedProvider>
            ));
            lifecycle.length = 0;
            setDisplayed(false);
            setDisplayed(true);
            setDisplayed(false);
            for (const run of frames) run();
            await new Promise((resolve) => setTimeout(resolve, 0));
            expect(lifecycle).toEqual(["deactivate l6", "activate l6", "deactivate l6"]);

            frames.length = 0;
            lifecycle.length = 0;
            setDisplayed(true);
            hasFocus.mockReturnValue(false);
            for (const run of frames) run();
            await new Promise((resolve) => setTimeout(resolve, 0));
            expect(lifecycle).toEqual(["activate l6"]);
            shown.unmount();
            setPaneFocused(false);
        } finally {
            hasFocus.mockRestore();
            raf.mockRestore();
        }
    });

    it("does not focus a window tab that unmounts before that timer", async () => {
        tabsKeptLaidOut = false;
        setBlockView("l7", "lifecycle");
        const [displayed, setDisplayed] = createSignal(true);
        const frames: Array<() => void> = [];
        const raf = vi.spyOn(window, "requestAnimationFrame").mockImplementation((cb: FrameRequestCallback) => {
            frames.push(() => cb(0));
            return 1;
        });
        try {
            const Block = await loadBlock();
            const shown = render(() => (
                <WindowTabDisplayedProvider value={displayed}>
                    <Block nodeModel={makeNodeModel({ blockId: "l7", isFocused: () => true })} preview={false} />
                </WindowTabDisplayedProvider>
            ));
            lifecycle.length = 0;
            setDisplayed(false);
            setDisplayed(true);
            shown.unmount();
            for (const run of frames) run();
            await new Promise((resolve) => setTimeout(resolve, 0));
            expect(lifecycle).toEqual(["deactivate l7", "activate l7", "deactivate l7"]);
        } finally {
            raf.mockRestore();
        }
    });

    it("deactivates an active tab when it unmounts, and never fires for a preview", async () => {
        setBlockView("l3", "lifecycle");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "l3" })} preview={true} />);
        const real = render(() => <Block nodeModel={makeNodeModel({ blockId: "l3" })} preview={false} />);
        real.unmount();
        expect(lifecycle).toEqual(["activate l3", "deactivate l3"]);
    });
});

describe("Block — a widget whose create(ctx) throws", () => {
    it("gets a ViewModel that shows the error, and nothing throws past its pane", async () => {
        setBlockView("x1", "ext:broken");
        const Block = await loadBlock();
        expect(() => render(() => <Block nodeModel={makeNodeModel({ blockId: "x1" })} preview={false} />)).not.toThrow();
        const vm = (registry.get("x1") as { viewModel: ViewModel }).viewModel;
        expect(vm.viewType).toBe("ext:broken");
        const VC = vm.viewComponent;
        const { container } = render(() => (
            <VC blockId="x1" blockRef={{ current: null }} contentRef={{ current: null }} model={vm} />
        ));
        expect(container.textContent).toContain("widget exploded");
    });
});

describe("Block — a native pane tab (create(ctx))", () => {
    it("creates the instance once, registers it as the pane's ViewModel, and disposes it on unmount", async () => {
        setBlockView("n1", "native");
        const Block = await loadBlock();
        const { unmount } = render(() => <Block nodeModel={makeNodeModel({ blockId: "n1" })} preview={false} />);

        expect(nativeCreates).toEqual([{ blockId: "n1", disposed: false }]);
        const vm = (registry.get("n1") as { viewModel: ViewModel }).viewModel;
        expect(vm.viewType).toBe("native");
        expect(vm.viewName?.()).toBe("native n1");

        unmount();
        expect(nativeCreates).toEqual([{ blockId: "n1", disposed: true }]);
    });

    it("a preview of a native tab never creates an instance", async () => {
        setBlockView("n2", "native");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "n2" })} preview={true} />);
        expect(nativeCreates).toHaveLength(0);
    });
});

describe("Block — the pane's modal layer, for every kind of pane", () => {
    it("hosts a pane-scope layer around the pane's content, so any view can open a pane modal", async () => {
        setBlockView("b-modal", "layerprobe");
        const Block = await loadBlock();
        const { container } = render(() => <Block nodeModel={makeNodeModel({ blockId: "b-modal" })} preview={false} />);

        const frame = container.querySelector('[data-testid="blockframe-real-b-modal"]')!;
        const mount = frame.querySelector(":scope > .modal-layer-mount--fill");
        expect(mount, "the frame's children sit in the pane's modal layer").not.toBeNull();
        expect(mount!.querySelector(".block-content [data-testid=probe-content]")).not.toBeNull();
    });

    it("a preview has no layer: it shows no content to lock", async () => {
        setBlockView("b-modal-preview", "layerprobe");
        const Block = await loadBlock();
        const { container } = render(() => <Block nodeModel={makeNodeModel({ blockId: "b-modal-preview" })} preview={true} />);
        expect(container.querySelector(".modal-layer-mount")).toBeNull();
    });
});

/**
 * A splitter drag settles once (#48351): the body keeps the size it had when the drag began, however the pane
 * is resized under it, so the view's own observers see no resize until the release; then the hold goes and the
 * view lays out once, at the final size.
 */
describe("Block — a splitter drag holds the body, and lets go once on release", () => {
    function stubInnerSize(w: number, h: number) {
        const proto = HTMLElement.prototype;
        const had = { w: Object.getOwnPropertyDescriptor(proto, "clientWidth"), h: Object.getOwnPropertyDescriptor(proto, "clientHeight") };
        Object.defineProperty(proto, "clientWidth", { configurable: true, get: () => w });
        Object.defineProperty(proto, "clientHeight", { configurable: true, get: () => h });
        return () => {
            if (had.w) Object.defineProperty(proto, "clientWidth", had.w);
            else delete (proto as unknown as Record<string, unknown>).clientWidth;
            if (had.h) Object.defineProperty(proto, "clientHeight", had.h);
            else delete (proto as unknown as Record<string, unknown>).clientHeight;
        };
    }

    it("holds the starting size for the whole drag, and clears it on release", async () => {
        setBlockView("b-hold", "layerprobe");
        const Block = await loadBlock();
        const [dragging, setDragging] = createSignal(false);
        const restore = stubInnerSize(640, 360);
        try {
            const { container } = render(() => (
                <Block nodeModel={makeNodeModel({ blockId: "b-hold", isSplitterDragging: dragging })} preview={false} />
            ));
            const content = container.querySelector<HTMLElement>(".block-content")!;
            expect(content.classList.contains("block-content--held")).toBe(false);

            setDragging(true);
            await Promise.resolve();
            expect(content.classList.contains("block-content--held")).toBe(true);
            expect(content.style.getPropertyValue("--held-width")).toBe("640px");
            expect(content.style.getPropertyValue("--held-height")).toBe("360px");

            // The pane is resized under it, move after move: the hold stays at the starting size.
            restore();
            const restoreSmaller = stubInnerSize(300, 200);
            try {
                await Promise.resolve();
                expect(content.style.getPropertyValue("--held-width")).toBe("640px");
                expect(content.style.getPropertyValue("--held-height")).toBe("360px");
            } finally {
                restoreSmaller();
            }

            setDragging(false);
            await Promise.resolve();
            expect(content.classList.contains("block-content--held")).toBe(false);
            expect(content.style.getPropertyValue("--held-width")).toBe("");
        } finally {
            restore();
        }
    });

    it("never holds a browser pane: its page is a native window that follows the pane's rect", async () => {
        setBlockView("b-hold-browser", "browser");
        const Block = await loadBlock();
        const [dragging, setDragging] = createSignal(false);
        const restore = stubInnerSize(640, 360);
        try {
            const { container } = render(() => (
                <Block nodeModel={makeNodeModel({ blockId: "b-hold-browser", isSplitterDragging: dragging })} preview={false} />
            ));
            setDragging(true);
            await Promise.resolve();
            expect(container.querySelector(".block-content--held")).toBeNull();
        } finally {
            restore();
        }
    });
});

/**
 * Phase 3 of SPEC_PANE_LOADING_CONSOLIDATION_2026_09_20.md.
 *
 * The headline acceptance criterion is a COUNT: at no point during a pane mount
 * is more than one loading indicator in the DOM. `spin:2` was measured before
 * this, with block.tsx, agent-view.tsx and AgentPicker.tsx each running their
 * own visible/fading/unmount state machine for the same pane.
 */
describe("Block — one loading cover, stated coverage", () => {
    const covers = () => document.querySelectorAll(".agent-pane-loading-overlay");

    it("covers the pane exactly once while its view is still unresolved", async () => {
        // No view type → getBlockViewClass returns null → viewModel() is null →
        // ready() is false. This is the pane-still-assembling state.
        setBlockView("b-assembling", undefined);
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "b-assembling" })} preview={false} />);

        expect(covers().length).toBe(1);
        expect(covers()[0].classList.contains("is-fading")).toBe(false);
    });

    it("sits in flow while there is no mounted content to overlay", async () => {
        setBlockView("b-inflow", undefined);
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "b-inflow" })} preview={false} />);

        // `.block` is rendered by BlockFrame, which does not exist until
        // ready() — so there is no positioned ancestor for `inset: 0` to
        // resolve against, and an absolute cover would collapse or escape the
        // pane depending on the render route.
        expect(covers()[0].classList.contains("is-in-flow")).toBe(true);
    });

    /**
     * The warm-cache path, and the one a naive port gets wrong: if the gates
     * complete during setup, the cover never painted, so fading it out would
     * flash an opaque panel over content that was never hidden. The code this
     * replaced special-cased exactly this ("reflect it directly, no fade").
     */
    it("never paints a cover for a block that is already ready on first flush", async () => {
        setBlockView("b-warm", "agent"); // resolves synchronously → ready() true
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "b-warm" })} preview={false} />);

        expect(covers().length).toBe(0);
    });
});

/**
 * The re-entrancy the one-way controller cannot express (reagent P1 on #3464).
 *
 * `useSubagentBackfillGate`'s `settled` flips back to false on EVERY "started"
 * event, including one arriving long after the first cycle settled — that
 * re-arm is the hook's round-7 fix, not an edge case. The pre-consolidation
 * code re-showed its spinner for it ("Not ready anymore ... show the spinner
 * again immediately"). Routing it through `PaneReadiness.gate()` type-checks
 * and reads correctly, and silently drops every re-cover after the first,
 * because gate release is one-shot and re-registering after reveal is a
 * documented no-op. So it drives its own cycle instead, rendered by the same
 * cover.
 */
describe("Block — a later backfill cycle re-covers the pane", () => {
    const covers = () => document.querySelectorAll(".agent-pane-loading-overlay");

    it("re-covers live content when backfill re-arms, and clears when it settles", async () => {
        setBlockView("b-rearm", "agent"); // ready() true → assembly cover never paints
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "b-rearm" })} preview={false} />);
        expect(covers().length).toBe(0);

        // A fresh "started" arrives well after the pane went live.
        setBackfillSettled(false);
        expect(covers().length).toBe(1);
        expect(covers()[0].classList.contains("is-fading")).toBe(false); // opaque, no fade in
        // Content stayed mounted underneath — this covers, it does not unmount.
        expect(document.querySelector('[data-testid="blockframe-real-b-rearm"]')).not.toBeNull();

        // ...and settles again, starting the fade rather than a hard cut.
        setBackfillSettled(true);
        expect(covers().length).toBe(1);
        expect(covers()[0].classList.contains("is-fading")).toBe(true);
    });

    it("overlays rather than displacing content on a re-cover", async () => {
        setBlockView("b-rearm2", "agent");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "b-rearm2" })} preview={false} />);

        setBackfillSettled(false);
        // ready() is true, so there IS mounted content to sit on top of.
        expect(covers()[0].classList.contains("is-in-flow")).toBe(false);
    });
});

/**
 * The realistic ordering for a fast-resolving pane with a slow backfill, and
 * the one the convenient mock default hid (reagent P1/P2 on #3466).
 *
 * The real hook initialises `settled` to FALSE and leaves it there until the
 * async backfill completes. So `ready()` — and with it the whole controller —
 * can reach `live` while the backfill signal has never changed value once. An
 * effect that reads the phase through `untrack` never re-runs to notice, the
 * cover never appears, and the pane reveals mid-backfill: exactly the Activity
 * Dock flicker rounds 2-8 of that hook exist to prevent.
 */
describe("Block — backfill outstanding from the very start", () => {
    const covers = () => document.querySelectorAll(".agent-pane-loading-overlay");

    it("covers a fast pane whose backfill is still outstanding", async () => {
        setBackfillSettled(false); // never changes value during this test
        setBlockView("b-slowfill", "agent"); // ready() true immediately
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "b-slowfill" })} preview={false} />);

        // The pane is live, but the backfill has not settled — it must still be
        // covered, over already-mounted content.
        expect(covers().length).toBe(1);
        expect(covers()[0].classList.contains("is-fading")).toBe(false);
        expect(covers()[0].classList.contains("is-in-flow")).toBe(false);
        expect(document.querySelector('[data-testid="blockframe-real-b-slowfill"]')).not.toBeNull();
    });

    it("shows the pane at the reveal bound even while the backfill is still running", async () => {
        vi.useFakeTimers();
        try {
            setBackfillSettled(false); // never settles during this test
            setBlockView("b-slowfill3", "agent");
            const Block = await loadBlock();
            render(() => <Block nodeModel={makeNodeModel({ blockId: "b-slowfill3" })} preview={false} />);
            expect(covers().length).toBe(1);
            vi.advanceTimersByTime(PANE_REVEAL_BOUND_MS - 1);
            expect(covers()[0].classList.contains("is-fading")).toBe(false);
            vi.advanceTimersByTime(1);
            expect(covers()[0].classList.contains("is-fading")).toBe(true);
            vi.advanceTimersByTime(1000);
            expect(covers().length).toBe(0);
            // Settling afterwards changes nothing: there is no cover to fade.
            setBackfillSettled(true);
            expect(covers().length).toBe(0);
        } finally {
            vi.useRealTimers();
        }
    });

    it("a backfill settling during the bound's fade still lets the cover go", async () => {
        vi.useFakeTimers();
        try {
            setBackfillSettled(false);
            setBlockView("b-slowfill4", "agent");
            const Block = await loadBlock();
            render(() => <Block nodeModel={makeNodeModel({ blockId: "b-slowfill4" })} preview={false} />);
            vi.advanceTimersByTime(PANE_REVEAL_BOUND_MS); // the bound fires: fading
            expect(covers()[0].classList.contains("is-fading")).toBe(true);
            vi.advanceTimersByTime(50);
            setBackfillSettled(true); // settles inside the 200 ms fade
            vi.advanceTimersByTime(1000);
            expect(covers().length).toBe(0);
        } finally {
            vi.useRealTimers();
        }
    });

    it("starts fading only once that first backfill finally settles", async () => {
        setBackfillSettled(false);
        setBlockView("b-slowfill2", "agent");
        const Block = await loadBlock();
        render(() => <Block nodeModel={makeNodeModel({ blockId: "b-slowfill2" })} preview={false} />);
        expect(covers()[0].classList.contains("is-fading")).toBe(false);

        setBackfillSettled(true);
        expect(covers().length).toBe(1);
        expect(covers()[0].classList.contains("is-fading")).toBe(true);
    });
});

/** A view that throws while it draws gets the pane's crash panel (Reload, Close), not a bare stack trace. */
describe("Block — a view that throws while it draws", () => {
    let throws = true;
    registerPaneTab({
        apiVersion: 1,
        view: "throwsondraw",
        label: "Throws",
        icon: "t",
        create: () => ({
            component: () => {
                if (throws) throw new Error("view exploded");
                return (<div data-testid="drawn-content" />) as any;
            },
        }),
    });

    it("shows the pane's crash panel, whose Reload draws the view again", async () => {
        throws = true;
        vi.spyOn(console, "error").mockImplementation(() => {});
        setBlockView("t1", "throwsondraw");
        const Block = await loadBlock();
        const { container } = render(() => <Block nodeModel={makeNodeModel({ blockId: "t1" })} preview={false} />);
        await vi.waitFor(() => expect(container.querySelector('[data-testid="block-error-fallback"]')).not.toBeNull());
        expect(container.querySelector(".error-boundary")).toBeNull();

        throws = false;
        container.querySelector<HTMLElement>('[data-testid="block-error-fallback-reload"]')!.click();
        await vi.waitFor(() => expect(container.querySelector('[data-testid="drawn-content"]')).not.toBeNull());
    });
});
