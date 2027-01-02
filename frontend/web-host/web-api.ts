// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// AppApi for AgentMux in a browser tab: the web host. A browser has none of
// the desktop host's capabilities (HostCaps all off), so the UI hides what
// needs them; what remains maps onto browser APIs. srv is reached on the
// page's own origin, through a proxy that adds srv's key, so the page holds none.
// `satisfies AppApi` at the end of buildWebApi: a member added to AppApi fails
// the type check here until this host answers it.

import { jsContextMenuApi } from "@/app/host/js-context-menu";
import { NO_HOST_CAPS } from "@/util/host-caps";

const notInBrowser = (what: string) => () => Promise.reject(new Error(`${what} isn't available in the browser`));
const resolved =
    <T>(value: T) =>
    () =>
        Promise.resolve(value);
const noop = (): void => {};

/** The OS the browser runs on, as `process.platform` names it. */
function browserPlatform(): NodeJS.Platform {
    const ua = navigator.userAgent;
    if (/Windows/i.test(ua)) return "win32";
    if (/Mac OS X|Macintosh|iPhone|iPad/i.test(ua)) return "darwin";
    return "linux";
}

/** The keys of `T` that are not optional: the ones every host answers. */
type RequiredKeys<T> = { [K in keyof T]-?: object extends Pick<T, K> ? never : K }[keyof T];

/**
 * A host sub-API none of whose capabilities the browser has: each required
 * member refuses its call (the UI doesn't make them, its capability checks
 * hide the UI). The optional members are left out, so the UI's "does this host
 * have it" checks (`typeof api.decideDesktop === "function"`) find none.
 * `required` names exactly `T`'s required members: a member added to `T` fails
 * the type check until it is listed.
 */
function unavailableHostApi<T extends object>(name: string, required: Record<RequiredKeys<T>, true>): T {
    return Object.fromEntries(Object.keys(required).map((key) => [key, notInBrowser(`${name}.${key}`)])) as T;
}

const refused = <K extends string>(...keys: K[]) => Object.fromEntries(keys.map((k) => [k, true])) as Record<K, true>;

let lastPointer = { x: 0, y: 0 };

/** `url`, if it's http or https; anything else (javascript:, file:, …) throws rather than opens. */
function webUrl(url: string): string {
    const u = new URL(url);
    if (u.protocol !== "https:" && u.protocol !== "http:") throw new Error(`not a web address: ${u.protocol}`);
    return u.href;
}

/** The page a reserved login window shows until its URL arrives (public/login-wait.html). */
const LOGIN_WAIT_PAGE = "/login-wait.html";
/** How long the waiting page has to say it is up before a window with no handle is taken to be blocked. */
const PAGE_UP_MS = 5000;

/**
 * A provider login's window, opened during the click that started the login
 * (app/view/agent/flows/login-window.ts): its URL comes seconds later, and a
 * browser blocks a window opened then. It opens the waiting page, which asks
 * for nothing but the URL: this page tells it over a BroadcastChannel (same
 * origin only), so it does not need the handle `window.open` returns. A host
 * that gives a page none (a pane of AgentMux's own Browser) still opens the
 * tab, and an empty window there would stay blank for good. The waiting page
 * cuts itself off from this page (no opener, no referrer) and accepts only
 * http(s). Null when the browser can't do it; `navigate` fails when the
 * browser blocked the window (no handle, and no word from the page in
 * `PAGE_UP_MS`), so the login then points at its link instead.
 */
