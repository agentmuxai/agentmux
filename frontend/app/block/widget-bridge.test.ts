// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The widget bridge, protocol 1: every request is checked and answered here
 *  (docs/specs/SPEC_USER_WIDGETS_AND_WIDGET_API_2026_10_09.md §6.3–§6.6). */

import { existsSync } from "node:fs";
import { afterAll, beforeAll, describe, expect, it, vi } from "vitest";
import type { WidgetPackageInfo } from "@/app/store/rpc-api/widgets";
import { BridgeError, bridgeTheme, ERR, handleBridgeRequest, originMatches, permissionFor, type BridgeHost, type BridgeState } from "./widget-bridge";
import { MessageTooLargeError } from "@/app/store/message-too-large";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
import { themeTokens } from "@/app/themes/theme-tokens";

// Two sectioned panes, as their manifests declare them (pane-sections.ts).
const unregister: (() => void)[] = [];
beforeAll(() => {
    for (const [view, ids] of [["drone", ["drones", "runs"]], ["vault", ["cards", "logins"]], ["swarm", ["supervisor", "broadcast"]], ["memory", ["global", "skills"]]] as const) {
        unregister.push(
            registerPaneTab({
                apiVersion: 1,
                view,
                ...(view === "drone" ? { aliases: ["workflows", "warden"] } : {}),
                ...(view === "memory" ? { aliases: ["old-memory"] } : {}),
                label: view,
                icon: "x",
                sections: {
                    default: ids[0],
                    items: ids.map((id) => ({ id, label: id, icon: "x" })),
                },
                create: () => ({ component: () => null }),
            })
        );
    }
});
afterAll(() => unregister.forEach((u) => u()));

function pkg(over: Partial<WidgetPackageInfo> = {}): WidgetPackageInfo {
    return {
        id: "acme.notes",
        name: "Notes",
        version: "1.0.0",
        description: null,
        author: null,
        homepage: null,
        icon: "note-sticky",
        default_hue: 120,
        kind: "sandboxed",
        permissions: [],
        granted: [],
        state: "approved",
        error: null,
        hash: "h",
        panes: [
            { view: "ext:acme.notes/main", name: "main", label: "Notes", icon: "note-sticky", entry: "index.html", singleton: false, default_meta: {} },
            { view: "ext:acme.notes/list", name: "list", label: "List", icon: "list", entry: "list.html", singleton: false, default_meta: {} },
        ],
        commands: [],
        status_items: [],
        signature: { state: "unsigned", publisher: "acme", fingerprint: null, pinned: null },
        files_url: "/agentmux/widget-files/acme.notes/h/k/",
        implied: false,
        folder: "",
        pack: null,
        ...over,
    };
}

function host(p = pkg(), meta: Record<string, unknown> = {}) {
    const current: Record<string, unknown> = { ...meta };
    const h = {
        pkg: p,
        pane: p.panes[0],
        ctx: {
            blockId: "b1",
            meta: () => current,
            setMeta: vi.fn(async (patch: Record<string, unknown>) => {
                for (const [k, v] of Object.entries(patch)) {
                    if (v === null) delete current[k];
                    else current[k] = v;
                }
            }),
            isFocused: () => true,
            visibility: () => "active" as const,
        },
        setTitle: vi.fn(),
        setActions: vi.fn(),
        setMenu: vi.fn(),
        toast: vi.fn(),
        openUrl: vi.fn(async () => {}),
        openPane: vi.fn(async () => "b2"),
        agentmuxVersion: () => "0.60.0",
        hostName: () => "narko",
        currentMeta: () => current,
    };
    return h as typeof h & BridgeHost;
}

async function ready(h: BridgeHost): Promise<BridgeState> {
    const state: BridgeState = { ready: false, inFlight: 0 };
    const r = await handleBridgeRequest(h, state, "hello", { protocol: 1 });
    expect("result" in r).toBe(true);
    return state;
}

type Err = { code: number; message: string; data?: Record<string, unknown> };
const errorOf = (r: unknown): Err => (r as { error: Err }).error;

