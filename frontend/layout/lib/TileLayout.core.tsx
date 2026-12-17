// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// TileLayout core — everything the three platform builds share.
//
// TileLayout.{win32,linux,darwin}.tsx used to be three ~550-line copies that
// differed in about a dozen places (437 of 598 lines were byte-identical
// across all three). Each platform file is now a `TileLayoutPlatform` object
// — the animate delay, the drag-start/drop side effects its browser engine
// needs, the resize-handle pointer model — handed to `createTileLayout()`.
//
// The drag REGISTRATION strategy is the same on every engine and so lives
// here: pragmatic-dnd's `dragHandle` option writes draggable="true" on the
// handle AND draggable="false" on the tile root, and WebView2, WebKitGTK and
// WKWebView all refuse to start a drag from a draggable="true" child inside a
// draggable="false" parent. So `draggable()` is registered directly on the
// live header element instead; only the header gets draggable="true", the
// tile root carries no drag attribute, and clicks, text selection and widget
// interaction in pane bodies keep working. No canDrag() tricks, no
// preventDefault() on dragstart.
//
// Vite's platformResolve plugin maps `TileLayout.platform` to one of the
// three platform files; this file is never platform-resolved.

import { shouldReduceMotion } from "@/app/motion/motion";
import { layoutBehind, markLayoutBehind, windowResizing } from "@/app/platform/window-resize";
import { EASE_OUT } from "@/app/motion/tokens";
import { gatingNodeIds } from "@/app/store/tab-reveal";
import { guardControlPress } from "@/app/util/press-on-control";
import { draggable } from "@atlaskit/pragmatic-drag-and-drop/element/adapter";
import clsx from "clsx";
import { createEffect, createMemo, createSignal, onCleanup, onMount, Show } from "solid-js";
import type { JSX } from "solid-js";
import { onWindowDrag } from "@/app/drag/window-drag-events";
import { hideDragImageOnNativeWayland } from "@/app/drag/wayland-drag-image";
import { Key } from "@/util/keyed";
import { debounce } from "throttle-debounce";
import { describeRejection } from "@/util/describe-rejection";
import { PaneLoadingCover } from "@/app/element/PaneLoadingCover";
import { CONTROL_MARK_OPACITY, controlMarkTransition } from "./layoutControlMark";
import { isRestorePreview } from "./layoutRestorePreview";
import { useDeferredInert } from "./tileInert";
import { LayoutModel } from "./layoutModel";
import { containerRectOf } from "./containerRect";
import { useNodeModel, useTileLayout } from "./layoutModelHooks";
import { pageCutsPending } from "@/app/drag/page-cut-gate";
import { paneCaptureInFlight } from "@/app/drag/pane-capture-gate";
import { movesWithReflow, REFLOW_CLIP, REFLOW_EDGES, REFLOW_TRANSFORM, reflowEdges, shownPx } from "./liveReflow";
import "./tilelayout.scss";
import { LayoutNode, ResizeHandleProps, TileLayoutContents } from "./types";
import { clearPlacement } from "./placementPreview";
import { releaseTileDrag, startTileDrag } from "./tile-drag";
import { dragState } from "./tilelayout-drag-state";
import { createTileDragRegistrar } from "./tile-drag-registrar";
import {
    computeDragPreviewSize,
    dragImageChoice,
    headerGrabOffset,
    createDragPreviewIntent,
    PANE_DRAG_EXCLUDED,
    overPaneHeader,
    pressCanStartPaneDrag,
    dragPreviewCursorOffset,
    DRAG_PREVIEW_FALLBACK,
    type DragPreviewSize,
} from "./drag-preview-size";
import {
    ClosedPaneGhosts,
    DisplayNodesWrapper,
    MagnifiedPaneOverlay,
    NodeBackdrops,
    OverlayNodeWrapper,
    Placeholder,
} from "./tilelayout-shared";
import { PillCatcher } from "./PillCatcher";
import { DropGuides } from "./DropGuideLayer";
import { tabTearOffOfferedIn } from "./tabTearOff";
import { TearOffPlace } from "./TearOffPlace";
import { tileItemType } from "@/app/drag/drag-types";

export interface TileLayoutProps {
    /**
     * The accessor returning the current tab.
     */
    tabAtom: () => Tab;

    /**
     * callbacks and information about the contents (or styling) of the TileLayout or contents
     */
    contents: TileLayoutContents;

    /**
     * A callback for getting the cursor point in reference to the current window.
     * @returns The cursor position relative to the current window.
     */
    getCursorPoint?: () => { x: number; y: number };
}

export interface ResizeHandleComponentProps {
    resizeHandleProps: ResizeHandleProps;
    layoutModel: LayoutModel;
}

/**
 * What a platform build supplies to `createTileLayout()`. Every member is
 * exactly the code that differed between the three former copies; the doc
 * on each says which platform sets it and why. Booleans and optional hooks
 * default to "off" — a platform that leaves one out gets the behaviour the
 * other platforms had without it.
 */
