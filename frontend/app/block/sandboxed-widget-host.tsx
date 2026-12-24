// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The pane host for a sandboxed widget
 * (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6).
 *
 * The widget's entry document runs in an `<iframe>` with an opaque origin
 * (`sandbox` without `allow-same-origin`), served by srv from the approved
 * package only (`/agentmux/widget-files/…`, under a CSP that allows no
 * network). It reaches AgentMux through one MessagePort, handed over after
 * its first `load`; a second `load` means it navigated away, and the port is
 * closed at once. Every request is checked here against the package's
 * granted permissions (and again by srv for what reaches srv).
 */

import { createEffect, createRoot, createSignal, on, onCleanup, Show, type Accessor } from "solid-js";
import type { PaneTabVisibility } from "@/app/block/pane-tab-visibility";
import { getPaneScope } from "@/app/backdrop/scope";
import { themeForSurface } from "@/app/store/surface-theme";
import { Button } from "@/app/element/ui";
import { createBlockSplitHorizontally, createBlockSplitVertically } from "@/app/store/block-layout-actions";
import { pushNotification } from "@/app/store/flash-notifications";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { WidgetPackageInfo, WidgetPaneInfo } from "@/app/store/rpc-api/widgets";
import { getHostName } from "@/app/store/misc-utils";
import { UI_VERSION } from "@/app/store/srv-info";
import { addWidgetAsPaneTab } from "@/layout/index";
import { getLayoutModelForStaticTab } from "@/layout/lib/layoutModelHooks";
import { writeText } from "@/util/clipboard";
import { getWebServerEndpoint } from "@/util/endpoints";
import type { PaneTabHostContext, PaneTabInstance, PaneTabManifest } from "@/app/store/pane-tab-registry";
import { BridgeError, bridgeErrorOf, bridgeTheme, ERR, handleBridgeRequest, type BridgeHost, type BridgeState } from "./widget-bridge";
import { setStatusLook, type CommandSource } from "./widget-panes";
import { WIDGET_FRAME_SANDBOX } from "./widget-sandbox";

import "./sandboxed-widget.scss";
import { t } from "@/app/i18n/i18n";

const PROTOCOL = 1;
const HELLO_TIMEOUT_MS = 10_000;
const MAX_IN_FLIGHT = 64;
/** Commands kept for a pane that hasn't connected yet. */
const MAX_PENDING_COMMANDS = 20;
/** How long a closing pane's widget has to save in its `dispose` handler: its frame, port and srv session stay this long. */
const DISPOSE_GRACE_MS = 1000;

export function makeSandboxedPaneManifest(pkg: WidgetPackageInfo, pane: WidgetPaneInfo): PaneTabManifest {
    return {
        apiVersion: 1,
        view: pane.view,
        label: pane.label,
        icon: pane.icon,
        singleton: pane.singleton,
        defaultHue: pkg.default_hue ?? undefined,
        capabilities: { noPadding: true },
        create: (ctx) => createSandboxedInstance(pkg, pane, ctx),
    };
}

/**
 * Calls `send(theme)` once the app's theme has settled after its paint (never in the click that asked for it: the
 * theme's JS consumers follow the settled theme, SPEC_INSTANT_THEME_SWITCH_2026_12_10 §4.4), and when the pane's
 * backdrop does (set, changed, cleared, or re-derived for a new app theme), once the frame has the new properties.
 * Only while the pane is on screen (§4.5): a hidden widget holds no subscription to the settled theme, and is sent
 * the current theme when its pane is shown. Returns the stop.
 */
function followTheme(blockId: string, visibility: Accessor<PaneTabVisibility>, send: (theme: string) => void): () => void {
    return createRoot((dispose) => {
        const theme = themeForSurface(visibility);
        let pending: ReturnType<typeof setTimeout> | undefined;
        let lastTheme = theme();
        let lastScope: unknown = getPaneScope(blockId)();
        // Coalesce a settle and the backdrop re-derivation it triggers into one message, read after they land. A show
        // with nothing changed sends nothing: the widget's theme changes once per theme (or backdrop) change.
        const schedule = () => {
            if (pending !== undefined) return;
            pending = setTimeout(() => {
                pending = undefined;
                if (visibility() !== "active") return;
                const nextTheme = theme();
                const nextScope = getPaneScope(blockId)();
                if (nextTheme === lastTheme && nextScope === lastScope) return;
                lastTheme = nextTheme;
                lastScope = nextScope;
                send(nextTheme);
            }, 0);
        };
        createEffect(on([visibility, theme, getPaneScope(blockId)], () => schedule(), { defer: true }));
        return () => {
            if (pending !== undefined) clearTimeout(pending);
            dispose();
        };
    });
}

