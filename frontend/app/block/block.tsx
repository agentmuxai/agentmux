// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { UnsavedHolderPanel } from "@/app/view/editor/unsaved-holders";
import {
    BlockComponentModel2,
    BlockNodeModel,
    BlockProps,
    FullBlockProps,
} from "@/app/block/blocktypes";
// For its side effect: registers every built-in pane tab. Nothing else
// imports it, so without this no built-in view would be registered and every
// pane would render "No View Component" (block-registry.load.test.ts).
import "@/app/block/block-registry";
import { adaptPaneTabInstance, makePaneTabHostContext } from "@/app/block/pane-tab-host";
import {
    getPaneTab,
    resolvePaneTabView,
    type PaneTabHostContext,
    type PaneTabInstance,
    type PaneTabManifest,
} from "@/app/store/pane-tab-registry";
import { usePaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { PaneSurfaceVisibilityProvider } from "@/app/store/surface-theme";
import { getApi } from "@/util/app-api";
import { PaneLoadingCover } from "@/app/element/PaneLoadingCover";
import { registerPaneMounted } from "@/app/store/pane-content-holds";
import { createPaneReadiness, PANE_REVEAL_BOUND_MS, type PaneReadinessPhase } from "@/app/store/pane-readiness";
import { keepInactiveTabsLaidOut, useWindowTabDisplayed } from "@/app/workspace/window-tab-visibility";
import { CenteredDiv } from "@/element/quickelems";
import { NodeModel, useDebouncedNodeInnerRect } from "@/layout/index";
import { afterControlPaint } from "@/layout/lib/controls/controlPath";
import { counterInc } from "@/store/global";
import { getBlockComponentModel, registerBlockComponentModel, unregisterBlockComponentModel } from "@/store/block-component-registry";
import { getMuxObjectAtom, makeORef, useMuxObjectValue } from "@/store/mos";
import { focusBlockAfterShown, giveBlockFocus } from "@/app/store/focusManager";
import { focusedBlockId, userCaretInBlock } from "@/util/focusutil";
import { isBlank, useAtomValueSafe } from "@/util/util";
import clsx from "clsx";
import type { JSX } from "solid-js";
import { createEffect, createMemo, createRoot, createSignal, onCleanup, onMount, Show, untrack } from "solid-js";
import "./block.scss";
import "./pane-size-badge.scss";
import { BlockErrorBoundary } from "./BlockErrorBoundary";
import { catchPaneErrors } from "@/app/util/pane-error-scope";
import { BlockSuspenseSpinner } from "./BlockSuspenseSpinner";
import { PaneViewBoundary } from "./PaneViewBoundary";
import { agentNameOf, logBlockCover } from "./pane-cover-log";
import { MissingWidget } from "./missing-widget";
import { BlockFrame } from "./blockframe";
import { bodyHoldVars, paneHeldByDrag, usePaneBodyHold } from "./pane-body-hold";
import { useBlockBodyTurn } from "./block-body-turn";
import { blockViewToIcon, blockViewToName } from "./blockutil";
import { paneTabCapability } from "@/app/store/pane-tab-registry";
import { paneZoom } from "@/app/store/pane-zoom-local";
import { PaneRequestModals } from "@/app/view/agent/pane-requests/PaneRequestDock";
import { SshApprovalPanels } from "./ssh-approvals";
import { useSubagentBackfillGate } from "@/app/view/agent/hooks/useSubagentBackfillGate";
import { ModalLayer } from "@/element/ModalLayer";
import { scaledMs } from "@/app/motion/motion";
import { DURATION_BASE_MS } from "@/app/motion/tokens";
import { t } from "@/app/i18n/i18n";

// BrainSpinner.scss's and PaneLoadingCover.scss's `.is-fading` transition:
// `--duration-base` scaled by the Animations setting, so the timer reads the same
// scaled value (0 under Off) and the cover is not removed partway through its fade.
const readyGateFadeMs = () => scaledMs(DURATION_BASE_MS);

/**
 * Applies the view-type migration/rename redirects below. Exported so
 * `pane-leaf-chrome.tsx` can apply the identical rules when deciding
 * whether a stack member's EFFECTIVE view is "agent" — e.g. a still-live
 * "forge" block must route through the same redirect `makeViewModel`
 * itself applies, not just a raw `meta.view === "agent"` check.
 */
export function resolveEffectiveViewType(blockView: string): string {
    // Migration aliases (forge → agent, workflows → drone)
    // are declared on each view's manifest in block-registry.ts.
    return resolvePaneTabView(blockView);
}

// Each ViewModel's own reactive root, disposed with it (`disposeViewModel`).
const viewModelRoots = new WeakMap<ViewModel, () => void>();
/** The manifest each live ViewModel was built from (`null`: none was
 *  registered). A pane whose view's manifest is replaced (a widget reloaded
 *  after an edit, or one that registered after the pane mounted) rebuilds.
 *  SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §8.5. */
const viewModelManifests = new WeakMap<ViewModel, PaneTabManifest | null>();

/**
 * Builds a ViewModel in its OWN reactive root. It is called from inside
 * `Block`'s effect, and a constructor's memos/effects used to belong to that
 * effect run, while its reads (block meta, config) subscribed the effect to
 * them. The first meta change then re-ran the effect, which disposed the run
 * and with it every memo of the cached, reused ViewModel: Sysinfo's plot type
 * changed once and then froze. `createRoot` gives the constructor an owner
 * that lives as long as the ViewModel, and runs it untracked.
 * REPORT_SYSINFO_PLOT_TYPE_AND_BROWSER_PREVIEW_VM_2026_09_25.md §3.
 */
function makeViewModel(blockId: string, blockView: string, nodeModel: NodeModel): ViewModel {
    const effectiveView = resolveEffectiveViewType(blockView);
    const manifest = getPaneTab(effectiveView);
    let disposeRoot!: () => void;
    const vm = createRoot((dispose) => {
        disposeRoot = dispose;
        // The root has no owner, so a memo or effect the constructor made had no handler above it: a throw there
        // aborted the window's flush and named no pane. This one logs the pane and carries on (a throw while the
        // constructor runs still reaches its caller, as before).
        return catchPaneErrors(
            blockId,
            `${effectiveView} view model`,
            () => {
                // An unregistered view (a widget that failed to load, a view from a
                // newer build) gets the default ViewModel.
                if (manifest == null) return makeDefaultViewModel(blockId, effectiveView);
                // The instance gets a host context, never the raw nodeModel.
                const ctx = makePaneTabHostContext(blockId, nodeModel);
                return adaptPaneTabInstance(manifest, ctx, createPaneTabInstance(manifest, ctx));
            },
            "contain"
        );
    });
    viewModelRoots.set(vm, disposeRoot);
    viewModelManifests.set(vm, manifest ?? null);
    return vm;
}

/**
 * The ViewModel a preview mount (a drag-preview thumbnail, `<Block preview>`)
 * renders its header with. A preview NEVER builds a live instance of the view's
 * class: every tile keeps its preview mounted (TileLayout.core.tsx's
 * `previewElement`), and constructors can have global side effects —
 * BrowserViewModel registers itself in the block-id-keyed browser-pane store,
 * replacing the real pane's projections, and its dispose unregisters that slot,
 * which left a split browser pane black
 * (REPORT_SYSINFO_PLOT_TYPE_AND_BROWSER_PREVIEW_VM_2026_09_25.md §2).
 *
 * Instead, reads go to the live ViewModel registered for the block when there
 * is one (the thumbnail shows the pane's real title), else to the default
 * ViewModel for the view type. Nothing is registered, published or disposed on
 * the live one's behalf; the live ViewModel's cached `nodeModel` is never used
 * for the preview's header (BlockFrame reads `paneChromeHoisted` off its own
 * `nodeModel` prop).
 */
function makePreviewViewModel(blockId: string, blockView: string): ViewModel {
    const effectiveView = resolveEffectiveViewType(blockView);
    let disposeRoot!: () => void;
    const fallback = createRoot((dispose) => {
        disposeRoot = dispose;
        return makeDefaultViewModel(blockId, effectiveView);
    });
    const live = (): ViewModel | undefined => {
        const vm = getBlockComponentModel(blockId)?.viewModel;
        return vm != null && vm.viewType === effectiveView ? vm : undefined;
    };
    const preview = new Proxy(fallback, {
        get(target, prop) {
            if (prop === "viewComponent") return null;
            if (prop === "dispose") return undefined;
            const lv = live() as unknown as Record<PropertyKey, unknown> | undefined;
            if (lv != null && prop in lv) {
                const value = lv[prop];
                return typeof value === "function" ? value.bind(lv) : value;
            }
            return (target as unknown as Record<PropertyKey, unknown>)[prop];
        },
    });
    viewModelRoots.set(preview, disposeRoot);
    return preview;
}

/**
 * `manifest.create(ctx)`, contained: it runs here, inside `Block`'s effect and
 * outside the pane's `BlockErrorBoundary`, so a widget that throws while
 * starting (Pane Tab contract Phase 6: third-party code) would otherwise take
 * the whole tab down. It gets an instance that shows the error instead.
 */
function createPaneTabInstance(manifest: PaneTabManifest, ctx: PaneTabHostContext): PaneTabInstance {
    try {
        return manifest.create!(ctx);
    } catch (e) {
        const message = e instanceof Error ? e.message : String(e);
        console.error(`[pane-tab] ${manifest.view} failed to start:`, e);
        return {
            component: () => (
                <CenteredDiv>
                    {t("block.failedToStart", { view: manifest.label, message })}
                </CenteredDiv>
            ),
        };
    }
}

function disposeViewModel(vm: ViewModel): void {
    vm.dispose?.();
    viewModelRoots.get(vm)?.();
    viewModelRoots.delete(vm);
}

/**
 * Disposes a view model that has left the screen. Under a control's close its teardown (a terminal's GPU context, an
 * editor's document, a widget's frame) runs after the frame that shows the pane gone, one view to a task.
 */
function retireViewModel(vm: ViewModel): void {
    afterControlPaint(vm, "dispose", () => disposeViewModel(vm));
}

function getViewElem(
    blockId: string,
    blockRef: { current: HTMLDivElement | null },
    contentRef: { current: HTMLDivElement | null },
    blockView: string,
    viewModel: ViewModel
): JSX.Element {
    if (isBlank(blockView)) {
        return <CenteredDiv>{t("block.noView")}</CenteredDiv>;
    }
    if (viewModel.viewComponent == null) {
        // A widget's pane whose widget isn't running: say why.
        if (blockView.startsWith("ext:")) return <MissingWidget blockId={blockId} view={blockView} />;
        return <CenteredDiv>{t("block.noViewComponent")}</CenteredDiv>;
    }
    const VC = viewModel.viewComponent;
    return <VC blockId={blockId} blockRef={blockRef} contentRef={contentRef} model={viewModel} />;
}

/**
 * A pane in the shared zoom has its level as `--pane-zoom`, for a view that scales only part of itself (Sysinfo: its
 * text, not its charts) and for a dialog over it that follows the pane's zoom (the agent pane's sign-in).
 */
function paneZoomLevelOf(blockId: string, meta: { view?: string } | null | undefined): string | undefined {
    // Through the held level, so a zoom `Zoom fit` is trying reaches a view that takes only this variable (Atlas, Sysinfo's plots).
    return paneTabCapability(meta?.view, "paneZoom") ? String(paneZoom(blockId, meta)) : undefined;
}

/**
 * The pane's modal host, for every kind of pane: a dialog about this pane (`<Modal scope="pane">`,
 * `useModalLayer()`, or a request raised with `openPaneModal`) covers its content and nothing else.
 * SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md D3.
 */
function PaneModalHost(props: { blockId: string; paneZoom?: string; children: JSX.Element }): JSX.Element {
    return (
        // `--pane-zoom` is the pane's level, for a dialog that follows the pane's zoom (the agent pane's sign-in)
        // instead of the chrome's, as every other dialog does.
        <ModalLayer scope="pane" fill style={props.paneZoom === undefined ? undefined : { "--pane-zoom": props.paneZoom } as JSX.CSSProperties}>
            <PaneRequestModals blockId={props.blockId} />
            <SshApprovalPanels blockId={props.blockId} />
            {props.children}
        </ModalLayer>
    );
}

/** The pane's view, created where it is drawn: inside `PaneModalHost`, or its `useModalLayer()` would find the tab's. */
function PaneView(props: {
    blockId: string;
    blockRef: { current: HTMLDivElement | null };
    contentRef: { current: HTMLDivElement | null };
    viewType: string;
    viewModel: ViewModel;
}): JSX.Element {
    const viewElem = createMemo(() => getViewElem(props.blockId, props.blockRef, props.contentRef, props.viewType, props.viewModel));
    return <>{viewElem()}</>;
}

function makeDefaultViewModel(blockId: string, viewType: string): ViewModel {
    const blockDataAtom = getMuxObjectAtom<Block>(makeORef("block", blockId));
    let viewModel: ViewModel = {
        viewType: viewType,
        viewIcon: createMemo(() => {
            const blockData = blockDataAtom();
            return blockViewToIcon(blockData?.meta?.view);
        }),
        viewName: createMemo(() => {
            const blockData = blockDataAtom();
            return blockViewToName(blockData?.meta?.view);
        }),
        preIconButton: createMemo(() => null),
        endIconButtons: createMemo(() => null),
        viewComponent: null,
    };
    return viewModel;
}

function BlockPreview({ nodeModel, viewModel }: FullBlockProps): JSX.Element {
    const [blockData] = useMuxObjectValue<Block>(makeORef("block", nodeModel.blockId));
    if (!blockData()) {
        return null;
    }
    return (
        <BlockFrame
            nodeModel={nodeModel}
            preview={true}
            blockModel={null}
            viewModel={viewModel}
        />
    );
}

/** Ask the host to give this window's own page the keyboard. Costs nothing when the page has it. Also asked by a click
 *  where the caret already is, which fires no focus event: the window can be without the keyboard all the same (one
 *  opened behind another by an upgrade), so the caret blinks and what is typed goes nowhere. */
function askForKeys(): void {
    const windowLabel = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
    getApi().reclaimWindowFocus(windowLabel).catch(() => {});
}

/** A hidden input the pane's focus can rest on when its view has nothing to focus. */
function FocusAnchor(props: { blockId: string }): JSX.Element {
    return (
        <div class="block-focuselem">
            <input
                type="text"
                value=""
                id={`${props.blockId}-dummy-focus`}
                class="dummy-focus" aria-label={t("block.focusAnchor")} data-raw-text-field="a hidden focus anchor that is never typed into, not a field"
                onInput={() => {}}
            />
        </div>
    );
}

function BlockFull({ nodeModel, viewModel, covered, bodyOpen }: FullBlockProps & { bodyOpen?: () => boolean }): JSX.Element {
    counterInc("render-BlockFull");
    let blockRef: { current: HTMLDivElement | null } = { current: null };
    let contentRef: { current: HTMLDivElement | null } = { current: null };
    const [blockClicked, setBlockClicked] = createSignal(false);
    const [blockData] = useMuxObjectValue<Block>(makeORef("block", nodeModel.blockId));
    const isFocused = nodeModel.isFocused;
    const disablePointerEvents = nodeModel.disablePointerEvents;
    const innerRect = useDebouncedNodeInnerRect(nodeModel);
    const noPadding = useAtomValueSafe(viewModel.noPadding);

    // Track previous focus state to handle blockClicked
    const [blockContentOffset, setBlockContentOffset] = createSignal<Dimensions>(null);

    const bodyHold = usePaneBodyHold(() => paneHeldByDrag(nodeModel), () => contentRef.current, () => blockData()?.meta?.view);
    const paneZoomLevel = createMemo(() => paneZoomLevelOf(nodeModel.blockId, blockData()?.meta));
    const blockContentStyle = createMemo<JSX.CSSProperties>(() => {
        const retVal: JSX.CSSProperties = {
            "pointer-events": disablePointerEvents() ? "none" : undefined, ...bodyHoldVars(bodyHold()),
        };
        if (paneZoomLevel() !== undefined) (retVal as Record<string, string>)["--pane-zoom"] = paneZoomLevel()!;
        const rect = innerRect();
        const offset = blockContentOffset();
        if (rect?.width && rect?.height && offset) {
            retVal.width = `calc(${rect.width} - ${offset.width}px)`;
            retVal.height = `calc(${rect.height} - ${offset.height}px)`;
        }
        return retVal;
    });

    const blockViewType = createMemo(() => blockData()?.meta?.view);

    const handleChildFocus = (event: FocusEvent) => {
        if (!isFocused()) {
            nodeModel.focusNode();
        }
        // Any DOM element gaining focus lives in the main window's
        // render widget (pane HWNDs are OS-level and never fire DOM
        // focus events). Tell the host to move Win32 keyboard focus
        // back to the main HWND — without this, a previously-clicked
        // browser pane keeps Win32 focus and subsequent keystrokes
        // keep routing there instead of the now-focused element.
        // Browser panes' address-bar onFocus handler fires the same
        // IPC; this widens the trigger to every non-pane block
        // (terminal, agent, editor, ...). Idempotent when
        // focus is already on main.
        //
        // Pass `window_label` so the backend targets THIS window's
        // main browser. Without it, `main_window_focus` always
        // reclaims focus to `label=main` (the first non-pane browser
        // in state.browsers) — clicking an input in window 2 would
        // steal focus back to window 1.
        askForKeys();
    };

    // Same routine every pane-selection path uses — see giveBlockFocus().
    const setFocusTarget = () => giveBlockFocus(nodeModel.blockId);

    const setBlockClickedTrue = () => {
        setBlockClicked(true);
    };

    // Handle blockClicked -> focus logic
    onMount(() => {
        // Measure content offset once DOM is ready
        if (blockRef.current && contentRef.current) {
            const blockRect = blockRef.current.getBoundingClientRect();
            const contentRect = contentRef.current.getBoundingClientRect();
            setBlockContentOffset({
                top: 0,
                left: 0,
                width: blockRect.width - contentRect.width,
                height: blockRect.height - contentRect.height,
            });
        }
    });

    // Watch isFocused to handle setBlockClicked
    // In SolidJS we use createEffect for reactive side effects, but here we just handle
    // the click in the onClick handler directly
    const handleBlockClick = () => {
        setBlockClicked(true);
        const focusWithin = focusedBlockId() == nodeModel.blockId;
        if (!focusWithin) {
            setFocusTarget();
        } else if (userCaretInBlock(nodeModel.blockId)) {
            askForKeys();
        }
        if (!isFocused()) {
            nodeModel.focusNode();
        }
    };

    const blockModel: BlockComponentModel2 = {
        onClick: handleBlockClick,
        onFocusCapture: handleChildFocus,
        blockRef: blockRef,
    };

    return (
        <BlockFrame
            nodeModel={nodeModel}
            preview={false}
            blockModel={blockModel}
            viewModel={viewModel}
        >
            <PaneModalHost blockId={nodeModel.blockId} paneZoom={paneZoomLevel()}>
                <FocusAnchor blockId={nodeModel.blockId} />
                <UnsavedHolderPanel blockId={nodeModel.blockId} />
                <div
                    class={clsx("block-content", { "block-no-padding": noPadding, "block-content--held": bodyHold() !== null, "block-content--waiting": bodyOpen?.() === false })}
                    ref={(el) => { contentRef.current = el; }}
                    style={blockContentStyle()}
                >
                    {/* A view that suspends AFTER the pane is live stays where it is, with
                        its size and scroll (PaneViewBoundary); a read that stays pending
                        gets a mark over it. Not folded into the cover (not initial
                        assembly), but suppressed while the cover is up over this box:
                        "two brains at once". SPEC_PANE_LOADING_CONSOLIDATION §5.3. */}
                    <PaneViewBoundary fallback={<Show when={!covered?.()}><BlockSuspenseSpinner blockId={nodeModel.blockId} agent={() => agentNameOf(blockData())} /></Show>}>
                        {catchPaneErrors(nodeModel.blockId, "body", () => <PaneView blockId={nodeModel.blockId} blockRef={blockRef} contentRef={contentRef} viewType={blockViewType()} viewModel={viewModel} />)}
                    </PaneViewBoundary>
                </div>
            </PaneModalHost>
        </BlockFrame>
    );
}

type Activatable = { onActivate?: () => void; onDeactivate?: () => void };

/** Fires a pane tab's activate and deactivate from the one visibility signal, and focuses a focused pane. */
function watchPaneActivation(viewModel: () => Activatable | null | undefined, blockId: string, focused: () => boolean): () => void {
    const visibility = usePaneTabVisibility(blockId);
    const displayed = useWindowTabDisplayed();
    let activeVm: Activatable | null = null;
    let wasDisplayed: boolean | null = null;
    let cancelFocus: (() => void) | null = null;
    const deactivate = () => {
        cancelFocus?.();
        cancelFocus = null;
        const vm = activeVm;
        activeVm = null;
        vm?.onDeactivate?.();
    };
    createEffect(() => {
        const vm = viewModel();
        const vis = visibility();
        const nowDisplayed = displayed();
        // Only the flip that shows this window tab. A pane tab inside a tab
        // already on screen, and the first mount, stay synchronous.
        const becameShown = wasDisplayed === false && nowDisplayed;
        wasDisplayed = nowDisplayed;
        const active = vm != null && vis === "active" && nowDisplayed;
        if (activeVm === (active ? vm : null)) return;
        untrack(() => {
            deactivate();
            if (!active || vm == null) return;
            activeVm = vm;
            vm.onActivate?.();
            if (!focused()) return;
            if (!becameShown) {
                giveBlockFocus(blockId);
                return;
            }
            // The visibility style is already applied (it is a render binding).
            // focus() here would flush that style before the first paint.
            // A kept-laid-out switch focuses the selected pane after the frame
            // (workspace.tsx); this effect must not add a second one.
            if (keepInactiveTabsLaidOut()) return;
            cancelFocus = focusBlockAfterShown(
                blockId,
                () => visibility() === "active" && displayed() && focused(),
            );
        });
    });
    return () => untrack(deactivate);
}

function Block(props: BlockProps): JSX.Element {
    counterInc("render-Block");
    counterInc("render-Block-" + props.nodeModel?.blockId?.substring(0, 8));
    const [blockData, loading] = useMuxObjectValue<Block>(makeORef("block", props.nodeModel.blockId));

    // Track only the view type (not the full blockData) so the effect only re-runs
    // when the view changes (e.g. the launcher swapping in a widget), not on every meta update.
    // This prevents Solid.js from disposing ViewModel createMemo computations
    // that are owned by the effect when unrelated meta fields change.
    const viewType = createMemo(() => blockData()?.meta?.view);
    // Whether this block has a persisted session id (`agent:sessionid`) --
    // i.e. whether `scan_session_subagents` (crates/srv/src/server/reactive.rs)
    // WILL definitely run for this block, not just whether it happens to have
    // run yet. `useSubagentBackfillGate` needs this precise distinction — see
    // its own doc comment (reagentx P0, PR #2781 round 4) for why inferring it
    // from an empty history read alone is unsound.
    const hasPersistedSession = createMemo(() => !!blockData()?.meta?.["agent:sessionid"]);
    const [viewModel, setViewModel] = createSignal<ViewModel>(null);

    // Ownership tracking (SPEC_DRAG_SESSION_ARCHITECTURE_REFACTOR §3.4):
    // remember exactly which bcm THIS mount registered and which ViewModels
    // it created, so cleanup can neither clobber a newer mount's registration
    // nor dispose a ViewModel it merely adopted from the registry.
    let registeredBcm: BlockComponentModel | null = null;
    const createdViewModels: ViewModel[] = [];
    // A preview mount's stand-in ViewModel (`makePreviewViewModel`), kept
    // across effect re-runs (#3482 — see the preview branch below). Rebuilt
    // only when the view type actually changes.
    let previewViewModel: ViewModel | null = null;
    let previewViewType: string | null = null;
    createEffect(() => {
        const view = viewType();
        if (!view) return;
        // A drag-preview thumbnail (`tabcontent.tsx`'s `renderPreview`,
        // `<Block preview>` with the RAW leaf nodeModel) renders through
        // this SAME component but must never share a ViewModel instance —
        // or the leaf's `activeViewModel` signal — with the real,
        // non-preview mount of the same blockId. Two confirmed collisions
        // when it did:
        // 1. `getBlockComponentModel`/`registerBlockComponentModel` are
        //    keyed by blockId ALONE, with no preview/real distinction, and
        //    adoption below is last-writer-wins. If the preview mount's
        //    effect happened to run first, the real mount adopted ITS
        //    ViewModel — one whose cached `nodeModel` (the raw leaf model)
        //    has no `paneChromeHoisted` at all, silently and permanently
        //    breaking `noHeader()` for the real pane (reproduced live: two
        //    agent panes stuck with a double header, `noHeader()` frozen
        //    `false` because the adopted vm's `nodeModel` wasn't the
        //    correctly-hoisted wrapper). See custom.d.ts's own doc comment
        //    on `paneChromeHoisted` for the fix that made THIS symptom
        //    possible to diagnose (a live accessor, not a snapshot) — the
        //    accessor was never the bug; sharing the vm across mounts was.
        // 2. Worse: `setActiveViewModel` below has NO owner-check on its
        //    SET path (only its CLEAR path does — see
        //    layoutNodeModels.ts) — for every non-keep-alive hoisted type,
        //    the preview mount's raw leaf nodeModel and the real content
        //    mount's `scopedNodeModel` wrapper share the exact SAME
        //    underlying signal, so whichever mount's effect runs LAST
        //    simply overwrites the other's ViewModel in that signal — not
        //    just a broken header, chrome could render the PREVIEW's own
        //    ViewModel instance for the real, visible pane.
        // Fixed by never letting a preview mount touch either shared
        // surface: it is never registered or published anywhere another mount
        // could adopt or overwrite. It also never builds a live instance of
        // the view's class (`makePreviewViewModel`): a private one still hit
        // the view's OWN block-id-keyed stores (the browser pane store, the
        // editor store — #3483, and the black split browser pane).
        if (props.preview) {
            // REUSE across effect re-runs rather than rebuilding (this effect
            // re-runs while the preview stays mounted — a meta change is
            // enough; rebuilding once stranded tens of thousands of live
            // editor ViewModels, #3482). The preview ViewModel holds no live
            // instance, so disposing it (on unmount) touches no store.
            if (previewViewModel == null || previewViewType !== view) {
                previewViewModel = makePreviewViewModel(props.nodeModel.blockId, view);
                previewViewType = view;
                createdViewModels.push(previewViewModel);
            }
            setViewModel(previewViewModel);
            return;
        }
        const bcm = getBlockComponentModel(props.nodeModel.blockId);
        let vm = bcm?.viewModel;
        // Reactive on the registry: a replaced manifest rebuilds the pane.
        const manifestNow = getPaneTab(resolveEffectiveViewType(view)) ?? null;
        const stale = vm != null && viewModelManifests.has(vm) && viewModelManifests.get(vm) !== manifestNow;
        if (vm == null || vm.viewType !== view || stale) {
            const replaced = stale && createdViewModels.includes(vm) ? vm : null;
            vm = makeViewModel(props.nodeModel.blockId, view, props.nodeModel);
            createdViewModels.push(vm);
            registeredBcm = { viewModel: vm };
            registerBlockComponentModel(props.nodeModel.blockId, registeredBcm);
            // The old instance's dispose runs now (a widget's iframe closes,
            // its bridge says goodbye), not at unmount.
            if (replaced) {
                disposeViewModel(replaced);
                createdViewModels.splice(createdViewModels.indexOf(replaced), 1);
            }
        }
        setViewModel(vm);
        // See NodeModel.activeViewModel/setActiveViewModel's own doc
        // comments (layout/lib/types.ts) — hoisted pane chrome's only live
        // pointer to a callable ViewModel, since the global registry
        // doesn't survive this component's own dispose-on-unmount. Owner
        // matches the SAME object identity `unregisterBlockComponentModel`
        // below would be called with, so an adopting (not creating) mount's
        // eventual cleanup correctly no-ops instead of clobbering the
        // creating mount's still-live registration.
        props.nodeModel.setActiveViewModel?.(vm, registeredBcm ?? bcm);
    });

    onCleanup(() => {
        // Preview mounts never touched either shared surface above — see
        // that branch's own comment — so there's nothing to unregister or
        // clear here for them, just their own private ViewModel(s) below.
        if (!props.preview) {
            // Owner is `registeredBcm` here too (not `registeredBcm ?? bcm`) —
            // an adopting mount never created its own registration object, so
            // this correctly no-ops for it instead of clearing the creating
            // mount's still-live activeViewModel out from under it.
            props.nodeModel.setActiveViewModel?.(null, registeredBcm);
            if (registeredBcm) {
                unregisterBlockComponentModel(props.nodeModel.blockId, registeredBcm);
            }
        }
        // Dispose only ViewModels this mount CREATED and that are not the
        // registry's live one (a newer mount may have adopted nothing from
        // us, but never dispose someone else's live vm out from under them).
        const liveVm = getBlockComponentModel(props.nodeModel.blockId)?.viewModel;
        for (const vm of createdViewModels) {
            if (vm && vm !== liveVm) retireViewModel(vm);
        }
    });

    // Pane Tab contract Phase 3b: the host fires a tab's activation hooks from
    // the one visibility signal, on BOTH paths — a remount tab activates by
    // mounting, a kept-alive one by leaving dormancy or a hidden window tab —
    // and a tab that becomes visible in a focused pane gets focus. That used
    // to exist only as the terminal's pane-chrome tab-switch handler, which a
    // pane only had if its FIRST tab was a terminal (spec §2.3, §2.4 #2).
    // A preview never activates anything.
    if (!props.preview) {
        onCleanup(watchPaneActivation(
            viewModel,
            props.nodeModel.blockId,
            () => !!props.nodeModel.isFocused?.(),
        ));
    }

    const ready = createMemo(() => !loading() && !isBlank(props.nodeModel.blockId) && blockData() != null && viewModel() != null);

    // reagentx P0 (PR #2781, round 5): a DEADLOCK, not a flip-flop. Folding
    // `subagentBackfillSettled()` directly into `ready()` above (round 4)
    // meant `<Show when={ready()}>` (below) would never mount `BlockFull`
    // at all for a persisted-session agent block — but `BlockFull` /
    // `AgentPresentationView` mounting is the ONLY thing that ever calls
    // `registerAgent` (agent-view.tsx), which is the ONLY thing that ever
    // triggers `scan_session_subagents` (the ONLY source of the
    // "started"/"done" this gate waits for). `ready()` needed
    // `subagentBackfillSettled()` to become true; `subagentBackfillSettled()`
    // needed `ready()` to become true first. Fixed by decoupling: `ready()`
    // (content mounting, unchanged from before this whole feature) no
    // longer depends on backfill status at all — the real content mounts
    // exactly as it always did, which is what lets it register and
    // actually trigger the backfill. Only the SPINNER OVERLAY's own
    // visibility (below) additionally waits on backfill settling, sitting
    // on top of the now-already-mounted (registering, backfilling) content
    // underneath — matching the retro's own framing ("the pulsing brain
    // until everything is ready") literally: a brain covering already-live
    // content, not a gate blocking that content from existing at all.
    const subagentBackfillSettled = useSubagentBackfillGate(props.nodeModel.blockId, viewType, hasPersistedSession);

    // ONE readiness authority for this pane (phase 3 of
    // SPEC_PANE_LOADING_CONSOLIDATION_2026_09_20.md). This block used to own a
    // hand-rolled visible/fading/unmount state machine of its own, a second one
    // lived in agent-view.tsx, and a third in AgentPicker.tsx — all rendering
    // their own spinner with their own timers, up to two of them measured on
    // screen at once. They are now the same controller and the same cover.
    //
    // This is a REVEAL gate, never a mount gate. `ready()` still decides
    // mounting entirely on its own and depends on nothing here — see the
    // deadlock note above, which is exactly what happens if that is blurred.
    onCleanup(registerPaneMounted(props.nodeModel.blockId));
    const windowTabDisplayed = useWindowTabDisplayed();
    const readiness = createPaneReadiness({
        label: `block:${props.nodeModel.blockId.substring(0, 8)}`,
        holdFor: props.nodeModel.blockId,
        hidden: () => !windowTabDisplayed(),
    });
    const releaseMountGate = readiness.gate("content");
    createEffect(() => {
        if (ready()) releaseMountGate();
    });
    const bodyOpen = useBlockBodyTurn(props.nodeModel, readiness, windowTabDisplayed, props.preview);
    // `subagentBackfillSettled()` is deliberately NOT a gate, and that is the
    // whole point of this block of code.
    //
    // PaneReadiness is one-way by design: `assembling → revealing → live`, and
    // a gate registered after reveal is a no-op precisely so a late dependency
    // cannot yank the cover back over content the user is already reading.
    // But this signal is RE-ENTRANT — `useSubagentBackfillGate` calls
    // `setSettled(false)` on EVERY "started" event, including one arriving long
    // after the first cycle settled. Feeding it to a one-way gate compiles and
    // looks right, and silently drops every re-cover after the first: exactly
    // the behaviour the hook's own round-7 fix exists to provide. (reagent P1
    // on #3464.)
    //
    // So it drives its own small cycle, which the cover renders with the same
    // component. Same split as the `<Suspense>` fallback below and the browser
    // pane's post-first-paint badge (§6.1): one-time assembly is the
    // controller's job, mid-life re-covers are not.
    const [reCoverPhase, setReCoverPhase] = createSignal<PaneReadinessPhase>("live");
    let reCoverFade: ReturnType<typeof setTimeout> | undefined;
    // A re-cover lasts at most PANE_REVEAL_BOUND_MS: a backfill measured at
    // ~14 s (useSubagentBackfillGate) would otherwise keep a reopened agent
    // covered long past the agent view's own 1.5 s bound (#4374). The pane
    // then shows mid-backfill; a later "started" cycle re-covers and is
    // bounded again.
    let reCoverBound: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => {
        clearTimeout(reCoverFade);
        clearTimeout(reCoverBound);
    });
    const fadeReCover = () => {
        setReCoverPhase("revealing");
        reCoverFade = setTimeout(() => setReCoverPhase("live"), readyGateFadeMs());
    };
    createEffect(() => {
        const settled = subagentBackfillSettled();
        // BOTH reads are tracked, deliberately. An earlier version read the
        // phase through `untrack`, so this only re-ran when the backfill signal
        // itself changed value — and the real hook initialises `settled` to
        // FALSE and leaves it there until the async backfill completes. The
        // ordinary case for a fast-resolving pane with a slow backfill is
        // therefore: settled is false and never changes, the pane reaches
        // `live`, and this effect never re-runs to notice, so the cover never
        // appears at all and the pane reveals mid-backfill — the exact Activity
        // Dock flicker rounds 2-8 of the hook exist to prevent. Nothing
        // corrected it later either: when `settled` finally flipped true the
        // effect early-returned, already believing itself live.
        // (reagent P1 on #3466.)
        //
        // While the pane is still assembling the initial cover is already up;
        // the controller owns the screen until it reaches `live`.
        if (readiness.phase() !== "live") return;
        if (!settled) {
            clearTimeout(reCoverFade);
            clearTimeout(reCoverBound);
            setReCoverPhase("assembling"); // re-covered, opaque, no fade in
            reCoverBound = setTimeout(fadeReCover, PANE_REVEAL_BOUND_MS);
            return;
        }
        clearTimeout(reCoverBound);
        // Already fading (the bound fired) or gone: leave its fade timer to
        // finish the job — cancelling it would strand the cover at
        // "revealing".
        if (untrack(reCoverPhase) !== "assembling") return;
        clearTimeout(reCoverFade);
        fadeReCover();
    });

    // One cover, two sources: the controller until it goes live, this block's
    // own re-cover cycle afterwards.
    const coverPhase = (): PaneReadinessPhase => (readiness.phase() === "live" ? reCoverPhase() : readiness.phase());
    logBlockCover(props.nodeModel.blockId, readiness, reCoverPhase, blockData, windowTabDisplayed);

    // Cross-fade the cover out on top of the real content instead of an instant
    // hard cut (SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22.md §2.3/§4
    // Option B) — generic over every block type (agent, terminal, browser, ...),
    // unlike agent-view.tsx's picker-fade which is agent-specific.
    //
    // The first observation is special-cased, and the reason is a retro. An
    // earlier version seeded its spinner signal from `!ready()` read once at
    // construction, then relied on a deferred effect to correct it — two
    // DIFFERENT reads of `ready()` at two different times, so a block whose
    // data resolved in the gap (the common case for a warm cache) got seeded
    // "visible" and was never corrected, leaving the spinner up forever
    // (docs/retro/retro-block-ready-gate-spinner-stuck-visible-race-2026-08-23.md).
    // Here the phase starts at `assembling` unconditionally and only a gate
    // completion moves it, so there is no second read to disagree with — but a
    // block that is ALREADY ready on its first flush must still skip the fade
    // rather than flash an opaque cover over content that was never hidden.
    // Deliberately ONE effect reading the phase once. Splitting "was this the
    // first flush?" across two effects re-creates the retro's shape: two reads
    // at two times that can disagree.
    let firstFlush = true;
    let fadeTimeout: ReturnType<typeof setTimeout> | undefined;
    onCleanup(() => clearTimeout(fadeTimeout));
    createEffect(() => {
        const phase = readiness.phase();
        const wasFirstFlush = firstFlush;
        firstFlush = false;
        if (phase !== "revealing") return;
        clearTimeout(fadeTimeout);
        if (wasFirstFlush) {
            // Already revealed by the time this block first flushed: the gates
            // completed synchronously during setup (warm cache), so the cover
            // never painted and there is nothing to fade FROM. Go straight to
            // live, matching the pre-consolidation "reflect it directly, no
            // fade" first-observation behaviour.
            readiness.revealComplete();
            return;
        }
        fadeTimeout = setTimeout(() => readiness.revealComplete(), readyGateFadeMs());
    });

    // Per-block ErrorBoundary: a renderer fault in this pane only blanks
    // THIS pane, not the whole tab. See retro
    // docs/retro/retro-agent-pane-cascade-replacechild-2026-05-23.md.
    // The fallback reads only from props passed in (blockId, viewType,
    // error, reset, onClose) — never touches the broken pane's reactive
    // graph, which may be half-flushed.
    const viewTypeStr = createMemo(() => blockData()?.meta?.view);
    return (
        <PaneSurfaceVisibilityScope blockId={props.nodeModel.blockId}>
            <Show when={ready()}>
                <BlockErrorBoundary
                    blockId={props.nodeModel.blockId}
                    viewType={viewTypeStr()}
                    onClose={props.nodeModel.onClose}
                >
                    {/* Keyed on the ViewModel: BlockFull and BlockPreview take it
                        once, so a rebuilt one (a widget reloaded or unloaded,
                        SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §8.5) has
                        to mount a new frame, or the old instance keeps
                        rendering. The same ViewModel never remounts. */}
                    <Show when={viewModel()} keyed>
                        {(vm) =>
                            props.preview
                                ? <BlockPreview nodeModel={props.nodeModel} viewModel={vm} preview={props.preview} />
                                : <BlockFull nodeModel={props.nodeModel} viewModel={vm} preview={props.preview} covered={() => coverPhase() !== "live"} bodyOpen={bodyOpen} />
                        }
                    </Show>
                </BlockErrorBoundary>
            </Show>
            {/* The same cover component agent-view.tsx and AgentPicker.tsx
                render, driven by the same controller — this block used to
                render a third, independent spinner here.

                `overlay` flips to true the instant ready() does (the same
                render as the real content appearing), so the cover never sits
                in normal flow alongside that content, even for one frame. */}
            <PaneLoadingCover phase={coverPhase} overlay={ready} />
        </PaneSurfaceVisibilityScope>
    );
}

/** Provides a pane's own visibility to its JS theme consumers (SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.5). */
function PaneSurfaceVisibilityScope(props: { blockId: string; children: JSX.Element }): JSX.Element {
    const visibility = usePaneTabVisibility(props.blockId);
    return <PaneSurfaceVisibilityProvider value={visibility}>{props.children}</PaneSurfaceVisibilityProvider>;
}

export { Block };
