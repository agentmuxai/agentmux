// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The first-run factory offer (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §5, §8 item 5):
 * the card shows only while unseen, "Not now" stores dismissed, the card is not a dialog, every type
 * stays in the scrolling list, and a click sends the template id and nothing else.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { Show } from "solid-js";
import { afterEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    stored: undefined as string | undefined,
    set: vi.fn(),
    templates: vi.fn(),
    panes: vi.fn(),
    input: vi.fn(),
    openPane: vi.fn(),
    openExternal: vi.fn(),
    activeTab: "",
    about: { version: "0.60.90", buildLabel: "0.60.90" } as { version?: string | null; buildLabel?: string | null } | null,
}));

vi.mock("@/app/store/ui-pref", () => ({
    getSettingPref: () => h.stored,
    setSettingPref: (...args: unknown[]) => h.set(...args),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        FactoryTemplatesCommand: (...args: unknown[]) => h.templates(...args),
        AgentOpenPanesCommand: (...args: unknown[]) => h.panes(...args),
        AgentInputCommand: (...args: unknown[]) => h.input(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/global", async (orig) => {
    const real = await orig<typeof import("@/app/store/global")>();
    return { ...real, atoms: { ...real.atoms, activeTabId: () => h.activeTab } };
});
vi.mock("@/util/app-api", () => ({
    getApi: () => ({
        openExternal: (...args: unknown[]) => h.openExternal(...args),
        getAboutModalDetails: () => h.about,
    }),
}));
vi.mock("@/app/store/palette-open-pane", () => ({
    openPane: (...args: unknown[]) => h.openPane(...args),
}));

import {
    FACTORY_DOCS_URL,
    factoryOfferBrief,
    factoryOfferTarget,
    factoryOfferDismissRecord,
    factoryOfferReachVisible,
    factoryOfferRecord,
    factoryOfferVisible,
} from "./factory-offer-state";
import { FactoryOfferCard, FactoryOfferLive, FactoryOfferSlot } from "./factory-offer";
import type { FactoryTemplateOption } from "./factory-templates";

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    h.stored = undefined;
    h.about = { version: "0.60.90", buildLabel: "0.60.90" };
    h.set.mockClear();
    h.templates.mockReset();
    h.panes.mockReset();
    h.input.mockReset();
    h.openPane.mockClear();
    h.openExternal.mockClear();
    h.activeTab = "";
});

function template(id: string, name: string): FactoryTemplateOption {
    return {
        id,
        type: name,
        name,
        purpose: `${name} purpose that must not be sent.`,
        version: 1,
        source: "builtin",
        preview: false,
        stages: [{ id: "backlog", name: "Backlog" }],
        gate_count: 1,
        staffing: [],
    } as FactoryTemplateOption;
}

const TYPES = ["Software", "Research", "Docs", "Support", "Personal", "Blank"].map((name) => template(name.toLowerCase(), name));

function clickNamed(root: HTMLElement, selector: string, text: string): void {
    const node = Array.from(root.querySelectorAll(selector)).find((el) => el.textContent?.includes(text));
    node?.dispatchEvent(new MouseEvent("click", { bubbles: true }));
}