/** Where the frames of closing panes wait: outside every pane, unseen. */
let closingFrames: HTMLDivElement | null = null;

/**
 * Takes a closing widget's frame out of its pane and keeps it running: `moveBefore` moves a frame without reloading it.
 * False where that can't be done (no `moveBefore`, or the frame has left the document).
 */
function parkFrame(el: HTMLIFrameElement): boolean {
    if (closingFrames && el.parentNode === closingFrames) return true;
    if (!el.isConnected) return false;
    if (!closingFrames?.isConnected) {
        closingFrames = document.createElement("div");
        closingFrames.hidden = true;
        document.body.appendChild(closingFrames);
    }
    const holder = closingFrames as HTMLDivElement & { moveBefore?: (node: Node, child: Node | null) => void };
    if (!holder.moveBefore) return false;
    holder.moveBefore(el, null);
    // A view that unmounts to mount again is never disposed: its old frame still goes.
    setTimeout(() => el.remove(), 2 * DISPOSE_GRACE_MS);
    return true;
}

/**
 * Closes a widget's pane: the widget may save as it closes, so its frame leaves the pane alive, `tell` sends it
 * `dispose`, and `end` (the port and the srv session) runs only after the grace.
 */
function closeWithGrace(frame: HTMLIFrameElement | null, ready: boolean, tell: () => void, end: () => void): void {
    if (frame && !(ready && parkFrame(frame))) frame.remove();
    tell();
    setTimeout(() => {
        end();
        frame?.remove();
    }, DISPOSE_GRACE_MS);
}

/** Frames that were taken out of the document and put back (a magnify or a move re-parents the pane): a browser reloads such a frame. */
const movedFrames = new WeakSet<HTMLIFrameElement>();
const watchedFrames = new Set<HTMLIFrameElement>();
let frameWatcher: MutationObserver | null = null;

/** Marks each watched frame that leaves the document (itself, or inside what was removed) until its next load. Returns the stop. */
function watchFrame(el: HTMLIFrameElement): () => void {
    watchedFrames.add(el);
    frameWatcher ??= new MutationObserver((records) => {
        for (const r of records)
            for (const n of r.removedNodes) for (const f of watchedFrames) if (n === f || (n instanceof Element && n.contains(f))) movedFrames.add(f);
    });
    frameWatcher.observe(document.documentElement, { childList: true, subtree: true });
    return () => {
        watchedFrames.delete(el);
        movedFrames.delete(el);
        if (watchedFrames.size === 0) {
            frameWatcher?.disconnect();
            frameWatcher = null;
        }
    };
}

/**
 * Calls `first` on a frame's first load, and again after a load that follows the frame being taken out of the document and
 * put back (a magnify or a move re-parents the pane, and the browser reloads the frame from the pane's own address: a quiet
 * restart on a new session). Any other later load is `again`: the widget has gone somewhere else, which stops it, so the port
 * is not handed to a page that is not its own. The pane's view mounting again builds a new frame, whose first load is `first`.
 */
function onFrameLoads(el: HTMLIFrameElement, first: () => void, again: () => void): void {
    let loads = 0;
    onCleanup(watchFrame(el));
    el.addEventListener("load", () => {
        loads++;
        // The marker is consumed on every load, the first included, so a move before the first load cannot excuse a later one.
        const moved = movedFrames.delete(el);
        if (loads === 1 || moved) first();
        else again();
    });
}

/**
 * The calls srv answers, on the pane's session with srv. The session is opened on the first such call; srv checks every
 * call against the package again. srv keeps sessions in memory, so after a restart the old one is gone: a new one goes
 * through the same package check, and the refused call, which never ran, is made once more.
 */
