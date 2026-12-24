// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The first-run factory offer (SPEC_FACTORY_MUXAPI_TEMPLATES_AND_FIRST_RUN_2026_12_20.md §5, §8 item 5):
 * the card shows only while unseen, "Not now" stores dismissed, the card is not a dialog, every type stays in the
 * scrolling list, a click on a type only shows it, and only "Create this factory" makes anything.
 */

import { cleanup, render } from "@solidjs/testing-library";
import { Show } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({
    stored: undefined as string | undefined,
    set: vi.fn(),
    templates: vi.fn(),
    plan: vi.fn(),
    create: vi.fn(),
    input: vi.fn(),
    now: 0,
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
        FactoryTemplateCommand: (...args: unknown[]) => h.plan(...args),
        FactoryCreateCommand: (...args: unknown[]) => h.create(...args),
        AgentInputCommand: (...args: unknown[]) => h.input(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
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
    factoryBeingMade,
    factoryOfferDismissRecord,
    factoryOfferReachVisible,
    factoryOfferRecord,
    factoryOfferVisible,
} from "./factory-offer-state";
import { FactoryOfferCard, FactoryOfferLive, FactoryOfferSlot } from "./factory-offer";
import { MAKE_GUARD_MS, type FactoryTemplateOption } from "./factory-templates";

beforeEach(() => {
    h.now = 1_000_000;
    vi.spyOn(Date, "now").mockImplementation(() => h.now);
    h.plan.mockResolvedValue({ template: { stages: [{ id: "backlog", name: "Backlog", takes: ["backlog"] }], gates: [] } });
    h.create.mockResolvedValue({ ok: true, board: { id: "b1", slug: "made", name: "Made" }, summary: "Made it", steps: [], staffing: [] });
});

afterEach(() => {
    cleanup();
    vi.unstubAllGlobals();
    h.stored = undefined;
    h.about = { version: "0.60.90", buildLabel: "0.60.90" };
    h.set.mockClear();
    h.templates.mockReset();
    h.plan.mockReset();
    h.create.mockReset();
    h.input.mockReset();
    h.openPane.mockClear();
    h.openExternal.mockClear();
    vi.restoreAllMocks();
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

    it("treats a loaded board with no factory as empty, and a loading ledger as not empty", () => {
        expect(factoryOfferReachVisible({ ledger: null, creating: false, forced: false })).toBe(false);
        expect(factoryOfferReachVisible({ ledger: { factory: null }, creating: false, forced: false })).toBe(true);
        expect(factoryOfferReachVisible({ ledger: { factory: { template: "software" } }, creating: false, forced: false })).toBe(false);
        expect(factoryOfferReachVisible({ ledger: { factory: null }, creating: true, forced: false })).toBe(false);
        expect(factoryOfferReachVisible({ ledger: { factory: { template: "software" } }, creating: false, forced: true })).toBe(true);
    });
});

describe("the offer card", () => {
    const card = (stored: string | null | undefined) =>
        render(() => (
            <Show when={factoryOfferVisible(stored)}>
                <FactoryOfferCard
                    mode="card"
                    templates={TYPES}
                    failed={false}
                    onMade={() => undefined}
                    onDismiss={() => undefined}
                    onDocs={() => undefined}
                />
            </Show>
        ));

    it("shows when unseen and hides when dismissed or chosen", () => {
        const unseen = card(null);
        expect(unseen.container.textContent).toContain("Set up a factory");
        expect(unseen.container.textContent).toContain("A factory is a set path that work follows from start to finish");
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

const buttonNamed = (root: HTMLElement, text: string) =>
    Array.from(root.querySelectorAll("button")).find((el) => el.textContent?.trim() === text);
const press = (node: Element | undefined, detail = 1) => node?.dispatchEvent(new MouseEvent("click", { bubbles: true, detail }));
const rows = (root: HTMLElement) => Array.from(root.querySelectorAll(".factory-template-option"));

async function offer(mode: "card" | "reach", onMade?: (slug: string, summary: string) => void) {
    h.templates.mockResolvedValue({ templates: TYPES });
    const view = render(() => <FactoryOfferLive mode={mode} onMade={onMade} />);
    await vi.waitFor(() => expect(rows(view.container).length).toBe(TYPES.length));
    return view;
}

describe("looking at a template", () => {
    it("persists Not now as dismissed at this release, and the card stays hidden for that record", async () => {
        h.templates.mockResolvedValue({ templates: TYPES });
        const view = render(() => <FactoryOfferSlot />);
        clickNamed(view.container, "button", "Not now");
        await vi.waitFor(() => expect(h.set).toHaveBeenCalledWith("factory:offer", "dismissed@0.60.90"));
        expect(factoryOfferVisible("dismissed@0.60.90")).toBe(false);
    });

    it("sends and creates nothing for clicks, double-clicks and Enter across templates", async () => {
        const view = await offer("card");
        for (let round = 0; round < 2; round++) {
            for (let i = 0; i < TYPES.length; i++) {
                const row = rows(view.container)[i];
                row.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
                press(row);
                press(row, 2);
                // What the person sees now: that one template, the question, and the way out.
                expect(view.container.textContent).toContain(`Create the “${TYPES[i].name}” factory?`);
                expect(rows(view.container).length).toBe(0);
                view.container.querySelector(".factory-look")?.dispatchEvent(new KeyboardEvent("keydown", { key: "Enter", bubbles: true }));
                press(buttonNamed(view.container, "Back"));
            }
        }
        expect(h.create).not.toHaveBeenCalled();
        expect(h.input).not.toHaveBeenCalled();
        expect(h.set).not.toHaveBeenCalled();
    });

    it("explains the factory, then the template: what goes in, what happens, where it waits and what comes out", async () => {
        const view = await offer("reach");
        expect(view.container.textContent).toContain("waits until a check passes or a person approves");
        press(rows(view.container)[0]);
        for (const heading of ["What goes in", "What happens", "Where it waits for you", "What comes out"]) {
            expect(view.container.textContent).toContain(heading);
        }
        expect(view.container.textContent).toContain("A person approves the spec before it is built");
    });

    it("ignores the second click of a double-click that lands on Create", async () => {
        const view = await offer("card");
        press(rows(view.container)[0]);
        h.now += MAKE_GUARD_MS - 1;
        press(buttonNamed(view.container, "Create this factory"), 2);
        expect(h.create).not.toHaveBeenCalled();
    });

    it("creates once however fast Create is pressed, with no agent, then shows the factory", async () => {
        const view = await offer("card");
        press(rows(view.container)[0]);
        h.now += MAKE_GUARD_MS;
        const create = buttonNamed(view.container, "Create this factory");
        for (let i = 0; i < 4; i++) press(create);
        await vi.waitFor(() => expect(h.openPane).toHaveBeenCalledWith({ meta: { view: "factory", "factory:board": "made" } }, true));
        expect(h.create).toHaveBeenCalledTimes(1);
        expect(h.create.mock.calls[0][1]).toEqual({ template: "software", name: "Software", staff: "none" });
        expect(h.input).not.toHaveBeenCalled();
        expect(h.set).toHaveBeenCalledWith("factory:offer", "chosen");
    });

    it("says what Create also does above the chart, where it is read before the button is pressed", async () => {
        const view = await offer("card");
        press(rows(view.container)[0]);
        const purpose = view.container.querySelector(".factory-look__text");
        expect(purpose?.nextElementSibling?.classList.contains("factory-look__makes")).toBe(true);
    });

    it("counts a factory as being made until its pane is there", async () => {
        let opened: () => void = () => {};
        h.openPane.mockImplementationOnce(() => new Promise<void>((resolve) => (opened = resolve)));
        const view = await offer("card");
        press(rows(view.container)[0]);
        h.now += MAKE_GUARD_MS;
        expect(factoryBeingMade()).toBe(false);
        press(buttonNamed(view.container, "Create this factory"));
        await vi.waitFor(() => expect(h.openPane).toHaveBeenCalled());
        expect(factoryBeingMade()).toBe(true);
        opened();
        await vi.waitFor(() => expect(factoryBeingMade()).toBe(false));
    });

    it("leaves nothing behind on Escape", async () => {
        const view = await offer("card");
        press(rows(view.container)[0]);
        view.container.querySelector(".factory-look")?.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
        expect(rows(view.container).length).toBe(TYPES.length);
        expect(h.create).not.toHaveBeenCalled();
        expect(h.set).not.toHaveBeenCalled();
    });

    it("in the Factory pane hands the new board to the pane, and ends the one-time card", async () => {
        const onMade = vi.fn();
        const view = await offer("reach", onMade);
        press(rows(view.container)[0]);
        h.now += MAKE_GUARD_MS;
        press(buttonNamed(view.container, "Create this factory"));
        await vi.waitFor(() => expect(onMade).toHaveBeenCalledWith("made", "Made it"));
        expect(h.openPane).not.toHaveBeenCalled();
        expect(h.set).toHaveBeenCalledWith("factory:offer", "chosen");
    });

    it("says why when the factory could not be created, and stays on the template", async () => {
        h.create.mockRejectedValue(new Error("no room"));
        const view = await offer("card");
        press(rows(view.container)[0]);
        h.now += MAKE_GUARD_MS;
        press(buttonNamed(view.container, "Create this factory"));
        await vi.waitFor(() => expect(view.container.textContent).toContain("Could not create the factory: no room"));
        expect(h.set).not.toHaveBeenCalled();
    });
});
