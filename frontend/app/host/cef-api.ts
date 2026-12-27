// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// CEF API shim — provides the same window.api (AppApi) interface
// using the platform-agnostic invokeCommand()/listenEvent() from ipc.ts.
//
// The CEF host API bridge (successor of the old Tauri API bridge). Must be loaded before
// the React app bootstraps.

import { invokeCommand, invokeSaveFile, listenEvent } from "@/app/platform/ipc";
import { invokeLaneOnly } from "@/app/platform/ipc-query";
import type { HostKey } from "@/app/keybindings/host-keys";
import type { MenuKey } from "@/app/keybindings/menu-keys";
import type { HealthPayload } from "@/app/store/health-signals";
import { jsContextMenuApi } from "@/app/host/js-context-menu";
import { benchMark } from "@/util/startup-bench";
import {
    cefApprovals,
    cefBrowserPanes,
    cefHostMisc,
    cefInputOwnerState,
    cefReclaimWindowFocus,
    cefWindows,
} from "@/app/host/cef-host-commands";
import { CEF_HOST_CAPS } from "@/util/host-caps";
import { reloadKeepingHostCredentials } from "@/app/init/error-display";
import { isTransientNetworkError, retryTransient } from "@/util/transient-network";

// Cache for "synchronous" values that are fetched once at startup.
let cachedValues: {
    authKey: string;
    isDev: boolean;
    platform: string;
    zoomFactor: number;
    updaterStatus: UpdaterStatus;
    updaterVersion: string | null;
    updaterChannel: string;
    aboutDetails: AboutModalDetails;
} | null = null;

/**
 * Initialize the CEF API shim by pre-fetching all cached values.
 * Must be called after __AGENTMUX_IPC_PORT__ and __AGENTMUX_IPC_TOKEN__
 * are set on window (from URL query params).
 */
export async function initCefApi(): Promise<void> {
    benchMark("initCefApi-start");

    // Wait for backend endpoints (backend may still be starting)
    console.log("[cef-api] Checking if backend is ready...");
    let backendEndpoints: { ws: string; web: string };

    try {
        // Read-only, so a request that never got a response is retried (#3868:
        // one refused loopback connect here left the window blank for the full
        // 30 s event wait below, because backend-ready had fired long before).
        backendEndpoints = await retryTransient(() =>
            invokeCommand<{ ws: string; web: string }>("get_backend_endpoints")
        );
        console.log("[cef-api] Backend already ready:", backendEndpoints);
        benchMark("backend-endpoints-cached");
    } catch (e) {
        // Still unreachable after retries: not a "not ready yet" answer, so
        // don't wait for an event — fail fast into bootstrap's auto-recover.
        if (isTransientNetworkError(e)) throw e;
        benchMark("backend-wait-start");
        console.log("[cef-api] Backend not ready yet, waiting for backend-ready event...");
        backendEndpoints = await new Promise<{ ws: string; web: string }>((resolve, reject) => {
            const timeout = setTimeout(() => {
                reject(new Error("[cef-api] Backend failed to start within 30s"));
            }, 30_000);
            listenEvent<{ ws: string; web: string }>("backend-ready", (payload) => {
                clearTimeout(timeout);
                console.log("[cef-api] Backend ready:", payload);
                resolve(payload);
            });
            listenEvent<{ error: string }>("backend-spawn-error", (payload) => {
                clearTimeout(timeout);
                reject(new Error(`[cef-api] Backend spawn failed: ${payload.error}`));
            });
        });
        benchMark("backend-ready-received");
    }
    console.log("[cef-api] Using backend endpoints:", backendEndpoints);

    // Set endpoints as window globals for getEnv() to find
    window.__WAVE_SERVER_WS_ENDPOINT__ = backendEndpoints.ws;
    window.__WAVE_SERVER_WEB_ENDPOINT__ = backendEndpoints.web;

    benchMark("invoke-batch-start");
    const [
        authKey,
        isDev,
        platform,
        zoomFactor,
        aboutDetails,
    ] = await Promise.all([
        // All read-only getters — safe to retry a request that never got a
        // response (#3868).
        retryTransient(() => invokeCommand<string>("get_auth_key")),
        retryTransient(() => invokeCommand<boolean>("get_is_dev")),
        retryTransient(() => invokeCommand<string>("get_platform")),
        retryTransient(() => invokeCommand<number>("get_zoom_factor")),
        retryTransient(() => invokeCommand<AboutModalDetails>("get_about_modal_details")),
    ]);
    benchMark("invoke-batch-done");

    cachedValues = {
        authKey,
        isDev,
        platform,
        zoomFactor,
        aboutDetails,
        updaterStatus: "up-to-date" as UpdaterStatus,
        updaterVersion: null,
        updaterChannel: "latest",
    };
}