export interface TileLayoutPlatform {
    /**
     * ms after mount before CSS transitions enable and `layoutModel.ready`
     * flips. win32: 150 — Issue #774 / SPEC_TAB_CONTENT_REVEAL_GATE: block
     * measurements (block.tsx `getBoundingClientRect`, and at the time the
     * since-retired TanStack virtualizer's `measureElement`) hadn't
     * completed at the 50 ms mark, so transitions enabled mid-settle and
     * panes snapped-then-animated. linux/darwin: 50.
     */
    animateDelayMs: number;
    /**
     * Runs inside the root component's onMount, so `onCleanup` works. win32
     * installs its Windows 11 `dragend` safety net here.
     */
    onRootMount?: () => void;
    /**
     * linux: the debounced dragover bounds check only fires during an active
     * tile drag (`dragState.nodeId` set). Tab DnD must not run treeReducer
     * from it — that crashed on Linux (see drag.rs notes).
     */
    boundsCheckRequiresTileDrag: boolean;
    /**
     * win32, linux: called whenever a leaf's geometry changes outside the
     * first-paint reveal gate and a resize drag. Native browser panes read the
     * settle signal to re-sample their placeholder and move onto the new rect
     * (SPEC_PANE_REFLOW_ANIMATION_2026_05_29.md).
     */
    onLeafGeometryChange?: () => void;
    /**
     * win32: clear a tile's `.dragging` class when activeDrag goes false
     * without onDrop having fired (the Win11 safety-net path), which would
     * otherwise leave the tile stuck with the class.
     */
    clearDraggingWhenInactive: boolean;
    /**
     * Extra veto for canDrag, evaluated after the shared ephemeral/magnified
     * check. win32 rejects presses that land inside a resize-handle zone.
     */
    rejectDragAt?: (layoutModel: LayoutModel, input: { clientX: number; clientY: number }) => boolean;
    /**
     * Drag-lifecycle side effects, at the positions the per-platform copies
     * had them: linux/darwin call `preventUnhandled.start()` before the shared
     * onDragStart body and `.stop()` before the shared onDrop body; linux also
     * tells the host about the JS drag after each.
     */
    beforeDragStart?: () => void;
    afterDragStart?: () => void;
    beforeDrop?: () => void;
    afterDrop?: () => void;
    /**
     * The resize divider. Three pointer models: win32 and darwin use pointer
     * capture; linux (CEF on Wayland) cannot, because pointerId is not stable
     * across press → move there, and drives the resize from `window`
     * listeners instead.
     */
    ResizeHandle: (props: ResizeHandleComponentProps) => JSX.Element;
}

interface DisplayNodeProps {
    layoutModel: LayoutModel;
    node: LayoutNode;
}

interface ResizeHandleWrapperProps {
    layoutModel: LayoutModel;
}

const devicePixelRatio = () => window.devicePixelRatio ?? 1;

type NodeModelOf = ReturnType<typeof useNodeModel>;

type PreviewImage = { img: HTMLImageElement; size: DragPreviewSize } | null;

function useAnimateOnMount(platform: TileLayoutPlatform, layoutModel: LayoutModel): () => boolean {
    // Track animate state. The delay is per platform — see
    // `TileLayoutPlatform.animateDelayMs`.
    const [animate, setAnimate] = createSignal(false);
    onMount(() => {
        setTimeout(() => {
            setAnimate(true);
            layoutModel.ready._set(true);
        }, platform.animateDelayMs);
        platform.onRootMount?.();
    });
    return animate;
}

function useCursorBoundsCheck(platform: TileLayoutPlatform, layoutModel: LayoutModel): void {
    // Handle drag-over for bounds checking to clear pending action when cursor leaves container.
    const checkForCursorBounds = debounce(100, (x: number, y: number) => {
        if (platform.boundsCheckRequiresTileDrag && !dragState.nodeId) return;
        if (layoutModel.displayContainerRef?.current) {
            const displayContainerRect = containerRectOf(layoutModel, layoutModel.displayContainerRef.current);
            const normalizedX = x - displayContainerRect.x;
            const normalizedY = y - displayContainerRect.y;
            if (
                normalizedX <= 0 ||
                normalizedX >= displayContainerRect.width ||
                normalizedY <= 0 ||
                normalizedY >= displayContainerRect.height
            ) {
                clearPlacement(layoutModel);
            }
        }
    });

    // Clear a pending drop when the cursor leaves the tile layout. Only a
    // tile drag stages one (a resize is pointer-driven, no dragover).
    onMount(() => {
        const stop = onWindowDrag({ kinds: ["tile"], over: (e) => checkForCursorBounds(e.clientX, e.clientY) });
        onCleanup(stop);
    });
}

