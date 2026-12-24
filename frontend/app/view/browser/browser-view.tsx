// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { createSignal, onCleanup, Show, type Accessor, type JSX } from "solid-js";
import { ELEMENT_DRAG_KINDS, isAnyUnderway } from "@/app/drag/drag-session";
import { installWindowResizeTracking, windowResizing } from "@/app/platform/window-resize";
import { beginPageCut } from "@/app/drag/page-cut-gate";
import { hostHas } from "@/util/host-caps";
import { getApi } from "@/util/app-api";
import { usePaneOverlay, usePaneOverlayRect, type OverlayRect } from "@/app/platform/pane-overlay";
import { BrainSpinner } from "@/app/element/BrainSpinner";
import { EmptyPaneLogo } from "@/app/element/EmptyPaneLogo";
import type { BrowserViewModel } from "./browser-model";
import { usePaneRectSync } from "./use-pane-rect-sync";
import { useDragSnapshot, type DragSnapshot } from "./use-drag-snapshot";
import { useFreezeFrame } from "./use-freeze-frame";
import { usePaneSleep } from "./use-pane-sleep";
import { useLoadingOverlay, useSleepCard, type LoadingOverlay } from "./use-load-overlay";
import { useBlankLogo } from "./use-blank-logo";
import { BrowserSignInArea } from "./browser-signin-area";
import { Button } from "@/app/element/ui";
import { BrowserSigninOffer, BrowserSigninPending } from "./browser-signin-offer";
import { BrowserCredentialApproval } from "./browser-credential-approval";
import { BrowserAttentionBanner } from "./browser-attention";
import { Search } from "@/app/element/search";
import { useBrowserFind } from "./browser-find";
import { BrowserNavBar } from "./browser-nav-bar";
import { StreamedBrowserPane } from "./streamed/StreamedBrowserPane";
import { BrowserPopupNotes } from "./browser-popups";
import { DownloadStrip } from "./download-strip";
import { DrivenByStrip } from "./driven-by-strip";
import { NoDriverStrips } from "./give-back-strip";
import { openViewForPerson } from "@/app/deeplinks/open-view";
import { etaLabel, isOverdue, NOT_KEPT_TEXT, sleepName, sleepReasonText, type BrowserSleep } from "./hibernation";
import { estimatedLoadMs } from "./load-history";
import "./browser-view.scss";
import { tip } from "@/app/element/tip";
import { t } from "@/app/i18n/i18n";
import { logAddress } from "@/util/log-address";

// How long the drag catcher waits for the page snapshot before opening the
// hole anyway: a drop that works beats a pretty one. Captures measured
// 50-90ms on Windows, and are usually prewarmed before the drag starts
// (use-drag-snapshot.ts).
const DRAG_SNAPSHOT_CAP_MS = 500;

// The page is a native window drawn above the DOM and can't see the in-app
// drags (`ELEMENT_DRAG_KINDS`), so the catcher below is shown from each one's
// start until its source releases it.

/**
 * Covers the page for the length of an in-app drag (a pane, a Pane Tab, a
 * Window Tab) and opens a hole through the native page. Without it the OS
 * handed the drag to the page, which refused it: a circle-slash cursor, and
 * dropping a tab onto a browser pane did nothing because the pane's own drop
 * target never saw the drag.
 *
 * The hole alone showed the bare placeholder (the page turned grey mid-drag),
 * so the catcher first shows a snapshot of the page and only opens the hole
 * once that has painted, or after DRAG_SNAPSHOT_CAP_MS. The snapshot is
 * static; a drag is short.
 *
 * The hole is the page's own rect (`pageRect`), not this element's: the page is held where it was for the
 * drag (use-pane-rect-sync.ts `held`) while the live reflow draws the pane's tile, picture and all, wherever
 * the drop would put it. The reflow waits for the cut (page-cut-gate.ts): until the host has answered the clip
 * that carries the hole (pane-overlay.ts `usePaneOverlayRect`). Counting frames from when the hole was asked
 * for was not enough: where the host hides the whole page for a hole (macOS, Linux, Windows panes that cannot
 * be clipped), the clip waits up to 300 ms for the page's freeze-frame before it is sent (#47510).
 */
