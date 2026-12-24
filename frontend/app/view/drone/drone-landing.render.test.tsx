// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Drone pane's landing view (docs/specs/SPEC_DRONE_AGENT_FIRST_2026_12_05.md §6b, test 9): the pane opens on cards,
 * never on the canvas; "My drones" is empty on first use and says what a drone is; a drone's card shows its state and who
 * made it; a template's card shows what starts it and what it touches; a click on a template opens its settings under
 * its row, and making the copy opens the copy on the canvas, without running anything. Real landing and DroneView; only
 * RPC is mocked.
 */

import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { mkTemplate } from "@/app/view/warden-jobs/jobs-fixtures";
import type { DroneCardInfo } from "@/types/rpc/DroneCardInfo";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { JobTemplateInfo } from "@/types/rpc/JobTemplateInfo";

const rpc = vi.hoisted(() => ({
    drones: vi.fn(),
    cards: vi.fn(),
    templates: vi.fn(),
    makeDrone: vi.fn(),
    getDrone: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => rpc.drones(),
        ListDroneCardsCommand: () => rpc.cards(),
        ListDroneRunsCommand: () => Promise.resolve([]),
        GetDroneCommand: (_c: unknown, d: unknown) => rpc.getDrone(d),
        ListBundlesCommand: () => Promise.resolve([]),
        JobsTemplatesListCommand: () => rpc.templates(),
        JobsTemplatesApproveCommand: () => Promise.resolve({ templates: [] }),
        JobsTemplatesMakeDroneCommand: (_c: unknown, d: unknown) => rpc.makeDrone(d),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

const drone = (id: string, name: string, over: Partial<DroneDefinition> = {}): DroneDefinition => ({
    id,
    name,
    description: "",
    graph: { nodes: [], edges: [] },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at: 1,
    ...over,
});

function template(id: string, name: string, over: Partial<JobTemplateInfo> = {}, trigger: Record<string, unknown> = { kind: "cron" }): JobTemplateInfo {
    const base = mkTemplate();
    return {
        ...base,
        id,
        hash: `hash-${id}`,
        manifest: { ...base.manifest!, id, name, kind: "drone", description: `${name} does a thing.`, params: { type: "object", properties: {}, required: [] }, trigger, outputs: ["message:owner"] },
        ...over,
    };
}

const briefing = template("agentmux.daily-briefing", "Daily briefing");
const triage = template("agentmux.triage-requests", "Triage requests", {}, { kind: "event", source: "webhook_local" });
const asks = template("agentmux.ask-before-acting", "Ask before it acts", { state: "needs_approval" });
const upgrade = template("agentmux.after-upgrade-check", "Check after an upgrade");

let model: DroneViewModel | null = null;
const text = (root: HTMLElement) => root.textContent ?? "";
const button = (root: HTMLElement, label: string) =>
    [...root.querySelectorAll("button")].find((b) => b.textContent?.trim() === label) as HTMLButtonElement;
const dots = (root: HTMLElement) => [...root.querySelectorAll("[role=img]")].map((e) => e.getAttribute("aria-label"));
const cardOf = (root: HTMLElement, id: string) => root.querySelector(`[data-testid="drone-landing-template-${id}"]`) as HTMLElement;

beforeEach(() => {
    rpc.drones.mockResolvedValue([]);
    rpc.cards.mockResolvedValue([]);
    rpc.templates.mockResolvedValue({ templates: [briefing, triage, asks, upgrade] });
    rpc.makeDrone.mockResolvedValue({ drone: { id: "d-new", name: "Daily briefing" } });
    rpc.getDrone.mockImplementation(async ({ id }: { id: string }) => drone(id, "Opened"));
    model = new DroneViewModel({ blockId: "drone-landing-block", meta: () => ({ "drone:section": "drones" }) } as any);
});

afterEach(() => {
    cleanup();
    model?.dispose();
    model = null;
    vi.clearAllMocks();
});

describe("the pane's opening view", () => {
    it("is the cards, never the canvas, and with no drone yet says what a drone is", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        expect(container.querySelector('[data-testid="drone-landing"]')).toBeTruthy();
        expect(container.querySelector(".drone-bar")).toBeNull();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-landing-empty"]')?.textContent).toContain("A drone is a saved set of steps"));
        // The empty state carries the drone picture beside its one explanation line.
        expect(container.querySelector(".drone-landing-empty .art-picture svg")).toBeTruthy();
        expect(text(container)).toContain("My drones");
        expect(text(container)).toContain("Templates");
    });

    it("lists a few drones with their state and who made them, and a click opens the drone on the canvas", async () => {
        rpc.drones.mockResolvedValue([drone("d1", "Daily run", { description: "Tells me the news" }), drone("d2", "Triage", { updated_at: 5 })]);
        const cards: DroneCardInfo[] = [
            { id: "d1", owner: "operator", enabled_jobs: 1, last_run: { status: "done", ended_at: Date.now() - 7_200_000 } },
            { id: "d2", owner: "loap", enabled_jobs: 0, last_run: null },
        ];
        rpc.cards.mockResolvedValue(cards);
        await model!.refreshList();
        await model!.refreshCards();
        const { container } = render(() => <DroneView model={model!} />);
        await waitFor(() => expect(text(container.querySelector('[data-testid="drone-landing-mine"]') as HTMLElement)).toContain("Made by loap"));
        const mine = text(container.querySelector('[data-testid="drone-landing-mine"]') as HTMLElement);
        expect(mine).toContain("Daily run");
        expect(mine).toContain("Tells me the news");
        expect(mine).toContain("On");
        expect(mine).toContain("Off");
        expect(mine).toContain("Ran 2h ago · ok");
        expect(mine).not.toContain("needs_attention");
        expect(mine).toContain("Has not run yet");
        expect(mine).not.toContain("Made by operator");
        fireEvent.click(container.querySelector('[data-testid="drone-landing-mine"] .ui-card') as HTMLElement);
        await waitFor(() => expect(container.querySelector(".drone-bar")).toBeTruthy());
        expect(container.querySelector('[data-testid="drone-landing"]')).toBeNull();
    });

    it("filters the drones and the templates by what is typed", async () => {
        rpc.drones.mockResolvedValue([drone("d1", "Daily run"), drone("d2", "Triage")]);
        await model!.refreshList();
        const { container } = render(() => <DroneView model={model!} />);
        await waitFor(() => expect(text(container)).toContain("Daily run"));
        fireEvent.input(container.querySelector('[data-testid="drone-landing-filter-input"]') as HTMLInputElement, { target: { value: "triage" } });
        await waitFor(() => expect(text(container.querySelector('[data-testid="drone-landing-mine"]') as HTMLElement)).not.toContain("Daily run"));
        expect(text(container.querySelector('[data-testid="drone-landing-mine"]') as HTMLElement)).toContain("Triage");
        expect(cardOf(container, triage.id)).toBeTruthy();
        expect(cardOf(container, briefing.id)).toBeNull();
    });
});

describe("the template cards", () => {
    it("say what starts each one, what it touches and whether it asks first; the development ones are folded away", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        await waitFor(() => expect(cardOf(container, briefing.id)).toBeTruthy());
        expect(text(cardOf(container, briefing.id))).toContain("On a schedule");
        expect(text(cardOf(container, briefing.id))).toContain("Tells an agent");
        expect(dots(cardOf(container, briefing.id))).toEqual(["Approved"]);
        expect(text(cardOf(container, triage.id))).toContain("When a request arrives");
        expect(dots(cardOf(container, asks.id))).toEqual(["Asks first"]);
        expect(cardOf(container, upgrade.id)).toBeNull();
        fireEvent.click(button(container, "For developing AgentMux (1)"));
        await waitFor(() => expect(cardOf(container, upgrade.id)).toBeTruthy());
        expect(container.querySelector('[data-testid="drone-landing-blank"]')).toBeTruthy();
    });

    it("tell the person at the top that an agent can make a drone, and that it appears here", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        const line = container.querySelector('[data-testid="drone-landing-ask"]');
        expect(line?.textContent).toBe("Ask any of your agents to make a drone, and it appears here.");
        expect(line?.querySelector("strong")?.textContent).toBe("make a drone");
        // The first thing in the view's own text, above the lists.
        expect(line?.compareDocumentPosition(container.querySelector('[data-testid="drone-landing-mine"]')!)).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    });

    it("show when a drone that starts by itself will run, and make nothing until asked", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        await waitFor(() => expect(cardOf(container, briefing.id)).toBeTruthy());
        fireEvent.click(cardOf(container, briefing.id));
        await waitFor(() => expect(button(container, "Make the drone")).toBeTruthy());
        expect(container.querySelector('[data-testid="drone-templates-when"]')).not.toBeNull();
        expect(rpc.makeDrone).not.toHaveBeenCalled();
    });

    it("make the copy at once and open it on the canvas without running anything", async () => {
        const byHand = template("agentmux.daily-briefing", "Daily briefing", {}, { kind: "manual" });
        rpc.templates.mockResolvedValue({ templates: [byHand] });
        const { container } = render(() => <DroneView model={model!} />);
        await waitFor(() => expect(cardOf(container, briefing.id)).toBeTruthy());
        fireEvent.click(cardOf(container, briefing.id));
        await waitFor(() => expect(rpc.makeDrone).toHaveBeenCalled());
        expect(rpc.makeDrone).toHaveBeenCalledWith({
            id: briefing.id,
            version: briefing.manifest!.version,
            params: {},
            fill_on_canvas: true,
        });
        await waitFor(() => expect(container.querySelector(".drone-bar")).toBeTruthy());
        expect(rpc.getDrone).toHaveBeenCalledWith({ id: "d-new" });
    });

    it("ask for approval first when the template has not been approved, and make nothing", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        await waitFor(() => expect(cardOf(container, asks.id)).toBeTruthy());
        fireEvent.click(cardOf(container, asks.id));
        await waitFor(() => expect(button(container, "Approve")).toBeTruthy());
        expect(button(container, "Approve").closest("[data-operator-only]")).not.toBeNull();
        expect(rpc.makeDrone).not.toHaveBeenCalled();
    });

    it("start a Blank drone with one empty Agent step", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        await waitFor(() => expect(container.querySelector('[data-testid="drone-landing-blank"]')).toBeTruthy());
        fireEvent.click(container.querySelector('[data-testid="drone-landing-blank"]') as HTMLElement);
        await waitFor(() => expect(container.querySelector(".drone-bar")).toBeTruthy());
        const nodes = model!.draftAtom().graph.nodes;
        expect(nodes).toHaveLength(1);
        expect(nodes[0].data.kind).toBe("agent");
    });
});

describe("back to drones", () => {
    it("returns from the canvas to the cards", async () => {
        const { container } = render(() => <DroneView model={model!} />);
        model!.newDrone();
        await waitFor(() => expect(button(container, "Back to drones")).toBeTruthy());
        fireEvent.click(button(container, "Back to drones"));
        await waitFor(() => expect(container.querySelector('[data-testid="drone-landing"]')).toBeTruthy());
    });
});