function tileLayout(
    platform: TileLayoutPlatform,
    props: TileLayoutProps,
    DisplayNode: (props: DisplayNodeProps) => JSX.Element,
    ResizeHandleWrapper: (props: ResizeHandleWrapperProps) => JSX.Element
): JSX.Element {
    const layoutModel = useTileLayout(props.tabAtom, props.contents);
    const animate = useAnimateOnMount(platform, layoutModel);

    const gapSizePx = () => layoutModel.gapSizePx();
    const animationTimeS = () => layoutModel.animationTimeS();

    const tileStyle = createMemo(
        () =>
            ({
                "--gap-size-px": `${gapSizePx()}px`,
                "--animation-time-s": `${animationTimeS()}s`,
            }) as JSX.CSSProperties
    );

    useCursorBoundsCheck(platform, layoutModel);

    // `animate` only eases the drag-rearrange placeholder. It isn't dropped
    // while the window or a splitter resizes: its class flips restyled the
    // whole tab, every ~90 ms of a window drag
    // (ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md §10).
    return (
        <div
            class={clsx("tile-layout", props.contents.className, { animate: animate() })}
            style={tileStyle()}
        >
            <ClosedPaneGhosts layoutModel={layoutModel} />
            <div
                ref={(el) => {
                    (layoutModel.displayContainerRef as any).current = el;
                }}
                class="display-container"
            >
                <ResizeHandleWrapper layoutModel={layoutModel} />
                <DisplayNodesWrapper layoutModel={layoutModel} DisplayNode={DisplayNode} />
            </div>

            {/* Magnify layer — outside display-container to avoid stacking context issues */}
            <NodeBackdrops layoutModel={layoutModel} />
            <MagnifiedPaneOverlay layoutModel={layoutModel} />

            {/* Both go with the drag: nothing of the landing zone plays after the release (Placeholder),
                so the overlay is not held in place for it (it was, for an exit fade, since #836). */}
            <Placeholder layoutModel={layoutModel} style={{ top: "10000px", ...(layoutModel.overlayTransform() as JSX.CSSProperties) }} />
            <OverlayNodeWrapper layoutModel={layoutModel} />
            <PillCatcher layoutModel={layoutModel} />
            <DropGuides layoutModel={layoutModel} />
        </div>
    );
}

function useLeafGeometryNotify(platform: TileLayoutPlatform, layoutModel: LayoutModel, nodeModel: NodeModelOf): void {
    const addlProps = () => nodeModel.additionalProps();
    // Ping the platform's settle signal whenever this node's geometry
    // changes outside the first-paint reveal gate and a resize drag. (The
    // CSS reflow animation this once tracked was removed; DOM panes just
    // take the new rect directly.) Only win32 and linux supply the hook — see
    // `TileLayoutPlatform.onLeafGeometryChange`.
    if (platform.onLeafGeometryChange) {
        const notify = platform.onLeafGeometryChange;
        let prevGeomKey: string | undefined;
        createEffect(() => {
            const t = addlProps()?.transform as JSX.CSSProperties | undefined;
            const key = t ? `${t.transform ?? ""}|${t.width ?? ""}|${t.height ?? ""}` : "";
            const animating = layoutModel.ready() === true && !layoutModel.isResizing();
            if (prevGeomKey !== undefined && key !== prevGeomKey && animating) {
                notify();
            }
            prevGeomKey = key;
        });
    }
}

/**
 * How a pane's drag picture is rasterised. An image in the pane that can't be inlined (a browser pane's
 * favicon from another origin, an avatar that is gone) is left blank; without this the rasteriser rejects
 * with that image's `error` event and there is no picture at all.
 */
const PREVIEW_RASTER = {
    imagePlaceholder: "data:image/gif;base64,R0lGODlhAQABAAAAACH5BAEKAAEALAAAAAABAAEAAAICTAEAOw==",
    onImageErrorHandler: () => {},
};

function useDragPreview(
    getTileNode: () => HTMLDivElement | undefined,
    getPreviewRef: () => HTMLDivElement | undefined
) {
    // Drag preview image state
    // The rasterised ghost, stored WITH the size it was rendered at. Keeping
    // them together is deliberate: the cursor grab-offset must be derived from
    // the size the image actually has, and a separate nominal constant is
    // exactly how the two drift and the ghost detaches from the cursor.
    const [previewImage, setPreviewImage] = createSignal<{ img: HTMLImageElement; size: DragPreviewSize } | null>(
        null
    );
    // Drives the hidden .tile-preview element. Starts at the historical fixed
    // square and is replaced with the pane-shaped size on first hover.
    const [previewSize, setPreviewSize] = createSignal<DragPreviewSize>(DRAG_PREVIEW_FALLBACK);
    const [previewElementGeneration, setPreviewElementGeneration] = createSignal(0);
    const [previewImageGeneration, setPreviewImageGeneration] = createSignal(0);

    // Monotonic token for in-flight rasterisations. `toPng` is async and a
    // pane can be resized between two hovers, so two requests can be pending
    // at once; without this the OLDER one resolving last overwrites the
    // correctly-sized image, and the next drag uses that stale aspect ratio
    // with no further pointerenter to repair it.
    let previewRequestSeq = 0;

    const generatePreviewImage = () => {
        // Size the ghost from the pane being dragged, so its shape matches what
        // you are holding — a wide terminal reads wide, a tall pane reads tall.
        // Capped and ratio-preserving; see drag-preview-size.ts for why NOT the
        // pane's literal size.
        const measured = computeDragPreviewSize(getTileNode()?.getBoundingClientRect());
        setPreviewSize(measured);
        // Applied to the element directly as well as through the signal: toPng
        // reads the LIVE DOM, and Solid has not necessarily flushed the signal
        // into the style by the time we rasterise below. Writing both keeps the
        // declarative binding honest without racing it.
        if (getPreviewRef()) {
            getPreviewRef().style.width = `${measured.width}px`;
            getPreviewRef().style.height = `${measured.height}px`;
        }
        const cached = previewImage();
        const prevElGen = previewElementGeneration();
        const prevImgGen = previewImageGeneration();
        // A cached image is only reusable if it was rasterised at the size we
        // would render NOW. Without this, resizing a pane and then dragging it
        // hands you the pre-resize ghost shape: the generation counters track
        // CONTENT changes and know nothing about geometry.
        const sizeMatches =
            cached !== null && cached.size.width === measured.width && cached.size.height === measured.height;
        if (cached !== null && prevElGen === prevImgGen && sizeMatches) {
            // already up-to-date preview image; used on next dragstart
        } else if (getPreviewRef()) {
            setPreviewImageGeneration(prevElGen);
            const seq = ++previewRequestSeq;
            // Loaded with the first drag preview, not at startup.
            import("html-to-image")
                .then(({ toPng }) => toPng(getPreviewRef(), PREVIEW_RASTER))
                .then((url) => {
                    // A newer rasterisation was requested while this one was in
                    // flight — it measured the pane more recently, so drop this
                    // result rather than clobbering it.
                    if (seq !== previewRequestSeq) return;
                    const newImg = new Image();
                    newImg.src = url;
                    setPreviewImage({ img: newImg, size: measured });
                })
                // The drag then shows the picture it had, or the browser's own: nothing waits on this one.
                .catch((e) => console.warn(`[drag-preview] no picture of the pane: ${describeRejection(e)}`));
        }
    };

    // Rasterise on a resting hover or a press, not on every pointer that
    // crosses the pane — see DRAG_PREVIEW_HOVER_MS.
    const previewIntent = createDragPreviewIntent(generatePreviewImage);
    onCleanup(previewIntent.dispose);

    return { previewImage, previewSize, previewIntent };
}