function widgetSession(pkg: WidgetPackageInfo, blockId: string): { srv: BridgeHost["srv"]; end: () => void } {
    let session: Promise<string> | null = null;
    const sessionToken = (): Promise<string> =>
        (session ??= RpcApi.WidgetsSessionCommand(TabRpcClient, { id: pkg.id, hash: pkg.hash, blockid: blockId })
            .then((r) => r.token)
            .catch((e) => {
                session = null;
                throw bridgeErrorOf(e);
            }));
    const srv: BridgeHost["srv"] = async (method, params) => {
        const call = async (token: Promise<string>) =>
            (await RpcApi.WidgetsCallCommand(TabRpcClient, { token: await token, method, params })).result;
        const used = sessionToken();
        try {
            return await call(used);
        } catch (e) {
            const error = bridgeErrorOf(e);
            if (!error.message.includes("session ended")) throw error;
            if (session === used) session = null;
            try {
                return await call(sessionToken());
            } catch (again) {
                throw bridgeErrorOf(again);
            }
        }
    };
    const end = () => void session?.then((token) => RpcApi.WidgetsEndSessionCommand(TabRpcClient, { token })).catch(() => {});
    return { srv, end };
}

function createSandboxedInstance(pkg: WidgetPackageInfo, pane: WidgetPaneInfo, ctx: PaneTabHostContext): PaneTabInstance {
    const [title, setTitle] = createSignal<{ text: string; icon?: string } | null>(null);
    const [actions, setActions] = createSignal<{ id: string; icon: string; title: string }[]>([]);
    const [menu, setMenu] = createSignal<({ id: string; label: string; disabled?: boolean } | { separator: true })[]>([]);
    const [failure, setFailure] = createSignal<string | null>(null);
    // Bumped by Restart: a new frame, a new port, a fresh handshake.
    const [generation, setGeneration] = createSignal(0);

    let port: MessagePort | null = null;
    let iframe: HTMLIFrameElement | null = null;
    let disposed = false;
    // One per session: a request still running when the widget restarts
    // finishes against its own session's state and port, never the new one's.
    let state: BridgeState = { ready: false, inFlight: 0 };

    const notify = (method: string, params: unknown) => port?.postMessage({ jsonrpc: "2.0", method, params });

    // A command for a pane still starting (it was opened for the command) is
    // delivered right after its hello.
    const pendingCommands: { id: string; source: CommandSource }[] = [];
    const flushCommands = () => {
        if (!state.ready) return;
        for (const c of pendingCommands.splice(0)) notify("command", c);
    };

    const session = widgetSession(pkg, ctx.blockId);

    const host: BridgeHost = {
        pkg,
        pane,
        ctx,
        setTitle,
        setActions,
        setMenu,
        toast: (text, kind) =>
            pushNotification({
                icon: kind === "error" ? "fa-circle-exclamation" : kind === "warning" ? "fa-triangle-exclamation" : "fa-puzzle-piece",
                title: pkg.name,
                message: text,
                timestamp: new Date().toISOString(),
                type: kind === "error" ? "error" : kind === "warning" ? "warning" : "info",
                expiration: Date.now() + 6000,
            }),
        openUrl: async (url) => {
            await createBlockSplitHorizontally({ meta: { view: "browser", url } }, ctx.blockId, "after");
        },
        openPane: async (view, meta, split) => {
            const blockDef = { meta: { ...meta, view } };
            if (split === "tab") {
                const model = getLayoutModelForStaticTab();
                const nodeId = model.getNodeByBlockId(ctx.blockId)?.id;
                if (!nodeId) throw new Error("this widget's pane isn't in the layout");
                await addWidgetAsPaneTab(model, nodeId, blockDef);
                return "";
            }
            return split === "down"
                ? createBlockSplitVertically(blockDef, ctx.blockId, "after")
                : createBlockSplitHorizontally(blockDef, ctx.blockId, "after");
        },
        agentmuxVersion: () => UI_VERSION,
        hostName: () => getHostName(),
        themeScope: () => iframe?.closest("[data-backdrop]") ?? undefined,
        srv: session.srv,
        pickFiles: (accept, multiple) => pickFiles(accept, multiple),
        saveFile: (name, type, data) => saveFile(name, type, data),
        writeClipboard: (text) => writeText(text),
        setStatusItem: (id, look) => setStatusLook(pkg.id, id, ctx.blockId, look),
    };

    const closePort = () => {
        port?.close();
        port = null;
        state.ready = false;
        state = { ready: false, inFlight: 0 };
    };

    // Stopping removes the frame (it unmounts with the failure shown).
    const stop = (reason: string) => {
        closePort();
        setFailure(reason);
    };

    const restart = () => {
        closePort();
        setFailure(null);
        setGeneration((g) => g + 1);
    };

    // A new session on the frame that just loaded: a previous frame's port and state are closed first.
    const connect = () => {
        closePort();
        const started = generation();
        const channel = new MessageChannel();
        const own = channel.port1;
        const session = state;
        port = own;
        own.onmessage = async (ev) => {
            const msg = ev.data;
            if (!msg || msg.jsonrpc !== "2.0" || msg.id == null || typeof msg.method !== "string") return;
            if (session.inFlight >= MAX_IN_FLIGHT) {
                own.postMessage({ jsonrpc: "2.0", id: msg.id, error: { code: 1002, message: "too many requests in flight", data: { limit: "inFlight" } } });
                return;
            }
            session.inFlight++;
            try {
                let reply;
                try {
                    reply = await handleBridgeRequest(host, session, msg.method, msg.params ?? {});
                } catch (e) {
                    reply = { error: { code: 1099, message: e instanceof Error ? e.message : String(e) } };
                }
                if (port === own) own.postMessage({ jsonrpc: "2.0", id: msg.id, ...reply });
                // After the hello's answer, so the widget is listening.
                if (msg.method === "hello" && session.ready) setTimeout(flushCommands, 0);
            } finally {
                session.inFlight--;
            }
        };
        own.start();
        iframe!.contentWindow?.postMessage({ type: "agentmux:connect", protocols: [PROTOCOL] }, "*", [channel.port2]);
        setTimeout(() => {
            if (state === session && !state.ready && port && !disposed && generation() === started) stop(t("sandboxedWidget.didNotStart", { name: pkg.name, seconds: String(HELLO_TIMEOUT_MS / 1000) }));
        }, HELLO_TIMEOUT_MS);
    };

    // Events the widget follows.
    createEffect(on(() => ctx.visibility(), (v) => state.ready && notify("visibility", { state: v }), { defer: true }));
    createEffect(on(() => ctx.isFocused(), (f) => state.ready && notify("focus", { focused: f }), { defer: true }));
    createEffect(
        on(
            () => JSON.stringify(ownMeta(pkg.id, ctx.meta())),
            (json) => {
                if (!state.ready || json === state.lastMetaSent) return;
                state.lastMetaSent = json;
                notify("meta", { meta: JSON.parse(json) });
            },
            { defer: true }
        )
    );
    // Another pane of this package (or this one) changed its storage.
    const unsubscribeStorage = onMuxEvent(WpsEvent.WidgetStorage, (data) => {
        if (state.ready && data.id === pkg.id && pkg.granted.includes("storage")) notify("storage", { keys: data.keys });
    });
    const stopTheme = followTheme(ctx.blockId, ctx.visibility, (theme) => state.ready && notify("theme", bridgeTheme(pkg, host.themeScope?.(), theme)));

    const src = (): string =>
        `${getWebServerEndpoint()}${pkg.files_url}${pane.entry}?pane=${encodeURIComponent(crypto.randomUUID())}`;

    return {
        liveTitle: () => title() ?? { text: pane.label },
        headerActions: () =>
            actions().map((a) => ({
                elemtype: "iconbutton" as const,
                icon: a.icon,
                title: a.title,
                click: () => notify("action", { id: a.id, source: "header" }),
            })),
        command: (id, source) => {
            if (state.ready) notify("command", { id, source });
            else if (pendingCommands.length < MAX_PENDING_COMMANDS) pendingCommands.push({ id, source });
        },
        contextMenu: () =>
            menu().map((item) =>
                "separator" in item
                    ? { type: "separator" as const }
                    : { label: item.label, enabled: !item.disabled, click: () => notify("action", { id: item.id, source: "menu" }) }
            ),
        component: () => {
            const frame = () => {
                const el = (
                    <iframe
                        sandbox={WIDGET_FRAME_SANDBOX}
                        allow="clipboard-write"
                        referrerpolicy="no-referrer"
                        title={pane.label}
                        class="sandboxed-widget-frame"
                        src={src()}
                    />
                ) as HTMLIFrameElement;
                onFrameLoads(el, connect, () => stop(t("sandboxedWidget.leftPage", { name: pkg.name })));
                // A closing pane's widget may still save. A stopped or restarting one has no port and just goes.
                onCleanup(() => void (state.ready && port && parkFrame(el)));
                iframe = el;
                return el;
            };
            return (
                <div class="sandboxed-widget">
                    <Show when={failure() ? null : generation() + 1} keyed>
                        {(_generation: number) => frame()}
                    </Show>
                    <Show when={failure()}>
                        {(reason) => (
                            <div class="sandboxed-widget-failure" role="alert">
                                <i class="fa fa-solid fa-puzzle-piece" aria-hidden="true" />
                                <div class="sandboxed-widget-failure-text">{reason()}</div>
                                <Button icon="rotate-right" onClick={restart}>
                                    {t("sandboxedWidget.restart")}
                                </Button>
                            </div>
                        )}
                    </Show>
                </div>
            );
        },
        dispose: () => {
            disposed = true;
            unsubscribeStorage();
            stopTheme();
            closeWithGrace(iframe, state.ready, () => notify("dispose", {}), () => {
                session.end();
                closePort();
            });
        },
    };
}

