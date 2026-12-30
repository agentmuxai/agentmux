// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** `Zoom check` and `fit` on a whole tab: a pane with no pane zoom is listed apart and never counts against `ok`. */

import { beforeEach, describe, expect, it, vi } from "vitest";

const views = new Map<string, string>();
const metas = new Map<string, Record<string, unknown>>();

vi.mock("@/app/store/global", () => ({
    MOS: {
        makeORef: (type: string, id: string) => `${type}:${id}`,
        getObjectValue: (oref: string) => ({ meta: metas.get(oref.slice(oref.indexOf(":") + 1)) ?? {} }),
    },
}));
vi.mock("@/app/store/block-component-registry", () => ({
    getBlockComponentModel: (id: string) => (views.has(id) ? { viewModel: { viewType: views.get(id) } } : undefined),
    getFocusedBlockId: () => undefined,
    getAllBlockComponentModelEntries: () => Array.from(views.entries()).map(([id, vt]) => [id, { viewModel: { viewType: vt } }]),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { SetMetaCommand: () => Promise.resolve(undefined) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const history: { id?: string; message?: string }[] = [];
const actions = new Map<string, () => void>();
vi.mock("@/app/notification/notification-history", async (orig) => ({
    ...(await orig<object>()),
    recordNotification: (n: { id?: string; message?: string; history?: boolean }) => void (n.history !== false && history.push(n)),
    markNotificationRead: () => {},
}));
vi.mock("@/app/notification/usenotification", () => ({ setNotificationAction: (key: string, fn: () => void) => void actions.set(key, fn) }));

import { stubPaneTab } from "@/app/block/pane-tab-test-utils";
import { registerPaneTab } from "@/app/store/pane-tab-registry";
registerPaneTab(stubPaneTab("kanban", { capabilities: { paneZoom: {} } }));
registerPaneTab(stubPaneTab("widgetview"));

import { getBlockZoom } from "./zoom";
import { zoomCheck, zoomFit, zoomPrompt, zoomSet } from "./zoom-agent";

/** A laid-out pane body, which jsdom has no layout for. */
function pane(id: string, view: string): void {
    views.set(id, view);
    const host = document.createElement("div");
    host.setAttribute("data-blockid", id);
    const body = document.createElement("div");
    body.className = "block-content";
    body.getBoundingClientRect = () => ({ left: 0, top: 0, right: 100, bottom: 100, width: 100, height: 100, x: 0, y: 0, toJSON: () => ({}) }) as DOMRect;
    host.append(body);
    document.body.append(host);
}

beforeEach(() => {
    document.body.innerHTML = "";
    views.clear();
    metas.clear();
    pane("k1", "kanban");
    pane("w1", "widgetview");
});

describe("a whole-tab check", () => {
    it("lists a pane with no pane zoom apart, and ok depends on the others", () => {
        const r = zoomCheck({ blocks: ["k1", "w1"], all: true }) as { ok: boolean; panes: { block: string }[]; not_zoomable?: { block: string; view?: string }[] };
        expect(r.panes.map((p) => p.block)).toEqual(["k1"]);
        expect(r.not_zoomable).toEqual([{ block: "w1", view: "widgetview" }]);
        expect(r.ok).toBe(true);
    });

    it("still refuses a pane that was named, whose view has no pane zoom", () => {
        const r = zoomCheck({ blocks: ["k1", "w1"] }) as { ok: boolean; panes: { block: string; fits: boolean; error?: string }[]; not_zoomable?: unknown };
        expect(r.ok).toBe(false);
        expect(r.panes.find((p) => p.block === "w1")).toMatchObject({ fits: false, error: "unsupported_view" });
        expect(r.not_zoomable).toBeUndefined();
    });
});

describe("a whole-tab fit", () => {
    it("is ok when every pane that can be zoomed fits, and names the ones that cannot", () => {
        const r = zoomFit({ agent: "jory", blocks: ["k1", "w1"], all: true, apply: false }) as { ok: boolean; refused: unknown[]; results: { block: string }[]; not_zoomable?: { block: string }[] };
        expect(r.ok).toBe(true);
        expect(r.refused).toEqual([]);
        expect(r.results.map((x) => x.block)).toEqual(["k1"]);
        expect(r.not_zoomable?.map((x) => x.block)).toEqual(["w1"]);
    });

    it("refuses a named pane with no pane zoom, so ok is false", () => {
        const r = zoomFit({ agent: "jory", blocks: ["w1"], apply: false }) as { ok: boolean; refused: { block: string; error: string }[] };
        expect(r.ok).toBe(false);
        expect(r.refused[0]).toMatchObject({ block: "w1", error: "unsupported_view" });
    });
});

describe("the window's prompt check, asked by srv before it zooms a browser pane", () => {
    it("is ok with nothing waiting on the person", () => {
        expect(zoomPrompt({ block: "b1" })).toEqual({ ok: true });
    });

    it("refuses as person_prompt_showing while a prompt over the window or in that pane is open", () => {
        const prompt = document.createElement("div");
        prompt.setAttribute("data-operator-only", "");
        document.body.append(prompt);
        expect(zoomPrompt({ block: "b1" })).toMatchObject({ ok: false, error: "person_prompt_showing" });
    });

    it("is not held by a prompt open in another pane", () => {
        const prompt = document.createElement("div");
        prompt.setAttribute("data-operator-only", "");
        document.querySelector('[data-blockid="k1"]')!.append(prompt);
        expect(zoomPrompt({ block: "b1" })).toEqual({ ok: true });
        expect(zoomPrompt({ block: "k1" })).toMatchObject({ error: "person_prompt_showing" });
    });
});

describe("an agent that zooms a pane twice", () => {
    it("has one Undo back to the first value, and a history row for each change", () => {
        zoomSet({ agent: "jory", target: "pane", block: "k1", value: 0.8 });
        zoomSet({ agent: "jory", target: "pane", block: "k1", value: 0.9 });
        expect(history).toHaveLength(2);
        expect(new Set(history.map((n) => n.id)).size).toBe(2);
        actions.get("zoom-agent:jory:undo")!();
        expect(getBlockZoom("k1") ?? 1).toBe(1);
    });
});
