// Copyright 2025, Command Line Inc.
// Copyright 2025-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Install the replaceChild crash diagnostic FIRST, before any rendering module
// loads, so it's active when the agent pane mounts. See the module header,
// SPEC_REPLACECHILD_CRASH_FULL_ANALYSIS_AND_FIX_2026-06-06.md §7.4, and #1326.
import "./diag/replace-child-diagnostic";

// Periodic, read-only atom-cache/registry diagnostics — see the module
// header for context (a 2026-09-20 latency/memory report).
import "./diag/atom-cache-diagnostic";
// The five-minute state of this window: heap, panes, rows, what holds a recycle back.
import { startRendererStateReports } from "./diag/renderer-state-diagnostic";
startRendererStateReports();

import { Workspace } from "@/app/workspace/workspace";
import { FloatingPaneWorkspace } from "@/app/workspace/floating-pane-workspace";
import { showTextInputContextMenu } from "@/store/contextmenu";
import { isLightTheme, isOmarchyTheme } from "@/app/menu/base-menus";
import { atoms, getSettingsPrefixAtom, isDev, removeFlashError, flashErrors } from "@/store/global";
import { appHandleKeyDown, keyboardMouseDownHandler } from "@/store/keymodel";
import {
    chromeZoomIn,
    chromeZoomOut,
    zoomAllPanesIn,
    zoomAllPanesOut,
    zoomBlockIn,
    zoomBlockOut,
    WHEEL_STEP,
    wheelNotches,
} from "@/store/zoom";
import { zoomSubjectAt } from "@/store/zoom-parts";
import { getElemAsStr } from "@/util/focusutil";
import * as keyutil from "@/util/keyutil";
import { writeText as clipboardWriteText } from "@/util/clipboard";
import { PLATFORM } from "@/util/platformutil";
import * as util from "@/util/util";
import clsx from "clsx";
import { debugLog } from "@/util/debuglog";
import { createEffect, createSignal, For, onCleanup, onMount, Show, untrack } from "solid-js";
import { useTick } from "@/app/hook/useTick";
import {
    currentWindowLabel,
    currentWindowOpacity,
    currentWindowTheme,
    markWindowThemeApplied,
} from "@/app/store/window-appearance";
import { dispatchWindowOpacity } from "@/app/store/window-opacity-store";
import { AppBackground } from "./app-bg";
import { appShellState } from "./app-shell-state";
import { CrossWindowDragMonitor } from "./drag/CrossWindowDragMonitor.platform";
import { hostHas } from "@/util/host-caps";
import { CrossWindowDropOverlay } from "./drag/CrossWindowDropOverlay";
import "./drag/drop-indicators.scss";
import { installMediaMenuGuard } from "./element/media-menu-guard";
import { CenteredDiv } from "./element/quickelems";
import { ZoomIndicator } from "./element/zoomindicator";
import { isOverChrome } from "@/app/store/chrome-zoom-target";
import { PerfHud } from "@/perf/hud";
import { DiagPanel } from "./devtools/diag-panel";
import { checkSeparatorParity, setupDprTracking } from "./init/dpr";
import { NotificationBubbles } from "./notification/notificationbubbles";
import { UpgradeOverlay } from "./upgrade/UpgradeOverlay";
import { BrowserPaneOutsideClickBridge } from "./window/browser-pane-outside-click-bridge";
import { CredentialApprovalWindow } from "./view/credential-approval/CredentialApprovalWindow";
import { SshApprovalWindow } from "./view/ssh-approval/SshApprovalWindow";

import "./app.scss";
import "./element/custom-glyphs.scss";

setupDprTracking();
// Vite-evaluated build-time flag — no API/IPC dependency, safe at module load.
if (import.meta.env.DEV) checkSeparatorParity();

// tailwindsetup.css should come *after* app.scss (don't remove the newline above otherwise prettier will reorder these imports)
import "../tailwindsetup.css";
import { tip } from "@/app/element/tip";