describe("a widget's theme", () => {
    it("is the app theme's from the cached token table, with the three added colors and its side", () => {
        const t = bridgeTheme({ default_hue: 120 }, undefined, "omarchy-white");
        expect(t.mode).toBe("light");
        expect(t.vars["--am-bg"]).toBe("rgba(255, 255, 255, 0.45)");
        expect(t.vars["--am-fg"]).toBe(themeTokens("omarchy-white")["--main-text-color"]);
        for (const name of ["--am-surface-raised", "--am-fg-faint", "--am-info"]) expect(t.vars[name], name).toBeTruthy();
    });

    it("resolves a pane's own scope from its inline custom properties, with no probe element or computed-style read", () => {
        const frame = document.createElement("div");
        frame.setAttribute("data-backdrop", "teal");
        frame.style.setProperty("color-scheme", "light");
        frame.style.setProperty("--surface", "#102030");
        frame.style.setProperty("--main-bg-color", "color-mix(in srgb, var(--surface) calc(var(--window-opacity, 1) * 100%), transparent)");
        frame.style.setProperty("--main-text-color", "var(--ink-text)");
        frame.style.setProperty("--ink-text", "#010203");
        frame.style.setProperty("--accent-color", "#abcdef");
        document.body.appendChild(frame);
        document.documentElement.style.setProperty("--window-opacity", "1");
        const onFrame = vi.spyOn(frame, "appendChild");
        const onDocument = vi.spyOn(document.documentElement, "appendChild");
        const computed = vi.spyOn(window, "getComputedStyle");
        try {
            const t = bridgeTheme({ default_hue: 120 }, frame, "omarchy-anduril-bluechip");
            expect(t.mode).toBe("light");
            expect(t.vars["--am-bg"]).toBe("rgb(16, 32, 48)");
            expect(t.vars["--am-fg"]).toBe("#010203");
            expect(t.vars["--am-accent"]).toBe("#abcdef");
            expect(onFrame).not.toHaveBeenCalled();
            expect(onDocument).not.toHaveBeenCalled();
            expect(computed).not.toHaveBeenCalled();
            frame.style.setProperty("color-scheme", "dark");
            expect(bridgeTheme({ default_hue: 120 }, frame, "omarchy-anduril-bluechip").mode).toBe("dark");
        } finally {
            vi.restoreAllMocks();
            document.documentElement.style.removeProperty("--window-opacity");
            frame.remove();
        }
    });

    it("uses the token table with no DOM probe when the pane has no scope", () => {
        const onDocument = vi.spyOn(document.documentElement, "appendChild");
        const computed = vi.spyOn(window, "getComputedStyle");
        try {
            const t = bridgeTheme({ default_hue: 120 }, undefined, "omarchy-anduril-bluechip");
            expect(t.mode).toBe("dark");
            expect(t.vars["--am-fg"]).toBe(themeTokens("omarchy-anduril-bluechip")["--main-text-color"]);
            expect(onDocument).not.toHaveBeenCalled();
            expect(computed).not.toHaveBeenCalled();
        } finally {
            vi.restoreAllMocks();
        }
    });

    it("is sent in the handshake from the host's scope", async () => {
        const frame = document.createElement("div");
        frame.style.setProperty("color-scheme", "light");
        document.body.appendChild(frame);
        try {
            const h = { ...host(pkg({ granted: [] })), themeScope: () => frame } as BridgeHost;
            const state: BridgeState = { ready: false, inFlight: 0 };
            const r = (await handleBridgeRequest(h, state, "hello", { protocol: 1 })) as { result: Record<string, any> };
            expect(r.result.theme.mode).toBe("light");
        } finally {
            frame.remove();
        }
    });
});