export function BrowserDragCatcher(props: {
    takeSnapshot: () => Promise<DragSnapshot | null>;
    pageRect: Accessor<OverlayRect | undefined>;
}): JSX.Element {
    const [snapshot, setSnapshot] = createSignal<DragSnapshot | null>(null);
    const [holeOpen, setHoleOpen] = createSignal(false);
    const cap = setTimeout(() => setHoleOpen(true), DRAG_SNAPSHOT_CAP_MS);
    const cut = beginPageCut();
    let disposed = false;
    onCleanup(() => {
        disposed = true;
        clearTimeout(cap);
        cut();
    });
    void props.takeSnapshot().then((s) => {
        if (disposed) return;
        if (s) setSnapshot(s);
        else setHoleOpen(true);
    });
    return (
        <div class="browser-drag-catcher">
            <Show when={snapshot()}>
                <img
                    class="browser-freeze-snapshot"
                    alt=""
                    src={snapshot()!.src}
                    style={snapshot()!.style}
                    // One frame after load, so the image is on screen before
                    // the page is cut away from above it.
                    onLoad={() => requestAnimationFrame(() => setHoleOpen(true))}
                />
            </Show>
            <Show when={holeOpen()}>
                <BrowserDragHole pageRect={props.pageRect} onCut={cut} />
            </Show>
        </div>
    );
}

/** The hole itself: the page's own rect, registered through `usePaneOverlayRect` rather than
 *  `data-pane-overlay` so it also works off Windows. It draws nothing. `onCut` is called once the host has
 *  cut the page away, or at once for a page that is not on screen. */
function BrowserDragHole(props: { pageRect: Accessor<OverlayRect | undefined>; onCut: () => void }): JSX.Element {
    usePaneOverlayRect(props.pageRect, props.onCut);
    return null;
}

/**
 * The browser pane. The HTTP Basic / Digest auth modal on a 401-protected URL covers the page only
 * (`BrowserSignInArea`): the pane's own bar and strips, and everything else in the tab, stay interactive.
 * SPEC_LAUNCH_MODAL_PANE_SCOPE_2026_05_25.md §5 (browser-auth follow-up),
 * SPEC_PANE_MODALS_NOT_WINDOW_MODALS_2026_11_02.md D3.
 */
export function BrowserViewComponent(props: { model: BrowserViewModel }): JSX.Element {
    // A browser pane is a native browser drawn by the host. A host without
    // them (HostCaps.nativeBrowserPane) gets a notice, never a pane that
    // issues commands nothing will answer.
    return (
        <Show
            when={hostHas("nativeBrowserPane")}
            fallback={
                // A host with no native browser may stream one from a server (the web UI of a headless server).
                <Show when={hostHas("streamedBrowserPane")} fallback={<BrowserPaneUnavailable />}>
                    <StreamedBrowserPane model={props.model} />
                </Show>
            }
        >
            <BrowserViewInner model={props.model} />
        </Show>
    );
}

/** The site's own icon, or the moon when it has none or its image doesn't load. */
function SleepCardIcon(props: { favicon?: string }): JSX.Element {
    const [failed, setFailed] = createSignal<string>();
    return (
        <Show
            when={props.favicon && failed() !== props.favicon}
            fallback={<i class="fa-solid fa-moon" aria-hidden="true" />}
        >
            <img class="browser-sleep-card-icon" src={props.favicon} alt="" onError={() => setFailed(props.favicon)} />
        </Show>
    );
}

/**
 * Shown in place of a hibernated pane's page while it wakes: what is
 * restoring, about how long it takes, and why it slept
 * (SPEC_BROWSER_PANE_HIBERNATION_2026_10_20.md §7). A pane overlay, so it stays
 * above the native page that is loading under it: `data-pane-overlay` does that
 * on Windows alone, `usePaneOverlay` on every platform. No AgentMux mark:
 * a sleeping or restoring pane shows only this panel, never a logo over it
 * (task #49770).
 */