/** The pragmatic-dnd registration of a tile's header: returns what binds it, which returns its cleanup. */
function createHeaderDraggable(
    platform: TileLayoutPlatform,
    props: DisplayNodeProps,
    nodeModel: NodeModelOf,
    getTileNode: () => HTMLDivElement | undefined,
    previewImage: () => PreviewImage,
    setIsDragging: (v: boolean) => void
): (handle: HTMLElement) => () => void {
    const isEphemeral = () => nodeModel.isEphemeral();
    const isMagnified = () => nodeModel.isMagnified();

    const bind = (handle: HTMLElement) => {
        // A press that began on a header button (close, minimise, a menu trigger) is never a pane drag.
        const press = guardControlPress(handle);
        const stop = draggable({
            element: handle,
            canDrag: ({ input }) => {
                if (press.pressedOnControl()) return false;
                if (isEphemeral() || isMagnified()) return false;
                if (platform.rejectDragAt?.(props.layoutModel, input)) return false;
                // SPEC_PANE_TAB_DRAG_AND_DROP_2026_09_19.md §3.1: a
                // Pane Tab pill (and its own close button — a
                // descendant, caught by the same `.closest`) gets its
                // OWN draggable() (PaneTabStripItem) — a mousedown
                // starting on one must not ALSO start the whole-pane
                // drag registered on the header that contains it.
                // Defense-in-depth, not solely relied-upon: nested
                // `draggable=true` elements resolve to the innermost
                // one under the native HTML5 drag spec, but this
                // repo's embedded-CEF drag stack has repeatedly
                // diverged from browser-drag assumptions in practice
                // (see docs/retro/retro-native-pointer-drag-tearoff-shelved-2026-07-29.md)
                // — checked explicitly here rather than trusted
                // implicitly. `.pane-grip` (the pane's grip, left of
                // the pane controls, PaneGrip.tsx) is deliberately NOT
                // in this selector — it stays part of this region.
                const atPoint = document.elementFromPoint(input.clientX, input.clientY);
                if (atPoint?.closest(PANE_DRAG_EXCLUDED)) return false;
                return true;
            },
            getInitialData: () => ({ nodeId: props.node.id, type: tileItemType }),
            onGenerateDragPreview: ({ nativeSetDragImage, location }) => {
                // A tear-off's release outside the window would slide
                // the picture back on native Wayland (wayland-drag-image.ts).
                if (hideDragImageOnNativeWayland(nativeSetDragImage)) return;
                if (!nativeSetDragImage) return;
                const preview = previewImage();
                const now = computeDragPreviewSize(getTileNode()?.getBoundingClientRect());
                // A chip is dragged as itself, and a ghost drawn at another size is never
                // shown (dragImageChoice).
                if (dragImageChoice(nodeModel.isMinimized(), preview?.size, now) === "header") {
                    const offset = headerGrabOffset(handle.getBoundingClientRect(), location.initial.input);
                    nativeSetDragImage(handle, offset.x, offset.y);
                    return;
                }
                if (preview) {
                    const dpr =
                        typeof devicePixelRatio === "function" ? (devicePixelRatio as () => number)() : devicePixelRatio;
                    // Offsets from the size THIS image was rasterised at,
                    // never a nominal constant — see the previewImage
                    // signal's comment.
                    const offset = dragPreviewCursorOffset(preview.size, dpr);
                    nativeSetDragImage(preview.img, offset.x, offset.y);
                }
            },
            onDragStart: () => {
                platform.beforeDragStart?.();
                startTileDrag(props.node, props.layoutModel);
                setIsDragging(true);
                platform.afterDragStart?.();
            },
            onDrop: () => {
                platform.beforeDrop?.();
                // Fires for every release, in or out of the window: the
                // payload stays for the cross-window monitor (tile-drag.ts).
                releaseTileDrag(props.layoutModel);
                setIsDragging(false);
                platform.afterDrop?.();
            },
        });
        return () => {
            stop();
            press.dispose();
        };
    };

    return bind;
}