function reserveExternalWindow(): ExternalWindow | null {
    if (typeof BroadcastChannel === "undefined") return null;
    const id = `${Date.now().toString(36)}${Math.random().toString(36).slice(2)}`;
    const channel = new BroadcastChannel(`agentmux-login-window-${id}`);
    const w = window.open(`${LOGIN_WAIT_PAGE}?c=${id}`, "_blank");
    const openedAt = Date.now();
    let ready = false;
    let waiting: string | null = null;
    let shown: (() => void) | null = null;
    const finish = () => setTimeout(() => channel.close(), 1000);
    const go = (href: string) => {
        channel.postMessage({ type: "go", url: href });
        finish();
    };
    channel.onmessage = (e: MessageEvent) => {
        if (e.data?.type !== "ready") return;
        ready = true;
        if (waiting) go(waiting);
        shown?.();
    };
    return {
        navigate(url) {
            const href = webUrl(url);
            if (ready) return go(href);
            // The page has not said it is up: it may still be loading.
            waiting = href;
            if (w) return;
            // With no handle, only the page's word says it opened. None in all this time: the browser blocked it.
            return new Promise<void>((resolve, reject) => {
                const give = setTimeout(
                    () => {
                        channel.close();
                        reject(new Error("the sign-in window did not open"));
                    },
                    Math.max(0, openedAt + PAGE_UP_MS - Date.now()),
                );
                shown = () => {
                    clearTimeout(give);
                    resolve();
                };
            });
        },
        close() {
            channel.postMessage({ type: "close" });
            try {
                w?.close();
            } catch {
                // Already gone.
            }
            finish();
        },
    };
}

/** Desktop-only capabilities: refused or absent. */
function desktopOnlyApi() {
    return {
        getHostCaps: () => NO_HOST_CAPS,
        getAutostartStatus: notInBrowser("Start at login"),
        openLoginItems: notInBrowser("Login Items"),
        openSettingsFileInEditor: notInBrowser("Opening the settings file"),
        ensureSettingsFile: notInBrowser("The settings file"),
        browserPanes: {
            ...unavailableHostApi<Omit<BrowserPaneHostApi, "mediaCaptures" | "mediaQuestions">>(
                "browserPanes",
                refused(
                    "create",
                    "resize",
                    "setRects",
                    "close",
                    "navigate",
                    "showPopup",
                    "closePopup",
                    "takeBackPopup",
                    "goBack",
                    "goForward",
                    "reload",
                    "stop",
                    "find",
                    "stopFind",
                    "cancelDownload",
                    "startDownload",
                    "focus",
                    "cut",
                    "copy",
                    "paste",
                    "print",
                    "viewSource",
                    "inspectElement",
                    "screenshot",
                    "authSubmit",
                    "authCancel",
                    "authSave",
                    "setOverlayClip",
                    "respondMediaPermission",
                    "revokeMedia"
                )
            ),
            // The window asks as it loads. No pane's page runs in a browser window, so none asks or captures.
            mediaQuestions: async () => [],
            mediaCaptures: async () => [],
        },
        windows: unavailableHostApi<WindowHostApi>(
            "windows",
            refused(
                "startDrag",
                "maximize",
                "getPosition",
                "setPosition",
                "getRect",
                "setRect",
                "getCursorScreenPoint",
                "getPaneDebugState",
                "captureViewport",
                "keepViewport",
                "nativePictureProbe",
                "cutKeptViewport",
                "recycleBegin",
                "recycleDeclined",
                "recycleCancel",
                "takeReloadSnapshot",
                "openFloatingPane",
                "wantPaneSpare",
                "isMaximized",
                "toggleFloatingMaximize",
                "setFloatingAlwaysOnTop",
                "setModalOpen",
                "setTabAreas",
                "getFloatingRedockTarget",
                "updateFloatingRedockHover",
                "clearFloatingRedockHover",
                "setFloatingRedockTarget",
                "setFloaterFade",
                "poolWindowReady",
                "panePoolWindowReady",
                "resolveWindowAtCursor"
            )
        ),
        approvals: {
            ...unavailableHostApi<ApprovalHostApi>(
                "approvals",
                refused("decideCredential", "decideSsh", "decideBrowserAttention", "decideWidget", "decidePack", "removePack")
            ),
            // The version panel's buttons and the answer to an agent's upgrade request. A browser has no host to relay
            // them, so they are the person's own requests from this signed-in tab (a route only that session opens).
            appUpdate: (action, now) => personRequest("/api/v1/person/app_update", { action, now: now ?? false }),
            lanPairing: (args) => personRequest("/api/v1/person/lan_pairing", args),
            // A page with no host cannot open the Vault pane; the DeepSeek key's request can still be answered, by a
            // command srv takes only from the person's own window, which creates that one entry and nothing else.
            vaultKey: (args) => deepSeekKeyCommand(args),
            decideUpgrade: async (id, version, accept) => {
                await personRequest("/api/v1/person/upgrade_request", { id, version, accept });
            },
        },
    } satisfies Partial<AppApi>;
}

