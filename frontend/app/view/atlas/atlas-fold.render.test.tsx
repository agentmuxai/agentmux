// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The rows over the map in a small pane: what folds, what opens it again, and what survives the folding. */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { buildAtlasGraph, type AtlasAgent, type AtlasMachine } from "./atlas-graph";
import type { AtlasData } from "./atlas-model";
import { AtlasView } from "./atlas-view";

const LARGE = { w: 1000, h: 700 };
const SMALL = { w: 320, h: 300 };
let size = { ...LARGE };
let observers: (() => void)[] = [];
/** `focusWhenRendered` gives the focus once what a press or a resize shows is in the page: two microtasks later. */
const focusGiven = () => new Promise((done) => setTimeout(done, 0));
const resize = (to: typeof LARGE) => {
    size = { ...to };
    observers.forEach((run) => run());
};

beforeEach(() => {
    size = { ...LARGE };
    observers = [];
    vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => size.w);
    vi.spyOn(HTMLElement.prototype, "clientHeight", "get").mockImplementation(() => size.h);
    vi.stubGlobal(
        "ResizeObserver",
        class {
            constructor(run: () => void) {
                observers.push(run);
            }
            observe() {}
            disconnect() {}
        }
    );
});
afterEach(() => {
    cleanup();
    vi.restoreAllMocks();
    vi.unstubAllGlobals();
});

const machine = (key: string, note?: string): AtlasMachine => ({ key, title: key, badge: "LAN", platform: null, stale: false, seenAtMs: null, note }) as AtlasMachine;
const agent = (name: string, m: string) =>
    ({ key: `${m}/${name}`, name, state: "idle", line: null, machine: m, agentId: `id-${name}`, seat: null, blockId: null, remote: false, stale: false }) as unknown as AtlasAgent;

function open(at: typeof LARGE, machines = [machine("desk"), machine("lab")]) {
    size = { ...at };
    const agents = machines.map((m, i) => agent(`A${i}`, m.key));
    const [selected] = createSignal(new Set<string>());
    const [text, setText] = createSignal("");
    const [meta, setMeta] = createSignal<Record<string, unknown>>({ "atlas:layout": "seat" });
    const nop = () => {};
    const data = {
        graph: () => buildAtlasGraph(machines, agents),
        model: { selectedBlockIdsAtom: selected, otherInstancesAtom: () => null, fleetActionInFlightAtom: () => false, lastFleetResultAtom: () => null, fleetTargets: () => new Map(), setManySelected: nop, toggleSelected: nop, selectAll: nop, clearSelection: nop },
        swarm: { tree: () => [], shownSelectableKeys: () => [], filter: { text, setText, clear: () => setText(""), query: () => ({ words: [], scope: "both" }), shown: () => null, stopped: () => [], counts: () => ({ shown: 2, total: 2 }) } },
        agents: () => new Map(agents.map((a) => [a.key, a])),
        machines: () => new Map(machines.map((m) => [m.key, m])),
        flows: () => [],
        cloudUnavailable: () => false,
    } as unknown as AtlasData;
    const ctx = { meta, setMeta: async (p: Record<string, unknown>) => void setMeta((m) => ({ ...m, ...p })), visibility: () => "active" } as unknown as PaneTabHostContext;
    const utils = render(() => <AtlasView data={data} ctx={ctx} />);
    const shown = (el: Element | null) => !!el && !el.closest("[hidden]");
    const field = () => utils.getByTestId("swarm-filter-input") as HTMLInputElement;
    return {
        ...utils,
        shown,
        field,
        text,
        meta,
        opener: () => utils.container.querySelector<HTMLElement>(".atlas-bar__opener button")!,
        hosts: () => utils.container.querySelector<HTMLElement>(".atlas-bar__hosts button"),
        legend: () => utils.queryByTestId("atlas-legend"),
    };
}

describe("the Atlas's bar", () => {
    it("has its search, its words and the hosts in a pane with room for them", () => {
        const a = open(LARGE);
        expect(a.shown(a.field())).toBe(true);
        expect(a.shown(a.legend())).toBe(true);
        expect(a.shown(a.opener())).toBe(false);
        expect(a.shown(a.hosts())).toBe(false);
        expect(a.getByRole("radio", { name: "By seat" }).textContent).toBe("By seat");
    });

    it("folds in a narrow pane and in a low one, and unfolds with room", () => {
        const a = open({ w: 300, h: 900 });
        const folded = () => !a.shown(a.field()) && !a.shown(a.legend()) && a.shown(a.opener()) && a.shown(a.hosts());
        expect(folded()).toBe(true);
        resize(LARGE);
        expect(folded()).toBe(false);
        resize({ w: 1200, h: 250 });
        expect(folded()).toBe(true);
    });

    it("keeps every control's name for a screen reader, and both layouts to pick", () => {
        const a = open(SMALL);
        const machines = a.getByRole("radio", { name: "By machine" });
        expect(machines.textContent).toBe("");
        expect(a.getByRole("radio", { name: "By seat" }).getAttribute("aria-checked")).toBe("true");
        for (const name of ["Filter agents", "2 hosts", "Zoom out", "Zoom in", "Refit"]) expect(a.getByRole("button", { name })).toBeTruthy();
        // Refit is the one way back to the whole map: there is no second button that nearly does the same.
        expect(a.queryByRole("button", { name: /^fit/i })).toBeNull();
        fireEvent.click(machines);
        expect(a.meta()["atlas:layout"]).toBeNull();
        expect(machines.getAttribute("aria-checked")).toBe("true");
        // There each computer has a section that says its name: the bar has none to list.
        expect(a.hosts()).toBeNull();
    });

    it("leaves the focus where it was when it folds and unfolds: the controls are the same ones", () => {
        const a = open(LARGE);
        for (const el of [a.getByRole("radio", { name: "By machine" }), a.getByRole("button", { name: "Refit" })]) {
            el.focus();
            for (const to of [SMALL, LARGE]) {
                resize(to);
                expect(document.activeElement).toBe(el);
            }
        }
    });

    it("gives the focus of a button that goes to what takes its place", async () => {
        const a = open(SMALL);
        a.opener().focus();
        resize(LARGE);
        await focusGiven();
        expect(document.activeElement).toBe(a.field());
        resize(SMALL);
        a.hosts()!.focus();
        resize(LARGE);
        await focusGiven();
        expect(document.activeElement).toBe(a.getByRole("radio", { name: "By seat" }));
    });
});