/** The host commands the shim forwards as they are, and the app-level settings and autostart calls. */
function cefHostApi() {
    return {
        getHostCaps: () => CEF_HOST_CAPS,
        getAutostartStatus: async () =>
            (await invokeCommand<AutostartStatus>("autostart_status", {})) ?? { available: false, enabled: false },
        openLoginItems: async () => {
            await invokeCommand("autostart_open_login_items", {});
        },
        ensureSettingsFile: async () => (await invokeCommand<string>("ensure_settings_file"))!,
        openSettingsFileInEditor: async () => {
            const path = await invokeCommand<string>("ensure_settings_file");
            await invokeCommand("open_in_editor", { path });
        },
        browserPanes: cefBrowserPanes,
        windows: cefWindows,
        approvals: cefApprovals,
        ...cefHostMisc,
        reclaimWindowFocus: cefReclaimWindowFocus,
        inputOwnerState: cefInputOwnerState,
    } satisfies Partial<AppApi>;
}

/** The getters that answer from the values read at startup, and the backend and health calls. */
function cachedValueApi() {
    return {
        // --- Synchronous getters (return cached values) ---
        getAuthKey: () => cachedValues!.authKey,
        getWindowKey: () => invokeLaneOnly<string>("get_window_key"),
        // A plain reload drops the IPC creds cef-init.ts strips from the URL.
        reloadWindow: reloadKeepingHostCredentials,
        getIsDev: () => cachedValues!.isDev,
        getPlatform: () => cachedValues!.platform as NodeJS.Platform,
        getZoomFactor: () => cachedValues!.zoomFactor,
        getEnv: (_varName: string) => {
            return "";
        },

        // --- Cursor ---
        getCursorPoint: () => {
            return { x: 0, y: 0 };
        },

        // --- About ---
        getAboutModalDetails: () => {
            return cachedValues!.aboutDetails;
        },
        getBackendInfo: async () => {
            return await invokeCommand<{ pid?: number; started_at?: string; web_endpoint?: string; version: string }>(
                "get_backend_info"
            );
        },
        restartBackend: async () => {
            await invokeCommand("restart_backend");
        },
        getHealthSignals: async () => {
            return await invokeCommand<HealthPayload[]>("get_health_signals");
        },
    } satisfies Partial<AppApi>;
}

/** The context menu (a JS overlay) and navigation interception. */
function menuAndNavigationApi() {
    return {
        // --- Context menu (JS overlay; CEF has no native menu API) ---
        ...jsContextMenuApi(),

        // --- Navigation ---
        onNavigate: (_callback: (url: string) => void) => {
            // Navigation interception handled by CEF host
        },
        onIframeNavigate: (_callback: (url: string) => void) => {
            // No iframe navigation interception needed in CEF
        },
    } satisfies Partial<AppApi>;
}