/** `vault.deepseek_key` over the page's own connection, held until that connection is proven to be the person's. The
 * app's modules are loaded when first asked for: this file runs before they do. */
async function deepSeekKeyCommand(args: Parameters<NonNullable<ApprovalHostApi["vaultKey"]>>[0]) {
    const [{ RpcApi }, { TabRpcClient }] = await Promise.all([import("@/app/store/rpc-api"), import("@/app/store/rpc-util")]);
    const answer = await RpcApi.VaultDeepSeekKeyCommand(TabRpcClient, { ...args, op: args.op ?? "save" });
    return answer;
}

/**
 * A request only the person's own signed-in tab may make (srv's `PersonSession` routes): the tab's token goes in the header and
 * the session cookie with the request, and the browser itself adds the word that it is this page asking. srv answers
 * `{ ok, data }` or `{ ok: false, error }`; the data is returned and an error thrown with srv's own words.
 */
async function personRequest(path: string, body: unknown): Promise<unknown> {
    let token = "";
    try {
        token = window.sessionStorage.getItem("amx-session") ?? "";
    } catch {
        // No tab storage: the request goes without a token and srv refuses it.
    }
    const resp = await fetch(path, {
        method: "POST",
        headers: { "Content-Type": "application/json", "X-AM-Session": token },
        body: JSON.stringify(body),
        credentials: "same-origin",
    });
    const answer = (await resp.json().catch(() => ({}))) as { ok?: boolean; data?: unknown; error?: unknown };
    if (!resp.ok || answer.ok === false) {
        throw new Error(typeof answer.error === "string" && answer.error ? answer.error : "srv did not accept the request");
    }
    return answer.data;
}

/** Links, the clipboard and dropped files. */
function linkAndClipboardApi() {
    return {
        openExternalChecked: async (url) => {
            window.open(webUrl(url), "_blank", "noopener,noreferrer");
        },
        openExternal: (url) => {
            // Fire-and-forget: a non-web address (a `vscode://` file link, say)
            // means nothing to this browser, so it's logged, not opened.
            try {
                window.open(webUrl(url), "_blank", "noopener,noreferrer");
            } catch (e) {
                console.warn(`[web-api] not opening ${String(e)}`);
            }
        },
        reserveExternalWindow,
        readClipboardText: () => navigator.clipboard.readText(),
        readClipboardAttachments: async () => ({ text: await navigator.clipboard.readText(), paths: [] }),
        writeClipboardText: (text) => navigator.clipboard.writeText(text),
        consumeDroppedFilePaths: resolved([]),
        peekDroppedFilePaths: resolved([]),
        copyFileToDir: notInBrowser("Copying a dropped file"),
        openDataDirInFileManager: notInBrowser("Opening the data folder"),
        getHostInfo: resolved({}),
        setTaskbarAttention: resolved(undefined),
        takeBackgroundAudit: resolved(null),
        reclaimWindowFocus: resolved(undefined),
        inputOwnerState: resolved(null),
    } satisfies Partial<AppApi>;
}

/**
 * Notifications through the browser: srv decides what is worth one, the desktop's launcher shows them, and here the
 * tab does. A phone's browser shows them only from a service worker, which this page has none of; and a page that is
 * not a secure context (plain http) is answered "denied", which no setting of the person's changes.
 */
function systemNotificationsApi(): SystemNotificationsHostApi {
    const shown = new Map<string, Notification>();
    const able = () =>
        typeof Notification === "function" && window.isSecureContext !== false && !/Android|iPhone|iPad/i.test(navigator.userAgent);
    const state = (): SystemNotificationsState => (able() ? Notification.permission : "unsupported");
    return {
        state,
        request: async () => (able() ? Notification.requestPermission() : "unsupported"),
        show({ tag, title, body }, onClick) {
            if (state() !== "granted") return;
            const notification = new Notification(title, { tag, body });
            notification.onclick = () => {
                window.focus();
                notification.close();
                onClick();
            };
            shown.set(tag, notification);
        },
        close(tag) {
            shown.get(tag)?.close();
            shown.delete(tag);
        },
    };
}