function BrowserSleepCard(props: { sleep: BrowserSleep; startedAt: () => number; onKeepAwake: () => void }): JSX.Element {
    let box: HTMLDivElement | undefined;
    usePaneOverlay(() => box);
    const [now, setNow] = createSignal(performance.now());
    const tick = setInterval(() => setNow(performance.now()), 250);
    onCleanup(() => clearInterval(tick));
    // The pane's own last load, else what its site usually takes (spec §7.2).
    const expectedMs = () => props.sleep.loadMs ?? estimatedLoadMs(props.sleep.url);
    const eta = () =>
        props.startedAt() > 0 && isOverdue(expectedMs(), now() - props.startedAt())
            ? t("browserView.stillLoading")
            : etaLabel(expectedMs());
    return (
        <div class="browser-sleep-card" role="status" data-pane-overlay ref={box}>
            <div class="browser-sleep-card-body">
                <div class="browser-sleep-card-head">
                    <SleepCardIcon favicon={props.sleep.favicon} />
                    <span class="browser-sleep-card-title" {...tip(props.sleep.url)}>
                        {t("browserView.restoring", { name: sleepName(props.sleep) })}
                    </span>
                </div>
                <div class="browser-sleep-card-eta">
                    <span>{eta()}</span>
                </div>
                <p class="browser-sleep-card-why">{sleepReasonText(props.sleep.reason, props.sleep.memoryBytes)}</p>
                <Show when={!props.sleep.kept}>
                    <p class="browser-sleep-card-lost">{NOT_KEPT_TEXT}</p>
                </Show>
                <div class="browser-sleep-card-actions">
                    <Button density="compact" onClick={props.onKeepAwake}>
                        {t("browserView.keepAwake")}
                    </Button>
                    <Button density="compact" onClick={() => void openViewForPerson("settings")}>
                        {t("browserView.settings")}
                    </Button>
                </div>
            </div>
        </div>
    );
}

function BrowserPaneUnavailable(): JSX.Element {
    return (
        <div class="browser-view browser-pane-unavailable">
            <p>{t("browserView.needsDesktop")}</p>
        </div>
    );
}

/** The person pressed inside the pane. */
function focusPageOnPress(model: BrowserViewModel, paneCreated: Accessor<boolean>): void {
    // An explicit click hands the pane HWND keyboard focus. Not on hover: the address bar
    // sits right above the page, so the cursor drifting back over it re-grabbed focus
    // before the user could type.
    if (paneCreated() && !model.closed) {
        getApi().browserPanes.focus(model.blockId).catch(() => {});
    }
}