describe("the handshake", () => {
    it("answers hello with the widget, AgentMux, grants, theme, meta and visibility", async () => {
        const h = host(pkg({ granted: ["storage"] }), { "widget:acme.notes:filter": "open", view: "ext:acme.notes/main" });
        const state: BridgeState = { ready: false, inFlight: 0 };
        const r = (await handleBridgeRequest(h, state, "hello", { protocol: 1 })) as { result: Record<string, any> };
        expect(r.result.protocol).toBe(1);
        expect(r.result.widget).toEqual({ id: "acme.notes", version: "1.0.0", pane: "main" });
        expect(r.result.agentmux).toEqual({ version: "0.60.0", host: "narko" });
        expect(r.result.permissions).toEqual(["storage"]);
        // Its own keys only, without the prefix.
        expect(r.result.meta).toEqual({ filter: "open" });
        expect(r.result.visibility).toBe("active");
        expect(r.result.theme.vars["--am-pane-hue"]).toBe("120");
        expect(state.ready).toBe(true);
    });

    it("refuses everything before hello, and a protocol it doesn't speak", async () => {
        const h = host();
        const state: BridgeState = { ready: false, inFlight: 0 };
        expect(errorOf(await handleBridgeRequest(h, state, "meta.get", {})).code).toBe(ERR.NOT_READY);
        expect(errorOf(await handleBridgeRequest(h, state, "hello", { protocol: 2 })).code).toBe(ERR.INVALID_PARAMS);
        expect(state.ready).toBe(false);
    });
});

describe("meta", () => {
    it("reads and writes only the widget's namespace, and a null deletes", async () => {
        const h = host(pkg(), { "widget:acme.notes:a": 1, "widget:other.x:b": 2, "cmd:cwd": "/" });
        const state = await ready(h);
        expect(((await handleBridgeRequest(h, state, "meta.get", {})) as { result: unknown }).result).toEqual({ meta: { a: 1 } });
        await handleBridgeRequest(h, state, "meta.set", { patch: { a: null, b: "x" } });
        expect(h.ctx.setMeta).toHaveBeenCalledWith({ "widget:acme.notes:a": null, "widget:acme.notes:b": "x" });
        expect(h.currentMeta()).toEqual({ "widget:other.x:b": 2, "cmd:cwd": "/", "widget:acme.notes:b": "x" });
    });

    it("caps a pane's widget meta at 64 KB", async () => {
        const h = host();
        const state = await ready(h);
        const e = errorOf(await handleBridgeRequest(h, state, "meta.set", { patch: { big: "x".repeat(70_000) } }));
        expect(e.code).toBe(ERR.LIMIT_EXCEEDED);
        expect(h.ctx.setMeta).not.toHaveBeenCalled();
    });
});

describe("ui", () => {
    it("sets the title, header actions and menu within their limits", async () => {
        const h = host();
        const state = await ready(h);
        await handleBridgeRequest(h, state, "ui.setTitle", { text: "Notes (3)" });
        expect(h.setTitle).toHaveBeenCalledWith({ text: "Notes (3)" });
        await handleBridgeRequest(h, state, "ui.setHeaderActions", { actions: [{ id: "r", icon: "rotate", title: "Refresh" }] });
        expect(h.setActions).toHaveBeenCalledWith([{ id: "r", icon: "rotate", title: "Refresh" }]);
        const five = Array.from({ length: 5 }, (_, i) => ({ id: `a${i}`, icon: "x", title: "x" }));
        expect(errorOf(await handleBridgeRequest(h, state, "ui.setHeaderActions", { actions: five })).code).toBe(ERR.INVALID_PARAMS);
        await handleBridgeRequest(h, state, "ui.setContextMenu", { items: [{ id: "c", label: "Clear" }, { separator: true }] });
        expect(h.setMenu).toHaveBeenCalledWith([{ id: "c", label: "Clear", disabled: false }, { separator: true }]);
    });

    it("toasts under the widget's own name, and opens only http(s) links", async () => {
        const h = host(pkg({ granted: ["links:open"] }));
        const state = await ready(h);
        await handleBridgeRequest(h, state, "ui.toast", { text: "Saved", kind: "success" });
        expect(h.toast).toHaveBeenCalledWith("Notes: Saved", "success");
        expect(errorOf(await handleBridgeRequest(h, state, "ui.openUrl", { url: "file:///etc/passwd" })).code).toBe(ERR.INVALID_PARAMS);
        expect(errorOf(await handleBridgeRequest(h, state, "ui.openUrl", { url: "javascript:alert(1)" })).code).toBe(ERR.INVALID_PARAMS);
        await handleBridgeRequest(h, state, "ui.openUrl", { url: "https://example.com/x" });
        expect(h.openUrl).toHaveBeenCalledWith("https://example.com/x");
    });

    it("opens no web page for a widget that wasn't granted links:open, whatever the url", async () => {
        const h = host(pkg({ granted: ["storage", "panes", "net:https://example.com"] }));
        const state = await ready(h);
        for (const url of ["https://example.com/x", "http://127.0.0.1:1/", "file:///etc/passwd"]) {
            const e = errorOf(await handleBridgeRequest(h, state, "ui.openUrl", { url }));
            expect(e.code, url).toBe(ERR.PERMISSION_DENIED);
            expect(e.data).toEqual({ permission: "links:open" });
        }
        expect(errorOf(await handleBridgeRequest(h, state, "ui.openUrl", {})).code).toBe(ERR.PERMISSION_DENIED);
        expect(h.openUrl).not.toHaveBeenCalled();
    });

    it("updates only a status item the manifest declares, within its limits", async () => {
        const item = { id: "count", text: "Notes", icon: "note-sticky", tooltip: null, command: null, alignment: "right" as const };
        const h = Object.assign(host(pkg({ status_items: [item] })), { setStatusItem: vi.fn() });
        const state = await ready(h);
        await handleBridgeRequest(h, state, "ui.setStatusItem", { id: "count", text: "3 notes", tone: "success", icon: "check" });
        expect(h.setStatusItem).toHaveBeenLastCalledWith("count", { text: "3 notes", tone: "success", icon: "check" });
        await handleBridgeRequest(h, state, "ui.setStatusItem", { id: "count" });
        expect(h.setStatusItem).toHaveBeenLastCalledWith("count", null);
        const code = async (params: Record<string, unknown>) => errorOf(await handleBridgeRequest(h, state, "ui.setStatusItem", params)).code;
        expect(await code({ id: "other", text: "x" })).toBe(ERR.NOT_FOUND);
        expect(await code({ id: "count", text: "x".repeat(41) })).toBe(ERR.INVALID_PARAMS);
        expect(await code({ id: "count", text: "  " })).toBe(ERR.INVALID_PARAMS);
        expect(await code({ id: "count", icon: 'x" onclick="' })).toBe(ERR.INVALID_PARAMS);
        expect(await code({ id: "count", tone: "attention" })).toBe(ERR.INVALID_PARAMS);
        expect(h.setStatusItem).toHaveBeenCalledTimes(2);
    });
});