function useTileDrag(
    platform: TileLayoutPlatform,
    props: DisplayNodeProps,
    nodeModel: NodeModelOf,
    getTileNode: () => HTMLDivElement | undefined,
    previewImage: () => PreviewImage,
    setIsDragging: (v: boolean) => void
): void {
    // Register pragmatic-dnd draggable on the HEADER element directly.
    // pragmatic-dnd wraps HTML5 DnD and fires onDragStart AFTER the browser
    // commits the drag, so SolidJS reactive state updates won't cause
    // mid-event DOM mutations. See the file header for why the header and
    // not the tile root (WebView2 / WebKitGTK / WKWebView all break on
    // pragmatic-dnd's dragHandle option).
    //
    // The header may mount after the tile (block content loads behind a Show
    // gate), and a Show gate replaces it later on. The registrar rebinds when
    // the tile's DOM actually changes (tile-drag-registrar.ts, spec §5.7).
    onMount(() => {
        const tileNodeRef = getTileNode();
        if (!tileNodeRef) return;
        // Query the actual live header from the DOM rather than relying on dragHandleRef.
        // dragHandleRef is written by two BlockFrame_Header instances (primary + ErrorBoundary
        // fallback), and the fallback (never inserted into the DOM) always overwrites the
        // primary one last, so the ref always points to a detached element.
        // querySelector from tileNodeRef finds the header that is ACTUALLY in the DOM.
        const findHandle = (): HTMLElement | null =>
            tileNodeRef?.querySelector<HTMLElement>('[data-role="block-header"]') ?? null;

        const bind = createHeaderDraggable(platform, props, nodeModel, getTileNode, previewImage, setIsDragging);

        const registrar = createTileDragRegistrar({
            root: tileNodeRef,
            find: findHandle,
            bind,
            // NEVER tear down while a drag is in progress: pragmatic-dnd would
            // drop its onDrop listener and activeDrag would never reset,
            // leaving pointer-events:none on every pane body.
            dragging: () => props.layoutModel.activeDrag(),
        });
        registrar.register();
        createEffect(() => {
            if (!props.layoutModel.activeDrag()) registrar.dragEnded();
        });
        onCleanup(() => registrar.dispose());
    });
}

/** The scrolled elements inside `leaf` and where each is scrolled to: a browser puts a list that was taken out of the
 *  document and put back at the top, and a pane that is already shown (a pinned agent pane) has no "shown again" step
 *  to find its place again. */
function scrollPositions(leaf: HTMLElement): Array<[HTMLElement, number, number]> {
    const out: Array<[HTMLElement, number, number]> = [];
    for (const el of leaf.querySelectorAll<HTMLElement>("*")) {
        const [top, left] = [el.scrollTop, el.scrollLeft]; // perf:allow-layout-read — once per move, before the pane is taken out
        if (top > 0 || left > 0) out.push([el, top, left]);
    }
    return out;
}

/** Move `leaf` into `into` (before `before`), keeping the focus it holds (a move takes the caret off a focused element)
 *  and the place of every list scrolled inside it. */
function moveLeaf(leaf: HTMLElement, into: HTMLElement, before: Node | null): void {
    const focused = document.activeElement instanceof HTMLElement && leaf.contains(document.activeElement) ? document.activeElement : null;
    const scrolled = scrollPositions(leaf);
    into.insertBefore(leaf, before);
    for (const [el, top, left] of scrolled) {
        el.scrollTop = top;
        el.scrollLeft = left;
    }
    if (focused && document.activeElement !== focused) focused.focus({ preventScroll: true });
}

function useLeafMount(
    layoutModel: LayoutModel,
    nodeId: string,
    isMagnified: () => boolean,
    getLeaf: () => HTMLDivElement | undefined,
    getTileNode: () => HTMLDivElement | undefined
): void {
    // Single-instance magnify: the pane's `.tile-leaf` is rendered exactly
    // once (below, in the tile node). While this node is magnified, move that
    // same DOM node into the magnify overlay's mount slot rather than letting
    // the overlay render a second copy. Moving a DOM subtree does not dispose
    // its SolidJS component, so the Block, its ViewModel, the block-component
    // registry entry, and any browser-pane native window all survive the
    // magnify/restore cycle intact. See
    // SPEC_MAGNIFY_ZOOM_IMPLEMENTATION_2026-05-21.md.
    //
    // A pinned pane is drawn the same way while another window tab shows: its leaf moves into the window's pin layer
    // (`layoutModel.pinMount`), which wins over magnify, and comes back when its own tab shows again.
    createEffect(() => {
        const mount = layoutModel.magnifyMount();
        const pin = layoutModel.pinMount();
        const leafRef = getLeaf();
        const tileNodeRef = getTileNode();
        if (!leafRef) return;
        const target = pin?.nodeId === nodeId ? pin.el : isMagnified() && mount ? mount : null;
        if (target) {
            if (leafRef.parentElement !== target) moveLeaf(leafRef, target, null);
        } else if (tileNodeRef && leafRef.parentElement !== tileNodeRef) {
            moveLeaf(leafRef, tileNodeRef, tileNodeRef.firstChild);
        }
    });
    // A pane that closes, or leaves for another tab, while its leaf is out of its tile takes the leaf with it: the pin
    // layer's slot outlives the pane, and would keep showing it.
    onCleanup(() => {
        const leafRef = getLeaf();
        if (leafRef && leafRef.parentElement !== getTileNode()) leafRef.remove();
    });
}

