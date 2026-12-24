// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * A sandboxed widget pane that is magnified or moved in the layout (its view mounts again, which builds a new frame) keeps
 * running: the new frame's first load starts a new session. A frame that loads a second time has gone to another page and
 * is stopped (#48688).
 */
import { cleanup, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { WidgetPackageInfo, WidgetPaneInfo } from "@/app/store/rpc-api/widgets";
import { markWindowThemeSettled } from "@/app/store/window-appearance";
import { themeTokens } from "@/app/themes/theme-tokens";

vi.mock("@/app/backdrop/scope", () => ({ getPaneScope: () => () => undefined }));
vi.mock("@/app/store/block-layout-actions", () => ({ createBlockSplitHorizontally: async () => {}, createBlockSplitVertically: async () => {} }));
vi.mock("@/app/store/flash-notifications", async (orig) => ({ ...(await orig<object>()), pushNotification: () => {} }));
vi.mock("@/app/store/mps", async (orig) => ({ ...(await orig<object>()), onMuxEvent: () => () => {} }));
const srv = vi.hoisted(() => ({ session: vi.fn(), call: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { WidgetsSessionCommand: srv.session, WidgetsCallCommand: srv.call } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/misc-utils", () => ({ getHostName: () => "host" }));
vi.mock("@/app/store/srv-info", () => ({ UI_VERSION: "1" }));
vi.mock("@/layout/index", () => ({ addWidgetAsPaneTab: async () => {} }));
vi.mock("@/layout/lib/layoutModelHooks", () => ({ getLayoutModelForStaticTab: () => ({}) }));
vi.mock("@/util/clipboard", () => ({ writeText: async () => {} }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://localhost:1" }));
vi.mock("./widget-panes", () => ({ setStatusLook: () => {} }));

import { makeSandboxedPaneManifest } from "./sandboxed-widget-host";

const pkg = { id: "acme.clock", name: "Clock", hash: "h", files_url: "/w/acme.clock/", granted: [] } as unknown as WidgetPackageInfo;
const pane = { view: "ext:acme.clock/main", label: "Clock", icon: "clock", entry: "index.html" } as unknown as WidgetPaneInfo;
const ctx = {
    blockId: "blk-1",
    meta: () => ({}),
    setMeta: async () => {},
    isFocused: () => false,
    visibility: () => "active",
} as never;

afterEach(() => {
    cleanup();
    markWindowThemeSettled("omarchy-anduril-bluechip");
});

/** The frame in the container, with what the host posts to it (the connect message) recorded. */
function frameOf(container: HTMLElement): { el: HTMLIFrameElement; posts: unknown[] } {
    const el = container.querySelector("iframe") as HTMLIFrameElement;
    const posts: unknown[] = [];
    vi.spyOn(el.contentWindow!, "postMessage").mockImplementation(((m: unknown) => {
        posts.push(m);
    }) as never);
    return { el, posts };
}

const connects = (posts: unknown[]) => posts.filter((m) => (m as { type?: string })?.type === "agentmux:connect").length;

describe("a sandboxed widget pane that mounts again", () => {
    it("connects on its first load", () => {
        const inst = makeSandboxedPaneManifest(pkg, pane).create(ctx);
        const { container } = render(() => <>{inst.component({ ctx })}</>);
        const { el, posts } = frameOf(container);
        el.dispatchEvent(new Event("load"));
        expect(connects(posts)).toBe(1);
        expect(container.querySelector(".sandboxed-widget-failure")).toBeNull();
        inst.dispose?.();
    });

    it("keeps running when the view mounts again (a magnify or a move), on a new session", () => {
        const inst = makeSandboxedPaneManifest(pkg, pane).create(ctx);
        const first = render(() => <>{inst.component({ ctx })}</>);
        const a = frameOf(first.container);
        a.el.dispatchEvent(new Event("load"));
        expect(connects(a.posts)).toBe(1);
        first.unmount();

        const second = render(() => <>{inst.component({ ctx })}</>);
        const b = frameOf(second.container);
        b.el.dispatchEvent(new Event("load"));
        expect(second.container.querySelector(".sandboxed-widget-failure")).toBeNull();
        expect(connects(b.posts)).toBe(1);
        inst.dispose?.();
    });

    it("keeps running when the same frame is moved to another parent and reloads (a magnify re-parents the pane)", async () => {
        const inst = makeSandboxedPaneManifest(pkg, pane).create(ctx);
        const { container } = render(() => <>{inst.component({ ctx })}</>);
        const a = frameOf(container);
        a.el.dispatchEvent(new Event("load"));
        expect(connects(a.posts)).toBe(1);

        // The frame is taken out of the document and put back elsewhere; the browser reloads it.
        const elsewhere = document.createElement("div");
        document.body.appendChild(elsewhere);
        elsewhere.appendChild(a.el);
        await Promise.resolve();
        const after = frameOf(elsewhere);
        after.el.dispatchEvent(new Event("load"));
        expect(document.querySelector(".sandboxed-widget-failure")).toBeNull();
        expect(connects(after.posts)).toBe(1);

        // A later load with no move in between is the widget going somewhere else.
        after.el.dispatchEvent(new Event("load"));
        expect(document.querySelector(".sandboxed-widget-failure")?.textContent).toContain("left its page");
        expect(connects(after.posts)).toBe(1);
        elsewhere.remove();
        inst.dispose?.();
    });

    it("a move before the first load does not excuse a later load: it still stops the widget", async () => {
        const inst = makeSandboxedPaneManifest(pkg, pane).create(ctx);
        const { container } = render(() => <>{inst.component({ ctx })}</>);
        const first = frameOf(container);
        // Moved before its initial document has loaded.
        const elsewhere = document.createElement("div");
        document.body.appendChild(elsewhere);
        elsewhere.appendChild(first.el);
        await Promise.resolve();
        const el = frameOf(elsewhere);
        el.el.dispatchEvent(new Event("load"));
        expect(connects(el.posts)).toBe(1);
        // A navigation with no move since: stopped, and no second connect.
        el.el.dispatchEvent(new Event("load"));
        expect(document.querySelector(".sandboxed-widget-failure")?.textContent).toContain("left its page");
        expect(connects(el.posts)).toBe(1);
        elsewhere.remove();
        inst.dispose?.();
    });

    it("stops a frame that loads a second time: it went to another page and gets no port", () => {
        const inst = makeSandboxedPaneManifest(pkg, pane).create(ctx);
        const { container } = render(() => <>{inst.component({ ctx })}</>);
        const { el, posts } = frameOf(container);
        el.dispatchEvent(new Event("load"));
        el.dispatchEvent(new Event("load"));
        expect(container.querySelector(".sandboxed-widget-failure")?.textContent).toContain("Clock left its page and was stopped.");
        expect(connects(posts)).toBe(1);
        inst.dispose?.();
    });

    it("still stops a mounted-again frame that then loads a second time", () => {
        const inst = makeSandboxedPaneManifest(pkg, pane).create(ctx);
        const first = render(() => <>{inst.component({ ctx })}</>);
        frameOf(first.container).el.dispatchEvent(new Event("load"));
        first.unmount();
        const second = render(() => <>{inst.component({ ctx })}</>);
        const b = frameOf(second.container);
        b.el.dispatchEvent(new Event("load"));
        b.el.dispatchEvent(new Event("load"));
        expect(second.container.querySelector(".sandboxed-widget-failure")?.textContent).toContain("left its page");
        expect(connects(b.posts)).toBe(1);
        inst.dispose?.();
    });
});

describe("a sandboxed widget's theme follows its pane's visibility", () => {
    const wait = (ms = 20) => new Promise((r) => setTimeout(r, ms));

    it("is not sent the theme while hidden, and is sent the current one when shown", async () => {
        markWindowThemeSettled("omarchy-anduril-bluechip");
        const [visibility, setVisibility] = createSignal<"active" | "dormant">("dormant");
        const localCtx = { ...(ctx as Record<string, unknown>), visibility } as never;
        const inst = makeSandboxedPaneManifest(pkg, pane).create(localCtx);
        const { container } = render(() => <>{inst.component({ ctx: localCtx })}</>);
        const el = container.querySelector("iframe") as HTMLIFrameElement;
        let widgetPort: MessagePort | undefined;
        vi.spyOn(el.contentWindow!, "postMessage").mockImplementation(((_m: unknown, _target: unknown, transfer?: unknown) => {
            if (Array.isArray(transfer) && transfer[0] instanceof MessagePort) widgetPort = transfer[0] as MessagePort;
        }) as never);
        const received: any[] = [];
        el.dispatchEvent(new Event("load"));
        expect(widgetPort).toBeDefined();
        widgetPort!.onmessage = (ev) => received.push(ev.data);
        widgetPort!.start();
        widgetPort!.postMessage({ jsonrpc: "2.0", id: 1, method: "hello", params: { protocol: 1 } });
        await wait();
        expect(received.some((m) => m.id === 1)).toBe(true);
        const themes = () => received.filter((m) => m.method === "theme");
        expect(themes()).toEqual([]);

        // The theme settles while the pane is hidden: the widget is not sent it.
        markWindowThemeSettled("omarchy-white");
        await wait();
        expect(themes()).toEqual([]);

        // Shown: the widget gets the current theme (light), from the table.
        setVisibility("active");
        await wait();
        expect(themes().length).toBe(1);
        expect(themes()[0].params.vars["--am-fg"]).toBe(themeTokens("omarchy-white")["--main-text-color"]);
        expect(themes()[0].params.mode).toBe("light");

        // Visible again: the next settle is sent.
        markWindowThemeSettled("omarchy-nord");
        await wait();
        expect(themes().length).toBe(2);
        expect(themes()[1].params.mode).toBe("dark");
        inst.dispose?.();
    });
});

describe("a sandboxed widget whose session srv has forgotten (it restarted)", () => {
    it("opens a new session and makes the call again", async () => {
        srv.session.mockResolvedValueOnce({ token: "old" }).mockResolvedValueOnce({ token: "new" });
        srv.call.mockImplementation(async (_c: unknown, req: { token: string }) => {
            if (req.token === "old") throw new Error(`widget-error:{"code":1005,"message":"this widget's session ended; reload it"}`);
            return { result: { value: 7 } };
        });
        const inst = makeSandboxedPaneManifest({ ...pkg, granted: ["storage"] } as WidgetPackageInfo, pane).create(ctx);
        const { container } = render(() => <>{inst.component({ ctx })}</>);
        const el = container.querySelector("iframe") as HTMLIFrameElement;
        let port: MessagePort | undefined;
        vi.spyOn(el.contentWindow!, "postMessage").mockImplementation(((_m: unknown, _target: unknown, transfer?: unknown) => {
            if (Array.isArray(transfer) && transfer[0] instanceof MessagePort) port = transfer[0] as MessagePort;
        }) as never);
        el.dispatchEvent(new Event("load"));
        const received: any[] = [];
        port!.onmessage = (ev) => received.push(ev.data);
        port!.start();
        const wait = () => new Promise((r) => setTimeout(r, 30));
        port!.postMessage({ jsonrpc: "2.0", id: 1, method: "hello", params: { protocol: 1 } });
        await wait();
        port!.postMessage({ jsonrpc: "2.0", id: 2, method: "storage.get", params: { key: "note" } });
        await wait();
        expect(received.find((m) => m.id === 2)?.result).toEqual({ value: 7 });
        expect(srv.session).toHaveBeenCalledTimes(2);
        inst.dispose?.();
    });
});
