// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Closing a sandboxed widget's pane: the widget gets about a second to save in its `dispose` handler. Its frame is moved
 * out of the pane without a reload, its port and srv session stay, and then all three go.
 */
import { cleanup, render } from "@solidjs/testing-library";
import { afterAll, afterEach, beforeAll, describe, expect, it, vi } from "vitest";
import type { WidgetPackageInfo, WidgetPaneInfo } from "@/app/store/rpc-api/widgets";

const srv = vi.hoisted(() => ({ log: [] as string[] }));

vi.mock("@/app/backdrop/scope", () => ({ getPaneScope: () => () => undefined }));
vi.mock("@/app/store/block-layout-actions", () => ({ createBlockSplitHorizontally: async () => {}, createBlockSplitVertically: async () => {} }));
vi.mock("@/app/store/flash-notifications", async (orig) => ({ ...(await orig<object>()), pushNotification: () => {} }));
vi.mock("@/app/store/mps", async (orig) => ({ ...(await orig<object>()), onMuxEvent: () => () => {} }));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        WidgetsSessionCommand: async () => ({ token: "t" }),
        WidgetsCallCommand: async (_client: unknown, req: { method: string }) => {
            srv.log.push(req.method);
            return { result: {} };
        },
        WidgetsEndSessionCommand: async () => {
            srv.log.push("end session");
        },
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/misc-utils", () => ({ getHostName: () => "host" }));
vi.mock("@/app/store/srv-info", () => ({ UI_VERSION: "1" }));
vi.mock("@/layout/index", () => ({ addWidgetAsPaneTab: async () => {} }));
vi.mock("@/layout/lib/layoutModelHooks", () => ({ getLayoutModelForStaticTab: () => ({}) }));
vi.mock("@/util/clipboard", () => ({ writeText: async () => {} }));
vi.mock("@/util/endpoints", () => ({ getWebServerEndpoint: () => "http://localhost:1" }));
vi.mock("./widget-panes", () => ({ setStatusLook: () => {} }));
vi.mock("./widget-waiting-live", () => ({
    followWaiting: () => ({ summary: () => ({ rows: [] }), go: async () => {}, dispose: () => srv.log.push("end waiting") }),
}));
vi.mock("./widget-waiting", async (orig) => ({ ...(await orig<object>()), waitingRows: () => [] }));

import { makeSandboxedPaneManifest } from "./sandboxed-widget-host";

const pkg = { id: "acme.notes", name: "Notes", hash: "h", files_url: "/w/acme.notes/", granted: ["storage"] } as unknown as WidgetPackageInfo;
const pane = { view: "ext:acme.notes/main", label: "Notes", icon: "note-sticky", entry: "index.html" } as unknown as WidgetPaneInfo;
const ctx = {
    blockId: "blk-1",
    meta: () => ({}),
    setMeta: async () => {},
    isFocused: () => false,
    visibility: () => "active",
} as never;

const wait = (ms = 20) => new Promise((r) => setTimeout(r, ms));

// jsdom has no `moveBefore`; the app's browser does, and it moves a frame without reloading it.
type Movable = { moveBefore?: (node: Node, child: Node | null) => void };
const proto = HTMLElement.prototype as unknown as Movable;
beforeAll(() => {
    proto.moveBefore = function (this: HTMLElement, node: Node, child: Node | null) {
        this.insertBefore(node, child);
    };
});
afterAll(() => {
    delete proto.moveBefore;
});
afterEach(() => {
    cleanup();
    srv.log.length = 0;
});

/** A connected pane, and the widget's end of its port. */
async function connected(of = pkg) {
    const inst = makeSandboxedPaneManifest(of, pane).create(ctx);
    const view = render(() => <>{inst.component({ ctx })}</>);
    const el = view.container.querySelector("iframe") as HTMLIFrameElement;
    let port: MessagePort | undefined;
    vi.spyOn(el.contentWindow!, "postMessage").mockImplementation(((_m: unknown, _target: unknown, transfer?: unknown) => {
        if (Array.isArray(transfer)) port = transfer[0] as MessagePort;
    }) as never);
    el.dispatchEvent(new Event("load"));
    const received: { id?: number; method?: string }[] = [];
    port!.onmessage = (ev) => received.push(ev.data);
    port!.start();
    port!.postMessage({ jsonrpc: "2.0", id: 1, method: "hello", params: { protocol: 1 } });
    await wait();
    return { inst, view, el, port: port!, received };
}

describe("closing a sandboxed widget's pane", () => {
    it("lets the widget save as it closes, then ends the session and removes the frame", async () => {
        const { inst, view, el, port, received } = await connected();
        // The pane leaves the screen first; the host disposes the view after that paint.
        view.unmount();
        inst.dispose?.();
        await wait();
        expect(el.isConnected).toBe(true);
        expect(received.some((m) => m.method === "dispose")).toBe(true);

        port.postMessage({ jsonrpc: "2.0", id: 2, method: "storage.set", params: { key: "draft", value: "last words" } });
        await wait();
        expect(srv.log).toEqual(["storage.set"]);
        expect(received.some((m) => m.id === 2)).toBe(true);

        await wait(1100);
        expect(el.isConnected).toBe(false);
        expect(srv.log).toEqual(["storage.set", "end session"]);
    });

    it("still answers what waits for you while the widget saves, then stops following it", async () => {
        const { inst, view, port, received } = await connected({ ...pkg, granted: ["waiting:read"] } as WidgetPackageInfo);
        view.unmount();
        inst.dispose?.();
        port.postMessage({ jsonrpc: "2.0", id: 2, method: "waiting.list", params: {} });
        await wait();
        expect(received.find((m) => m.id === 2)).toMatchObject({ result: { waiting: [] } });
        expect(srv.log).toEqual([]);

        await wait(1100);
        expect(srv.log).toEqual(["end waiting"]);
    });

    it("does not keep the frame of a widget it stopped", async () => {
        const { inst, el } = await connected();
        el.dispatchEvent(new Event("load"));
        await wait();
        expect(el.isConnected).toBe(false);
        inst.dispose?.();
    });
});