function useTileStyle(props: DisplayNodeProps, nodeModel: NodeModelOf, magnifyHidden: () => boolean) {
    const addlProps = () => nodeModel.additionalProps();
    const tileTransform = () => addlProps()?.transform;

    // A pane that is not on screen does not lay its content out while the window is resized, nor until it is its turn
    // to catch up afterwards (window-resize.ts): ten of them laid out in one frame is a long frame of its own. That is
    // a minimized pane, and since a tile behind a maximized pane keeps its layout (`tile-hidden`), a pane behind a
    // maximized one too.
    const waitsForResize = () => nodeModel.isMinimized() || magnifyHidden();
    const skipsLayout = () => waitsForResize() && (windowResizing() || layoutBehind(props.node.id));
    createEffect(() => {
        if (waitsForResize() && windowResizing()) markLayoutBehind(props.node.id);
    });

    // SPEC_PANE_BLOCK_STACK_MOUNT_FLICKER_2026_08_22 — hide this leaf while
    // it's mid-remount (a block-stack push/switch, e.g. "+", Quick Fork,
    // Agent History all force `<Key>` above to tear down and rebuild this
    // subtree). Merged into the same style object as `tileTransform()`
    // rather than a separate wrapper element, so the leaf's own absolute
    // positioning is untouched. Mirrors `workspace.tsx`'s identical
    // visibility+opacity treatment for the whole-tab reveal gate.
    const isRevealGated = () => gatingNodeIds().has(props.node.id);
    // The live reflow of a pane drag (liveReflow.ts): every tile takes the rect the armed drop leaves it. Its
    // size is set at once (`box`); its four edges glide, as registered properties (tilelayout.scss) that its
    // transform and its clip are read from. Not a transition on the transform itself: that one runs on the
    // compositor and a clip's on the main thread, and with the main thread busy laying the panes out the two
    // came apart, a gap beside every pane. A tile carries its edges at rest too, so the first glide starts
    // from them (docs/reports/REPORT_LIVE_REFLOW_REAL_SIZES_2026_11_10.md §3).
    const reflow = () => props.layoutModel.reflowFor(props.node.id);
    // A pane that came or was restored fades in at its rect while its neighbours glide aside (settlingPass.ts;
    // `.tile-entering` in tilelayout.scss), over the glide's own length. It is not drawn until the glide
    // starts (`waiting`): a pass stands at its start while the first frames lay the panes out, its neighbours
    // still cover its place for that time, and a fade that ran through it would be over before they moved.
    const enters = createMemo(() => props.layoutModel.settlingPass()?.enters.includes(props.node.id) ?? false);
    // A pane whose fade began in the pass this one replaced keeps fading (`fading`): not drawn again at 0.
    const entering = createMemo(() => {
        const pass = props.layoutModel.settlingPass();
        return enters() && !!pass && (pass.gliding || (pass.fading?.includes(props.node.id) ?? false));
    });
    const waiting = createMemo(() => enters() && !entering());
    // The pane's own exit (a close that has passed its guards): it fades from the click's frame, on opacity alone,
    // and the layout change that takes it out of the tree follows once that frame is drawn (layoutClosing.ts).
    const leaves = () => nodeModel.isLeaving?.() ?? false;
    // A Minimize or Maximize that has been clicked and not yet made: the tile dims in the click's frame, on opacity alone,
    // and the layout change follows the frame that draws it (layoutControlMark.ts).
    const marked = () => nodeModel.isMarked?.() ?? false;
    const tileStyle = createMemo<JSX.CSSProperties>(() => {
        const entry = reflow();
        const reduce = shouldReduceMotion("transition");
        const own = addlProps()?.rect;
        const shown = entry?.rect ?? (own && shownPx(own));
        const style: JSX.CSSProperties = {
            ...(tileTransform() as JSX.CSSProperties),
            ...(shown && reflowEdges(shown)),
            visibility: isRevealGated() ? "hidden" : undefined,
            opacity: leaves() || waiting() ? 0 : marked() ? CONTROL_MARK_OPACITY : reduce ? undefined : isRevealGated() ? 0 : 1,
            // No transition out of the wait: the fade is the animation's, and the two would both run.
            // `ease-out` on the way out, because the ghost that takes over plays the fade-in backwards with `ease-in`,
            // and the browser eases after reversing: opacity = ease-in(1 - t), which is 1 - ease-out(t) (tilelayout.scss
            // `.tile-ghost`). The two curves are one curve, so the hand-over has no step.
            transition: leaves()
                ? `opacity var(${reduce ? "--duration-fast" : "--duration-base"}) ease-out`
                : marked()
                  ? controlMarkTransition(reduce)
                  : reduce || enters()
                    ? undefined
                    : `opacity var(--duration-quick) ${EASE_OUT}`,
            "animation-duration": entering() && reduce ? "var(--duration-fast)" : undefined,
        };
        if (!entry) return style;
        // Essential spatial motion, so it glides under reduced motion too, shorter. The plain style takes over
        // in the same batch as the drop's real rect, so nothing glides twice.
        const timing = `var(${reduce ? "--duration-fast" : "--duration-base"}) ${EASE_OUT}`;
        const glide = REFLOW_EDGES.map((edge) => `${edge} ${timing}`).join(", ");
        return {
            ...style,
            transform: REFLOW_TRANSFORM,
            WebkitTransform: REFLOW_TRANSFORM,
            width: `${entry.box.width}px`,
            height: `${entry.box.height}px`,
            "clip-path": REFLOW_CLIP,
            "will-change": "transform, clip-path",
            // A pane being torn off has left the layout: its neighbours close over its slot. It fades over
            // the glide's own length (under reduced motion too), so its slot is never bare while they arrive.
            ...(entry.leaving && { opacity: 0 }),
            // The tile's own opacity transition rides along where it has one (none for a pane that is fading in).
            transition: entry.leaving ? `${glide}, opacity ${timing}` : style.transition ? `${glide}, ${style.transition}` : glide,
        };
    });

    return { skipsLayout, tileStyle, entering };
}

