// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { ErrorBoundary } from "@/app/element/errorboundary";
import { CenteredDiv } from "@/app/element/quickelems";
import { ModalsRenderer } from "@/app/modals/modalsrenderer";
import { PaneMediaPermissionPrompt } from "@/app/window/pane-media-permission-prompt";
import { PaneMediaCaptureIndicator } from "@/app/window/pane-media-capture-indicator";
import { AppSshApprovals } from "@/app/block/ssh-approvals";
import { StatusBar } from "@/app/statusbar/StatusBar";
import { statusBarVisible } from "@/app/statusbar/status-bar-visibility";
import { startViewingNotices } from "@/app/statusbar/viewing-notices";
import { WindowHeader } from "@/app/window/window-header";
import { TabContent } from "@/app/tab/tabcontent";
import { runInViewTransition } from "@/app/util/view-transition";
import { shouldReduceMotion } from "@/app/motion/motion";
import { atoms } from "@/store/global";
import {
    WindowTabDisplayedProvider,
    WindowTabIdProvider,
    keepInactiveTabsLaidOut,
    resolveDisplayedTabId,
    trackLightTabShow,
    tabContainerVisibility,
} from "./window-tab-visibility";
import {
    clearShownTabs,
    forgetTabShown,
    gateTargetTabId,
    markTabShown,
    scheduleRevealLift,
    tabSwitching,
} from "@/store/tab-reveal";
import { creatingTabId, switchIntentTabId } from "@/store/tab-actions";
import { focusManager } from "@/store/focusManager";
import { markLoadedTabsShownWhenSettled } from "@/app/tab/tab-content-settled";
import { paneContentSettled, paneContentTracked } from "@/store/pane-content-holds";
import { drainWhenIdle, installWindowResizeTracking, windowResizing } from "@/app/platform/window-resize";
import { refreshPaneFreezeFrames } from "@/app/platform/pane-freeze-refresh";
import { startAgentPrewarm } from "./agent-prewarm-driver";
import { holdsPinnedPane, PinLayer } from "./pin-layer";
import { TabSwitchCover } from "./tab-switch-cover";
import { revealTabSwitchCover, TAB_SWITCH_COVER_CAP_MS, tabSwitchCover, tabSwitchCoverHoldsPanes } from "@/store/tab-switch-cover";
import { createDisplayWatchdog } from "./display-watchdog";
import { createPaneWatchdog } from "./pane-watchdog";
import { mountedPaneIds } from "./mounted-panes";
import { chosenReloadOffer, WindowReloadOffer } from "./window-reload-offer";
import { peekLayoutModelForTab } from "@/layout/index";
import { onWindowErrorBurst } from "@/app/util/window-error-burst";
import { blurFocusInHiddenTab, keepFocusOutOfHiddenTab } from "./tab-focus-guard";
import { setThemeScopeActive } from "@/app/store/window-appearance";
import { For, Show, createEffect, createMemo, createSignal, on, onCleanup, untrack } from "solid-js";
import type { Accessor, JSX } from "solid-js";

/**
 * Fonts that arrive after a tab's panes settle would re-wrap its text one frame after the cover's last look.
 * Waits for them, but not forever: a font that never loads must not hold the reveal.
 */
function whenFontsReady(capMs: number): Promise<void> {
    const fonts = document.fonts;
    if (!fonts || fonts.status !== "loading") return Promise.resolve();
    return new Promise((resolve) => {
        const timer = setTimeout(resolve, capMs);
        void fonts.ready.finally(() => {
            clearTimeout(timer);
            resolve();
        });
    });
}

/** A tab's content must be unchanged for this many frames in a row before the cover over it is lifted. */
const COVER_SETTLE_FRAMES = 3;

/**
 * Resolves true once the tab has settled: its layout loaded, every pane mounted (mount-turns hands bodies
 * their turns, so a cold tab gets there over several frames), and no pane that reports its own loading still
 * holding its content. Views that do not report loading (a terminal, an editor) cannot be waited on past their
 * mount, so they settle on the mounted check plus the frames. Also waits for fonts, then resolves.
 * `stillCurrent` is re-checked each frame: a newer switch, or the store's cap, ends the wait.
 */