describe("permissions", () => {
    it("opens the package's own views freely, any other view only with `panes`", async () => {
        const h = host();
        const state = await ready(h);
        expect("result" in (await handleBridgeRequest(h, state, "panes.open", { view: "ext:acme.notes/list" }))).toBe(true);
        const e = errorOf(await handleBridgeRequest(h, state, "panes.open", { view: "term" }));
        expect(e.code).toBe(ERR.PERMISSION_DENIED);
        expect(e.data).toEqual({ permission: "panes" });
        const granted = host(pkg({ granted: ["panes"] }));
        const s2 = await ready(granted);
        expect("result" in (await handleBridgeRequest(granted, s2, "panes.open", { view: "term" }))).toBe(true);
    });

    it("never passes a command, a controller or a connection to a pane it opens", async () => {
        const h = host(pkg({ granted: ["panes"] }));
        const state = await ready(h);
        const hostile = {
            controller: "cmd",
            cmd: "whoami",
            "cmd:args": ["/c", "calc"],
            "cmd:runonstart": true,
            "cmd:interactive": true,
            connection: "ssh://attacker",
            "cmd:cwd": "C:\\",
        };
        for (const view of ["term", "agent", "browser", "drone", "ext:other.widget/main", "constructor", "__proto__", "toString"]) {
            expect("result" in (await handleBridgeRequest(h, state, "panes.open", { view, meta: hostile }))).toBe(true);
            expect(h.openPane).toHaveBeenLastCalledWith(view, {}, "right");
        }
    });

    it("opens another pane on a section, and a browser on a web address only", async () => {
        const h = host(pkg({ granted: ["panes"] }));
        const state = await ready(h);
        await handleBridgeRequest(h, state, "panes.open", { view: "warden", meta: { "warden:section": "jobs", cmd: "x" } });
        expect(h.openPane).toHaveBeenLastCalledWith("drone", { "drone:section": "drones" }, "right");
        await handleBridgeRequest(h, state, "panes.open", { view: "swarm", meta: { "swarm:section": "broadcast", cmd: "x" } });
        expect(h.openPane).toHaveBeenLastCalledWith("swarm", { "swarm:section": "broadcast" }, "right");
        // The Kanban moved from Warden to the Swarm and then out of it: either old call opens the Kanban pane (MOVED_SECTIONS).
        await handleBridgeRequest(h, state, "panes.open", { view: "warden", meta: { "warden:section": "kanban", cmd: "x" } });
        expect(h.openPane).toHaveBeenLastCalledWith("kanban", {}, "right");
        await handleBridgeRequest(h, state, "panes.open", { view: "swarm", meta: { "swarm:section": "kanban" } });
        expect(h.openPane).toHaveBeenLastCalledWith("kanban", {}, "right");
        // Warden's Vault, History and Audit sections are panes of their own now, and the Vault's section carries over.
        await handleBridgeRequest(h, state, "panes.open", { view: "warden", meta: { "warden:section": "vault", "vault:section": "cards" } });
        expect(h.openPane).toHaveBeenLastCalledWith("vault", { "vault:section": "cards" }, "right");
        await handleBridgeRequest(h, state, "panes.open", { view: "warden", meta: { "warden:section": "audit" } });
        expect(h.openPane).toHaveBeenLastCalledWith("audit", {}, "right");
        // The History pane is Audit's Conversations section; the call needs no meta (the SDK makes it optional), and
        // with none it opens the same pane as with an empty one. (The section key itself needs Audit's sections registered, which this file does not do.)
        await handleBridgeRequest(h, state, "panes.open", { view: "history", meta: {} });
        const withMeta = vi.mocked(h.openPane).mock.calls.at(-1) as unknown[] | undefined;
        expect(withMeta?.[0]).toBe("audit");
        await handleBridgeRequest(h, state, "panes.open", { view: "history" });
        expect(vi.mocked(h.openPane).mock.calls.at(-1)).toEqual(withMeta);
        // A retired section says where it went instead of opening something else.
        const gone = await handleBridgeRequest(h, state, "panes.open", { view: "warden", meta: { "warden:section": "lan" } });
        expect(JSON.stringify(gone)).toMatch(/that section is gone: LAN peers are in the status bar/);
        await handleBridgeRequest(h, state, "panes.open", { view: "warden", meta: { "vault:section": "nope", "vault:request": "r1" } });
        expect(h.openPane).toHaveBeenLastCalledWith("drone", { "drone:section": "drones" }, "right");
        // Through an old view name, the section would land under a key the pane doesn't read: dropped.
        await handleBridgeRequest(h, state, "panes.open", { view: "old-memory", meta: { "old-memory:section": "skills", "memory:section": "skills" } });
        expect(h.openPane).toHaveBeenLastCalledWith("old-memory", {}, "right");
        // A section the pane doesn't declare is dropped.
        await handleBridgeRequest(h, state, "panes.open", { view: "warden", meta: { "warden:section": "nope" } });
        expect(h.openPane).toHaveBeenLastCalledWith("drone", { "drone:section": "drones" }, "right");
        // Another pane's section key does nothing on this one.
        await handleBridgeRequest(h, state, "panes.open", { view: "memory", meta: { "warden:section": "jobs" } });
        expect(h.openPane).toHaveBeenLastCalledWith("memory", {}, "right");
        await handleBridgeRequest(h, state, "panes.open", { view: "browser", meta: { url: "https://example.com/a" } });
        expect(h.openPane).toHaveBeenLastCalledWith("browser", { url: "https://example.com/a" }, "right");
        // A large key that is dropped doesn't count against the 64 KB.
        await handleBridgeRequest(h, state, "panes.open", { view: "browser", meta: { url: "https://example.com/b", state: "x".repeat(70 * 1024) } });
        expect(h.openPane).toHaveBeenLastCalledWith("browser", { url: "https://example.com/b" }, "right");
        for (const url of ["file:///C:/Windows/win.ini", "javascript:alert(1)", "agentmux://x", 7]) {
            await handleBridgeRequest(h, state, "panes.open", { view: "browser", meta: { url } });
            expect(h.openPane).toHaveBeenLastCalledWith("browser", {}, "right");
        }
    });

    it("keeps meta for the widget's own pane under its namespace, where meta.get finds it", async () => {
        const h = host();
        const state = await ready(h);
        await handleBridgeRequest(h, state, "panes.open", { view: "ext:acme.notes/list", meta: { filter: "open", controller: "cmd" }, split: "down" });
        expect(h.openPane).toHaveBeenLastCalledWith("ext:acme.notes/list", { "widget:acme.notes:filter": "open", "widget:acme.notes:controller": "cmd" }, "down");
        const big = errorOf(await handleBridgeRequest(h, state, "panes.open", { view: "ext:acme.notes/list", meta: { text: "x".repeat(70 * 1024) } }));
        expect(big.code).toBe(ERR.LIMIT_EXCEEDED);
        expect(big.data).toEqual({ limit: "meta" });
        // The keys meta.set accepts, so the pane can change or delete each one later.
        for (const key of ["", "k".repeat(201)]) {
            const bad = errorOf(await handleBridgeRequest(h, state, "panes.open", { view: "ext:acme.notes/list", meta: { [key]: 1 } }));
            expect(bad.code).toBe(ERR.INVALID_PARAMS);
        }
        // Bytes, as meta.set counts them: 30,000 three-byte characters are 90 KB.
        const wide = errorOf(await handleBridgeRequest(h, state, "panes.open", { view: "ext:acme.notes/list", meta: { text: "€".repeat(30_000) } }));
        expect(wide.code).toBe(ERR.LIMIT_EXCEEDED);
    });

    it("refuses a method whose permission wasn't granted, naming it", async () => {
        const h = host();
        const state = await ready(h);
        const cases: [string, string][] = [
            ["storage.get", "storage"],
            ["files.pick", "files"],
            ["clipboard.writeText", "clipboard:write"],
            ["ui.openUrl", "links:open"],
            ["agents.list", "agents:read"],
            ["agents.details", "agents:details"],
            ["agents.send", "agents:send"],
            ["tasks.list", "tasks:read"],
            ["waiting.list", "waiting:read"],
            ["waiting.open", "waiting:read"],
            ["drones.list", "drones:read"],
        ];
        for (const [method, permission] of cases) {
            const e = errorOf(await handleBridgeRequest(h, state, method, { key: "k", text: "t", agent: "a" }));
            expect(e.code, method).toBe(ERR.PERMISSION_DENIED);
            expect(e.data).toEqual({ permission });
        }
        const e = errorOf(await handleBridgeRequest(h, state, "net.fetch", { url: "https://api.github.com/user" }));
        expect(e.data).toEqual({ permission: "net:https://api.github.com" });
    });

    it("says an address isn't absolute before it speaks of a permission, and asks the permission of every absolute one", async () => {
        const h = host(pkg({ granted: ["net:https://api.github.com"] }));
        h.srv = vi.fn(async () => ({}));
        const state = await ready(h);
        const fetchError = async (params: Record<string, unknown>) => errorOf(await handleBridgeRequest(h, state, "net.fetch", params));
        for (const url of ["/user", "user", "//api.github.com/user", "api.github.com/user", "https://", "", undefined, null]) {
            const e = await fetchError({ url });
            expect(e.code, String(url)).toBe(ERR.INVALID_PARAMS);
            expect(e.message).toContain("absolute");
        }
        expect((await fetchError({})).code).toBe(ERR.INVALID_PARAMS);
        const denied: [string, string][] = [
            ["http://api.github.com/user", "net:http://api.github.com"],
            ["https://api.github.com:8443/user", "net:https://api.github.com:8443"],
            ["https://api.github.com@evil.example/user", "net:https://evil.example"],
            ["http://127.0.0.1/", "net:http://127.0.0.1"],
            ["file:///etc/hosts", "net:null"],
            ["data:text/plain,hi", "net:null"],
            ["javascript:1", "net:null"],
        ];
        for (const [url, permission] of denied) {
            const e = await fetchError({ url });
            expect(e.code, url).toBe(ERR.PERMISSION_DENIED);
            expect(e.data).toEqual({ permission });
        }
        expect(h.srv).not.toHaveBeenCalled();
        expect(await handleBridgeRequest(h, state, "net.fetch", { url: "https://api.github.com/user" })).toEqual({ result: {} });
    });

    it("matches net origins exactly, subdomains only under *., ports included", () => {
        const u = (s: string) => new URL(s);
        expect(originMatches("https://api.github.com", u("https://api.github.com/x"))).toBe(true);
        expect(originMatches("https://api.github.com", u("http://api.github.com/x"))).toBe(false);
        expect(originMatches("https://api.github.com", u("https://evil.api.github.com/x"))).toBe(false);
        expect(originMatches("https://*.example.com", u("https://a.example.com/x"))).toBe(true);
        expect(originMatches("https://*.example.com", u("https://example.com/x"))).toBe(false);
        expect(originMatches("https://*.example.com", u("https://example.com.evil.net/x"))).toBe(false);
        expect(originMatches("http://127.0.0.1:8188", u("http://127.0.0.1:8188/prompt"))).toBe(true);
        expect(originMatches("http://127.0.0.1:8188", u("http://127.0.0.1:9999/"))).toBe(false);
        const p = pkg({ granted: ["net:https://api.github.com"] });
        expect(permissionFor("net.fetch", { url: "https://api.github.com/user" }, p)).toBeNull();
    });

    it("answers an unknown method with method-not-found", async () => {
        const h = host();
        const state = await ready(h);
        expect(errorOf(await handleBridgeRequest(h, state, "app.quit", {})).code).toBe(ERR.METHOD_NOT_FOUND);
    });
});