/** File and dialog operations. */
function fileApi() {
    return {
        // --- File operations ---
        downloadFile: (path: string) => {
            invokeCommand("download_file", { path }).catch(console.error);
        },
        openExternal: (url: string) => {
            // CEF: open in system browser
            invokeCommand("open_external", { url }).catch(console.error);
        },
        openAgent: (agentId: string) => {
            return invokeCommand("open_agent", { agent_id: agentId });
        },
        // Opens a folder, or shows a file in its folder; never opens the path itself, which
        // would run an executable. Rejects when the host can't (callers show why).
        revealInFileExplorer: (filePath: string) => {
            return invokeCommand<void>("reveal_in_file_explorer", { filePath });
        },
        allowForeground: () => {
            return invokeCommand<void>("allow_foreground");
        },
        showOpenFileDialog: () => {
            return invokeCommand<string | null>("show_open_file_dialog");
        },
        showOpenFolderDialog: (title?: string) => {
            return invokeCommand<string | null>("show_open_file_dialog", { folder: true, title });
        },
        showOpenBundleDialog: () => {
            return invokeCommand<string | null>("show_open_bundle_dialog");
        },
        showSaveFileDialog: (defaultName: string) => {
            return invokeCommand<string | null>("show_save_file_dialog", { defaultName });
        },
        showExportWorkspaceDialog: (defaultName: string) => {
            return invokeCommand<string | null>("show_save_layout_dialog", { defaultName, kind: "workspace" });
        },
        showImportWorkspaceDialog: () => {
            return invokeCommand<string | null>("show_open_layout_dialog", { kind: "workspace" });
        },
        saveFile: (name: string, data: Uint8Array) => {
            return invokeSaveFile(name, data, new URLSearchParams(window.location.search).get("windowLabel") ?? "main");
        },
        onQuicklook: (filePath: string) => {
            invokeCommand("quicklook", { filePath }).catch(console.error);
        },
    } satisfies Partial<AppApi>;
}

/** Window events, zoom, the updater and the window controls overlay. */
function windowEventApi() {
    return {
        // --- Window events ---
        onFullScreenChange: (callback: (isFullScreen: boolean) => void) => {
            listenEvent<boolean>("fullscreen-change", (payload) => {
                callback(payload);
            });
        },
        onZoomFactorChange: (callback: (zoomFactor: number) => void) => {
            listenEvent<number>("zoom-factor-change", (payload) => {
                cachedValues!.zoomFactor = payload;
                callback(payload);
            });
        },
        setZoomFactor: (zoomFactor: number) => {
            invokeCommand("set_zoom_factor", { factor: zoomFactor }).catch(console.error);
        },
        setHostKeys: (keys: HostKey[]) => {
            invokeCommand("set_host_keys", { keys }).catch(console.error);
        },
        setMenuKeys: (keys: MenuKey[]) => {
            invokeCommand("set_menu_keys", { keys }).catch(console.error);
        },

        // --- Updater ---
        getUpdaterStatus: () => cachedValues!.updaterStatus,
        getUpdaterVersion: () => cachedValues!.updaterVersion,
        getUpdaterChannel: () => cachedValues!.updaterChannel,
        onUpdaterStatusChange: (callback: (status: UpdaterStatus) => void) => {
            listenEvent<{ status: string; version?: string }>(
                "app-update-status",
                (payload) => {
                    const status = payload.status as UpdaterStatus;
                    cachedValues!.updaterStatus = status;
                    cachedValues!.updaterVersion = payload.version ?? null;
                    callback(status);
                }
            );
        },
        installAppUpdate: () => {
            invokeCommand("install_update").catch(console.error);
        },

        // --- Window controls ---
        updateWindowControlsOverlay: (rect: Dimensions) => {
            invokeCommand("update_wco", { rect }).catch(console.error);
        },
    } satisfies Partial<AppApi>;
}

