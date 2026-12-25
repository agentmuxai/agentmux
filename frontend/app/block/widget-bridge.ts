// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The widget bridge's request handler: one place where each protocol 1 method
 * (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.3) is
 * checked and answered. Pure apart from the `BridgeHost` it acts through, so
 * the protocol is tested without an iframe.
 */

import type { Summary, SummaryClick } from "@/app/statusbar/summary";
import type { WidgetPackageInfo, WidgetPaneInfo } from "@/app/store/rpc-api/widgets";
import { currentViewNames, isSectionMeta, movedMeta, retiredSection, sectionKeyOf } from "@/app/store/pane-sections";
import { isLightTheme } from "@/app/menu/base-menus";
import { scopeTokenValue, themeTokens } from "@/app/themes/theme-tokens";
import { MessageTooLargeError } from "@/app/store/message-too-large";
import { settledWindowTheme } from "@/app/store/window-appearance";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import type { StatusLook, StatusTone } from "./widget-panes";
import { WaitingIds, waitingClick, waitingRows } from "./widget-waiting";

export const ERR = {
    INVALID_PARAMS: -32602,
    METHOD_NOT_FOUND: -32601,
    PERMISSION_DENIED: 1001,
    LIMIT_EXCEEDED: 1002,
    NOT_FOUND: 1003,
    NETWORK_ERROR: 1004,
    UNAVAILABLE: 1005,
    CANCELLED: 1006,
    NOT_READY: 1007,
    INTERNAL: 1099,
} as const;

const META_LIMIT_BYTES = 64 * 1024;
const FILES_LIMIT_BYTES = 25 * 1024 * 1024;
const CLIPBOARD_LIMIT_CHARS = 1024 * 1024;
/** srv's own limit on a request body; past it, nothing is sent (`MAX_REQUEST_BYTES` in net.rs). */
const FETCH_BODY_LIMIT_BYTES = 10 * 1024 * 1024;
const MAX_ACTIONS = 4;
const MAX_MENU_ITEMS = 20;
const TONES: StatusTone[] = ["info", "success", "warning", "error"];
const FA_NAME = /^[a-z0-9-]{1,60}$/;

export interface BridgeState {
    ready: boolean;
    inFlight: number;
    /** The ids this session's widget was given for what waits on the person. */
    waitingIds?: WaitingIds;
    lastMetaSent?: string;
}

/** What waits on the person, and the way to where a row is answered. */
export interface WaitingFeed {
    summary(): Summary;
    /** Throws a `BridgeError` when the person didn't click. */
    go(click: SummaryClick): Promise<void>;
}

export interface BridgeHost {
    pkg: WidgetPackageInfo;
    pane: WidgetPaneInfo;
    ctx: PaneTabHostContext;
    setTitle(t: { text: string; icon?: string } | null): void;
    setActions(a: { id: string; icon: string; title: string }[]): void;
    setMenu(items: ({ id: string; label: string; disabled?: boolean } | { separator: true })[]): void;
    toast?(text: string, kind: "info" | "success" | "warning" | "error"): void;
    openUrl?(url: string): Promise<void>;
    openPane?(view: string, meta: Record<string, unknown>, split: "right" | "down" | "tab"): Promise<string>;
    agentmuxVersion?(): string;
    hostName?(): string;
    /** The element the colors of the widget are resolved on: the frame of its pane. Without one they are the app's. */
    themeScope?(): Element | undefined;
    /** A method srv answers (storage, net, agents), through the pane's
     *  session; throws a `BridgeError` when srv refuses it. */
    srv?(method: string, params: Record<string, unknown>): Promise<unknown>;
    /** The host's open dialog; null when the user cancels it. */
    pickFiles?(accept: string[], multiple: boolean): Promise<File[] | null>;
    /** The host's save dialog; false when the user cancels it. */
    saveFile?(name: string, type: string, data: Uint8Array): Promise<boolean>;
    writeClipboard?(text: string): Promise<void>;
    /** Only for a widget granted `waiting:read`; null once the pane is closing. */
    waiting?(): Promise<WaitingFeed | null>;
    /** Sets one of the package's status bar items (null: the manifest's look). */
    setStatusItem?(id: string, look: StatusLook | null): void;
}