function BrowserViewInner(props: { model: BrowserViewModel }): JSX.Element {
    const model = props.model;
    const _diagTag = `[browser-pane:diag][${model.blockId.slice(0, 7)}]`;
    const diag = (msg: string): void => { console.log(`${_diagTag} ${msg}`); };
    // Captured once at mount — same window_label that createPane uses for
    // browser_pane_create. Required so main_window_focus reclaims OS focus
    // to the WINDOW that sent the IPC (otherwise the host's handler
    // defaults to "main" and misroutes in multi-window setups, creating a
    // 200 Hz focus bounce — the `main_window_focus` arm in ipc.rs documents
    // the misrouting).
    const windowLabel =
        new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
    diag(`view-mount window_label=${windowLabel} initial-urlAtom=${logAddress(model.urlAtom(), model.identityAtom?.())}`);

    let placeholderRef: HTMLDivElement | undefined;
    // Find in page (Ctrl/Cmd+F): the find bar floats at the top-end of the page area.
    const findBar = useBrowserFind(model, () => placeholderRef);

    const sl = usePaneSleep(model, diag);
    // Construction ORDER matters: freeze-frame reads paneRect()/paneCreated()
    // owned by the rect-sync hook, so rect-sync must be built first.
    const rectSync = usePaneRectSync({
        model,
        placeholderRef: () => placeholderRef,
        windowLabel,
        diag,
        asleep: () => sl.sleeping() && !sl.wakeRequested(),
        onWakeWithoutLoad: () => sl.wakeWithoutLoad(),
        held: pageCutAway, keepInside: windowResizing,
    });
    const freeze = useFreezeFrame({
        model,
        placeholderRef: () => placeholderRef,
        paneRect: rectSync.paneRect,
        paneCreated: rectSync.paneCreated,
        diag,
    });
    const dragSnapshot = useDragSnapshot({
        model,
        placeholderRef: () => placeholderRef,
        paneRect: rectSync.paneRect,
        paneCreated: rectSync.paneCreated,
        unavailable: () => !sl.visible() || sl.sleeping() || sl.freezer.isFrozen(),
        diag,
    });
    const loadingOverlay = useLoadingOverlay(model);
    const blankLogo = useBlankLogo(model);
    const sleepCard = useSleepCard({ model, sl, paneCreated: rectSync.paneCreated, diag });

    return (
        <div class="browser-view">
            <BrowserNavBar
                model={model}
                windowLabel={windowLabel}
                diag={diag}
                paneCreated={rectSync.paneCreated}
                createPane={rectSync.createPane}
            />

            <Show when={model.attentionAtom()}>
                {(a) => <BrowserAttentionBanner model={model} attention={a} />}
            </Show>
            <BrowserSigninPending blockId={model.blockId} meta={() => model.meta()} />
            <BrowserCredentialApproval blockId={model.blockId} />
            <BrowserSigninOffer blockId={model.blockId} meta={() => model.meta()} covered={() => model.attentionAtom() != null} />
            <BrowserPopupNotes model={model} />
            <Show
                when={model.driverAgentAtom()}
                fallback={<NoDriverStrips model={model} />}
            >
                {(agent) => <DrivenByStrip model={model} agent={agent()} />}
            </Show>
            <DownloadStrip model={model} />
            <Search {...findBar} />
            <Show when={model.errorAtom()}>
                <div class="browser-error">{model.errorAtom()}</div>
            </Show>

            <BrowserSignInArea model={model} diag={diag}>
                <div
                    class="browser-placeholder"
                    ref={placeholderRef}
                    onMouseDown={() => focusPageOnPress(model, rectSync.paneCreated)}
                >
                    <BrowserPageOverlays
                        model={model}
                        paneCreated={rectSync.paneCreated}
                        freeze={freeze}
                        sleepCard={sleepCard}
                        wakeStartedAt={sl.wakeStartedAt}
                        loadingOverlay={loadingOverlay}
                        blankLogo={blankLogo}
                        takeSnapshot={dragSnapshot.take}
                        pageRect={rectSync.pageRectCss}
                    />
                </div>
            </BrowserSignInArea>
        </div>
    );
}

/** The faded mark over a blank page. `data-pane-overlay` cuts it out of the native surface on Windows alone
 *  (pane-overlay-auto.ts); `usePaneOverlay` does it on every platform, and the same rect registered twice on Windows is one
 *  hole. It mounts only while the mark shows, so the hole is there for exactly as long. */
function BlankPageLogo(): JSX.Element {
    let box: HTMLDivElement | undefined;
    usePaneOverlay(() => box);
    return (
        <div class="browser-blank-logo" data-pane-overlay aria-hidden="true" ref={box}>
            <EmptyPaneLogo />
        </div>
    );
}

/** The cover over a pane's first load. Registered like `BlankPageLogo`: the tag alone cuts the page away on Windows
 *  only, and elsewhere the cover would be drawn under the page. */
function BrowserLoadingOverlay(props: { fading: boolean }): JSX.Element {
    let box: HTMLDivElement | undefined;
    usePaneOverlay(() => box);
    return (
        <div class="browser-loading-overlay" classList={{ "is-fading": props.fading }} data-pane-overlay ref={box}>
            <BrainSpinner />
        </div>
    );
}