/** Opening, closing, sizing and inspecting windows. */
function windowLifecycleApi() {
    return {
        // --- Window Management ---
        openNewWindow: async () => {
            return await invokeCommand<string>("open_new_window");
        },
        openNewWindowWithView: async (view: string, meta?: Record<string, unknown>) => {
            return await invokeCommand<string>("open_new_window", {
                initial_view: view,
                initial_meta: meta ? JSON.stringify(meta) : undefined,
            });
        },
        openWorkspaceInNewWindow: async (workspaceId: string) => {
            return await invokeCommand<string>("open_new_window", { workspace_id: workspaceId });
        },
        openRestoredWindow: async (w: { workspaceid: string; x?: number; y?: number; width?: number; height?: number }) => {
            return await invokeCommand<string>("open_restored_window", {
                workspace_id: w.workspaceid,
                x: w.x,
                y: w.y,
                width: w.width,
                height: w.height,
            });
        },
        closeWindow: async (label?: string) => {
            // Callers like the close button or `Cmd+W` invoke this without an
            // arg meaning "close the window I'm in." Resolve to the current
            // page's windowLabel so the Rust handler routes to the right CEF
            // window (its server-side default of "main" would close the wrong
            // window from any non-main window).
            const resolved = label ?? new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
            await closeSettled("close_window", resolved);
        },
        closeRequestSeen: async (seq: number) => {
            const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
            await invokeCommand("close_request_seen", { label, seq });
        },
        minimizeWindow: () => {
            const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
            invokeCommand("minimize_window", { label }).catch(console.error);
        },
        maximizeWindow: () => {
            const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
            invokeCommand("maximize_window", { label }).catch(console.error);
        },
        setWindowOpacity: async (label: string, opacity: number): Promise<void> => {
            await invokeCommand("set_window_opacity", { label, opacity });
        },
        toggleDevtools: () => {
            const params = new URLSearchParams(window.location.search);
            const label = params.get("windowLabel") ?? "main";
            invokeCommand("toggle_devtools", { label }).catch(console.error);
        },
        inspectElementAt: (x: number, y: number) => {
            const params = new URLSearchParams(window.location.search);
            const label = params.get("windowLabel") ?? "main";
            // CEF's show_dev_tools(..., inspect_element_at) expects DIP
            // (device-independent pixels in view coords). `MouseEvent.clientX/Y`
            // is in CSS pixels — these match DIP when no zoom applies in the
            // event-target's ancestor chain. AgentMux today only zooms
            // `.window-header` and `.status-bar` (via the per-pane chrome
            // zoom in `zoom.ts`), so pane content events ARE in
            // view DIP. Defensive against future page-zoom changes:
            // divide by any inherited CSS `zoom` on documentElement.
            const rootZoomStr = getComputedStyle(document.documentElement).getPropertyValue("zoom").trim();
            const zoom = rootZoomStr ? parseFloat(rootZoomStr) || 1 : 1;
            invokeCommand("inspect_element_at", {
                label,
                x: Math.round(x / zoom),
                y: Math.round(y / zoom),
            }).catch((err) => {
                // No fallback. The only candidate (toggle_devtools) is
                // stateful — it would CLOSE DevTools when already open,
                // the opposite of what the user asked for by clicking
                // "Inspect Element". Codex flagged this twice on #1043,
                // and the right answer is to surface the failure rather
                // than paper over it with the wrong action. If the host
                // is mismatched (frontend has the new IPC, host doesn't
                // yet — e.g. mid-dev-rebuild), the user can fall back
                // to the AgentMux logo menu's "Dev Tools" toggle manually.
                const errStr = typeof err === "string" ? err : (err?.message ?? String(err));
                if (errStr.startsWith("Unknown command")) {
                    console.warn(
                        "[cef-api] inspect_element_at not supported by current host. " +
                        "Rebuild the host binary (task build:backend) to enable Inspect Element; " +
                        "until then use the AgentMux logo menu's Dev Tools entry."
                    );
                } else {
                    console.error("[cef-api] inspect_element_at failed:", err);
                }
            });
        },
    } satisfies Partial<AppApi>;
}