/** A refusal with the bridge's own error code (§6.6). */
export class BridgeError extends Error {
    constructor(
        readonly code: number,
        message: string,
        readonly data?: unknown
    ) {
        super(message);
    }
}

/** srv's refusal (`widget-error:` and the error as JSON) as a BridgeError. */
export function bridgeErrorOf(e: unknown): BridgeError {
    if (e instanceof BridgeError) return e;
    const message = e instanceof Error ? e.message : String(e);
    const at = message.indexOf("widget-error:");
    if (at >= 0) {
        try {
            const v = JSON.parse(message.slice(at + "widget-error:".length));
            if (typeof v?.code === "number") return new BridgeError(v.code, String(v.message ?? ""), v.data);
        } catch {
            // Not srv's error object: an internal error, below.
        }
    }
    if (message === MessageTooLargeError) return new BridgeError(ERR.LIMIT_EXCEEDED, message, { limit: "request" });
    return new BridgeError(ERR.INTERNAL, message);
}

type BridgeReply = { result: unknown } | { error: { code: number; message: string; data?: unknown } };

const ok = (result: unknown = {}): BridgeReply => ({ result });
const fail = (code: number, message: string, data?: unknown): BridgeReply => ({ error: { code, message, ...(data ? { data } : {}) } });

/** The colors and fonts a widget's CSS variables carry (§6.3 `Theme`), from the generated token table (SPEC_INSTANT_THEME_SWITCH
 * §4.4) rather than a probe element and a computed-style read per token: `scope` is its pane's frame, which carries the
 * pane's backdrop as inline custom properties when it has one (docs/specs/SPEC_PANE_BACKGROUND_THEMES_2026_11_15.md §7.5),
 * so a widget in a pane with a backdrop gets the backdrop's colors and its side as `mode`. Without a scope, or in a pane
 * with no backdrop, they are the app theme's.
 */
export function bridgeTheme(
    pkg: Pick<WidgetPackageInfo, "default_hue">,
    scope?: Element,
    themeId?: string
): { mode: "dark" | "light"; vars: Record<string, string> } {
    const theme = themeId ?? settledWindowTheme();
    const appTokens = themeTokens(theme);
    const token = (name: string, fallback: string): string => {
        if (scope) {
            const scoped = scopeTokenValue(scope, name, appTokens);
            if (scoped !== undefined) return scoped;
        }
        const value = appTokens[name];
        return value !== undefined && value !== "" ? value : fallback;
    };
    const side = scope ? ((scope as HTMLElement).style?.getPropertyValue("color-scheme") ?? "").trim() : "";
    const light = side ? side.includes("light") : isLightTheme(theme);
    const bg = token("--main-bg-color", light ? "#ffffff" : "#1e1e1e");
    const muted = token("--secondary-text-color", "#9a9a9a");
    const accent = token("--accent-color", "#58c142");
    const radius = token("--radius-md", "6px");
    return {
        mode: light ? "light" : "dark",
        vars: {
            "--am-bg": bg,
            "--am-fg": token("--main-text-color", light ? "#1f1f1f" : "#e6e6e6"),
            "--am-muted": muted,
            "--am-accent": accent,
            "--am-border": token("--border-color", "#3a3a3a"),
            "--am-surface-raised": token("--elevated-bg-color", bg),
            "--am-fg-faint": token("--tertiary-text-color", muted),
            "--am-info": token("--info-color", accent),
            "--am-error": token("--error-color", "#e5484d"),
            "--am-warning": token("--warning-color", "#f5a623"),
            "--am-success": token("--success-color", "#46a758"),
            "--am-font": token("--font-sans", "system-ui, sans-serif"),
            "--am-font-mono": token("--font-mono", "ui-monospace, monospace"),
            "--am-radius": radius === "0" || radius === "0px" ? "6px" : radius,
            "--am-pane-hue": String(pkg.default_hue ?? 210),
        },
    };
}