/** The drag preview of a tile: its pane drawn off screen at the preview's size, for the picture a drag carries. */
function tilePreview(
    layoutModel: DisplayNodeProps["layoutModel"],
    nodeModel: NodeModelOf,
    previewSize: () => { width: number; height: number },
    ref: (el: HTMLDivElement) => void
): JSX.Element {
    const dpr = typeof devicePixelRatio === "function" ? (devicePixelRatio as () => number)() : devicePixelRatio;
    return (
        <div class="tile-preview-container">
            <div
                class="tile-preview"
                ref={ref}
                style={{
                    width: `${previewSize().width}px`,
                    height: `${previewSize().height}px`,
                    transform: `scale(${1 / dpr})`,
                }}
            >
                {layoutModel.renderPreview?.(nodeModel)}
            </div>
        </div>
    );
}

/** Where a tile offers the tear-off during a drag: the pane's own place, or the place under its header for one of its tabs. */
function useTearOffOffer(props: DisplayNodeProps, isDragging: () => boolean, tileNode: () => HTMLDivElement | undefined) {
    // This pane is a browser pane and a page is still on screen at the drag's start (page-cut-gate.ts).
    const ownPageUncut = () => pageCutsPending() && !movesWithReflow(props.node);
    // The pane's own place until the layout first shows a drop or the tear-off: a release tears it off.
    const tearOffOffered = () =>
        isDragging() && !paneCaptureInFlight() && !ownPageUncut() && props.layoutModel.tearOffOffered();
    // One of the pane's tabs dragged out of it (tabTearOff.ts): its place under the header offers the
    // tear-off. Not while the tab's picture is still being taken. Once the tab has left, the pane itself
    // shows the tab that takes its place (app/tab/pane-leaf-state.ts).
    const tabTearOffOffered = () => !paneCaptureInFlight() && tabTearOffOfferedIn(props.layoutModel, props.node.id);
    // Where the pane's body starts under its header, from the tile's top.
    const bodyTop = createMemo(() => {
        if (!tabTearOffOffered()) return 0;
        const node = tileNode();
        const header = node?.querySelector('[data-role="block-header"]');
        if (!node || !header) return 0;
        return Math.max(0, header.getBoundingClientRect().bottom - node.getBoundingClientRect().top);
    });
    return { tearOffOffered, tabTearOffOffered, bodyTop };
}

/**
 * The Restore click's own frame (layoutRestorePreview.ts): the tile is drawn as a frame with the blank loading logo until the
 * layout change that brings its content back is made. A chip has no frame to show, and a pane the pin layer draws is already
 * on screen. The content stays mounted underneath, covered.
 */
function RestoreCover(props: { layoutModel: LayoutModel; nodeModel: NodeModelOf; nodeId: string }): JSX.Element {
    const shown = () =>
        isRestorePreview(props.layoutModel) &&
        !!props.layoutModel.magnifiedNodeIdAtom() &&
        !props.nodeModel.isMinimized() &&
        props.layoutModel.pinMount?.()?.nodeId !== props.nodeId;
    return (
        <Show when={shown()}>
            <PaneLoadingCover phase={() => "assembling"} />
        </Show>
    );
}

/**
 * The draggable and displayable portion of a leaf node in a layout tree.
 */