/** Reading which window this is, listing windows, and the JS drag flag. */
function windowQueryApi() {
    return {
        getWindowLabel: async () => {
            const params = new URLSearchParams(window.location.search);
            return params.get("windowLabel") ?? "main";
        },
        registerBackendWindow: (label: string, windowId: string) => {
            console.log(`[cef-api] registerBackendWindow: label=${label} windowId=${windowId}`);
            invokeCommand("register_backend_window", { label, window_id: windowId }).catch((e: unknown) => {
                console.error(`[cef-api] registerBackendWindow IPC failed: ${e}`);
            });
        },
        isMainWindow: async () => {
            const params = new URLSearchParams(window.location.search);
            return !params.has("windowLabel");
        },
        listWindows: async () => {
            return await invokeCommand<string[]>("list_windows");
        },
        listWindowInstances: async () => {
            return await invokeCommand<Array<{ label: string; windowId: string | null }>>(
                "list_window_instances",
            );
        },
        getDoubleClickTime: async () => {
            return await invokeCommand<number>("get_double_click_time");
        },
        focusWindow: async (label: string) => {
            return await invokeCommand<FocusWindowResult>("focus_window", { label });
        },
        getInstanceNumber: async () => {
            const params = new URLSearchParams(window.location.search);
            const label = params.get("windowLabel") ?? "main";
            return await invokeCommand<number>("get_instance_number", { label });
        },

        setJsDragActive: async (active: boolean) => {
            await invokeCommand("set_js_drag_active", { active });
        },
    } satisfies Partial<AppApi>;
}

/** Workspaces and tabs, window init status, logging and screenshots. */
function appStateApi() {
    return {
        // --- Workspace & Tabs ---
        createWorkspace: () => {
            invokeCommand("create_workspace").catch(console.error);
        },
        switchWorkspace: (workspaceId: string) => {
            invokeCommand("switch_workspace", { workspaceId }).catch(console.error);
        },
        deleteWorkspace: (workspaceId: string) => {
            invokeCommand("delete_workspace", { workspaceId }).catch(console.error);
        },
        setActiveTab: (tabId: string) => {
            invokeCommand("set_active_tab", { tabId }).catch(console.error);
        },
        createTab: () => {
            invokeCommand("create_tab").catch(console.error);
        },
        closeTab: (workspaceId: string, tabId: string) => {
            invokeCommand("close_tab", { workspaceId, tabId }).catch(console.error);
        },

        // --- Init ---
        setWindowInitStatus: (status: "ready" | "wave-ready" | "revealed" | "snapshot-shown") => {
            const label = new URLSearchParams(window.location.search).get("windowLabel") ?? "main";
            invokeCommand("set_window_init_status", { status, label }).catch(console.error);
        },

        // --- Logging ---
        sendLog: (log: string) => {
            invokeCommand("fe_log", { msg: log }).catch(() => {});
        },
        sendLogStructured: (level: string, module: string, message: string, data: Record<string, any> | null) => {
            invokeCommand("fe_log_structured", { level, module, message, data }).catch(() => {});
        },

        // --- Screenshot ---
        captureScreenshot: async (_rect: { x: number; y: number; width: number; height: number }): Promise<string> => {
            return "";
        },
    } satisfies Partial<AppApi>;
}

/** Provider auth and CLI login, and the generic event listener. */
function providerApi() {
    return {
        // --- Provider Commands ---
        setProviderAuth: async (provider: string, token: string) => {
            await invokeCommand("set_provider_auth", { provider, token });
        },
        runCliLogin: async (
            cliPath: string,
            loginArgs: string[],
            authEnv: Record<string, string>,
            requiresTty?: boolean,
            authConfigDirEnvVar?: string,
            loginId?: string,
        ) => {
            const result = await invokeCommand<{ auth_url: string | null } | string | null>("run_cli_login", {
                loginId,
                cliPath,
                loginArgs,
                authEnv,
                requiresTty: requiresTty ?? false,
                authConfigDirEnvVar,
            });
            // Backend now returns { auth_url } — extract for callers expecting just a URL
            if (result && typeof result === "object" && "auth_url" in result) {
                return result.auth_url;
            }
            return result as string | null;
        },
        cancelCliLogin: async (loginId?: string) => {
            await invokeCommand("cancel_cli_login", { loginId });
        },
        // Whether a runCliLogin child is still alive host-side. The child-exit
        // half of the in-app login session's completion check
        // (SPEC_INAPP_CLAUDE_OAUTH_LOGIN_2026_08_03.md §3.1) — see
        // cli_login.rs's get_cli_login_status doc for why credential probing
        // alone isn't enough (present-but-expired tokens false-positive it).
        getCliLoginStatus: async () => {
            return await invokeCommand<{ active: boolean; credential_changed: boolean; generation: number }>("get_cli_login_status");
        },

        listen: <T = any>(event: string, callback: (payload: T) => void) => listenEvent<T>(event, callback),
    } satisfies Partial<AppApi>;
}