const isObj = (x: unknown): x is Record<string, unknown> => x != null && typeof x === "object" && !Array.isArray(x);
const str = (x: unknown, max = 500): x is string => typeof x === "string" && x.length <= max;

/** The permission a method needs, or null (§6.3 table). */
export function permissionFor(method: string, params: Record<string, unknown>, pkg: WidgetPackageInfo): string | null {
    if (method.startsWith("storage.")) return "storage";
    if (method.startsWith("files.")) return "files";
    if (method === "clipboard.writeText") return "clipboard:write";
    if (method === "ui.openUrl") return "links:open";
    if (method === "agents.list") return "agents:read";
    if (method === "agents.details") return "agents:details";
    if (method === "agents.send") return "agents:send";
    if (method === "tasks.list") return "tasks:read";
    if (method.startsWith("waiting.")) return "waiting:read";
    if (method === "drones.list") return "drones:read";
    if (method === "panes.open") {
        const own = pkg.panes.some((p) => p.view === params.view);
        return own ? null : "panes";
    }
    if (method === "net.fetch") {
        try {
            const u = new URL(String(params.url));
            const granted = pkg.granted.filter((g) => g.startsWith("net:")).map((g) => g.slice(4));
            const match = granted.find((origin) => originMatches(origin, u));
            return match ? null : `net:${u.origin}`;
        } catch {
            return "net:";
        }
    }
    return null;
}

/** Does a granted `net:` origin cover `url`? Exact origin, or `*.domain`
 *  for its subdomains (never the bare domain, never another port). */
export function originMatches(granted: string, url: URL): boolean {
    let g: URL;
    try {
        g = new URL(granted.replace("://*.", "://wildcard-placeholder."));
    } catch {
        return false;
    }
    if (g.protocol !== url.protocol || g.port !== url.port) return false;
    if (granted.includes("://*.")) {
        const domain = g.hostname.slice("wildcard-placeholder.".length);
        return url.hostname.endsWith(`.${domain}`);
    }
    return g.hostname === url.hostname;
}

export async function handleBridgeRequest(host: BridgeHost, state: BridgeState, method: string, params: unknown): Promise<BridgeReply> {
    try {
        return await answer(host, state, method, params);
    } catch (e) {
        const err = bridgeErrorOf(e);
        return fail(err.code, err.message, err.data);
    }
}

export const b64 = {
    encode(bytes: Uint8Array): string {
        let s = "";
        for (let i = 0; i < bytes.length; i += 0x8000) s += String.fromCharCode(...bytes.subarray(i, i + 0x8000));
        return btoa(s);
    },
    decode(text: string): Uint8Array {
        const s = atob(text);
        const out = new Uint8Array(s.length);
        for (let i = 0; i < s.length; i++) out[i] = s.charCodeAt(i);
        return out;
    },
};

/** The bytes a `net.fetch` would send: its text as UTF-8, or what its base64 stands for. */
function fetchBodyBytes(p: Record<string, unknown>): number {
    if (typeof p.bodyBase64 === "string") return Math.floor((p.bodyBase64.replace(/=+$/, "").length * 3) / 4);
    return typeof p.body === "string" ? new Blob([p.body]).size : 0;
}

/** A call srv answers, once what can be checked here is. */
async function askSrv(host: BridgeHost, method: string, p: Record<string, unknown>): Promise<unknown> {
    if (method.startsWith("storage.") && method !== "storage.list" && !str(p.key, 256)) {
        throw new BridgeError(ERR.INVALID_PARAMS, `${method} needs { key } (at most 256 characters)`);
    }
    if (!host.srv) throw new BridgeError(ERR.UNAVAILABLE, `${method} isn't available in this AgentMux`);
    if (method === "net.fetch" && fetchBodyBytes(p) > FETCH_BODY_LIMIT_BYTES) {
        throw new BridgeError(ERR.LIMIT_EXCEEDED, "a request body is limited to 10 MB", { limit: "requestBody" });
    }
    return host.srv(method, p);
}