async function whenTabSwitchSettled(
    tabId: string,
    tabEls: Map<string, HTMLDivElement>,
    stillCurrent: () => boolean
): Promise<boolean> {
    const start = performance.now();
    let stable = 0;
    do {
        if (!stillCurrent()) return false;
        const model = peekLayoutModelForTab(tabId);
        const expected = model ? model.leafOrder().map((leaf) => leaf.blockid) : null;
        const mounted = mountedPaneIds(tabEls.get(tabId));
        const ready =
            expected != null &&
            expected.every((id) => mounted.has(id)) &&
            expected.every((id) => !paneContentTracked(id) || paneContentSettled(id));
        stable = ready ? stable + 1 : 0;
        if (stable >= COVER_SETTLE_FRAMES) {
            await whenFontsReady(300);
            return stillCurrent();
        }
        await new Promise<void>((resolve) => requestAnimationFrame(() => resolve()));
    } while (performance.now() - start < TAB_SWITCH_COVER_CAP_MS);
    // The cap ran out (a stuck pane): reveal anyway, as the task asks.
    return stillCurrent();
}

/**
 * Lifts the tab-switch cover (task #49750) once the tab it switched to is ON SCREEN and SETTLED (see
 * whenTabSwitchSettled). That is the operator's whole point — restoring a snapshot "looks jerky… like the text
 * jumped"; nothing may move after the reveal. A warm switch is displayed in the click's frame and a cold one
 * when the backend commits and the display follows it, so the wait starts only when the destination is the tab
 * on screen. Two frames pass between settled and the fade: the first paints the cover, the second changes a
 * style on an element that has painted, so the transition runs instead of the cover just flashing. An older
 * switch's wait is dropped by its generation; the store's cap reveals the tab anyway if it never settles.
 */
function createTabSwitchCoverReveal(displayedTabId: Accessor<string>, tabEls: Map<string, HTMLDivElement>): void {
    let seq = 0;
    createEffect(
        on(
            () => [tabSwitchCover().gen, displayedTabId()] as const,
            () => {
                const cover = tabSwitchCover();
                if (cover.phase !== "covered" || cover.target == null) return;
                if (displayedTabId() !== cover.target) return;
                const gen = cover.gen;
                const mine = ++seq;
                const stillCurrent = () => mine === seq && tabSwitchCover().gen === gen && tabSwitchCover().phase === "covered";
                void whenTabSwitchSettled(cover.target, tabEls, stillCurrent).then(async (settled) => {
                    if (!settled) return;
                    // A browser pane cut away or hidden under the cover hands over a fresh frame first, so the fade
                    // uncovers the settled page instead of an empty placeholder that pops when the cover goes. Asked
                    // here rather than when the tab was first displayed: started during the switch's own work, the
                    // capture took longer than the settle wait it overlapped and every switch waited for it (bookee,
                    // task #49764), and the tab is settled now, so it is the fastest place to ask.
                    const painted = await refreshPaneFreezeFrames();
                    if (!stillCurrent()) return;
                    // It answered `false` (panes answered, no frame before the short cap) or `null` (no pane could
                    // answer, e.g. one still mounting on a cold tab): ask once more and hold the cover for that frame
                    // rather than fade over an empty page. A tab with no browser pane answers at once again, adding
                    // no wait, and the store's own cap still lifts the cover on its own.
                    if (painted !== true) {
                        await refreshPaneFreezeFrames(TAB_SWITCH_COVER_CAP_MS);
                        if (!stillCurrent()) return;
                    }
                    requestAnimationFrame(() =>
                        requestAnimationFrame(() => {
                            if (stillCurrent()) revealTabSwitchCover(gen);
                        })
                    );
                });
            }
        )
    );
}