describe("factory offer state", () => {
    it("shows only while unseen, and a dismiss records the release without returning later", () => {
        expect(factoryOfferVisible(undefined)).toBe(true);
        expect(factoryOfferVisible("")).toBe(true);
        expect(factoryOfferVisible("unseen")).toBe(true);
        expect(factoryOfferVisible("dismissed")).toBe(false);
        expect(factoryOfferVisible("dismissed@0.60.90")).toBe(false);
        expect(factoryOfferVisible("chosen")).toBe(false);
        expect(factoryOfferVisible("done")).toBe(false);
        expect(factoryOfferRecord("dismissed@later")).toBe("dismissed");
        expect(factoryOfferDismissRecord("0.60.90")).toBe("dismissed@0.60.90");
        expect(factoryOfferDismissRecord("  ")).toBe("dismissed");
    });

    it("builds the brief from the template id alone", () => {
        const brief = factoryOfferBrief("software");
        expect(brief).toContain("software");
        expect(brief).toContain("Factory create");
        expect(brief).toContain("staff: create");
        expect(brief).not.toContain("purpose");
    });

    it("sends the brief to the current tab's agent pane when one is open there", () => {
        const panes = [
            { block_id: "elsewhere", tab_id: "other-tab" },
            { block_id: "here", tab_id: "this-tab" },
        ];
        expect(factoryOfferTarget(panes, "this-tab")).toEqual({ status: "ready", blockId: "here" });
        // No pane in the current tab (or no tab known): the first usable pane, as before.
        expect(factoryOfferTarget(panes, "no-such-tab")).toEqual({ status: "ready", blockId: "elsewhere" });
        expect(factoryOfferTarget(panes)).toEqual({ status: "ready", blockId: "elsewhere" });
        expect(factoryOfferTarget(panes, "")).toEqual({ status: "ready", blockId: "elsewhere" });
        // Blank block ids never take the brief, in-tab or not.
        expect(factoryOfferTarget([{ block_id: " ", tab_id: "this-tab" }, { block_id: "there", tab_id: "other" }], "this-tab")).toEqual({ status: "ready", blockId: "there" });
        expect(factoryOfferTarget([{ block_id: " ", tab_id: "this-tab" }], "this-tab")).toEqual({ status: "stopped", blockId: null });
        expect(factoryOfferTarget(null)).toEqual({ status: "stopped", blockId: null });
        expect(factoryOfferTarget(undefined, "this-tab")).toEqual({ status: "stopped", blockId: null });
    });

    it("treats a loaded board with no factory as empty, and a loading ledger as not empty", () => {
        expect(factoryOfferReachVisible({ ledger: null, creating: false, forced: false })).toBe(false);
        expect(factoryOfferReachVisible({ ledger: { factory: null }, creating: false, forced: false })).toBe(true);
        expect(factoryOfferReachVisible({ ledger: { factory: { template: "software" } }, creating: false, forced: false })).toBe(false);
        expect(factoryOfferReachVisible({ ledger: { factory: null }, creating: true, forced: false })).toBe(false);
        expect(factoryOfferReachVisible({ ledger: { factory: { template: "software" } }, creating: false, forced: true })).toBe(true);
    });
});