/**
 * The open dialog, as a file input in the app's own document: it works in a
 * browser as in the desktop app. A dialog opens only on a user's click; a
 * click in the widget's frame counts for the app too.
 */
function pickFiles(accept: string[], multiple: boolean): Promise<File[] | null> {
    if (navigator.userActivation && !navigator.userActivation.isActive) {
        return Promise.reject(new BridgeError(ERR.UNAVAILABLE, "files.pick opens a dialog only from a click"));
    }
    return new Promise((resolve) => {
        const input = document.createElement("input");
        input.type = "file";
        input.multiple = multiple;
        if (accept.length) input.accept = accept.join(",");
        input.style.display = "none";
        const done = (files: File[] | null) => {
            input.remove();
            resolve(files);
        };
        input.addEventListener("change", () => done(input.files ? [...input.files] : []));
        input.addEventListener("cancel", () => done(null));
        document.body.appendChild(input);
        input.click();
    });
}

/** The save dialog where the host has one; otherwise a download. Like
 *  the open dialog, only on a user's click. */
async function saveFile(name: string, type: string, data: Uint8Array): Promise<boolean> {
    if (navigator.userActivation && !navigator.userActivation.isActive) {
        throw new BridgeError(ERR.UNAVAILABLE, "files.save opens a dialog only from a click");
    }
    const picker = (window as { showSaveFilePicker?: (o: { suggestedName: string }) => Promise<FileSystemFileHandle> }).showSaveFilePicker;
    if (picker) {
        try {
            const handle = await picker({ suggestedName: name });
            const writable = await handle.createWritable();
            await writable.write(data as BlobPart);
            await writable.close();
            return true;
        } catch (e) {
            if (e instanceof DOMException && e.name === "AbortError") return false;
            throw new BridgeError(ERR.INTERNAL, e instanceof Error ? e.message : String(e));
        }
    }
    const url = URL.createObjectURL(new Blob([data as BlobPart], type ? { type } : {}));
    const a = document.createElement("a");
    a.href = url;
    a.download = name;
    a.click();
    setTimeout(() => URL.revokeObjectURL(url), 60_000);
    return true;
}

/** The widget's own meta keys (`widget:<id>:<key>`), without the prefix. */
function ownMeta(id: string, meta: Record<string, unknown> | null | undefined): Record<string, unknown> {
    const prefix = `widget:${id}:`;
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(meta ?? {})) if (k.startsWith(prefix)) out[k.slice(prefix.length)] = v;
    return out;
}