/**
 * Whether the reveal gate is hiding `tid` right now, destination-aware (SPEC_TAB_CLOSE_BUTTON_SELECT_FLASH §9):
 * the holder announces WHICH tab is being revealed (gateTargetTabId), and only that tab hides while gated, so
 * the SOURCE tab keeps painting right up to the activetabid flip instead of blanking the whole content region
 * for the RPC round trip. No untargeted form anymore (SPEC_TAB_CREATION_REVEAL_ARCHITECTURE_2026_09_16.md) —
 * createTab used to hold this gate untargeted because its destination tab didn't exist yet; it now doesn't hold
 * this gate at all until the destination's content already exists.
 */
function gateHidesTab(tid: string, committedTabId: string, switching: boolean, gateTarget: string | null): boolean {
    return tid === committedTabId && switching && gateTarget === tid;
}

function WorkspaceElem(): JSX.Element {
    const tabId = atoms.activeTabId;
    const ws = atoms.workspace;
    // Keep inactive tabs laid out, the way pane tabs keep hidden members
    // (docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_SMOOTHNESS_2026_09_24.md §6.1):
    // `opacity: 0` instead of `content-visibility: hidden`, so a
    // returning tab has no layout to catch up on. The default; set
    // `window:keepinactivetabslaidout` to `false` for the old behavior.
    const keepLaidOut = keepInactiveTabsLaidOut;

    // Tab container elements by tab id, for the forced-layout effect below.
    const tabEls = new Map<string, HTMLDivElement>();

    // Displayed tab id — mirrors `tabId()`, but its OWN update is wrapped in
    // `document.startViewTransition()` so the swap uses Chromium's real
    // cached-snapshot cross-fade (ANALYSIS_CHROME_PARITY_TAB_SWITCH_LATENCY_
    // 2026_09_15.md) instead of a hard cut. `tabId()` itself is untouched —
    // it stays the backend-authoritative signal `gateHides` and everything
    // else already depends on. Only the content-visibility/pointer-events
    // bindings below read this derived signal; it's a presentation-only
    // layer, not a new source of truth. Feature-detected: View Transitions
    // shipped in Chromium 111, well within this app's CEF baseline
    // (browserslist "Chrome >= 128"), but detected rather than assumed — a
    // missing API degrades to the plain instant swap, not a throw.
    //
    // Skipped when the motion policy reduces `transition` (motion/motion.ts;
    // dormant today, everything runs in both tiers).
    //
    // Reveal-gate resync (reagent P1 on PR #3239): `document.
    // startViewTransition()`'s update callback is NOT guaranteed to run
    // synchronously with the call — the browser queues it (spec: a task on
    // the DOM manipulation task source), so `setDisplayTabId` can land an
    // unbounded-but-usually-short interval after `tabId()` itself flips.
    // Meanwhile `tab-actions.ts`'s `scheduleRevealLift()` starts its OWN
    // settle-detector clock the moment `tabId()` flips, independent of
    // `displayTabId()`. If that clock decides "settled" (80ms of no long
    // tasks) before `displayTabId()` has caught up, the gate can lift while
    // the destination tab is still content-visibility:hidden — so its
    // eventual real first paint, once content-visibility DOES flip, happens
    // completely unmasked, reintroducing the exact FOUC the gate exists to
    // prevent. Fix: re-arm the settle detector (idempotent — see
    // scheduleRevealLift's own doc comment, "a second call... resets the
    // detector") right when displayTabId actually catches up, so the clock
    // is always anchored to the real content-visibility flip, not to
    // whenever the RPC happened to resolve. Only if a gate is already
    // active (`tabSwitching()`) — never arms a NEW gate for a switch
    // nothing else decided to gate (e.g. backend-driven switches that
    // bypass setActiveTab entirely, per that file's own comment).
    const [displayTabId, setDisplayTabId] = createSignal(tabId());
    // A warm destination (already shown, kept laid out) is shown from the
    // switch intent, before the SetActiveTab round trip, so it swaps in the
    // same frame as the optimistic pill — as a pane tab does
    // (docs/analysis/ANALYSIS_WINDOW_TAB_SWITCH_PAINT_2026_09_30.md §5.2).
    // Anything else waits for the committed `tabId()`, as before.
    const targetTabId = (): string =>
        resolveDisplayedTabId({
            committed: tabId(),
            intent: switchIntentTabId(),
            tabIds: [...(ws()?.pinnedtabids ?? []), ...(ws()?.tabids ?? [])],
            keepLaidOut: keepInactiveTabsLaidOut(),
        });
    // The tab displayed until a moment ago, while it skips rendering instead
    // of restyling everything in it (window-tab-visibility.ts `leaving`).
    // Cleared two frames on: a single rAF would run before the switch's own
    // frame is rendered.
    const [leavingTabId, setLeavingTabId] = createSignal<string | null>(null);
    let leavingSeq = 0;
    // A warm tab just swapped in whose selected pane should take the caret, once
    // the effect below sees the swap's DOM (the same pattern as the layout read
    // further down: a separate effect runs after the bindings are applied).
    let focusWhenShown: string | null = null;
    createEffect(() => {
        const next = targetTabId();
        const prev = displayTabId();
        if (next === prev) return;
        // A tab kept laid out swaps in one frame, cold or warm (SPEC_INSTANT_TAB_SWITCH_FEEDBACK_2026_12_03.md).
        const instant = keepInactiveTabsLaidOut();
        const apply = () => {
            if (instant) {
                const seq = ++leavingSeq;
                setLeavingTabId(prev);
                requestAnimationFrame(() =>
                    requestAnimationFrame(() => {
                        if (seq === leavingSeq) setLeavingTabId(null);
                    })
                );
            }
            setDisplayTabId(next);
            // The caret goes with the content: the backend's commit (and the
            // focus net behind it) is a round trip away. Not from this effect:
            // the tab's visibility bindings are only applied once it has run,
            // and a terminal's focus() reports success on a hidden element.
            if (instant) focusWhenShown = next;
            if (tabSwitching()) scheduleRevealLift();
        };
        // No cross-fade under the cover: invisible behind it, and its callback is a cold switch's costliest step.
        if (!instant && !shouldReduceMotion("transition") && !tabSwitchCoverHoldsPanes()) {
            runInViewTransition(apply);
        } else {
            apply();
        }
    });

    // Force the just-activated tab's layout to complete SYNCHRONOUSLY,
    // in this same effect, rather than letting content-visibility defer it.
    //
    // Why this is needed (user report, 2026-09-15): "the tab shows before
    // the panes are fully set" — subtle glitches visible after switching.
    // `content-visibility: hidden -> visible` does not force layout the
    // instant the style flips; the browser is free to do that work on a
    // LATER frame, and it can arrive split across several sub-50ms chunks
    // instead of one blocking task. The reveal gate's settle detector
    // (tab-reveal.ts) only knows a tab has finished settling by watching
    // for a quiet window with no PerformanceObserver `longtask` entries —
    // work that never crosses the 50ms threshold is invisible to it, so
    // the gate can lift (revealing the tab) while genuine layout/paint
    // catch-up is still happening on subsequent frames.
    // SPEC_AGENT_PANE_TAB_SWITCH_PERF_2026_05_27.md's own investigation
    // log already named this exact shape of gap under the OLD
    // `display:none` mechanism too ("a separate 500-600ms long-task fires
    // AFTER the reveal gate lifts... the reveal gate's tab-switch number
    // is misleadingly small") — content-visibility didn't invent this race,
    // it just removed the 120ms opacity fade's incidental masking of it
    // (that fade was blending exactly these "un-cascaded" post-reveal
    // frames into invisibility, per its own now-removed comment).
    //
    // Reading a layout-dependent property (`getBoundingClientRect`) on the
    // tab's own container right after its `content-visibility` flips to
    // "visible" forces Chromium to synchronously complete that tab's
    // pending layout in THIS task, before the settle detector's first
    // `requestAnimationFrame` poll — turning a possibly-deferred, possibly-
    // sub-threshold cost back into one measurable, gate-respecting task,
    // the same character the settle detector was originally built around.
    createEffect(() => {
        const id = displayTabId();
        const el = tabEls.get(id);
        // Only while a gate waits on this layout: a forced layout here is time before the first frame.
        if (el && untrack(tabSwitching)) void el.getBoundingClientRect();
        blurFocusInHiddenTab();
        if (focusWhenShown === id) {
            focusWhenShown = null;
            // After the frame that shows the tab is drawn: focus() on a tab just shown reads layout.
            requestAnimationFrame(() => setTimeout(() => focusManager.focusShownTab(id), 0));
        }
    });

    // Reveal gate, destination-aware (see gateHidesTab).
    const gateHides = (tid: string) => gateHidesTab(tid, tabId(), tabSwitching(), gateTargetTabId());

    // A tab counts as shown once it's displayed and no gate is hiding it,
    // and only while inactive tabs are kept laid out. Changing the setting
    // forgets them all: a tab shown under the other mode wasn't kept laid out.
    createEffect(on(keepInactiveTabsLaidOut, () => clearShownTabs(), { defer: true }));
    trackLightTabShow();
    createEffect(() => {
        const id = displayTabId();
        if (id && keepInactiveTabsLaidOut() && !gateHides(id)) markTabShown(id);
    });

    // The tab-switch cover (task #49750): up in the click's own task, lifted here once the destination settles.
    createTabSwitchCoverReveal(displayTabId, tabEls);

    // A window whose tab content stopped following the active tab (Solid abandons
    // the bindings queued in a flush that throws) is shown the right tab again;
    // if that doesn't take, the person is offered a reload, never given one
    // (display-watchdog.ts).
    const [tabDisplayStuck, setTabDisplayStuck] = createSignal(false);
    const watchdog = createDisplayWatchdog({
        expected: () => untrack(targetTabId),
        shownInDom: () => {
            let found: string | null = null;
            let count = 0;
            for (const [id, el] of tabEls) {
                if (el.style.zIndex === "1" && el.style.pointerEvents === "auto") {
                    found = id;
                    count++;
                }
            }
            return count === 1 ? found : null;
        },
        inFlight: () =>
            untrack(
                () =>
                    tabSwitching() ||
                    switchIntentTabId() != null ||
                    gateTargetTabId() != null ||
                    creatingTabId() != null ||
                    !tabEls.has(targetTabId())
            ),
        repair: (id) => setDisplayTabId(id),
        offerReload: () => setTabDisplayStuck(true),
        withdrawOffer: () => setTabDisplayStuck(false),
        log: (message) => console.warn(message),
    });
    // The panes the displayed tab's layout holds against the ones the page has mounted (pane-watchdog.ts), and a burst of
    // errors the window could not contain: each offers the same reload, and none reloads on its own.
    const [panesMissing, setPanesMissing] = createSignal(false);
    const [errorBurst, setErrorBurst] = createSignal(false);
    onCleanup(onWindowErrorBurst(() => setErrorBurst(true)));
    const paneWatchdog = createPaneWatchdog({
        expected: () => peekLayoutModelForTab(untrack(displayTabId))?.leafOrder().map((e) => e.blockid) ?? [],
        mounted: () => mountedPaneIds(tabEls.get(untrack(displayTabId))),
        inFlight: () => untrack(() => tabSwitching() || switchIntentTabId() != null || gateTargetTabId() != null || creatingTabId() != null || displayTabId() !== targetTabId()),
        offerReload: () => setPanesMissing(true),
        withdrawOffer: () => setPanesMissing(false),
        log: (message) => console.warn(message),
    });
    const watchdogTimer = setInterval(() => {
        if (document.hidden) return;
        watchdog.check();
        paneWatchdog.check();
    }, 1000);
    onCleanup(() => clearInterval(watchdogTimer));
    // Draws never-shown tabs' agent panes while the window is idle, when the
    // setting is on (agent-prewarm-driver.ts).
    onCleanup(startAgentPrewarm());
    startViewingNotices(); // a paired device's first watch and drive, told whether or not the status bar is shown

    // All tab IDs (pinned + regular). Keep every tab mounted so terminals
    // preserve their xterm.js instance and scrollback across tab switches.
    // Inactive tabs are hidden via content-visibility:hidden — no
    // unmount/remount, and (unlike the display:none this replaced) no
    // discarded layout either. See the content-visibility comment below.
    const allTabIds = createMemo<string[]>(() => {
        const w = ws();
        if (!w) return [];
        return [...(w.pinnedtabids ?? []), ...(w.tabids ?? [])];
    });

    // Hidden tabs kept laid out skip layout while the window is being resized,
    // so each frame of a resize lays out only the displayed tab, then catch up
    // one per idle period once it settles instead of all in one long frame
    // (window-resize.ts; ANALYSIS_WINDOW_RESIZE_REPAINT_LAG_2026_10_06.md).
    installWindowResizeTracking();
    const [relayoutPending, setRelayoutPending] = createSignal<ReadonlySet<string>>(new Set());
    let cancelRelayoutDrain: (() => void) | null = null;
    onCleanup(() => cancelRelayoutDrain?.());
    createEffect(
        on(
            windowResizing,
            (now) => {
                cancelRelayoutDrain?.();
                cancelRelayoutDrain = null;
                if (now) {
                    setRelayoutPending(new Set(untrack(allTabIds)));
                    return;
                }
                cancelRelayoutDrain = drainWhenIdle(() => {
                    const pending = relayoutPending();
                    const [next] = pending;
                    if (next == null) return false;
                    const rest = new Set(pending);
                    rest.delete(next);
                    setRelayoutPending(rest);
                    return rest.size > 0;
                });
            },
            { defer: true }
        )
    );

    // The tabs this window loaded with count as shown once each one's content
    // has settled (markLoadedTabsShownWhenSettled), so the first switch to
    // each is as clean as any later one. Once, when the tab list first arrives: a tab arriving
    // later (torn in, say) still gets its first reveal gated, and a new tab
    // is marked by createTab once its panes are built.
    // Armed untracked, with its cancel tied to this component rather than to
    // the effect: the effect re-runs on every workspace update, and a re-run's
    // cleanup used to cancel the pending idle callback without re-arming it
    // (ReAgent P1 on #4132).
    let cancelLoadedTabsMark: (() => void) | null = null;
    onCleanup(() => cancelLoadedTabsMark?.());
    createEffect(() => {
        if (cancelLoadedTabsMark != null) return;
        const ids = allTabIds();
        if (ids.length === 0) return;
        cancelLoadedTabsMark = untrack(() =>
            keepInactiveTabsLaidOut() ? markLoadedTabsShownWhenSettled(ids, keepInactiveTabsLaidOut) : () => {}
        );
    });

    return (
        <div class="flex flex-col w-full flex-grow overflow-hidden">
            <WindowHeader workspace={ws()} />
            <div
                class="flex flex-row flex-grow overflow-hidden"
                style={{
                    "min-height": 0,
                    position: "relative",
                    // Scopes the view transition above to just this region —
                    // see app.scss's ::view-transition-old/new(workspace-tab-content)
                    // rule. Without a name, document.startViewTransition()
                    // snapshots the WHOLE document by default, briefly
                    // freezing the window header and status bar into the
                    // crossfade too.
                    "view-transition-name": "workspace-tab-content",
                }}
            >
                <WindowReloadOffer
                    reason={() => chosenReloadOffer({ tabs: tabDisplayStuck(), panes: panesMissing(), errors: errorBurst() })}
                    onDismiss={() => setErrorBurst(false)}
                />
                <ErrorBoundary>
                    <div data-pin-area style={{ flex: "1 1 0", position: "relative", "min-width": 0, "min-height": 0 }}>
                    <Show when={allTabIds().length > 0} fallback={<CenteredDiv>{t("workspaceShell.noActiveTab")}</CenteredDiv>}>
                        <For each={allTabIds()}>
                            {(tid) => {
                                onCleanup(() => {
                                    tabEls.delete(tid);
                                    forgetTabShown(tid);
                                });
                                const shown = createMemo(() =>
                                    tabContainerVisibility(
                                        tid === displayTabId(),
                                        keepLaidOut() || holdsPinnedPane(tid),
                                        gateHides(tid),
                                        tid === leavingTabId(),
                                        relayoutPending().has(tid) && !holdsPinnedPane(tid)
                                    ),
                                );
                                // A tab switch carries the theme onto the tab becoming displayed, and takes it
                                // off the one being left, before either paints (spec §4.8).
                                createEffect(() => setThemeScopeActive(tabEls.get(tid), tid === displayTabId()));
                                return (
                                <div
                                    ref={(el) => { tabEls.set(tid, el); el.setAttribute("data-theme-tab", ""); setThemeScopeActive(el, tid === displayTabId()); }}
                                    class="flex flex-row h-full w-full"
                                    style={{
                                        // Absolutely positioned, stacked on top of each other,
                                        // filling the relative-positioned parent above — NOT a
                                        // flex-row sibling of the other tabs. Every tab div is
                                        // now permanently `display: flex` (content-visibility
                                        // below is what hides inactive ones), and the parent
                                        // container is `flex flex-row` — without taking each tab
                                        // out of normal flow, N simultaneously-`display:flex`
                                        // siblings each wanting `width: 100%` get their widths
                                        // negotiated down by flexbox to fit one row, i.e. every
                                        // tab's content visibly compresses horizontally as more
                                        // tabs open. `position: absolute` + `inset: 0` removes
                                        // each tab div from the parent's flex layout entirely, so
                                        // only the content-visibility:visible one is ever
                                        // meaningfully occupying the area — same fix shape as
                                        // "keep mounted, show one" UI generally uses.
                                        position: "absolute",
                                        inset: "0",
                                        // ALWAYS "flex" now — content-visibility below is what
                                        // hides an inactive tab, not display. See the
                                        // content-visibility comment for why: `display:none`
                                        // removes the subtree from layout entirely, so
                                        // reactivating a tab meant the browser laying out and
                                        // painting it from zero, same as first insertion.
                                        display: "flex",
                                        // ANALYSIS_CHROME_PARITY_TAB_SWITCH_LATENCY_2026_09_15.md:
                                        // an inactive tab's whole content div is
                                        // content-visibility:hidden rather than display:none —
                                        // SPEC_AGENT_PANE_TAB_SWITCH_PERF_2026_05_27.md measured
                                        // the display:none/flex flip costing 500-600ms of
                                        // browser-side layout+paint per switch, confirmed (by
                                        // elimination of every JS-side hypothesis) to be the
                                        // engine laying out the revealed subtree as if newly
                                        // inserted — because display:none actually removes it
                                        // from the render tree, discarding any prior layout.
                                        // content-visibility:hidden skips rendering while
                                        // inactive (same "no ongoing cost while backgrounded" as
                                        // display:none) but keeps a cached rendering state, so
                                        // reactivating reuses it instead of starting from zero —
                                        // Chromium's own documented purpose for this property is
                                        // literally "tab-like UI." A DIFFERENT value,
                                        // content-visibility:auto, was already tried at the
                                        // per-ROW level inside the virtualized document list and
                                        // made things worse (auto's per-frame near-viewport
                                        // polling fighting the virtualizer's own visible-range
                                        // math) — that result doesn't predict this one: `hidden`
                                        // is a binary switch with no per-frame polling, applied
                                        // here at the tab-container boundary where nothing else
                                        // is already deciding visibility. Also incidentally
                                        // closes REPORT_TAB_FLASH_SYSTEMIC_ANALYSIS_2026_08_31.md
                                        // §3.4's 0x0-measurement/ResizeObserver cascade: unlike
                                        // display:none, a content-visibility:hidden element with
                                        // an explicit (non-content-derived) size — h-full/w-full
                                        // here, not "auto" — keeps that real size the whole time
                                        // it's hidden, so there's no 0x0-to-real-size jump left
                                        // for a ResizeObserver to fire on when it reactivates.
                                        // Never needs a `display:none` fallback: AgentMux always
                                        // runs on CEF/Chromium, which has supported
                                        // content-visibility since the property shipped.
                                        // With `window:keepinactivetabslaidout`, every tab
                                        // stays `visible` here and inactive ones hide with
                                        // `visibility` below instead.
                                        "content-visibility": shown()["content-visibility"],
                                        // content-visibility:hidden skips rendering but not hit-testing: a hidden tab's box
                                        // would swallow the clicks meant for the one showing beneath it (tabs 1-3 stopped
                                        // being clickable, tab 4 still worked). Only the active tab takes pointer events.
                                        "pointer-events": shown()["pointer-events"],
                                        // A tab kept laid out but not shown: opacity 0; the shown tab above takes
                                        // the clicks, tab-focus-guard.ts the focus.
                                        opacity: shown().opacity ?? undefined,
                                        "clip-path": shown()["clip-path"] ?? undefined,
                                        // The displayed tab sits above one still leaving
                                        // (content-visibility: hidden, not yet pointer-events: none).
                                        "z-index": shown()["z-index"] ?? undefined,
                                        // Reveal gate (issue #774): hide the active tab while
                                        // it's still settling so the piecemeal mount cascade
                                        // doesn't paint stage-by-stage. `visibility: hidden`
                                        // preserves layout and suppresses paint without
                                        // unmounting children. Lifted by `tab-reveal.ts`'s
                                        // frame-budget detector. Only applies to the active
                                        // tab — inactive tabs are `content-visibility: hidden`
                                        // already.
                                        //
                                        // No opacity fade on lift anymore (removed 2026-09-15,
                                        // user report against the content-visibility +
                                        // position:absolute rework above): the 120ms opacity
                                        // transition was animating a tab whose layout box is now
                                        // also interacting with content-visibility's own cached-
                                        // state reuse, and the combination read as part of the
                                        // "blocks compress/settle visibly" complaint the absolute-
                                        // positioning fix was already chasing. `visibility`
                                        // flips instantly with no animation, so this is a snap,
                                        // not a fade, on every platform including reduced-motion.
                                        //
                                        // Kept-laid-out inactive tabs hide here too: layout
                                        // continues, paint doesn't. Descendants must never set
                                        // `visibility: visible` unconditionally, or they'd show
                                        // through (pane stacks use `inherit` for that reason).
                                        visibility: shown().visibility,
                                    }}
                                    // Overlays in a hidden tab cut no hole through the
                                    // shown tab's browser panes (pane-overlay.ts HIDDEN_TAB_ATTR).
                                    data-window-tab-hidden={tid === displayTabId() ? undefined : ""}
                                    aria-hidden={shown().ariaHidden ? "true" : undefined} onFocusIn={keepFocusOutOfHiddenTab}
                                >
                                    <WindowTabDisplayedProvider value={() => tid === displayTabId()}>
                                        <WindowTabIdProvider value={tid}>
                                            <ErrorBoundary>
                                                <TabContent tabId={tid} />
                                            </ErrorBoundary>
                                        </WindowTabIdProvider>
                                    </WindowTabDisplayedProvider>
                                </div>
                                );
                            }}
                        </For>
                    </Show>
                    <PinLayer tabShown={(tid) => tid === displayTabId() && !gateHides(tid)} />
                    <TabSwitchCover />
                    </div>
                    <ModalsRenderer />
                    {/* Camera/mic prompts for browser panes, in the main window's DOM so the requesting page
                        cannot draw or click them (SPEC_BROWSER_PANE_CAMERA_ACCESS_2026_09_01.md §3.5). */}
                    <PaneMediaPermissionPrompt />
                    <PaneMediaCaptureIndicator />
                </ErrorBoundary>
            </div>
            <AppSshApprovals />
            <Show when={statusBarVisible()}>
                <StatusBar />
            </Show>
        </div>
    );
}

export { WorkspaceElem as Workspace };