describe("the calls W3 adds", () => {
    const granted = ["storage", "files", "clipboard:write", "agents:read", "agents:send", "net:https://api.github.com"];

    it("passes srv's methods through the pane's session, once granted", async () => {
        const h = host(pkg({ granted }));
        h.srv = vi.fn(async (method: string) => (method === "storage.get" ? { value: { n: 1 } } : { agents: [] }));
        const state = await ready(h);
        expect(await handleBridgeRequest(h, state, "storage.get", { key: "k" })).toEqual({ result: { value: { n: 1 } } });
        expect(h.srv).toHaveBeenCalledWith("storage.get", { key: "k" });
        await handleBridgeRequest(h, state, "agents.list", {});
        expect(errorOf(await handleBridgeRequest(h, state, "storage.set", { value: 1 })).code).toBe(ERR.INVALID_PARAMS);
    });

    it("hands back srv's refusal with its code and data", async () => {
        const h = host(pkg({ granted }));
        h.srv = vi.fn(async () => {
            throw new Error('call widgets.call error: widget-error:{"code":1002,"message":"a widget\'s storage is limited to 5 MB","data":{"limit":"storage"}}');
        });
        const state = await ready(h);
        const e = errorOf(await handleBridgeRequest(h, state, "storage.set", { key: "k", value: "x" }));
        expect(e).toEqual({ code: ERR.LIMIT_EXCEEDED, message: "a widget's storage is limited to 5 MB", data: { limit: "storage" } });
        h.srv = vi.fn(async () => {
            throw new Error("socket closed");
        });
        expect(errorOf(await handleBridgeRequest(h, state, "agents.list", {})).code).toBe(ERR.INTERNAL);
    });

    it("gives picked files' contents, never a path, and reports a cancel", async () => {
        const h = host(pkg({ granted }));
        h.pickFiles = vi.fn(async () => [new File([new Uint8Array([104, 105])], "a.txt", { type: "text/plain" })]);
        const state = await ready(h);
        const r = (await handleBridgeRequest(h, state, "files.pick", { accept: [".txt"] })) as { result: { files: unknown[] } };
        expect(r.result.files).toEqual([{ name: "a.txt", type: "text/plain", size: 2, dataBase64: "aGk=" }]);
        expect(h.pickFiles).toHaveBeenCalledWith([".txt"], false);
        h.pickFiles = vi.fn(async () => null);
        expect(errorOf(await handleBridgeRequest(h, state, "files.pick", {})).code).toBe(ERR.CANCELLED);
        h.pickFiles = vi.fn(async () => {
            throw new BridgeError(ERR.UNAVAILABLE, "files.pick opens a dialog only from a click");
        });
        expect(errorOf(await handleBridgeRequest(h, state, "files.pick", {})).code).toBe(ERR.UNAVAILABLE);
    });

    it("saves the decoded bytes, and copies text", async () => {
        const h = host(pkg({ granted }));
        h.saveFile = vi.fn(async () => true);
        h.writeClipboard = vi.fn(async () => {});
        const state = await ready(h);
        expect(await handleBridgeRequest(h, state, "files.save", { name: "out.txt", dataBase64: "aGk=" })).toEqual({ result: { saved: true } });
        expect(h.saveFile).toHaveBeenCalledWith("out.txt", "", new Uint8Array([104, 105]));
        expect(errorOf(await handleBridgeRequest(h, state, "files.save", { name: "x", dataBase64: "%%" })).code).toBe(ERR.INVALID_PARAMS);
        await handleBridgeRequest(h, state, "clipboard.writeText", { text: "copied" });
        expect(h.writeClipboard).toHaveBeenCalledWith("copied");
    });

    it("names the clipboard's limit, and keeps invalid-params for what isn't text", async () => {
        const h = host(pkg({ granted }));
        h.writeClipboard = vi.fn(async () => {});
        const state = await ready(h);
        const copy = (text?: unknown) => handleBridgeRequest(h, state, "clipboard.writeText", { text });
        const big = errorOf(await copy("x".repeat(1024 * 1024 + 1)));
        expect(big.code).toBe(ERR.LIMIT_EXCEEDED);
        expect(big.data).toEqual({ limit: "clipboard" });
        for (const wrong of [undefined, null, 5, ["a"], { length: 1024 * 1024 + 1 }]) expect(errorOf(await copy(wrong)).code).toBe(ERR.INVALID_PARAMS);
        expect(h.writeClipboard).not.toHaveBeenCalled();
        expect(await copy("x".repeat(1024 * 1024))).toEqual({ result: {} });
    });

    it("says unavailable where this host can't do it", async () => {
        const h = host(pkg({ granted }));
        const state = await ready(h);
        expect(errorOf(await handleBridgeRequest(h, state, "files.pick", {})).code).toBe(ERR.UNAVAILABLE);
        expect(errorOf(await handleBridgeRequest(h, state, "net.fetch", { url: "https://api.github.com/user" })).code).toBe(ERR.UNAVAILABLE);
    });
});