/**
 * The page is cut away behind its picture while an element is dragged and while the window is resized: in both the
 * rectangle it was last given is not where its pane is for the length of a frame or more, and the page would be
 * drawn outside its chrome. It is shown again once the final rect is placed (`held` in use-pane-rect-sync.ts).
 */
export function pageCutAway(): boolean {
    installWindowResizeTracking(); // idempotent; a floating window does not mount the workspace that installs it
    return isAnyUnderway(ELEMENT_DRAG_KINDS) || windowResizing();
}

/** What is drawn inside the page's placeholder: the empty state, the freeze snapshot, the sleep card, the loading overlay and the drag catcher. */
function BrowserPageOverlays(props: {
    model: BrowserViewModel;
    paneCreated: Accessor<boolean>;
    freeze: ReturnType<typeof useFreezeFrame>;
    sleepCard: Accessor<BrowserSleep | undefined>;
    wakeStartedAt: Accessor<number>;
    loadingOverlay: LoadingOverlay;
    blankLogo: Accessor<boolean>;
    takeSnapshot: () => Promise<DragSnapshot | null>;
    pageRect: Accessor<OverlayRect | undefined>;
}): JSX.Element {
    const { model, freeze, sleepCard, loadingOverlay } = props;
    return (
        <>
            <Show when={!model.urlAtom() && !props.paneCreated()}>
                <div class="browser-empty">
                    <div class="browser-empty-icon">{"🌐"}</div>
                    <div class="browser-empty-text">{t("browserView.enterUrl")}</div>
                </div>
            </Show>
            <Show when={freeze.freezeSnapshot()}>
                <img
                    class="browser-freeze-snapshot"
                    alt=""
                    src={freeze.freezeSnapshot()!}
                    style={freeze.freezeStyle()}
                />
            </Show>

            {/* A blank page shows the faded AgentMux mark, as an empty Editor does. The page is a native surface above the DOM,
                so it cuts its rect out of the surface (`BlankPageLogo`: tagged like the loading overlay below, and registered
                explicitly because the tag works on Windows alone) and the pane's own background and mark show through. Decoration only: aria-hidden, no text, and the page itself (its
                URL, its snapshot, its screenshot) is untouched. It sits under the sleep card and the loading overlay, and is
                not drawn while the sleep card is up: a sleeping or restoring pane shows only that panel (task #49770). */}
            <Show when={props.blankLogo() && !sleepCard()}>
                <BlankPageLogo />
            </Show>

            {/* `data-pane-overlay`: pane-overlay-auto.ts finds the element and punches a hole through the
                native browser-pane HWND, which paints above the DOM whatever the z-index
                (SPEC_PANE_OVERLAY_AUTO_CLIP_2026_05_11.md). The fade-out opacity goes on THIS wrapper
                (is-fading), not only on BrainSpinner: the clip reads the tagged element's computed
                opacity, so the hole lifts as it fades. Layer 2
                (SPEC_BROWSER_PANE_LOADING_INDICATOR_FLICKER_2026_08_17.md): full-pane coverage only
                for the first load; once the pane has painted, a later load shows its mark in the nav bar
                (`BrowserLoadMark`), never over the page: a mark over a native page needs a hole cut in the page, and the
                hole is a square of the pane's own colour. */}
            <Show when={sleepCard()}>
                {(s) => (
                    <BrowserSleepCard
                        sleep={s()}
                        startedAt={props.wakeStartedAt}
                        onKeepAwake={() => void model.keepAwake().catch(() => {})}
                    />
                )}
            </Show>
            <Show when={loadingOverlay.spinnerMounted() && !loadingOverlay.hasPaintedOnce() && !sleepCard()}>
                <BrowserLoadingOverlay fading={loadingOverlay.spinnerFading()} />
            </Show>
            <Show when={pageCutAway()}>
                <BrowserDragCatcher takeSnapshot={props.takeSnapshot} pageRect={props.pageRect} />
            </Show>
        </>
    );
}