/** Cross-window drag, tear-off and tab drag tracking. */
function crossWindowDragApi() {
    return {
        // --- Cross-window drag ---
        startCrossDrag: async (
            dragType: "pane" | "tab",
            sourceWindow: string,
            sourceWorkspaceId: string,
            sourceTabId: string,
            payload: { blockId?: string; tabId?: string }
        ) => {
            return await invokeCommand<string>("start_cross_drag", {
                dragType, sourceWindow, sourceWorkspaceId, sourceTabId, payload,
            });
        },
        updateCrossDrag: async (dragId: string, screenX: number, screenY: number) => {
            return await invokeCommand<string | null>("update_cross_drag", { dragId, screenX, screenY });
        },
        completeCrossDrag: async (
            dragId: string,
            targetWindow: string | null,
            screenX: number,
            screenY: number
        ) => {
            await invokeCommand("complete_cross_drag", { dragId, targetWindow, screenX, screenY });
        },
        cancelCrossDrag: async (dragId: string) => {
            await invokeCommand("cancel_cross_drag", { dragId });
        },
        claimCrossDragTarget: async (windowLabel: string) => {
            await invokeCommand("claim_cross_drag_target", { windowLabel });
        },
        openWindowAtPosition: async (
            screenX: number,
            screenY: number,
            workspaceId?: string,
            width?: number,
            height?: number,
            tabAnchorX?: number,
            tabAnchorY?: number,
        ) => {
            return await invokeCommand<string>("open_window_at_position", {
                screenX,
                screenY,
                workspaceId: workspaceId ?? "",
                width,
                height,
                tabAnchorX,
                tabAnchorY,
            });
        },
        tearOffPoolPromote: async (
            workspaceId: string,
            screenX: number,
            screenY: number,
            width?: number,
            height?: number,
            tabAnchorX?: number,
            tabAnchorY?: number,
            snapshot?: string,
        ) => {
            return await invokeCommand<string>("tear_off_pool_promote", {
                workspaceId,
                screenX,
                screenY,
                width,
                height,
                tabAnchorX,
                tabAnchorY,
                snapshot,
            });
        },
        tearOffSCMoveHandshake: async (args) => {
            return await invokeCommand<{ handshakeMs: number; totalMs: number }>(
                "tear_off_sc_move_handshake",
                args,
            );
        },
        hideFloater: async (label: string) => {
            await invokeCommand("hide_floater", { label });
        },
        showFloater: async (label: string) => {
            await invokeCommand("hide_floater", { label, show: true });
        },
        closeWindowByLabel: async (label: string) => {
            await closeSettled("close_window_by_label", label);
        },
        startTabDragTracking: async (args) => {
            await invokeCommand("start_tab_drag_tracking", args);
        },
        stopTabDragTracking: async () => {
            await invokeCommand("stop_tab_drag_tracking");
        },
        answerTabDrop: async (tabId, taken) => {
            return await invokeCommand<boolean>("answer_tab_drop", { tabId, taken });
        },
        tabDropTaken: async (tabId) => {
            return await invokeCommand<boolean>("tab_drop_taken", { tabId });
        },
    } satisfies Partial<AppApi>;
}

/** The picture of a dragged window tab or pane that the cursor carries (Windows; drag/live-follow.ts). */
function liveFollowApi() {
    return {
        liveFollowBegin: async (args) => {
            await invokeCommand("live_follow_begin", args);
        },
        liveFollowEnd: async () => {
            await invokeCommand("live_follow_end");
        },
        liveFollowResize: async (args) => {
            await invokeCommand("live_follow_resize", args);
        },
        liveFollowCapture: (args) => invokeCommand<{ staged: boolean }>("live_follow_capture", args),
        liveFollowQuiet: async (args) => {
            await invokeCommand("live_follow_quiet", args);
        },
        liveFollowFade: async (args) => {
            await invokeCommand("live_follow_fade", args);
        },
    } satisfies Partial<AppApi>;
}