/** The refusal of a call that may not run, or null: a `net.fetch` address that isn't absolute, which has no origin to
 *  check a permission for, then a permission the widget wasn't granted. */
function refusedAtOnce(method: string, p: Record<string, unknown>, pkg: WidgetPackageInfo): BridgeReply | null {
    if (method === "net.fetch" && !URL.canParse(String(p.url))) return fail(ERR.INVALID_PARAMS, "net.fetch needs an absolute http(s) url");
    const needs = permissionFor(method, p, pkg);
    if (!needs || pkg.granted.includes(needs)) return null;
    return fail(ERR.PERMISSION_DENIED, `${pkg.name} wasn't granted "${needs}"`, { permission: needs });
}

/** The methods srv answers, on the pane's session. */
const SRV_METHODS: ReadonlySet<string> = new Set([
    "storage.get",
    "storage.set",
    "storage.delete",
    "storage.list",
    "agents.list",
    "agents.details",
    "agents.send",
    "tasks.list",
    "drones.list",
    "net.fetch",
]);

/** `waiting.list` and `waiting.open`: answered in this window, which holds the summary. */
async function answerWaiting(host: BridgeHost, state: BridgeState, method: "waiting.list" | "waiting.open", p: Record<string, unknown>): Promise<BridgeReply> {
    const feed = await host.waiting?.();
    if (!feed) return fail(ERR.UNAVAILABLE, `${method} isn't available in this AgentMux`);
    const ids = (state.waitingIds ??= new WaitingIds());
    if (method === "waiting.list") return ok({ waiting: waitingRows(feed.summary(), ids) });
    if (!str(p.id, 100) || !p.id) return fail(ERR.INVALID_PARAMS, "waiting.open needs { id }, from waiting.list");
    const click = waitingClick(feed.summary(), ids, p.id);
    if (!click) return fail(ERR.NOT_FOUND, "that no longer waits");
    await feed.go(click);
    return ok();
}