const dlog = debugLog("wave:app");
const focusLog = debugLog("wave:focus");

const App = () => {
    return <AppInner />;
};

function AppSettingsUpdater() {
    const windowSettingsAtom = getSettingsPrefixAtom("window");
    createEffect(() => {
        const windowSettings = windowSettingsAtom();
        // A host that can't make its window see-through keeps it opaque, whatever the settings say.
        const isTransparentOrBlur =
            hostHas("windowTransparency") &&
            ((windowSettings?.["window:transparent"] || windowSettings?.["window:blur"]) ?? false);
        // This window's own opacity, else the channel default
        // (SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12 §4.1).
        const opacity = util.boundNumber(currentWindowOpacity(), 0, 1);
        const baseBgColor = windowSettings?.["window:bgcolor"];
        // `#main` may not exist on the first effect run: AppSettingsUpdater is
        // a sibling of <Workspace /> (which owns the main div), and SolidJS's
        // mount order is sibling-by-sibling. Without a null guard, this
        // effect threw on the first run and SolidJS lost the subscription —
        // settings.json could say `window:transparent: true` and the effect
        // would never re-fire on later settings ticks. Optional chaining
        // means the effect runs cleanly on the first (mainDiv-less) tick,
        // subscribes to windowSettingsAtom, and gets re-fired once both
        // settings AND the main div are ready.
        const mainDiv = document.getElementById("main");
        // `--window-opacity` MUST be set on :root, not body. theme.scss declares
        // `--main-bg-color: rgba(34, 34, 34, var(--window-opacity, 1))` on
        // :root. CSS substitutes var() at the element where the custom
        // property is computed — so at :root, with :root's --window-opacity.
        // Descendants inherit the already-substituted value. Setting
        // --window-opacity only on body leaves :root's --main-bg-color at
        // alpha=1, and all 30+ panes that use `background: var(--main-bg-color)`
        // stay fully opaque even with window:transparent on.
        if (isTransparentOrBlur) {
            mainDiv?.classList.add("is-transparent");
            document.documentElement.style.background = "transparent";
            if (opacity != null) {
                document.documentElement.style.setProperty("--window-opacity", `${opacity}`);
            } else {
                document.documentElement.style.removeProperty("--window-opacity");
            }
        } else {
            mainDiv?.classList.remove("is-transparent");
            document.documentElement.style.removeProperty("background");
            // Explicitly set opacity=1 to override theme.scss's translucent
            // default (0.45). The default is chosen for first-paint
            // alpha-awareness in the common transparent-window case;
            // non-transparent windows need to flip it back to fully opaque.
            document.documentElement.style.setProperty("--window-opacity", "1");
        }
        if (baseBgColor != null) {
            document.body.style.setProperty("--main-bg-color", baseBgColor);
        } else {
            document.body.style.removeProperty("--main-bg-color");
        }
        // Apply color theme: this window's own, else the channel default
        // (SPEC_PER_WINDOW_THEME_AND_OPACITY_2026_10_12 §5.1).
        const theme = currentWindowTheme();
        if (theme && theme !== "default") {
            document.documentElement.setAttribute("data-theme", theme);
        } else {
            document.documentElement.removeAttribute("data-theme");
        }
        // The Omarchy skin's shape layer (themes/omarchy/_skin.scss) goes with any of its palettes.
        if (isOmarchyTheme(theme)) {
            document.documentElement.setAttribute("data-skin", "omarchy");
        } else {
            document.documentElement.removeAttribute("data-skin");
        }
        // Generic light/dark polarity marker, independent of which specific
        // theme is active — see LIGHT_THEME_IDS for why this exists.
        if (isLightTheme(theme)) {
            document.documentElement.setAttribute("data-theme-polarity", "light");
        } else {
            document.documentElement.removeAttribute("data-theme-polarity");
        }
        markWindowThemeApplied(theme);
    });

    // The window's native opacity (whole-window alpha). Only this window's
    // resolved value moves it, so a settings change can't override a
    // window's own opacity, and a reload restores it. Through the same store
    // as the status bar slider and the AgentMux logo, so all three agree. It
    // replaces the old setWindowTransparency call, which applied the
    // channel's opacity to every window. Waits for the host label, which
    // the store addresses windows by.
    createEffect(() => {
        if (!hostHas("windowTransparency")) return;
        const label = currentWindowLabel();
        const opacity = currentWindowOpacity();
        if (!label) return;
        untrack(() => dispatchWindowOpacity({ type: "SetWindowOpacity", label, opacity, source: "restore" }));
    });
    return null;
}