/** Drag cursor helpers and window-system queries. */
function dragHelperApi() {
    return {
        // --- Drag cursor & helpers ---
        setDragCursor: async () => {
            await invokeCommand("set_drag_cursor");
        },
        restoreDragCursor: async () => {
            await invokeCommand("restore_drag_cursor");
        },
        releaseDragCapture: async () => {
            await invokeCommand("release_drag_capture");
        },
        getMouseButtonState: async () => {
            return await invokeCommand<boolean>("get_mouse_button_state");
        },
        getWindowSystem: async () => {
            return await invokeCommand<"wayland" | "x11" | "windows" | "macos">("get_window_system");
        },
        getWindowButtonLayout: async () => {
            return await invokeCommand<string | null>("get_window_button_layout");
        },
    } satisfies Partial<AppApi>;
}

/**
 * Build the AppApi-compatible shim backed by CEF IPC.
 */
/**
 * Close a window with `command`. Whichever page asks, what that window's panes hold as "Queued" is dealt with first
 * (window/held-before-close.ts): a window closed from elsewhere gets no say of its own.
 */
async function closeSettled(command: string, label: string): Promise<void> {
    let stays = () => {};
    try {
        const { settleBeforeClosing } = await import("@/app/window/held-before-close");
        stays = await settleBeforeClosing(label, new URLSearchParams(window.location.search).get("windowLabel") ?? "main");
    } catch (e) {
        console.warn("[cef-api] couldn't settle a window's held messages; closing it", e);
    }
    try {
        await invokeCommand(command, { label });
    } catch (e) {
        stays();
        throw e;
    }
}

export function buildCefApi(): AppApi {
    if (!cachedValues) {
        throw new Error("initCefApi() must be called before buildCefApi()");
    }

    const api: AppApi = {
        ...cefHostApi(),
        ...cachedValueApi(),
        ...menuAndNavigationApi(),
        ...fileApi(),
        ...windowEventApi(),
        ...windowLifecycleApi(),
        ...windowQueryApi(),
        ...appStateApi(),
        ...providerApi(),
        ...crossWindowDragApi(),
        ...liveFollowApi(),
        ...dragHelperApi(),
    };

    return api;
}

/**
 * Detect whether we're running inside a CEF host.
 *
 * Checks, in order: the `ipc_port` URL param (present only on first load),
 * the injected window global, then a sticky `sessionStorage` flag.
 *
 * The sessionStorage flag closes the #52 reload lock-out: `setupCefApi`
 * strips `ipc_port`/`ipc_token` from the URL after first read (token-leak
 * fix), so after ANY reload (Vite HMR, WebGL context-loss reload, bridge
 * auto-recover) neither the URL param nor the not-yet-re-injected global is
 * present — plain `isCef()` would return false and `setupCefApi` would bail
 * BEFORE `waitForIpcCreds`, so the host's `on_load_end` re-injection is
 * never awaited and `window.api` never rebuilds. Remembering "we are CEF"
 * in sessionStorage (set the moment we first see `ipc_port`) survives the
 * strip and any `history.replaceState` (e.g. pool promote), and is
 * per-browsing-context so it never leaks between windows or to a plain
 * browser tab (which never sees `ipc_port`).
 */
export function isCef(): boolean {
    if (new URLSearchParams(window.location.search).has("ipc_port")) {
        try { sessionStorage.setItem("amux:isCef", "1"); } catch { /* storage disabled */ }
        return true;
    }
    if (typeof window.__AGENTMUX_IPC_PORT__ !== "undefined") {
        return true;
    }
    try { return sessionStorage.getItem("amux:isCef") === "1"; } catch { return false; }
}