function displayNode(platform: TileLayoutPlatform, props: DisplayNodeProps): JSX.Element {
    const nodeModel = useNodeModel(props.layoutModel, props.node);
    let tileNodeRef: HTMLDivElement | undefined;
    let previewRef: HTMLDivElement | undefined;
    let leafRef: HTMLDivElement | undefined;
    useLeafGeometryNotify(platform, props.layoutModel, nodeModel);

    const isMagnified = () => nodeModel.isMagnified();
    // True when any pane is magnified. Every other tile node's content is then hidden (its leaf is
    // `visibility: hidden`, tilelayout.scss) so nothing inside AgentMux shows behind the magnified pane — DOM panes, and
    // a browser pane's native page through the pane's dormant state. The tiles keep their layout, so a restore only
    // turns them back on. The magnified pane itself is reparented into the magnify overlay, outside the tile nodes.
    const magnifyActive = () => !!props.layoutModel.magnifiedNodeIdAtom();
    const magnifyHidden = () => magnifyActive() && !isMagnified();
    const [isDragging, setIsDragging] = createSignal(false);

    // Clear isDragging when activeDrag goes false without onDrop having
    // fired — see `TileLayoutPlatform.clearDraggingWhenInactive`.
    if (platform.clearDraggingWhenInactive) {
        createEffect(() => {
            if (!props.layoutModel.activeDrag() && isDragging()) {
                setIsDragging(false);
            }
        });
    }

    const { previewImage, previewSize, previewIntent } = useDragPreview(
        () => tileNodeRef,
        () => previewRef
    );
    useTileDrag(platform, props, nodeModel, () => tileNodeRef, previewImage, setIsDragging);

    const leafContent = () => (
        <div class="tile-leaf" ref={leafRef}>
            {props.layoutModel.renderContent(nodeModel)}
        </div>
    );

    useLeafMount(props.layoutModel, props.node.id, isMagnified, () => leafRef, () => tileNodeRef);

    const previewElement = () => tilePreview(props.layoutModel, nodeModel, previewSize, (el) => (previewRef = el));

    const { skipsLayout, tileStyle, entering } = useTileStyle(props, nodeModel, magnifyHidden);
    const inert = useDeferredInert(props.node.id, magnifyHidden, () => isMagnified() || (nodeModel.isFocused?.() ?? false));
    const { tearOffOffered, tabTearOffOffered, bodyTop } = useTearOffOffer(props, isDragging, () => tileNodeRef);

    return (
        <div
            class={clsx("tile-node", {
                // The pane is being dragged. Not while its picture is still being taken (pane-capture-gate.ts).
                dragging: isDragging() && !paneCaptureInFlight(),
                // The pane's own place until the layout first shows a drop or the tear-off: a release tears it off.
                // A browser pane's sign waits for its page to be cut away: the page is drawn above it until then.
                "tear-off-offered": tearOffOffered(),
                "tab-tear-off-offered": tabTearOffOffered(),
                "tile-hidden": magnifyActive(),
                // This pane is behind a maximized one (its content is hidden and it does not lay out during a resize).
                "tile-magnified-away": magnifyHidden(),
                "tile-minimized": nodeModel.isMinimized(),
                // Its close has passed the guards: the pane fades from this frame (opacity only), and the layout change follows.
                "tile-leaving": nodeModel.isLeaving?.() ?? false,
                // On its way to its chip: its content stays drawn under the closing clip until the glide ends.
                "tile-minimizing": nodeModel.isMinimized() && (props.layoutModel.settlingPass()?.minimizing?.includes(props.node.id) ?? false),
                "tile-resize-skip": skipsLayout(),
                "tile-entering": entering(),
            })}
            ref={tileNodeRef}
            id={props.node.id}
            style={tileStyle()}
            // A pane behind a maximized one keeps its layout but is transparent (`tile-hidden`); `inert` keeps what is
            // inside it out of the tab order and off the pointer, which `display: none` used to do (and an explicit
            // `visibility: visible` could escape — that is also why the hiding is opacity, not visibility). Set in the
            // tile's own turn after the paint (tileInert.ts): toggled with the layout change it was most of its frame.
            inert={inert()}
            onPointerLeave={previewIntent.leave}
            onPointerUp={previewIntent.release}
            onPointerCancel={previewIntent.leave}
            onDragStart={previewIntent.leave}
            onPointerDown={(event) => {
                if (pressCanStartPaneDrag(event.target as Element | null)) previewIntent.press();
            }}
            onPointerOver={(event) => {
                event.stopPropagation();
                // The ghost is for a drag, which starts from the header: resting anywhere else on the pane makes none.
                if (overPaneHeader(event.target as Element | null)) previewIntent.enter();
                else previewIntent.leave();
            }}
        >
            {leafContent()}
            <RestoreCover layoutModel={props.layoutModel} nodeModel={nodeModel} nodeId={props.node.id} />
            <Show when={tearOffOffered()}>
                <TearOffPlace />
            </Show>
            <Show when={tabTearOffOffered()}>
                <TearOffPlace top={bodyTop()} />
            </Show>
            {previewElement()}
        </div>
    );
}

function resizeHandleWrapper(platform: TileLayoutPlatform, props: ResizeHandleWrapperProps): JSX.Element {
    const resizeHandles = () => props.layoutModel.resizeHandles();

    return (
        <Key each={resizeHandles()} by={(h) => h.id}>
            {(resizeHandleProps) => (
                <platform.ResizeHandle
                    layoutModel={props.layoutModel}
                    resizeHandleProps={resizeHandleProps()}
                />
            )}
        </Key>
    );
}

/**
 * Build the platform-bound `TileLayout` component. `DisplayNode` and
 * `ResizeHandleWrapper` close over `platform` so the shared wrappers in
 * tilelayout-shared.tsx can keep taking plain components.
 */
export function createTileLayout(platform: TileLayoutPlatform) {
    const DisplayNode = (props: DisplayNodeProps) => displayNode(platform, props);
    const ResizeHandleWrapper = (props: ResizeHandleWrapperProps) => resizeHandleWrapper(platform, props);

    function TileLayoutComponent(props: TileLayoutProps) {
        return tileLayout(platform, props, DisplayNode, ResizeHandleWrapper);
    }

    return TileLayoutComponent;
}