function appFocusIn(e: FocusEvent) {
    focusLog("focusin", getElemAsStr(e.target), "<=", getElemAsStr(e.relatedTarget));
}

function appFocusOut(e: FocusEvent) {
    focusLog("focusout", getElemAsStr(e.target), "=>", getElemAsStr(e.relatedTarget));
}

function appSelectionChange(e: Event) {
    const selection = document.getSelection();
    focusLog("selectionchange", getElemAsStr(selection.anchorNode));
}

function AppFocusHandler() {
    return null;

    // for debugging
    onMount(() => {
        document.addEventListener("focusin", appFocusIn);
        document.addEventListener("focusout", appFocusOut);
        document.addEventListener("selectionchange", appSelectionChange);
        const ivId = setInterval(() => {
            const activeElement = document.activeElement;
            if (activeElement instanceof HTMLElement) {
                focusLog("activeElement", getElemAsStr(activeElement));
            }
        }, 2000);
        onCleanup(() => {
            document.removeEventListener("focusin", appFocusIn);
            document.removeEventListener("focusout", appFocusOut);
            document.removeEventListener("selectionchange", appSelectionChange);
            clearInterval(ivId);
        });
    });
    return null;
}

const AppKeyHandlers = () => {
    onMount(() => {
        const staticKeyDownHandler = keyutil.keydownWrapper(appHandleKeyDown);
        document.addEventListener("keydown", staticKeyDownHandler);
        document.addEventListener("mousedown", keyboardMouseDownHandler);

        onCleanup(() => {
            document.removeEventListener("keydown", staticKeyDownHandler);
            document.removeEventListener("mousedown", keyboardMouseDownHandler);
        });
    });
    return null;
};

// The engine's own menu never opens over a video or audio element (element/media-menu-guard.ts).
const AppMediaMenuGuard = () => {
    onMount(() => onCleanup(installMediaMenuGuard()));
    return null;
};

const AppZoomHandler = () => {
    onMount(() => {
        const handleWheel = (e: WheelEvent) => {
            // Only zoom if Ctrl/Cmd is held, and not Shift — Ctrl+Shift+Scroll
            // is AppAllPanesZoomHandler's gesture below. Without excluding
            // Shift here, both handlers are separate window "wheel" listeners
            // and would BOTH fire on Ctrl+Shift+Scroll, double-stepping
            // whichever pane happens to be under the cursor relative to every
            // other pane the all-panes handler also steps once. See
            // docs/specs/SPEC_CTRL_SHIFT_SCROLL_ZOOM_ALL_PANES_2026_09_07.md.
            if ((!e.ctrlKey && !e.metaKey) || e.shiftKey) {
                return;
            }

            // Prevent default browser zoom
            e.preventDefault();

            const target = e.target as HTMLElement;
            const zoomOut = e.deltaY > 0;

            // Check if hovering over chrome (title bar, status bar, or pane header)
            if (isOverChrome(target)) {
                if (zoomOut) chromeZoomOut(WHEEL_STEP);
                else chromeZoomIn(WHEEL_STEP);
                return;
            }

            // Otherwise zoom the terminal pane under the cursor
            const blockEl = target.closest("[data-blockid]");
            const blockId = blockEl?.getAttribute("data-blockid");
            if (!blockId) return;

            // A pane whose parts zoom apart (the Editor's tree, Files' Places) zooms the part under the pointer.
            const subject = zoomSubjectAt(target, blockId);
            const anchor = { clientX: e.clientX, clientY: e.clientY };
            if (zoomOut) zoomBlockOut(subject, WHEEL_STEP, anchor, wheelNotches(e.deltaY));
            else zoomBlockIn(subject, WHEEL_STEP, anchor, wheelNotches(e.deltaY));
        };

        // Add with passive: false to allow preventDefault
        window.addEventListener("wheel", handleWheel, { passive: false });

        onCleanup(() => {
            window.removeEventListener("wheel", handleWheel);
        });
    });
    return null;
};