async function answer(host: BridgeHost, state: BridgeState, method: string, params: unknown): Promise<BridgeReply> {
    const p = isObj(params) ? params : {};
    const { pkg, pane, ctx } = host;
    if (method === "hello") {
        if (p.protocol !== 1) return fail(ERR.INVALID_PARAMS, `this AgentMux speaks widget protocol 1, the widget asked for ${String(p.protocol)}`);
        state.ready = true;
        const meta = ownMetaOf(pkg.id, ctx.meta());
        state.lastMetaSent = JSON.stringify(meta);
        return ok({
            protocol: 1,
            widget: { id: pkg.id, version: pkg.version, pane: pane.name },
            agentmux: { version: host.agentmuxVersion?.() ?? "", host: host.hostName?.() ?? "" },
            permissions: pkg.granted,
            theme: bridgeTheme(pkg, host.themeScope?.()),
            meta,
            visibility: ctx.visibility(),
            focused: ctx.isFocused(),
        });
    }
    if (!state.ready) return fail(ERR.NOT_READY, "say hello first");

    const refused = refusedAtOnce(method, p, pkg);
    if (refused) return refused;
    if (SRV_METHODS.has(method)) return ok(await askSrv(host, method, p));

    switch (method) {
        case "meta.get":
            return ok({ meta: ownMetaOf(pkg.id, ctx.meta()) });
        case "meta.set": {
            if (!isObj(p.patch)) return fail(ERR.INVALID_PARAMS, "meta.set needs { patch: object }");
            const next = { ...ownMetaOf(pkg.id, ctx.meta()) };
            for (const [k, v] of Object.entries(p.patch)) {
                if (!str(k, 200) || !k) return fail(ERR.INVALID_PARAMS, "meta keys are non-empty strings");
                if (v === null) delete next[k];
                else next[k] = v;
            }
            if (new TextEncoder().encode(JSON.stringify(next)).length > META_LIMIT_BYTES) {
                return fail(ERR.LIMIT_EXCEEDED, "a pane's widget meta is limited to 64 KB", { limit: "meta" });
            }
            const prefix = `widget:${pkg.id}:`;
            const patch: Record<string, unknown> = {};
            for (const [k, v] of Object.entries(p.patch)) patch[prefix + k] = v;
            state.lastMetaSent = JSON.stringify(next);
            await ctx.setMeta(patch);
            return ok();
        }
        case "ui.setTitle":
            if (!str(p.text, 200)) return fail(ERR.INVALID_PARAMS, "ui.setTitle needs { text } (at most 200 characters)");
            host.setTitle({ text: p.text, ...(str(p.icon, 60) ? { icon: p.icon } : {}) });
            return ok();
        case "ui.setHeaderActions": {
            const list = Array.isArray(p.actions) ? p.actions : null;
            if (!list || list.length > MAX_ACTIONS) return fail(ERR.INVALID_PARAMS, `ui.setHeaderActions takes up to ${MAX_ACTIONS} actions`);
            const actions = [];
            for (const a of list) {
                if (!isObj(a) || !str(a.id, 60) || !str(a.icon, 60) || !str(a.title, 120)) {
                    return fail(ERR.INVALID_PARAMS, "each action is { id, icon, title }");
                }
                actions.push({ id: a.id, icon: a.icon, title: a.title });
            }
            host.setActions(actions);
            return ok();
        }
        case "ui.setContextMenu": {
            const list = Array.isArray(p.items) ? p.items : null;
            if (!list || list.length > MAX_MENU_ITEMS) return fail(ERR.INVALID_PARAMS, `ui.setContextMenu takes up to ${MAX_MENU_ITEMS} items`);
            const items: ({ id: string; label: string; disabled?: boolean } | { separator: true })[] = [];
            for (const it of list) {
                if (isObj(it) && it.separator === true) items.push({ separator: true });
                else if (isObj(it) && str(it.id, 60) && str(it.label, 120)) items.push({ id: it.id, label: it.label, disabled: it.disabled === true });
                else return fail(ERR.INVALID_PARAMS, "each item is { id, label, disabled? } or { separator: true }");
            }
            host.setMenu(items);
            return ok();
        }
        case "ui.toast": {
            if (!str(p.text, 500)) return fail(ERR.INVALID_PARAMS, "ui.toast needs { text }");
            const kind = ["info", "success", "warning", "error"].includes(String(p.kind)) ? (p.kind as "info") : "info";
            host.toast?.(`${pkg.name}: ${p.text}`, kind);
            return ok();
        }
        case "ui.openUrl": {
            let u: URL;
            try {
                u = new URL(String(p.url));
            } catch {
                return fail(ERR.INVALID_PARAMS, "ui.openUrl needs an http(s) url");
            }
            if (u.protocol !== "http:" && u.protocol !== "https:") return fail(ERR.INVALID_PARAMS, "only http and https links open");
            if (!host.openUrl) return fail(ERR.UNAVAILABLE, "this AgentMux can't open links from widgets");
            await host.openUrl(u.toString());
            return ok();
        }
        case "ui.setStatusItem": {
            if (!str(p.id, 60) || !(pkg.status_items ?? []).some((s) => s.id === p.id)) {
                return fail(ERR.NOT_FOUND, `${pkg.name} declares no status item ${JSON.stringify(p.id)} (contributes.statusItems)`);
            }
            const look: StatusLook = {};
            if (p.text != null) {
                if (!str(p.text, 40) || !p.text.trim()) return fail(ERR.INVALID_PARAMS, "a status item's text is 1–40 characters");
                look.text = p.text;
            }
            if (p.tooltip != null) {
                if (!str(p.tooltip, 120)) return fail(ERR.INVALID_PARAMS, "a status item's tooltip is at most 120 characters");
                look.tooltip = p.tooltip;
            }
            if (p.icon != null) {
                if (typeof p.icon !== "string" || !FA_NAME.test(p.icon)) return fail(ERR.INVALID_PARAMS, "icon is a Font Awesome name");
                look.icon = p.icon;
            }
            if (p.tone != null) {
                if (!TONES.includes(p.tone as StatusTone)) return fail(ERR.INVALID_PARAMS, `tone is one of ${TONES.join(", ")}`);
                look.tone = p.tone as StatusTone;
            }
            if (p.hidden != null) {
                if (typeof p.hidden !== "boolean") return fail(ERR.INVALID_PARAMS, "hidden is true or false");
                look.hidden = p.hidden;
            }
            if (!host.setStatusItem) return fail(ERR.UNAVAILABLE, "this AgentMux has no status bar for widgets");
            host.setStatusItem(p.id, Object.keys(look).length ? look : null);
            return ok();
        }
        case "theme.get":
            return ok(bridgeTheme(pkg, host.themeScope?.()));
        case "panes.open": {
            if (!str(p.view, 200)) return fail(ERR.INVALID_PARAMS, "panes.open needs { view }");
            // A section that moved opens where it lives now (`panes.open("warden", { "warden:section": "kanban" })`, or Warden's Vault, History, Audit and Host).
            const { own, ...asked } = askedPane(p, pkg.panes);
            // A section that is gone says where it went instead of opening something else.
            const retiredNow = !own && isObj(asked.meta) ? retiredSection(asked.view, String(asked.meta[sectionKeyOf(asked.view)])) : null;
            if (retiredNow) return fail(ERR.INVALID_PARAMS, `that section is gone: ${retiredNow}`);
            const moved = !own ? movedMeta({ ...(isObj(asked.meta) ? asked.meta : {}), view: asked.view }) : undefined;
            const { view: movedView, ...movedRest } = moved ?? {};
            const openView = moved && movedView !== asked.view ? (movedView as string) : asked.view;
            const openMeta = moved && movedView !== asked.view ? movedRest : isObj(asked.meta) ? asked.meta : {};
            const split = p.split === "down" || p.split === "tab" ? p.split : "right";
            if (isObj(p.meta) && pkg.panes.some((pane) => pane.view === p.view) && Object.keys(p.meta).some((k) => !k || k.length > 200)) {
                return fail(ERR.INVALID_PARAMS, "meta keys are non-empty strings");
            }
            // Measured after filtering: a key another view drops doesn't count.
            const meta = paneMetaForWidget(pkg, openView, openMeta);
            if (new TextEncoder().encode(JSON.stringify(meta)).length > META_LIMIT_BYTES) {
                return fail(ERR.LIMIT_EXCEEDED, "a pane's widget meta is limited to 64 KB", { limit: "meta" });
            }
            if (!host.openPane) return fail(ERR.UNAVAILABLE, "this AgentMux can't open panes from widgets");
            return ok({ pane: await host.openPane(openView, meta, split) });
        }
        case "waiting.list":
        case "waiting.open":
            return answerWaiting(host, state, method, p);
        case "files.pick": {
            if (!host.pickFiles) return fail(ERR.UNAVAILABLE, "this AgentMux has no file dialog for widgets");
            const accept = Array.isArray(p.accept) ? p.accept.filter((a): a is string => str(a, 100)) : [];
            const files = await host.pickFiles(accept, p.multiple === true);
            if (!files) return fail(ERR.CANCELLED, "the user cancelled");
            if (files.reduce((n, f) => n + f.size, 0) > FILES_LIMIT_BYTES) {
                return fail(ERR.LIMIT_EXCEEDED, "picked files are limited to 25 MB in all", { limit: "files" });
            }
            const out = [];
            for (const f of files) {
                out.push({ name: f.name, type: f.type, size: f.size, dataBase64: b64.encode(new Uint8Array(await f.arrayBuffer())) });
            }
            return ok({ files: out });
        }
        case "files.save": {
            if (!str(p.name, 255) || !p.name || typeof p.dataBase64 !== "string") {
                return fail(ERR.INVALID_PARAMS, "files.save needs { name, dataBase64 }");
            }
            let data: Uint8Array;
            try {
                data = b64.decode(p.dataBase64);
            } catch {
                return fail(ERR.INVALID_PARAMS, "dataBase64 isn't base64");
            }
            if (data.length > FILES_LIMIT_BYTES) return fail(ERR.LIMIT_EXCEEDED, "a saved file is limited to 25 MB", { limit: "files" });
            if (!host.saveFile) return fail(ERR.UNAVAILABLE, "this AgentMux has no save dialog for widgets");
            return ok({ saved: await host.saveFile(p.name, str(p.type, 100) ? p.type : "", data) });
        }
        case "clipboard.writeText": {
            if (typeof p.text !== "string") return fail(ERR.INVALID_PARAMS, "clipboard.writeText needs { text }");
            if (p.text.length > CLIPBOARD_LIMIT_CHARS) return fail(ERR.LIMIT_EXCEEDED, "copied text is limited to 1,048,576 characters", { limit: "clipboard" });
            if (!host.writeClipboard) return fail(ERR.UNAVAILABLE, "this AgentMux can't write the clipboard for widgets");
            await host.writeClipboard(p.text);
            return ok();
        }
        default:
            return fail(ERR.METHOD_NOT_FOUND, `unknown method ${method}`);
    }
}