/** Who and where this host is, with no srv key. */
function identityAndEnvApi(platform: NodeJS.Platform) {
    return {
        // The proxy in front of srv adds the key; the page never holds it.
        getAuthKey: () => "",
        // The tab's session, set by srv's sign-in page after the person confirmed it in the terminal.
        // `sessionStorage` is per tab and per origin (port included); a hosted page has none.
        getSessionToken: () => {
            try {
                return window.sessionStorage.getItem("amx-session") ?? undefined;
            } catch {
                return undefined;
            }
        },
        signOutThisBrowser: async () => {
            const token = window.sessionStorage.getItem("amx-session") ?? "";
            // The cookie goes with the request; srv ends this session only and tells the browser to drop it.
            const resp = await fetch("/auth/signout", { method: "POST", headers: { "X-AM-Session": token }, credentials: "same-origin" });
            if (!resp.ok) throw new Error("this browser's sign-in was not ended: srv did not accept the request");
            try {
                window.sessionStorage.removeItem("amx-session");
            } catch {
                // The session is already ended on srv's side; the token is no use without it.
            }
            window.location.replace("/auth/enter");
        },
        signOutEverywhere: async () => {
            const token = window.sessionStorage.getItem("amx-session") ?? "";
            // Every browser signed in to this srv ends, this one too, and srv forgets them across a restart as well.
            const resp = await fetch("/auth/signout-all", { method: "POST", headers: { "X-AM-Session": token }, credentials: "same-origin" });
            if (!resp.ok) throw new Error("the browsers' sign-ins were not ended: srv did not accept the request");
            try {
                window.sessionStorage.removeItem("amx-session");
            } catch {
                // The session is already ended on srv's side; the token is no use without it.
            }
            window.location.replace("/auth/enter");
        },
        reloadWindow: () => window.location.reload(),
        getIsDev: () => false,
        getCursorPoint: () => lastPointer,
        getPlatform: () => platform,
        getEnv: () => "",
        getAboutModalDetails: () => ({ version: __AGENTMUX_VERSION__, buildTime: 0, platform }),
        getBackendInfo: async () => ({ version: __AGENTMUX_VERSION__ }),
        restartBackend: notInBrowser("Restarting the backend"),
        getHealthSignals: resolved([]),
        getZoomFactor: () => 1,
    } satisfies Partial<AppApi>;
}

/** Host hooks the UI calls that a tab has nothing to do for: menus, zoom, updates. */
function uiHooksApi() {
    return {
        ...jsContextMenuApi(),
        onNavigate: noop,
        onIframeNavigate: noop,
        downloadFile: noop,
        onFullScreenChange: noop,
        onZoomFactorChange: noop,
        setZoomFactor: noop,
        onUpdaterStatusChange: noop,
        getUpdaterStatus: () => "up-to-date",
        getUpdaterVersion: () => null,
        getUpdaterChannel: () => "",
        installAppUpdate: noop,
        updateWindowControlsOverlay: noop,
    } satisfies Partial<AppApi>;
}

/** One window: the tab. */
function windowApi() {
    return {
        openNewWindow: notInBrowser("A new window"),
        openNewWindowWithView: notInBrowser("A new window"),
        openRestoredWindow: notInBrowser("A new window"),
        openWorkspaceInNewWindow: notInBrowser("A new window"),
        closeWindow: async () => window.close(),
        // A tab gets no OS close request to hold back.
        closeRequestSeen: resolved(undefined),
        minimizeWindow: noop,
        maximizeWindow: noop,
        toggleDevtools: noop,
        inspectElementAt: noop,
        setWindowOpacity: resolved(undefined),
        getWindowLabel: resolved("main"),
        isMainWindow: resolved(true),
        registerBackendWindow: noop,
        listWindows: resolved(["main"]),
        listWindowInstances: resolved([{ label: "main", windowId: null }]),
        getDoubleClickTime: resolved(500),
        focusWindow: resolved(undefined),
        getInstanceNumber: resolved(1),
        createWorkspace: noop,
        switchWorkspace: noop,
        deleteWorkspace: noop,
        setActiveTab: noop,
        createTab: noop,
        closeTab: noop,
        setWindowInitStatus: noop,
    } satisfies Partial<AppApi>;
}