// Ctrl+Shift+Scroll: zoom every pane in this window together, each relative
// to its own current level. Over chrome (title bar/status bar/pane header),
// behaves exactly like plain Ctrl+Scroll there — one chrome-zoom step, not
// an all-panes zoom. See
// docs/specs/SPEC_CTRL_SHIFT_SCROLL_ZOOM_ALL_PANES_2026_09_07.md. Scoped to
// the CURRENT window only: a second open AgentMux window (or a torn-off
// pane in one) is a separate renderer process with its own block registry
// and is unaffected by a gesture here — see the spec's "Scope decisions".
const AppAllPanesZoomHandler = () => {
    onMount(() => {
        const handleWheel = (e: WheelEvent) => {
            if (!(e.ctrlKey || e.metaKey) || !e.shiftKey) {
                return;
            }

            e.preventDefault();

            const target = e.target as HTMLElement;
            const zoomOut = e.deltaY > 0;

            if (isOverChrome(target)) {
                if (zoomOut) chromeZoomOut(WHEEL_STEP);
                else chromeZoomIn(WHEEL_STEP);
                return;
            }

            const anchor = { clientX: e.clientX, clientY: e.clientY };
            if (zoomOut) zoomAllPanesOut(WHEEL_STEP, anchor);
            else zoomAllPanesIn(WHEEL_STEP, anchor);
        };

        window.addEventListener("wheel", handleWheel, { passive: false });

        onCleanup(() => {
            window.removeEventListener("wheel", handleWheel);
        });
    });
    return null;
};

const FlashError = () => {
    const errors = flashErrors;
    const [hoveredId, setHoveredId] = createSignal<string>(null);
    // The shared 1s tick (useTick): one interval for the app, cleared with
    // this component, instead of a new setTimeout on every run of the effect.
    const tick = useTick(1000);

    createEffect(() => {
        const errs = errors();
        const hovered = hoveredId();
        if (errs.length == 0 || hovered != null) {
            return;
        }
        tick();
        const now = Date.now();
        for (let ferr of errs) {
            if (ferr.expiration == null || ferr.expiration < now) {
                removeFlashError(ferr.id);
            }
        }
    });

    function copyError(id: string) {
        const errs = errors();
        const ferr = errs.find((f) => f.id === id);
        if (ferr == null) {
            return;
        }
        let text = "";
        if (ferr.title != null) {
            text += ferr.title;
        }
        if (ferr.message != null) {
            if (text.length > 0) {
                text += "\n";
            }
            text += ferr.message;
        }
        clipboardWriteText(text);
    }

    function convertNewlinesToBreaks(text: string) {
        return text.split("\n").map((part) => (
            <>
                {part}
                <br />
            </>
        ));
    }

    return (
        <Show when={errors().length > 0}>
            <div class="flash-error-container">
                <For each={errors()}>
                    {(err, idx) => (
                        <div
                            class={clsx("flash-error", { hovered: hoveredId() === err.id })}
                            onClick={() => copyError(err.id)}
                            onMouseEnter={() => setHoveredId(err.id)}
                            onMouseLeave={() => setHoveredId(null)}
                            {...tip("Click to Copy Error Message")}
                        >
                            <div class="flash-error-scroll">
                                <Show when={err.title != null}>
                                    <div class="flash-error-title">{err.title}</div>
                                </Show>
                                <Show when={err.message != null}>
                                    <div class="flash-error-message">{convertNewlinesToBreaks(err.message)}</div>
                                </Show>
                            </div>
                        </div>
                    )}
                </For>
            </div>
        </Show>
    );
};