describe("the offer card", () => {
    const card = (stored: string | null | undefined, agent: "ready" | "stopped" = "ready") =>
        render(() => (
            <Show when={factoryOfferVisible(stored)}>
                <FactoryOfferCard
                    mode="card"
                    templates={TYPES}
                    failed={false}
                    agent={agent}
                    onPick={() => undefined}
                    onDismiss={() => undefined}
                    onStart={() => undefined}
                    onDocs={() => undefined}
                />
            </Show>
        ));

    it("shows when unseen and hides when dismissed or chosen", () => {
        const unseen = card(null);
        expect(unseen.container.textContent).toContain("Set up a factory");
        expect(unseen.container.textContent).toContain("A factory is a board where agents hand work from idea to done, with checks along the way");
        cleanup();
        expect(card("dismissed").container.textContent).toBe("");
        cleanup();
        expect(card("chosen").container.textContent).toBe("");
        cleanup();
        expect(card("done").container.textContent).toBe("");
    });

    it("has no dialog, and every type stays inside the scrolling list", () => {
        const view = card("unseen");
        expect(view.container.querySelector("[role=dialog]")).toBeNull();
        const list = view.container.querySelector(".factory-offer__types");
        expect(list).not.toBeNull();
        for (const name of ["Software", "Research", "Docs", "Support", "Personal", "Blank"]) {
            expect(list?.textContent).toContain(name);
        }
    });

    it("reports a pick as the template id and nothing else", () => {
        const onPick = vi.fn();
        const view = render(() => (
            <FactoryOfferCard
                mode="card"
                templates={[template("software", "Software")]}
                failed={false}
                agent="ready"
                onPick={onPick}
                onDismiss={() => undefined}
                onStart={() => undefined}
                onDocs={() => undefined}
            />
        ));
        clickNamed(view.container, ".factory-template-option", "Software");
        expect(onPick.mock.calls).toEqual([["software"]]);
    });

    it("links to the docs page", () => {
        const view = card("unseen");
        expect(view.container.querySelector(".factory-offer__docs")?.getAttribute("href")).toBe(FACTORY_DOCS_URL);
    });

    it("goes compact when its pane is short and full again when the pane grows", async () => {
        let notify: ((entries: { contentRect: { height: number } }[]) => void) | null = null;
        const disconnect = vi.fn();
        vi.stubGlobal(
            "ResizeObserver",
            class {
                constructor(cb: (entries: { contentRect: { height: number } }[]) => void) {
                    notify = cb;
                }
                observe = vi.fn();
                disconnect = disconnect;
            }
        );
        const view = card("unseen");
        const offer = () => view.container.querySelector(".factory-offer");
        expect(offer()?.hasAttribute("data-compact")).toBe(false);
        notify?.([{ contentRect: { height: 200 } }]);
        await vi.waitFor(() => expect(offer()?.getAttribute("data-compact")).toBe("true"));
        notify?.([{ contentRect: { height: 387 } }]);
        await vi.waitFor(() => expect(offer()?.hasAttribute("data-compact")).toBe(false));
        cleanup();
        expect(disconnect).toHaveBeenCalled();
    });

    it("goes compact when the card's own content would overflow even in a tall pane", async () => {
        let notify: ((entries: { contentRect: { height: number } }[]) => void) | null = null;
        vi.stubGlobal(
            "ResizeObserver",
            class {
                constructor(cb: (entries: { contentRect: { height: number } }[]) => void) {
                    notify = cb;
                }
                observe = vi.fn();
                disconnect = vi.fn();
            }
        );
        const view = card("unseen");
        const offer = view.container.querySelector(".factory-offer") as HTMLElement;
        const list = view.container.querySelector(".factory-offer__types") as HTMLElement;
        Object.defineProperty(offer, "clientHeight", { configurable: true, value: 200 });
        Object.defineProperty(offer, "scrollHeight", { configurable: true, value: 260 });
        Object.defineProperty(list, "clientHeight", { configurable: true, value: 100 });
        notify?.([{ contentRect: { height: 619 } }]);
        await vi.waitFor(() => expect(offer.getAttribute("data-compact")).toBe("true"));
        Object.defineProperty(offer, "scrollHeight", { configurable: true, value: 180 });
        notify?.([{ contentRect: { height: 619 } }]);
        await vi.waitFor(() => expect(offer.hasAttribute("data-compact")).toBe(false));
    });
});