describe("the search in a folded bar", () => {
    it("opens focused, and closes when it is left empty", async () => {
        const a = open(SMALL);
        fireEvent.click(a.opener());
        await focusGiven();
        expect(a.shown(a.field())).toBe(true);
        expect(document.activeElement).toBe(a.field());
        a.field().blur();
        expect(a.shown(a.field())).toBe(false);
    });

    it("stays while it has text, whoever has the focus and however the pane changes", () => {
        const a = open(LARGE);
        a.field().focus();
        fireEvent.input(a.field(), { target: { value: "ann" } });
        resize(SMALL);
        expect(document.activeElement).toBe(a.field());
        a.field().blur();
        expect(a.shown(a.field())).toBe(true);
        expect(a.field().value).toBe("ann");
        resize(LARGE);
        resize(SMALL);
        expect(a.shown(a.field())).toBe(true);
        expect(a.text()).toBe("ann");
    });

    it("stays when the pane shrinks while the person is in it, before they have typed", () => {
        const a = open(LARGE);
        a.field().focus();
        resize(SMALL);
        expect(a.shown(a.field())).toBe(true);
        expect(document.activeElement).toBe(a.field());
    });

    it("clears on Escape, and on the next goes back to its button", () => {
        const a = open(SMALL);
        fireEvent.click(a.opener());
        fireEvent.input(a.field(), { target: { value: "ann" } });
        fireEvent.keyDown(a.field(), { key: "Escape" });
        expect(a.text()).toBe("");
        expect(a.shown(a.field())).toBe(true);
        fireEvent.keyDown(a.field(), { key: "Escape" });
        expect(a.shown(a.field())).toBe(false);
        expect(document.activeElement).toBe(a.opener());
    });
});

describe("the hosts in a folded bar", () => {
    it("are behind a button that says how many, and that they are open", () => {
        const a = open(SMALL);
        expect(a.hosts()!.textContent).toBe("2 hosts");
        expect(a.hosts()!.getAttribute("aria-expanded")).toBe("false");
        fireEvent.click(a.hosts()!);
        expect(a.shown(a.legend())).toBe(true);
        expect(a.hosts()!.getAttribute("aria-expanded")).toBe("true");
        expect(document.getElementById(a.hosts()!.getAttribute("aria-controls")!)!.contains(a.legend())).toBe(true);
        fireEvent.click(a.hosts()!);
        expect(a.shown(a.legend())).toBe(false);
    });

    it("say on the button when something is wrong with one of them", () => {
        const a = open(SMALL, [machine("desk"), machine("lab", "its container runtime is not running")]);
        expect(a.hosts()!.getAttribute("aria-label")).toBe("2 hosts, one or more needs a look");
        expect(a.hosts()!.querySelector(".fa-triangle-exclamation")).not.toBeNull();
    });

    it("say only their number where not even that short row fits, and keep the rest in the button's name", () => {
        const a = open({ w: 208, h: 320 });
        const tight = () => a.container.querySelector(".atlas-bar")!.classList.contains("atlas-bar--tight");
        expect(tight()).toBe(true);
        expect(a.hosts()!.textContent).toBe("2");
        expect(a.getByRole("button", { name: "2 hosts" })).toBe(a.hosts());
        expect(a.hosts()!.getAttribute("data-hover-tip")).toBe("2 hosts");
        resize({ w: 260, h: 400 });
        expect(tight()).toBe(false);
        expect(a.hosts()!.textContent).toBe("2 hosts");
        expect(a.hosts()!.hasAttribute("data-hover-tip")).toBe(false);
    });

    it("show only the warning there when one of them needs a look", () => {
        const a = open({ w: 173, h: 266 }, [machine("desk"), machine("lab", "its container runtime is not running")]);
        expect(a.hosts()!.textContent).toBe("");
        expect(a.hosts()!.querySelector(".fa-triangle-exclamation")).not.toBeNull();
        expect(a.hosts()!.getAttribute("data-hover-tip")).toBe("2 hosts, one or more needs a look");
    });

    it("have no button with one host: there is nothing to tell apart", () => {
        const a = open(SMALL, [machine("desk")]);
        expect(a.hosts()).toBeNull();
    });
});