const AppInner = () => {
    // Evaluated at component-mount time (not module-load time) so the pane
    // pool fast path works: awaitPanePoolPromote() calls replaceState() to
    // inject floatingPaneId into the URL BEFORE initHostNewWindow() calls
    // render(App) — but a module-level IIFE fires before any of that, so it
    // would always see the original ?pane-pool=1 URL and return false.
    // Cold path (open_floating_pane_window) opens the window with floatingPaneId
    // in the URL from the start, so both paths are correct here.
    const IS_FLOATING_PANE = new URLSearchParams(window.location.search).has("floatingPaneId");
    // The credential-approval subwindow (`open_subwindow` with
    // `initial_view=credential-approval` — see `credential_broker` in
    // agentmux-cef) is a cold-path-only window: unlike floatingPaneId,
    // there's no pool-promote path that could inject this param after
    // module load, so reading it once here (rather than at mount time) is
    // safe. Checked BEFORE the client/windowData gate below — this window
    // never opens a workspace/backend window object at all (see
    // app-init.ts's guard against firing `pane.open` for this view), so it
    // must never wait on atoms that will never populate.
    const IS_CREDENTIAL_APPROVAL = new URLSearchParams(window.location.search).get("initialView") === "credential-approval";
    // Same shape, for an agent's SSH access and its ssh's prompts (agentmux-cef
    // `ssh_approval`).
    const IS_SSH_APPROVAL = new URLSearchParams(window.location.search).get("initialView") === "ssh-approval";
    const client = atoms.client;
    const windowData = atoms.muxWindow;
    const isFullScreen = atoms.isFullScreen;

    if (IS_CREDENTIAL_APPROVAL) {
        return <CredentialApprovalWindow />;
    }
    if (IS_SSH_APPROVAL) {
        return <SshApprovalWindow />;
    }

    // Latches once client and window have both loaded; never resets (a
    // window's page is never re-initialized in place). Lets the fallback tell
    // a real startup failure from the window record being deleted on close.
    const [loadedOnce, setLoadedOnce] = createSignal(false);
    createEffect(() => {
        if (client() != null && windowData() != null) {
            setLoadedOnce(true);
        }
    });
    const shellState = () => appShellState(client() != null, windowData() != null, loadedOnce());

    return (
        <Show
            when={shellState() === "app"}
            fallback={
                <div class="flex flex-col w-full h-full">
                    <AppBackground />
                    <Show when={shellState() === "invalid"}>
                        <CenteredDiv>invalid configuration, client or window was not loaded</CenteredDiv>
                    </Show>
                </div>
            }
        >
            <div
                class={clsx("flex flex-col w-full h-full", PLATFORM, {
                    fullscreen: isFullScreen(),
                    "floating-pane-mode": IS_FLOATING_PANE,
                })}
                onContextMenu={showTextInputContextMenu}
            >
                <AppBackground />
                <AppKeyHandlers />
                <AppMediaMenuGuard />
                <AppZoomHandler />
                <AppAllPanesZoomHandler />
                <AppFocusHandler />
                <AppSettingsUpdater />
                <BrowserPaneOutsideClickBridge />
                <Show
                    when={IS_FLOATING_PANE}
                    fallback={<Workspace />}
                >
                    <FloatingPaneWorkspace />
                </Show>
                {/* Dragging a pane or tab out of the window tears it off into a new one. */}
                <Show when={hostHas("tearOff")}>
                    <CrossWindowDragMonitor />
                    <CrossWindowDropOverlay />
                </Show>
                <FlashError />
                <NotificationBubbles />
                <UpgradeOverlay />
                <ZoomIndicator />
                <Show when={isDev()}>
                    <PerfHud />
                    <DiagPanel />
                </Show>
            </div>
        </Show>
    );
};

export { App };