describe("the live offer", () => {
    it("persists Not now as dismissed at this release, and the card stays hidden for that record", async () => {
        h.templates.mockResolvedValue({ templates: TYPES });
        h.panes.mockResolvedValue({ panes: [{ block_id: "blk", agent_id: "lead", tab_id: "t", tab_name: "Lead", window_ids: [] }] });
        const view = render(() => <FactoryOfferSlot />);
        await vi.waitFor(() => expect(view.container.querySelector("[data-agent=ready]")).not.toBeNull());
        clickNamed(view.container, "button", "Not now");
        await vi.waitFor(() => expect(h.set).toHaveBeenCalledWith("factory:offer", "dismissed@0.60.90"));
        expect(factoryOfferVisible("dismissed@0.60.90")).toBe(false);
    });

    it("sends the template id in the fixed brief and nothing else about the template", async () => {
        h.templates.mockResolvedValue({ templates: [template("software", "Software")] });
        h.panes.mockResolvedValue({ panes: [{ block_id: "blk", agent_id: "lead", tab_id: "t", tab_name: "Lead", window_ids: [] }] });
        h.input.mockResolvedValue(undefined);
        const view = render(() => <FactoryOfferLive mode="card" />);
        await vi.waitFor(() => expect(view.container.querySelector("[data-agent=ready]")).not.toBeNull());
        clickNamed(view.container, ".factory-template-option", "Software");
        await vi.waitFor(() => expect(h.set).toHaveBeenCalledWith("factory:offer", "chosen"));
        expect(h.input).toHaveBeenCalledTimes(1);
        expect(h.input.mock.calls[0][1]).toEqual({ blockid: "blk", message: factoryOfferBrief("software") });
        const message = String(h.input.mock.calls[0][1].message);
        expect(message).not.toContain("must not be sent");
    });

    it("does not send or choose while no agent is running, and Start opens an agent pane", async () => {
        h.templates.mockResolvedValue({ templates: [template("software", "Software")] });
        h.panes.mockResolvedValue({ panes: [] });
        const view = render(() => <FactoryOfferLive mode="card" />);
        await vi.waitFor(() => expect(view.container.textContent).toContain("No agent is running"));
        clickNamed(view.container, ".factory-template-option", "Software");
        expect(h.input).not.toHaveBeenCalled();
        expect(h.set).not.toHaveBeenCalled();
        clickNamed(view.container, "button", "Start an agent");
        await vi.waitFor(() => expect(h.openPane).toHaveBeenCalledWith({ meta: { view: "agent" } }, true));
        expect(h.set).not.toHaveBeenCalled();
    });

    it("reads the panes again after Start, so a type can be sent once an agent is running", async () => {
        let running = false;
        h.templates.mockResolvedValue({ templates: [template("software", "Software")] });
        h.panes.mockImplementation(() =>
            Promise.resolve({
                panes: running ? [{ block_id: "blk", agent_id: "lead", tab_id: "t", tab_name: "Lead", window_ids: [] }] : [],
            }),
        );
        h.openPane.mockImplementation(() => {
            running = true;
            return Promise.resolve();
        });
        h.input.mockResolvedValue(undefined);
        const view = render(() => <FactoryOfferLive mode="card" />);
        await vi.waitFor(() => expect(view.container.textContent).toContain("No agent is running"));
        clickNamed(view.container, "button", "Start an agent");
        await vi.waitFor(() => expect(view.container.querySelector("[data-agent=ready]")).not.toBeNull());
        clickNamed(view.container, ".factory-template-option", "Software");
        await vi.waitFor(() => expect(h.set).toHaveBeenCalledWith("factory:offer", "chosen"));
        expect(h.input).toHaveBeenCalledTimes(1);
    });

    it("keeps the card unseen when the brief does not arrive, and says so", async () => {
        h.templates.mockResolvedValue({ templates: [template("software", "Software")] });
        h.panes.mockResolvedValue({ panes: [{ block_id: "blk", agent_id: "lead", tab_id: "t", tab_name: "Lead", window_ids: [] }] });
        h.input.mockRejectedValue(new Error("closed"));
        const view = render(() => <FactoryOfferLive mode="card" />);
        await vi.waitFor(() => expect(view.container.querySelector("[data-agent=ready]")).not.toBeNull());
        clickNamed(view.container, ".factory-template-option", "Software");
        await vi.waitFor(() => expect(view.container.textContent).toContain("That did not reach the agent. Try again."));
        expect(h.set).not.toHaveBeenCalled();
    });

    it("sends the brief to the agent in the current tab, not the first pane anywhere", async () => {
        h.activeTab = "here";
        h.templates.mockResolvedValue({ templates: [template("software", "Software")] });
        h.panes.mockResolvedValue({
            panes: [
                { block_id: "blk-elsewhere", agent_id: "other", tab_id: "elsewhere", tab_name: "Other", window_ids: [] },
                { block_id: "blk-here", agent_id: "lead", tab_id: "here", tab_name: "Here", window_ids: [] },
            ],
        });
        h.input.mockResolvedValue(undefined);
        const view = render(() => <FactoryOfferLive mode="card" />);
        await vi.waitFor(() => expect(view.container.querySelector("[data-agent=ready]")).not.toBeNull());
        clickNamed(view.container, ".factory-template-option", "Software");
        await vi.waitFor(() => expect(h.set).toHaveBeenCalledWith("factory:offer", "chosen"));
        expect(h.input.mock.calls[0][1]).toEqual({ blockid: "blk-here", message: factoryOfferBrief("software") });
    });

    it("sends from the always-reachable list without changing the one-time record", async () => {
        h.templates.mockResolvedValue({ templates: [template("software", "Software")] });
        h.panes.mockResolvedValue({ panes: [{ block_id: "blk", agent_id: "lead", tab_id: "t", tab_name: "Lead", window_ids: [] }] });
        h.input.mockResolvedValue(undefined);
        const view = render(() => <FactoryOfferLive mode="reach" />);
        await vi.waitFor(() => expect(view.container.querySelector("[data-agent=ready]")).not.toBeNull());
        clickNamed(view.container, ".factory-template-option", "Software");
        await vi.waitFor(() => expect(h.input).toHaveBeenCalledTimes(1));
        expect(h.set).not.toHaveBeenCalled();
    });
});
