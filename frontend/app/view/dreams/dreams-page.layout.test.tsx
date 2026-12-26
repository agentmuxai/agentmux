// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Mind > Dreams in a narrow pane, measured in a real browser: nothing on the page is wider than it, so the page itself
 * never scrolls sideways (the metrics table does, in its own box). Renders the real page. Skips with no browser.
 */

import { join } from "node:path";
import { cleanup, fireEvent, render, screen } from "@solidjs/testing-library";
import * as sass from "sass";
import { afterEach, describe, expect, it, vi } from "vitest";
import { findBrowser, measureInBrowser } from "@/app/view/agent/components/layout-browser";

const rpc = vi.hoisted(() => ({
    DreamsListCommand: vi.fn(async (): Promise<unknown> => ({ dreams: [], second_model: false })),
    DreamsMetricsCommand: vi.fn(async (): Promise<unknown> => ({ answer: { taken_at_ms: 1_798_200_000_000, days: 30, agents: [] } })),
    ListAgentDefinitionsCommand: vi.fn(async (): Promise<unknown> => []),
}));
vi.mock("@/app/store/global", async (orig) => ({ ...(await orig<object>()), getSettingsKeyAtom: () => () => undefined }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: vi.fn(() => () => {}), muxEventSubscribe: vi.fn(() => () => {}) }));

import { DreamsManager } from "./dreams-manager";

const BROWSER = findBrowser();
const root = join(__dirname, "../../..");
const css = ["theme.scss", "element/ui/ui.scss", "element/ui/pane-parts.scss", "view/dreams/dreams-manager.scss", "view/dreams/dream-metrics-manager.scss"]
    .map((path) => sass.compile(join(root, "app", path), { loadPaths: [root] }).css)
    .join("\n");

const MEASURE = `
const out = {};
for (const page of document.querySelectorAll("[data-case]")) {
  const scroll = page.querySelector(".ui-pane-scroll");
  const over = [...scroll.querySelectorAll("*")].filter((e) => !e.closest(".metrics-scroll") && e.clientWidth > 0 && e.scrollWidth > e.clientWidth); // perf:allow-layout-read — measured once in the test's own browser
  out[page.dataset.case] = { view: scroll.clientWidth, content: scroll.scrollWidth, over: over.map((e) => (e.className.baseVal ?? e.className) + ": " + e.textContent.slice(0, 40)) };
}
const pre = document.createElement("pre"); pre.id = "result"; pre.textContent = JSON.stringify(out); document.body.appendChild(pre);
`;
type Measured = { view: number; content: number; over: string[] };

describe.skipIf(!BROWSER)("the Dreams page in a narrow pane", () => {
    afterEach(cleanup);

    it("is no wider than the pane, whichever group is open", async () => {
        const { container } = render(() => <DreamsManager />);
        await screen.findByText(/No dreams yet/);
        const passes = container.innerHTML;
        fireEvent.click(screen.getByRole("button", { name: /^Passes/ }));
        fireEvent.click(screen.getByRole("button", { name: "Metrics" }));
        await screen.findByText(/Nothing counted yet/);
        const metrics = container.innerHTML;
        rpc.DreamsMetricsCommand.mockRejectedValueOnce(new Error("UNAVAILABLE: could not read"));
        fireEvent.click(screen.getByRole("button", { name: "Refresh" }));
        await screen.findByText(/Couldn't load the metrics/);
        const failed = container.innerHTML;
        const pages = { passes, metrics, failed };
        // 111 px is a 240 px pane at 200% zoom, less the pane's own edges; the font is the widest the app is set in.
        const cases = [96, 111, 240].flatMap((w) => Object.entries(pages).map(([name, html]) => `<div data-case="${name} at ${w}" style="width:${w}px;height:400px">${html}</div>`));
        const page = `<!doctype html><meta charset="utf-8"><style>${css}\nbody{margin:0;overflow:auto;font-family:"Courier New","DejaVu Sans Mono",monospace}</style>${cases.join("")}<script>window.addEventListener("load",()=>{${MEASURE}})</script>`;
        const r = await measureInBrowser<Record<string, Measured>>(BROWSER!, page, { width: 800, height: 600 });
        expect(Object.keys(r)).toHaveLength(9);
        for (const [name, { view, content, over }] of Object.entries(r)) {
            expect(over, name).toEqual([]);
            expect(content, name).toBeLessThanOrEqual(view);
        }
    });
});