const isWebUrl = (v: unknown): boolean => {
    if (!str(v, 4096)) return false;
    try {
        const u = new URL(v);
        return u.protocol === "https:" || u.protocol === "http:";
    } catch {
        return false;
    }
};

/** Whether a widget may set `key` on a pane of view `view`: the section a sectioned pane opens on
 *  (one its manifest declares, pane-sections.ts), and a browser's http(s) address. */
/** What a `panes.open` asks for, with the names the Swarm pane is being renamed to read as today's.
 *  The widget's own panes are left as asked. */
function askedPane(p: Record<string, unknown>, panes: WidgetPackageInfo["panes"]): { own: boolean; view: string; meta: unknown } {
    if (panes.some((pane) => pane.view === p.view)) return { own: true, view: String(p.view), meta: p.meta };
    const { view, ...meta } = currentViewNames({ ...(isObj(p.meta) ? p.meta : {}), view: p.view });
    return { own: false, view: String(view), meta };
}

function otherViewAllows(view: string, key: string, value: unknown): boolean {
    if (view === "browser") return key === "url" && isWebUrl(value);
    return isSectionMeta(view, key, value);
}

/**
 * The meta a pane opened by `panes.open` gets. A pane of the widget's own gets the widget's meta,
 * under its namespace as `meta.set` writes it. A pane of another kind gets only the keys
 * `otherViewAllows` allows: everything else (a controller, a command, a connection) is dropped, so
 * `panes` opens panes and never runs anything.
 */
function paneMetaForWidget(pkg: Pick<WidgetPackageInfo, "id" | "panes">, view: string, meta: Record<string, unknown>): Record<string, unknown> {
    const out: Record<string, unknown> = {};
    if (pkg.panes.some((p) => p.view === view)) {
        for (const [k, v] of Object.entries(meta)) if (v !== null && v !== undefined) out[`widget:${pkg.id}:${k}`] = v;
        return out;
    }
    for (const [k, v] of Object.entries(meta)) if (otherViewAllows(view, k, v)) out[k] = v;
    return out;
}

function ownMetaOf(id: string, meta: Record<string, unknown> | null | undefined): Record<string, unknown> {
    const prefix = `widget:${id}:`;
    const out: Record<string, unknown> = {};
    for (const [k, v] of Object.entries(meta ?? {})) if (k.startsWith(prefix)) out[k.slice(prefix.length)] = v;
    return out;
}