/** Logging, native dialogs and a few host actions. */
function logAndDialogApi() {
    return {
        sendLog: (log) => console.debug("[agentmux]", log),
        sendLogStructured: (level, module, message, data) =>
            console.debug(`[agentmux] ${level} ${module}: ${message}`, data ?? ""),
        onQuicklook: noop,
        revealInFileExplorer: notInBrowser("Showing a file in its folder"),
        // A browser tab has no window of another program to let forward.
        allowForeground: resolved(undefined),
        showOpenFileDialog: resolved(null),
        showOpenBundleDialog: resolved(null),
        showOpenFolderDialog: resolved(null),
        showSaveFileDialog: resolved(null),
        showExportWorkspaceDialog: resolved(null),
        showImportWorkspaceDialog: resolved(null),
        captureScreenshot: notInBrowser("A screenshot"),
        openAgent: notInBrowser("Opening an agent from the host"),
    } satisfies Partial<AppApi>;
}

/** Provider sign-in and the host event channel. */
function loginApi() {
    return {
        // Provider sign-in runs through srv (docs/specs/SPEC_PROVIDER_LOGIN_THROUGH_SRV_2026_10_09.md);
        // the host-side login commands don't exist here.
        setProviderAuth: notInBrowser("Host sign-in"),
        runCliLogin: notInBrowser("Host sign-in"),
        cancelCliLogin: resolved(undefined),
        getCliLoginStatus: resolved({ active: false, credential_changed: false, generation: 0 }),

        // No host events.
        listen: async () => noop,
    } satisfies Partial<AppApi>;
}

/** Dragging between windows, and the cursor and keys that follow it. */
function dragApi() {
    return {
        startCrossDrag: notInBrowser("Dragging between windows"),
        updateCrossDrag: resolved(null),
        completeCrossDrag: resolved(undefined),
        cancelCrossDrag: resolved(undefined),
        openWindowAtPosition: notInBrowser("A new window"),
        tearOffPoolPromote: notInBrowser("Tear-off"),
        tearOffSCMoveHandshake: notInBrowser("Tear-off"),
        closeWindowByLabel: resolved(undefined),
        hideFloater: resolved(undefined),
        showFloater: resolved(undefined),
        startTabDragTracking: resolved(undefined),
        stopTabDragTracking: resolved(undefined),
        setDragCursor: resolved(undefined),
        restoreDragCursor: resolved(undefined),
        releaseDragCapture: resolved(undefined),
        getMouseButtonState: resolved(false),
        // Refused, which window-system.ts reads as "not native Wayland".
        getWindowSystem: notInBrowser("The window system"),
        setJsDragActive: resolved(undefined),
        // No window picture follows the cursor in a tab, and a browser has no host keys to forward.
        liveFollowBegin: resolved(undefined),
        liveFollowEnd: resolved(undefined),
        liveFollowResize: resolved(undefined),
        liveFollowCapture: resolved({ staged: false }),
        liveFollowQuiet: resolved(undefined),
        liveFollowFade: resolved(undefined),
        setHostKeys: noop,
        setMenuKeys: noop,
    } satisfies Partial<AppApi>;
}

export function buildWebApi(options: { streamedBrowserPane?: boolean } = {}): AppApi {
    window.addEventListener("pointermove", (e) => (lastPointer = { x: e.screenX, y: e.screenY }), { passive: true });
    const platform = browserPlatform();

    return {
        ...desktopOnlyApi(),
        // The one capability a server can give a browser tab: Browser panes whose page runs on the server.
        getHostCaps: () => ({ ...NO_HOST_CAPS, streamedBrowserPane: options.streamedBrowserPane === true }),
        ...linkAndClipboardApi(),
        ...identityAndEnvApi(platform),
        ...uiHooksApi(),
        ...windowApi(),
        ...logAndDialogApi(),
        ...loginApi(),
        ...dragApi(),
        systemNotifications: systemNotificationsApi(),
    } satisfies AppApi;
}