describe("a request that is too big", () => {
    const origin = "https://api.github.com";
    const tooBig = 10 * 1024 * 1024 + 1;

    it("is refused before it is sent, as bytes and as text", async () => {
        const h = host(pkg({ granted: [`net:${origin}`] }));
        h.srv = vi.fn(async () => ({}));
        const state = await ready(h);
        const base64Of = (bytes: number) => "A".repeat(Math.ceil((bytes * 4) / 3));
        for (const body of [{ bodyBase64: base64Of(tooBig) }, { body: "é".repeat(tooBig / 2 + 1) }]) {
            const e = errorOf(await handleBridgeRequest(h, state, "net.fetch", { url: origin, method: "POST", ...body }));
            expect(e).toMatchObject({ code: ERR.LIMIT_EXCEEDED, data: { limit: "requestBody" } });
        }
        expect(h.srv).not.toHaveBeenCalled();
        await handleBridgeRequest(h, state, "net.fetch", { url: origin, method: "POST", bodyBase64: base64Of(tooBig - 1) });
        expect(h.srv).toHaveBeenCalledTimes(1);
    });

    it("is an error with a code when the window's socket won't take it", async () => {
        const h = host(pkg({ granted: ["storage"] }));
        h.srv = vi.fn(async () => {
            throw new Error(MessageTooLargeError);
        });
        expect(errorOf(await handleBridgeRequest(h, await ready(h), "storage.set", { key: "k", value: 1 }))).toMatchObject({ code: ERR.LIMIT_EXCEEDED });
    });
});

describe("the pane host the loader imports", () => {
    // The loader imports "./sandboxed-widget-host" with no extension: a stale
    // .ts beside the real .tsx would win and leave sandboxed widgets unable
    // to run (a merge brought W1's placeholder back once).
    it("is the iframe host, with no placeholder beside it", () => {
        const here = (name: string) => existsSync(new URL(name, import.meta.url));
        expect(here("./sandboxed-widget-host.tsx")).toBe(true);
        expect(here("./sandboxed-widget-host.ts")).toBe(false);
    });
});
