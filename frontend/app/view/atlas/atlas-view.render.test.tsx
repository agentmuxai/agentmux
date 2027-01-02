// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Atlas pane through its component: regions and nodes, the card, the folded chip, the layout toggle, zoom, and
 * selecting agents on the map for the Swarm's own Broadcast and Stop.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterAll, afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

const reveal = vi.hoisted(() => vi.fn(async () => true));
vi.mock("@/app/util/reveal-block", () => ({ revealBlock: reveal }));
vi.mock("@/app/store/agent-runtime-live", () => ({
    openAgentInActiveTab: vi.fn(async () => undefined),
    startAgent: vi.fn(async () => undefined),
    sharedAgentRuntime: vi.fn(),
}));
vi.mock("@/app/store/contextmenu", () => ({ ContextMenuModel: { showContextMenu: vi.fn() } }));
// What an open card reads from srv and the Kanban (atlas-work-store.test.ts): here, which pane it is asked about.
const workFor = vi.hoisted(() => ({ asked: [] as (string | null)[], board: [] as unknown[] }));
// What the other computers say of their agents' tasks (atlas-peer-tasks.test.ts), and whether the map asks for it.
const others = vi.hoisted(() => ({ said: null as unknown, looking: (): boolean => false }));
vi.mock("./atlas-peer-tasks", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    usePeerTasks: (looking: () => boolean) => {
        others.looking = looking;
        const said = () => (looking() ? (others.said as never) : null);
        return { tasks: () => readPeerTasks(said()), unread: () => readUnread(said()) };
    },
}));
vi.mock("./atlas-cross-route", async (original) => {
    const real = await original<typeof import("./atlas-cross-route")>();
    return { ...real, crossRoutes: vi.fn(real.crossRoutes) };
});
vi.mock("./atlas-work-store", () => ({
    useAtlasTasks: () => () => workFor.board,
    useAtlasWork: (agent: () => { blockId: string | null } | null) => () => {
        const blockId = agent()?.blockId ?? null;
        workFor.asked.push(blockId);
        return blockId ? { repo: "agentmuxai/agentmux", branch: `branch-of-${blockId}`, tasks: [], more: 0 } : null;
    },
}));
// A click on a task link or its pull request opens the Kanban's card or the page: here, which.
const opened = vi.hoisted(() => ({ tasks: [] as number[], links: [] as string[] }));
vi.mock("@/app/element/link-destinations", () => ({
    openTaskLink: vi.fn(async (num: number) => void opened.tasks.push(num)),
}));
vi.mock("@/app/store/misc-utils", async (original) => ({
    ...(await original<Record<string, unknown>>()),
    openLink: vi.fn(async (url: string) => void opened.links.push(url)),
}));
// The Swarm's own stop confirmation, as a title and its button: what it asks is the Swarm's to test.
vi.mock("@/app/element/confirm-modal", () => ({
    ConfirmModal: (props: { open: boolean; title: string; confirmLabel?: string; onConfirm: () => void }) => () =>
        props.open ? (
            <div data-testid="confirm">
                {props.title}
                <button onClick={() => props.onConfirm()}>confirm: {props.confirmLabel}</button>
            </div>
        ) : null,
}));

import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";
import { buildAtlasGraph, type AtlasAgent, type AtlasExtras, type AtlasMachine } from "./atlas-graph";
import type { AtlasFlow } from "./atlas-flow";
import { GAP_Y, fitMap, NODE_H, NODE_W, nodeHeight } from "./atlas-layout";
import type { AtlasData } from "./atlas-model";
import { readPeerTasks, readUnread } from "./atlas-peer-tasks";
import { crossRoutes } from "./atlas-cross-route";
import { POINT_MS } from "./atlas-lines";
import { AtlasView } from "./atlas-view";

afterEach(cleanup);

// The test DOM has no pointer capture; a drag on the map takes it.
beforeAll(() => {
    HTMLElement.prototype.setPointerCapture ??= () => {};
});

const machine = (key: string, title: string): AtlasMachine => ({
    key,
    title,
    badge: key === "local" ? "this machine" : "LAN",
    platform: null,
    stale: false,
    seenAtMs: null,
});

function agent(name: string, m: string, over: Partial<AtlasAgent> = {}): AtlasAgent {
    return {
        key: `${m}/${name}`,
        name,
        provider: "claude",
        state: "idle",
        line: null,
        machine: m,
        agentId: `id-${name}`,
        seat: null,
        contextTokens: null,
        currentTool: null,
        blockId: null,
        runtimeId: null,
        remote: m !== "local",
        stale: false,
        ...over,
    };
}

/** The Swarm's model as far as the map's selection reaches it: the selection itself, and the fleet actions as spies. */
function modelStub() {
    const [selected, setSelected] = createSignal<Set<string>>(new Set());
    const [result] = createSignal(null);
    const change = (keys: string[], on: boolean) =>
        setSelected((prev) => {
            const next = new Set(prev);
            for (const key of keys) (on ? next.add(key) : next.delete(key));
            return next;
        });
    return {
        selectedBlockIdsAtom: selected,
        otherInstancesAtom: () => null,
        fleetActionInFlightAtom: () => false,
        lastFleetResultAtom: result,
        fleetTargets: () => new Map(),
        setManySelected: vi.fn(change),
        toggleSelected: vi.fn((key: string) => change([key], !selected().has(key))),
        selectAll: vi.fn((keys: string[]) => setSelected(new Set(keys))),
        clearSelection: vi.fn(() => setSelected(new Set<string>())),
        broadcastToSelection: vi.fn(async () => ({ succeeded: [...selected()], failed: [], aborted_early: false, pending: [], held: [] })),
        bulkStopSelection: vi.fn(async () => ({ succeeded: [], failed: [], aborted_early: false, pending: [], held: [] })),
        superviseSelection: vi.fn(),
        dismissFleetResult: vi.fn(),
    };
}

/** What a test puts on the map besides agents, and what it says of this machine and of the cloud. */
interface RigExtras extends AtlasExtras {
    localNote?: string;
    cloudUnavailable?: boolean;
}

function rig(agents: AtlasAgent[], meta: Record<string, unknown> = {}, flows: AtlasFlow[] = [], extras: RigExtras = {}) {
    const machines = [
        { ...machine("local", "desk"), note: extras.localNote },
        machine("lab", "lab-1"),
        { ...machine("far", "far-1"), badge: "cloud", cloud: true },
    ];
    const model = modelStub();
    // The agents as the Swarm reports them now: a test replaces the list, as a live update does.
    const [live, setLive] = createSignal(agents);
    const selectable = agents.flatMap((a) => (a.remote ? [a.key] : a.blockId ? [a.blockId] : []));
    const [m, setM] = createSignal(meta);
    const setMeta = vi.fn(async (patch: Record<string, unknown>) => {
        setM((prev) => ({ ...prev, ...patch }));
    });
    const data: AtlasData = {
        graph: () => buildAtlasGraph(machines, live(), extras),
        model: model as unknown as AtlasData["model"],
        swarm: {
            tree: () => agents.flatMap((a) => (a.blockId ? [{ blockId: a.blockId, agentName: a.name }] : [])),
            shownSelectableKeys: () => selectable,
            filter: {
                text: () => "",
                setText: () => {},
                clear: () => {},
                query: () => ({ words: [], scope: "both" }),
                shown: () => null,
                stopped: () => [],
                counts: () => ({ shown: agents.length, total: agents.length }),
            },
        } as unknown as AtlasData["swarm"],
        agents: () => new Map(live().map((a) => [a.key, a] as const)),
        machines: () => new Map(machines.map((x) => [x.key, x] as const)),
        flows: () => flows,
        cloudUnavailable: () => !!extras.cloudUnavailable,
    };
    const [visibility, setVisibility] = createSignal<"active" | "dormant">("active");
    const ctx = { meta: m, setMeta, visibility } as unknown as PaneTabHostContext;
    const utils = render(() => <AtlasView data={data} ctx={ctx} />);
    /** A drag over the map from one pane point to another (the test pane's map starts 16 px in, at life size). */
    const drag = (from: [number, number], to: [number, number], init: Record<string, unknown> = {}) => {
        const viewport = utils.getByTestId("atlas-viewport");
        fireEvent.pointerDown(viewport, { button: 0, buttons: 1, pointerId: 1, clientX: from[0], clientY: from[1], ...init });
        fireEvent.pointerMove(viewport, { buttons: 1, pointerId: 1, clientX: to[0], clientY: to[1], ...init });
        return () => fireEvent.pointerUp(viewport, { button: 0, pointerId: 1, clientX: to[0], clientY: to[1], ...init });
    };
    /** Where a node stands in the test pane. */
    const at = (key: string): [number, number] => {
        const p = fitMap(buildAtlasGraph(machines, agents, extras), "machine", { w: 0, h: 0 }).layout.nodes.get(key)!;
        return [p.x + 16, p.y + 16];
    };
    return { ...utils, setMeta, model, drag, at, setAgents: setLive, setVisibility };
}

const BY_SEAT = { "atlas:layout": "seat" };

describe("AtlasView", () => {
    it("offers Refit from its bar, and no share control", () => {
        const { getByLabelText, queryByTestId } = rig([]);
        expect(getByLabelText("Refit")).toBeTruthy();
        expect(queryByTestId("share-faces")).toBeNull();
    });

    it("says so when there is nothing to show", () => {
        const { getByText } = rig([]);
        expect(getByText("No agents to show yet.")).toBeTruthy();
    });

    it("shows each agent's specialty in a few words, and No seat when there is none", () => {
        const { getAllByTestId, getByTestId } = rig([
            agent("Ann", "local"),
            agent("Kor", "local", {
                seat: { role: "specialist", qualifier: "website", lead: null, area: "the public site, docs and the landing" },
            }),
            agent("Raf", "lab", {
                seat: { role: "specialist", qualifier: null, lead: null, area: "Deploys and releases, the updater" },
            }),
        ]);
        const node = (name: string) => getAllByTestId("atlas-node").find((n) => n.getAttribute("aria-label")!.startsWith(name))!;
        expect(node("Ann").querySelector(".atlas-node__muted")?.textContent).toBe("No seat");
        expect(node("Kor").querySelector(".atlas-node__seat")?.textContent).toContain("website");
        expect(node("Kor").querySelector(".atlas-node__specialty")).toBeNull();
        expect(node("Kor").querySelector(".atlas-node__seat")?.getAttribute("title")).toBe("the public site, docs and the landing");
        const rafWords = node("Raf").querySelector(".atlas-node__specialty")!;
        expect(rafWords.textContent).toBe("Deploys and releases");
        expect(rafWords.getAttribute("data-hover-tip")).toBe("Deploys and releases, the updater");

        fireEvent.click(node("Ann"));
        expect(getByTestId("atlas-card").querySelector(".atlas-card__muted")?.textContent).toBe("No seat");
        fireEvent.click(node("Raf"));
        const card = getByTestId("atlas-card");
        expect(card.querySelector(".atlas-card__tag")).toBeTruthy();
        expect(card.querySelector(".atlas-card__specialty")?.textContent).toBe("Deploys and releases");
        expect(card.querySelector(".atlas-card__specialty")?.getAttribute("data-hover-tip")).toBe("Deploys and releases, the updater");
        expect(card.textContent).toContain("reports to the operator");
    });

    it("draws a section per computer with what its agents do, and a node per running agent with its state and its host in its name", () => {
        const { getAllByTestId } = rig([
            agent("Ann", "local", { state: "working" }),
            agent("Bo", "local"),
            agent("Cy", "lab"),
        ]);
        expect(getAllByTestId("atlas-frame").map((f) => f.getAttribute("aria-label"))).toEqual([
            "desk, this machine, 1 working, 1 idle",
            "lab-1, LAN, 1 idle",
        ]);
        const nodes = getAllByTestId("atlas-node");
        expect(nodes.map((n) => n.getAttribute("aria-label"))).toEqual(["Ann, Working, on desk", "Bo, Idle, on desk", "Cy, Idle, on lab-1"]);
        expect(nodes[0].className).toContain("atlas-node--working");
        // The state is a word and a shape as well as a colour.
        expect(nodes.map((n) => n.querySelector(".atlas-node__state")?.textContent)).toEqual(["working", undefined, undefined]);
        expect(nodes.map((n) => n.querySelector(".atlas-mark")!.className)).toEqual([
            "atlas-mark atlas-mark--working",
            "atlas-mark atlas-mark--idle",
            "atlas-mark atlas-mark--idle",
        ]);
    });

    it("draws every agent node with the harness-and-model pair, and leaves a non-agent node plain", () => {
        const orphans = [{ key: "container:agentmux-x", machine: "local", name: "agentmux-x", state: "stopped" as const, image: "i:1", sinceMs: 0 }];
        const { getAllByTestId, getByTestId } = rig([agent("Ann", "local"), agent("Bo", "local", { provider: "codex" }), agent("Cy", "lab")], {}, [], {
            orphans,
        });
        const nodes = getAllByTestId("atlas-node");
        expect(nodes).toHaveLength(3);
        for (const node of nodes) {
            expect(node.querySelector(".dual-provider-logo")).not.toBeNull();
            expect(node.querySelector(".dual-provider-logo-badge")).not.toBeNull();
        }
        // The non-agent node (a container nobody uses) is unchanged.
        expect(getByTestId("atlas-orphan").querySelector(".dual-provider-logo")).toBeNull();
    });

    it("keeps a reports-to line's element when the graph is made again with the same line", async () => {
        const lead = () => agent("Lea", "local");
        const worker = () => agent("Wim", "local", { seat: { role: "worker", qualifier: null, lead: { id: "id-Lea", name: "Lea" }, area: null } });
        const { container, setAgents } = rig([lead(), worker()]);
        const line = () => container.querySelector("path.atlas-edge");
        const first = line();
        expect(first).not.toBeNull();
        // A live update makes the agents, and so the graph and its edges, again as new objects: the line stays.
        setAgents([lead(), worker()]);
        await Promise.resolve();
        expect(line()).toBe(first);
        // The kind of the line changes: it is the same element, drawn as a spawned line.
        setAgents([lead(), { ...worker(), seat: { role: "worker", qualifier: "spawned", lead: { id: "id-Lea", name: "Lea" }, area: null } }]);
        await Promise.resolve();
        expect(line()).toBe(first);
        expect(line()!.classList.contains("atlas-edge--spawned")).toBe(true);
    });

    it("draws a further lead's line as a long dash, behind the reports-to line, with a key that appears with it", async () => {
        const lead = () => agent("Lea", "local");
        const steward = () => agent("Sol", "local");
        const seatOf = (also: { id: string; name: string }[]) => ({
            role: "worker" as const,
            qualifier: null,
            lead: { id: "id-Lea", name: "Lea" },
            also_leads: also,
            area: null,
        });
        const { container, queryByTestId, getByTestId, setAgents } = rig([lead(), steward(), agent("Wim", "local", { seat: seatOf([]) })]);
        expect(container.querySelectorAll("path.atlas-edge--also")).toHaveLength(0);
        expect(queryByTestId("atlas-line-key")).toBeNull();
        setAgents([lead(), steward(), agent("Wim", "local", { seat: seatOf([{ id: "id-Sol", name: "Sol" }]) })]);
        await Promise.resolve();
        const paths = [...container.querySelectorAll("path.atlas-edge")];
        expect(paths.map((p) => p.classList.contains("atlas-edge--also"))).toEqual([true, false]);
        expect(getByTestId("atlas-line-key").textContent).toContain("also reports to");
        // The map has the same nodes where it had them: the further line places nothing.
        setAgents([lead(), steward(), agent("Wim", "local", { seat: seatOf([]) })]);
        await Promise.resolve();
        expect(container.querySelectorAll("path.atlas-edge--also")).toHaveLength(0);
        expect(queryByTestId("atlas-line-key")).toBeNull();
    });

    it("routes a reverse also-lead line around the cards, so both lines of two agents leading each other show", () => {
        const lea = agent("Lea", "local", {
            seat: { role: "leader", qualifier: null, lead: null, also_leads: [{ id: "id-Sol", name: "Sol" }], area: null },
        });
        const sol = agent("Sol", "local", {
            seat: { role: "worker", qualifier: null, lead: { id: "id-Lea", name: "Lea" }, area: null },
        });
        const { container } = rig([lea, sol]);
        const paths = [...container.querySelectorAll<SVGPathElement>("path.atlas-edge")];
        expect(paths).toHaveLength(2);
        const [also, primary] = paths;
        expect(also.classList.contains("atlas-edge--also")).toBe(true);
        expect(primary.classList.contains("atlas-edge--also")).toBe(false);

        const node = (name: string) =>
            [...container.querySelectorAll<HTMLElement>("[data-testid='atlas-node']")].find((n) =>
                n.getAttribute("aria-label")!.startsWith(name)
            )!;
        const leaNode = node("Lea");
        const solNode = node("Sol");
        const left = parseFloat(leaNode.style.left);
        const top = parseFloat(leaNode.style.top);
        // The layout puts the lead directly above its report, in one column.
        expect(parseFloat(solNode.style.left)).toBe(left);
        expect(parseFloat(solNode.style.top)).toBe(top + NODE_H + GAP_Y);

        const d = also.getAttribute("d")!;
        expect(d).not.toBe(primary.getAttribute("d"));
        expect(d).not.toMatch(/ C/);
        const nums = d.match(/-?\d+(?:\.\d+)?/g)!.map(Number);
        const xs = nums.filter((_, i) => i % 2 === 0);
        const ys = nums.filter((_, i) => i % 2 === 1);
        // Out the lower card's right side, up beside the column, into the upper card's right side.
        expect([nums[0], nums[1]]).toEqual([left + NODE_W, top + NODE_H + GAP_Y + NODE_H / 2]);
        expect(nums.slice(-2)).toEqual([left + NODE_W, top + NODE_H / 2]);
        expect(Math.max(...xs)).toBeGreaterThan(left + NODE_W);
        expect(Math.min(...xs)).toBeGreaterThanOrEqual(left + NODE_W);
        expect(Math.min(...ys)).toBeGreaterThanOrEqual(top + NODE_H / 2);
        expect(Math.max(...ys)).toBeLessThanOrEqual(top + NODE_H + GAP_Y + NODE_H / 2);
    });

    it("redraws an agent node's pair when its harness changes live", async () => {
        const { getAllByTestId, setAgents } = rig([agent("Ann", "local", { provider: "claude" })]);
        const artwork = () => getAllByTestId("atlas-node")[0].querySelector(".dual-provider-logo > .provider-logo")!.innerHTML;
        const before = artwork();
        setAgents([agent("Ann", "local", { provider: "codex" })]);
        await Promise.resolve();
        expect(artwork()).not.toBe(before);
    });

    it("By seat marks the nodes of one host alike and of two hosts apart, names the host on each, and sets each mark beside its name", () => {
        const { getAllByTestId, getByTestId } = rig([agent("Ann", "local"), agent("Bo", "local"), agent("Cy", "lab")], BY_SEAT);
        const [ann, bo, cy] = getAllByTestId("atlas-node");
        const ring = (n: HTMLElement) => `${n.getAttribute("data-host-colour")}:${n.getAttribute("data-host-line")}`;
        expect(ann.getAttribute("data-host-colour")).not.toBeNull();
        expect(ring(ann)).toBe(ring(bo));
        expect(ring(ann)).not.toBe(ring(cy));
        const legend = getByTestId("atlas-legend");
        expect(legend.textContent).toContain("desk");
        expect(legend.textContent).toContain("lab-1");
        expect(cy.querySelector(".atlas-node__host")?.textContent).toBe("lab-1");
        // The legend's mark is the node's.
        const sample = [...legend.querySelectorAll<HTMLElement>(".atlas-legend__ring")].map(ring);
        expect(sample.sort()).toEqual([ring(ann), ring(cy)].sort());
    });

    it("By seat draws no legend with one host, and still says the host on each node", () => {
        const { getAllByTestId, queryByTestId } = rig([agent("Ann", "local"), agent("Bo", "local")], BY_SEAT);
        const [ann] = getAllByTestId("atlas-node");
        expect(queryByTestId("atlas-legend")).toBeNull();
        expect(ann.querySelector(".atlas-node__host")?.textContent).toBe("desk");
    });

    it("keeps each host's row of the legend when an update makes every agent again", () => {
        const agents = () => [agent("Ann", "local"), agent("Bo", "lab"), agent("Cy", "far")];
        const { getByTestId, setAgents } = rig(agents(), BY_SEAT);
        const rows = () => [...getByTestId("atlas-legend").querySelectorAll(".atlas-legend__host")];
        const before = rows();
        expect(before).toHaveLength(3);
        for (let i = 0; i < 5; i++) setAgents(agents());
        expect(rows().every((row, i) => row === before[i])).toBe(true);
        // One that goes takes only its own row with it.
        setAgents(agents().slice(0, 2));
        expect(rows()).toHaveLength(2);
        expect(rows().every((row) => before.includes(row))).toBe(true);
    });

    it("gives a host the same colour however the agents are ordered", () => {
        const ringOf = (agents: AtlasAgent[], name: string) => {
            const { getAllByTestId, unmount } = rig(agents, BY_SEAT);
            const node = getAllByTestId("atlas-node").find((n) => n.getAttribute("aria-label")!.startsWith(name))!;
            const out = `${node.getAttribute("data-host-colour")}:${node.getAttribute("data-host-line")}`;
            unmount();
            return out;
        };
        const ann = agent("Ann", "local");
        const cy = agent("Cy", "lab");
        const zo = agent("Zo", "far");
        expect(ringOf([ann, cy, zo], "Cy")).toBe(ringOf([zo, cy, ann], "Cy"));
        expect(ringOf([ann, cy, zo], "Ann")).toBe(ringOf([zo, cy, ann], "Ann"));
    });

    it("folds the stopped agents into a chip that lists them", () => {
        const { getByText, queryByText, getByTestId } = rig([
            agent("Ann", "local"),
            agent("Old", "local", { state: "stopped", runtimeId: "r1" }),
        ]);
        expect(queryByText("Old")).toBeNull();
        fireEvent.click(getByText(/1 stopped/));
        expect(getByText("Old")).toBeTruthy();
        expect(getByText("Start")).toBeTruthy();
        // With the host each is on.
        expect(getByTestId("atlas-stopped").textContent).toContain("desk");
    });

    it("opens a card for a node, and Open focuses its pane; Escape closes the card", () => {
        const { getAllByTestId, getByTestId, queryByTestId, getByText } = rig([
            agent("Ann", "local", { state: "working", line: "Fixing the cursor", blockId: "b1", currentTool: "Edit" }),
        ]);
        expect(queryByTestId("atlas-card")).toBeNull();
        fireEvent.click(getAllByTestId("atlas-node")[0]);
        const card = getByTestId("atlas-card");
        expect(card.textContent).toContain("Fixing the cursor");
        expect(card.textContent).toContain("Edit");
        // The host, and how its machine was found.
        expect(card.textContent).toContain("Hostdesk · this machine");
        fireEvent.click(getByText("Open"));
        expect(reveal).toHaveBeenCalledWith("b1", { source: "atlas" });
        fireEvent.keyDown(getByTestId("atlas"), { key: "Escape" });
        expect(queryByTestId("atlas-card")).toBeNull();
    });

    it("gives an agent of another machine a card with no Open", () => {
        const { getAllByTestId, queryByText } = rig([agent("Cy", "lab", { state: "waiting" })]);
        fireEvent.click(getAllByTestId("atlas-node")[0]);
        expect(queryByText("Open")).toBeNull();
    });

    it("keeps the layout in the pane's meta, and both layouts draw the same nodes with the same host colours", async () => {
        const { getByText, getAllByTestId, queryAllByTestId, setMeta } = rig([agent("Ann", "local"), agent("Cy", "lab")]);
        const colours = (what: string) => getAllByTestId(what).map((n) => `${n.getAttribute("data-host-colour")}${n.getAttribute("data-host-line")}`);
        const before = colours("atlas-frame");
        fireEvent.click(getByText("By seat"));
        expect(setMeta).toHaveBeenCalledWith({ "atlas:layout": "seat" });
        await Promise.resolve();
        expect(queryAllByTestId("atlas-node")).toHaveLength(2);
        expect(colours("atlas-node")).toEqual(before);
    });

    it("zooms with the wheel", () => {
        const { getByTestId } = rig([agent("Ann", "local")]);
        const world = () => getByTestId("atlas-viewport").querySelector<HTMLElement>(".atlas-world")!;
        const before = world().style.transform;
        fireEvent.wheel(getByTestId("atlas-viewport"), { deltaY: -200, clientX: 10, clientY: 10 });
        expect(world().style.transform).not.toBe(before);
    });

    // The Swarm's data is rebuilt on every update, so each agent is a new object with the same key. A node that goes and
    // comes back under a resting pointer loses its hover label's anchor and the cursor: the label shows for a moment and
    // goes while the pointer has not moved.
    it("keeps a node's element, and its hover label, when an update rebuilds every agent", () => {
        const { getAllByTestId, setAgents } = rig([agent("Ann", "local", { line: "Fixing the map" }), agent("Bo", "local")]);
        const [ann, bo] = getAllByTestId("atlas-node");
        expect(ann.getAttribute("data-hover-tip")).toBe("Fixing the map, on desk");
        setAgents([agent("Ann", "local", { line: "Testing the map" }), agent("Bo", "local")]);
        const after = getAllByTestId("atlas-node");
        expect(after).toHaveLength(2);
        expect(after[0]).toBe(ann);
        expect(after[1]).toBe(bo);
        expect(ann.isConnected).toBe(true);
        expect(ann.getAttribute("data-hover-tip")).toBe("Testing the map, on desk");
    });

    it("draws a new node for an agent that came, drops the one that went, and keeps the rest", () => {
        const { getAllByTestId, setAgents } = rig([agent("Ann", "local"), agent("Bo", "local")]);
        const [ann, bo] = getAllByTestId("atlas-node");
        setAgents([agent("Bo", "local", { state: "working" }), agent("Cy", "local")]);
        const after = getAllByTestId("atlas-node");
        expect(after.map((n) => n.getAttribute("aria-label"))).toEqual(["Bo, Working, on desk", "Cy, Idle, on desk"]);
        expect(after[0]).toBe(bo);
        expect(after[0].className).toContain("atlas-node--working");
        expect(ann.isConnected).toBe(false);
    });

    it("keeps the selected node selected, and its element, through an update", () => {
        const { getAllByTestId, getByTestId, setAgents } = rig([agent("Ann", "local", { blockId: "b1" })]);
        const ann = getAllByTestId("atlas-node")[0];
        fireEvent.click(ann);
        expect(getByTestId("atlas-card").textContent).toContain("Ann");
        setAgents([agent("Ann", "local", { blockId: "b1", line: "New line" })]);
        expect(getAllByTestId("atlas-node")[0]).toBe(ann);
        expect(ann.getAttribute("aria-pressed")).toBe("true");
        expect(getByTestId("atlas-card").textContent).toContain("New line");
    });
});

describe("a lead and its reports on two computers", () => {
    const under = (name: string, lead: string, m: string) => agent(name, m, { seat: { role: "worker", qualifier: null, lead: { id: `id-${lead}`, name: lead }, area: null } });
    const fleet = () => [agent("Lea", "local"), under("Wim", "Lea", "lab"), under("Ida", "Lea", "local"), agent("Zo", "far")];
    const named = (c: HTMLElement, name: string) => [...c.querySelectorAll<HTMLElement>("[data-testid=atlas-node]")].find((n) => n.getAttribute("aria-label")!.startsWith(name))!;
    const lines = (c: HTMLElement) => c.querySelectorAll("[data-testid=atlas-cross-lines] path").length;
    beforeEach(() => void vi.useFakeTimers());
    afterEach(() => void vi.useRealTimers());

    it("says it on both cards and draws no line between the computers, until one of them is pointed at for a moment", () => {
        const { container } = rig(fleet());
        expect(named(container, "Lea").textContent).toContain("↓ 1 elsewhere");
        expect(named(container, "Wim").textContent).toContain("↑ Lea");
        expect(named(container, "Ida").textContent).not.toContain("↑");
        expect(named(container, "Lea").getAttribute("aria-label")).toContain(", leads 1 elsewhere");
        expect(named(container, "Wim").getAttribute("aria-label")).toContain(", reports to Lea");
        expect(container.querySelectorAll("path.atlas-edge")).toHaveLength(1);

        fireEvent.pointerEnter(named(container, "Lea"));
        expect(lines(container)).toBe(0);
        vi.advanceTimersByTime(POINT_MS);
        expect(lines(container)).toBe(1);
        expect(named(container, "Wim").className).toContain("atlas-node--linked");
        expect(named(container, "Zo").className).toContain("atlas-node--quiet");

        // On its way to another card the pointer is off both for a moment: nothing goes and comes back.
        fireEvent.pointerLeave(named(container, "Lea"));
        fireEvent.pointerEnter(named(container, "Wim"));
        expect(lines(container)).toBe(1);
        fireEvent.pointerLeave(named(container, "Wim"));
        vi.advanceTimersByTime(POINT_MS);
        expect(lines(container)).toBe(0);
        expect(container.querySelector(".atlas-node--quiet")).toBeNull();
    });

    it("shows the selected agent's links again when the one pointed at leaves the map, which sends no event", () => {
        const { container, setAgents } = rig(fleet());
        fireEvent.click(named(container, "Lea"));
        fireEvent.pointerEnter(named(container, "Zo"));
        vi.advanceTimersByTime(POINT_MS);
        expect(lines(container)).toBe(0);
        setAgents(fleet().filter((a) => a.name !== "Zo"));
        expect(lines(container)).toBe(1);
    });

    // Each step of the wheel closes the gaps, which is a new layout to search.
    it("searches for no line while the wheel zooms the map with a lead selected, and shows them when it rests", () => {
        const { container, getByTestId } = rig(fleet());
        fireEvent.click(named(container, "Lea"));
        expect(lines(container)).toBe(1);
        vi.mocked(crossRoutes).mockClear();
        for (let i = 0; i < 2; i++) {
            fireEvent.wheel(getByTestId("atlas-viewport"), { deltaY: -200, clientX: 10, clientY: 10 });
            vi.advanceTimersByTime(50);
        }
        expect(crossRoutes).not.toHaveBeenCalled();
        vi.advanceTimersByTime(1000);
        expect(crossRoutes).toHaveBeenCalledOnce();
        expect(lines(container)).toBe(1);
    });

    it("dashes the line of a further lead on another computer, and not the one of the agent's own lead", () => {
        const wim = agent("Wim", "lab", { seat: { role: "worker", qualifier: null, lead: { id: "id-Lea", name: "Lea" }, also_leads: [{ id: "id-Zo", name: "Zo" }], area: null } });
        const { container } = rig([agent("Lea", "local"), agent("Zo", "far"), wim]);
        fireEvent.pointerEnter(named(container, "Wim"));
        vi.advanceTimersByTime(POINT_MS);
        expect(lines(container)).toBe(2);
        expect(container.querySelectorAll("[data-testid=atlas-cross-lines] .atlas-edge--also")).toHaveLength(1);
    });

    it("says the new lead's name when a report is moved between two that are not on the map", () => {
        const { container, setAgents } = rig([agent("Ann", "local"), under("Wim", "Old", "lab")]);
        expect(named(container, "Wim").textContent).toContain("↑ Old");
        setAgents([agent("Ann", "local"), under("Wim", "New", "lab")]);
        expect(named(container, "Wim").textContent).toContain("↑ New");
    });

    it("goes to the lead from the report's card: it is selected and has the focus", () => {
        const { container, getByRole } = rig(fleet());
        // As with a mouse: the pointer is on the report's card, and stays there.
        fireEvent.pointerEnter(named(container, "Wim"));
        vi.advanceTimersByTime(POINT_MS);
        fireEvent.click(getByRole("button", { name: "Reports to Lea. Go there" }));
        expect(named(container, "Lea").className).toContain("atlas-node--self");
        expect(named(container, "Lea").getAttribute("aria-pressed")).toBe("true");
        expect(document.activeElement).toBe(named(container, "Lea"));
        expect(named(container, "Wim").getAttribute("aria-pressed")).toBe("false");
        expect(lines(container)).toBe(1);
    });
});

describe("selecting agents on the map", () => {
    const fleet = () => [
        agent("Ann", "local", { blockId: "b1" }),
        agent("Bo", "local", { blockId: "b2" }),
        agent("Cy", "lab", { key: "remote:lab/Cy" }),
    ];
    const world = (c: HTMLElement) => c.querySelector<HTMLElement>(".atlas-pan")!;
    const picked = (c: HTMLElement) => [...c.querySelectorAll(".atlas-node--picked")].map((n) => n.querySelector(".atlas-node__name")!.textContent);

    it("shows nothing of the fleet actions until an agent is selected", () => {
        const { queryByTestId } = rig(fleet());
        expect(queryByTestId("atlas-fleet")).toBeNull();
    });

    it("selects the agents a box dragged with Shift touches, by the Swarm's own keys, and does not move the map", () => {
        const { container, drag, at, model, getByTestId, queryByTestId } = rig(fleet());
        const before = world(container).style.transform;
        const [x, y] = at("local/Ann");
        const [x2, y2] = at("local/Bo");
        const release = drag([x - 4, y - 4], [x2 + 10, y2 + 10], { shiftKey: true });
        expect(getByTestId("atlas-lasso")).toBeTruthy();
        expect(picked(container)).toEqual(["Ann", "Bo"]);
        expect(model.setManySelected).not.toHaveBeenCalled();
        release();
        expect(model.setManySelected).toHaveBeenCalledWith(["b1", "b2"], true);
        expect(queryByTestId("atlas-lasso")).toBeNull();
        expect(world(container).style.transform).toBe(before);
        expect(getByTestId("atlas-fleet").textContent).toContain("2 selected");
        expect(getByTestId("atlas-fleet").textContent).toContain("Stop 2");
        expect(container.querySelector<HTMLTextAreaElement>(".swarm-broadcast-input")!.placeholder).toBe("Broadcast to 2 agents");
    });

    it("adds to the selection with a second box, an agent of another machine included", () => {
        const { container, drag, at, model, getByTestId } = rig(fleet());
        model.setManySelected(["b1"], true);
        const [x, y] = at("remote:lab/Cy");
        drag([x - 4, y - 4], [x + 10, y + 10], { shiftKey: true })();
        expect(picked(container)).toEqual(["Ann", "Cy"]);
        expect(getByTestId("atlas-fleet").textContent).toContain("2 selected");
    });

    it("pans with a plain drag, and selects nothing", () => {
        const { container, drag, model } = rig(fleet());
        const before = world(container).style.transform;
        drag([300, 300], [340, 320])();
        expect(world(container).style.transform).not.toBe(before);
        expect(model.setManySelected).not.toHaveBeenCalled();
    });

    it("drops the box on Escape, selecting nothing", () => {
        const { drag, at, model, getByTestId, queryByTestId } = rig(fleet());
        const [x, y] = at("local/Ann");
        const release = drag([x - 4, y - 4], [x + 10, y + 10], { shiftKey: true });
        fireEvent.keyDown(getByTestId("atlas"), { key: "Escape" });
        expect(queryByTestId("atlas-lasso")).toBeNull();
        release();
        expect(model.setManySelected).not.toHaveBeenCalled();
    });

    it("toggles one agent with a Shift click and leaves its card closed; a plain click still opens the card", () => {
        const { container, getAllByTestId, queryByTestId, model } = rig(fleet());
        const ann = () => getAllByTestId("atlas-node")[0];
        fireEvent.click(ann(), { shiftKey: true });
        expect(model.toggleSelected).toHaveBeenCalledWith("b1");
        expect(picked(container)).toEqual(["Ann"]);
        expect(ann().getAttribute("aria-label")).toBe("Ann, Idle, on desk, selected");
        expect(queryByTestId("atlas-card")).toBeNull();
        fireEvent.click(ann(), { shiftKey: true });
        expect(picked(container)).toEqual([]);
        fireEvent.click(ann());
        expect(queryByTestId("atlas-card")).not.toBeNull();
    });

    it("with Select on, a click and a plain drag select, and Shift and drag moves the map", () => {
        const { container, getAllByTestId, getByLabelText, drag, at, model } = rig(fleet());
        fireEvent.click(getByLabelText("Select agents (or hold Shift and drag)"));
        expect(container.querySelector(".atlas-viewport--selecting")).not.toBeNull();
        expect(container.querySelector("[data-testid=atlas-fleet]")!.textContent).toContain("Drag a box around agents");
        fireEvent.click(getAllByTestId("atlas-node")[0]);
        expect(picked(container)).toEqual(["Ann"]);
        const [x, y] = at("local/Bo");
        drag([x - 4, y - 4], [x + 10, y + 10])();
        expect(picked(container)).toEqual(["Ann", "Bo"]);
        const before = world(container).style.transform;
        model.setManySelected.mockClear();
        drag([300, 300], [340, 320], { shiftKey: true })();
        expect(world(container).style.transform).not.toBe(before);
        expect(model.setManySelected).not.toHaveBeenCalled();
    });

    it("leaves out an agent the Swarm cannot select: one with no pane opens its card instead", () => {
        const { container, getAllByTestId, queryByTestId, drag, at, model } = rig([agent("Ann", "local"), agent("Bo", "local", { blockId: "b2" })]);
        const [x, y] = at("local/Ann");
        const [x2, y2] = at("local/Bo");
        drag([x - 4, y - 4], [x2 + 10, y2 + 10], { shiftKey: true })();
        expect(model.setManySelected).toHaveBeenCalledWith(["b2"], true);
        expect(picked(container)).toEqual(["Bo"]);
        fireEvent.click(getAllByTestId("atlas-node")[0], { shiftKey: true });
        expect(queryByTestId("atlas-card")).not.toBeNull();
    });

    it("Select all takes the nodes drawn, and Select none clears them", () => {
        const { container, getByText, getAllByTestId, model } = rig(fleet());
        fireEvent.click(getAllByTestId("atlas-node")[0], { shiftKey: true });
        fireEvent.click(getByText("Select all"));
        expect(model.selectAll).toHaveBeenCalledWith(["b1", "b2", "remote:lab/Cy"]);
        expect(picked(container)).toEqual(["Ann", "Bo", "Cy"]);
        fireEvent.click(getByText("Select none"));
        expect(picked(container)).toEqual([]);
    });

    it("broadcasts to the selection through the Swarm's own composer", async () => {
        const { container, getAllByTestId, model } = rig(fleet());
        fireEvent.click(getAllByTestId("atlas-node")[0], { shiftKey: true });
        fireEvent.input(container.querySelector(".swarm-broadcast-input")!, { target: { value: "ship it" } });
        fireEvent.keyDown(container.querySelector(".swarm-broadcast-input")!, { key: "Enter" });
        await Promise.resolve();
        // The second argument is the id the composer follows the send's progress by.
        expect(model.broadcastToSelection).toHaveBeenCalledWith("ship it", expect.any(String));
    });

    it("stops the selection only after the Swarm's own confirmation", async () => {
        const { getAllByTestId, getByText, getByTestId, queryByTestId, model } = rig(fleet());
        fireEvent.click(getAllByTestId("atlas-node")[0], { shiftKey: true });
        fireEvent.click(getAllByTestId("atlas-node")[1], { shiftKey: true });
        expect(queryByTestId("confirm")).toBeNull();
        fireEvent.click(getByText(/Stop 2/));
        expect(model.bulkStopSelection).not.toHaveBeenCalled();
        expect(getByTestId("confirm").textContent).toContain("Stop 2 agents?");
        fireEvent.click(getByText("confirm: Stop 2"));
        await Promise.resolve();
        expect(model.bulkStopSelection).toHaveBeenCalled();
    });
});

describe("the card's facts", () => {
    it("shows the branch of one of this instance's agents, asked by its pane", () => {
        const { getByText, getByTestId } = rig([agent("Ann", "local", { blockId: "b-ann", runtime: "host" })]);
        fireEvent.click(getByText("Ann"));
        expect(getByTestId("atlas-card-branch").textContent).toBe("agentmuxai/agentmux · branch-of-b-ann");
        expect(getByTestId("atlas-card-runtime")).toBeTruthy();
    });

    it("asks nothing about an agent of another instance, and shows its account", () => {
        const account = { id: "claude:0123456789abcdef", label: "Work" };
        const { getByText, getByTestId, queryByTestId } = rig([
            agent("Cy", "lab", { blockId: "b-cy", account }),
            agent("Dee", "lab", { account: { ...account } }),
        ]);
        workFor.asked = [];
        fireEvent.click(getByText("Cy"));
        expect(workFor.asked.every((id) => id === null)).toBe(true);
        expect(queryByTestId("atlas-card-branch")).toBeNull();
        expect(getByTestId("atlas-card-account").textContent).toContain("Work");
        expect(getByTestId("atlas-card-account").textContent).toContain("Also on it: Dee");
    });
});

describe("messages and tasks on the map", () => {
    const fleet = () => [agent("Ann", "local"), agent("Bo", "local"), agent("Cy", "lab")];
    const flow = (over: Partial<AtlasFlow>): AtlasFlow => ({
        id: "f1",
        kind: "message",
        from: { agent: "ann", host: "desk" },
        to: { agent: "bo", host: "desk" },
        tone: "delivered",
        label: null,
        atMs: 0,
        leaving: false,
        ...over,
    });
    const marks = (c: HTMLElement) => [...c.querySelectorAll<SVGGElement>("[data-testid=atlas-flow]")];

    it("draws nothing with nothing happening", () => {
        const { container } = rig(fleet());
        expect(marks(container)).toHaveLength(0);
    });

    it("draws a message as a line from its sender to its receiver, in the colour of what became of it", () => {
        const { container } = rig(fleet(), {}, [flow({}), flow({ id: "f2", to: { agent: "cy", host: "lab-1" }, tone: "waiting" })]);
        const [first, second] = marks(container);
        expect(first.classList.contains("atlas-flow--delivered")).toBe(true);
        expect(first.querySelector(".atlas-flow__line")!.getAttribute("d")).toMatch(/^M[\d.]+,[\d.]+ Q/);
        expect(first.querySelector(".atlas-flow__end")).not.toBeNull();
        expect(first.querySelector(".atlas-flow__ping")).toBeNull();
        expect(second.classList.contains("atlas-flow--waiting")).toBe(true);
    });

    it("rings the end that is on the map when the other is not", () => {
        const { container } = rig(fleet(), {}, [flow({ from: { agent: "github-consumer" } })]);
        const [mark] = marks(container);
        expect(mark.querySelector(".atlas-flow__ping")).not.toBeNull();
        expect(mark.querySelector(".atlas-flow__line")).toBeNull();
    });

    it("draws a task handed over as a numbered line, and nothing for one with an end off the map", () => {
        const task = flow({ id: "t1", kind: "task", tone: "task", label: "#12" });
        const { container } = rig(fleet(), {}, [task, flow({ id: "t2", kind: "task", tone: "task", label: "#13", to: { agent: "nobody" } })]);
        const [mark, ...rest] = marks(container);
        expect(rest).toHaveLength(0);
        expect(mark.dataset.kind).toBe("task");
        expect(mark.querySelector(".atlas-flow__label")!.textContent).toBe("#12");
        // On a chip in the line's own colour, behind the text, so a number on a crossing reads as that line's.
        const chip = mark.querySelector(".atlas-flow__chip")!;
        expect(chip.compareDocumentPosition(mark.querySelector(".atlas-flow__label")!) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
        expect(mark.querySelector(".atlas-flow__line")!.hasAttribute("pathLength")).toBe(false);
    });

    it("runs the lines behind the nodes, so a line that passes a node does not cross its name", () => {
        const { container } = rig(fleet(), {}, [flow({})]);
        const layer = container.querySelector(".atlas-flows:not(.atlas-flows--over)")!;
        const node = container.querySelector(".atlas-node")!;
        expect(layer.compareDocumentPosition(node) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("draws a faint copy of each line over the nodes, the same path with no number or end, so a line behind a card can be followed", () => {
        const task = flow({ id: "t1", kind: "task", tone: "task", label: "#12" });
        const { container } = rig(fleet(), {}, [flow({}), task, flow({ id: "r1", from: { agent: "github-consumer" } })]);
        const over = container.querySelector(".atlas-flows--over")!;
        const paths = [...over.querySelectorAll("[data-testid=atlas-flow-over] .atlas-flow__line")].map((p) => p.getAttribute("d"));
        const behind = [...container.querySelectorAll("[data-testid=atlas-flow] .atlas-flow__line")].map((p) => p.getAttribute("d"));
        // A message and a task have a curve; the ring of a message with one end on the map has none.
        expect(paths).toHaveLength(2);
        expect(paths).toEqual(behind);
        expect(over.querySelector(".atlas-flow__label, .atlas-flow__end, .atlas-flow__ping")).toBeNull();
    });

    it("marks the faint copy of a line in its last second as leaving, with the line", () => {
        const { container } = rig(fleet(), {}, [flow({ leaving: true })]);
        expect(container.querySelector("[data-testid=atlas-flow-over]")!.classList.contains("atlas-flow--leaving")).toBe(true);
    });

    it("marks a line in its last second as leaving", () => {
        const { container } = rig(fleet(), {}, [flow({ leaving: true })]);
        expect(marks(container)[0].classList.contains("atlas-flow--leaving")).toBe(true);
    });
});

describe("what is not an agent", () => {
    const fleet = () => [agent("Ann", "local", { blockId: "b1" }), agent("Bo", "local"), agent("Cy", "lab")];

    it("frames a container agent with its container, in the container's state, and names it on the card", () => {
        const container = { name: "agentmux-a1", state: "starting" as const, image: "agentmux/agent:1", sinceMs: 0 };
        const { getAllByTestId, getByTestId } = rig([agent("Ann", "local", { runtime: "container", container }), agent("Bo", "local", { runtime: "host" })]);
        const [ann, bo] = getAllByTestId("atlas-node");
        expect(ann.classList.contains("atlas-node--container")).toBe(true);
        expect(ann.dataset.container).toBe("starting");
        expect(ann.getAttribute("aria-label")).toBe("Ann, Idle, on desk, in a container");
        expect(bo.classList.contains("atlas-node--container")).toBe(false);
        fireEvent.click(ann);
        expect(getByTestId("atlas-card-container").textContent).toContain("agentmux-a1");
    });

    it("draws a container no agent uses as a node of its machine, with a card and no part in a selection", () => {
        const orphans = [{ key: "container:agentmux-x", machine: "local", name: "agentmux-x", state: "stopped" as const, image: "i:1", sinceMs: 0 }];
        const { getByTestId, getAllByTestId, model, drag } = rig(fleet(), {}, [], { orphans });
        const node = getByTestId("atlas-orphan");
        expect(node.textContent).toContain("agentmux-x");
        expect(node.textContent).toContain("No agent · stopped");
        // A container is a node of its host too: its name says where it is.
        expect(node.getAttribute("aria-label")).toContain(", on desk");
        expect(getAllByTestId("atlas-node")).toHaveLength(3);
        fireEvent.click(node);
        expect(getByTestId("atlas-card").textContent).toContain("no agent of this machine uses it");
        // A box over the whole map takes the agents and leaves the container.
        drag([0, 0], [2000, 2000], { shiftKey: true })();
        expect(model.setManySelected.mock.calls.at(-1)![0]).toEqual(["b1", "lab/Cy"]);
    });

    it("draws no pull request node, region or line: the map is agents, their containers and what passes between them", () => {
        const { queryByTestId, container, getAllByTestId } = rig(fleet());
        expect(queryByTestId("atlas-services")).toBeNull();
        expect(queryByTestId("atlas-service")).toBeNull();
        expect(getAllByTestId("atlas-node")).toHaveLength(3);
        expect(container.querySelector('[data-kind="review"], [data-kind="checks"]')).toBeNull();
    });

    it("marks one of the account's other machines in the legend, and says when they could not be read", () => {
        const { getByTestId } = rig([agent("Ann", "local"), agent("Zo", "far")], BY_SEAT, [], { cloudUnavailable: true });
        const legend = getByTestId("atlas-legend").textContent!;
        expect(legend).toContain("far-1");
        expect(legend).toContain("cloud");
        expect(legend).toContain("this machine");
        expect(getByTestId("atlas-cloud-note").textContent).toContain("could not be read");
    });

    it("says nothing of the cloud while it reads fine, and says what is wrong with this machine after its badge", () => {
        const { queryByTestId, getByTestId } = rig([agent("Ann", "local")], BY_SEAT, [], { localNote: "container runtime not running" });
        expect(queryByTestId("atlas-cloud-note")).toBeNull();
        expect(getByTestId("atlas-machine-note").textContent).toBe("desk: this machine · container runtime not running");
    });

    it("says a machine's trouble once, on its section's strip or By seat in the legend: no line of it in the corner over the nodes", () => {
        for (const meta of [{}, BY_SEAT]) {
            const { queryByTestId, getByTestId, getAllByTestId, unmount } = rig([agent("Ann", "local"), agent("Zo", "far")], meta, [], { localNote: "container runtime not running" });
            const says = meta === BY_SEAT ? getByTestId("atlas-legend") : getAllByTestId("atlas-frame")[0];
            expect(says.textContent).toContain("container runtime not running");
            expect(queryByTestId("atlas-machine-note")).toBeNull();
            unmount();
        }
    });

    it("says the trouble of a computer with nothing drawn in the corner: it has no section to say it", () => {
        const { getByTestId, getAllByTestId } = rig([agent("Ann", "local", { state: "stopped" }), agent("Zo", "far")], {}, [], { localNote: "container runtime not running" });
        expect(getAllByTestId("atlas-frame")).toHaveLength(1);
        expect(getByTestId("atlas-machine-note").textContent).toContain("container runtime not running");
    });
});

describe("the tasks on the nodes", () => {
    // A pane that is measured, as a real one is: the map is fitted to it, and the nodes list their tasks when it can be read.
    const real = Object.getOwnPropertyDescriptor(Element.prototype, "clientWidth");
    const realH = Object.getOwnPropertyDescriptor(Element.prototype, "clientHeight");
    const size = { w: 1200, h: 700 };
    beforeAll(() => {
        Object.defineProperty(Element.prototype, "clientWidth", { configurable: true, get: () => size.w });
        Object.defineProperty(Element.prototype, "clientHeight", { configurable: true, get: () => size.h });
    });
    afterAll(() => {
        if (real) Object.defineProperty(Element.prototype, "clientWidth", real);
        if (realH) Object.defineProperty(Element.prototype, "clientHeight", realH);
    });
    afterEach(() => {
        workFor.board = [];
        opened.tasks = [];
        opened.links = [];
        size.w = 1200;
        size.h = 700;
    });

    const held = (num: number, block: string, over: { pr?: string; state?: string } = {}) => ({
        title: `Task title ${num}`,
        state: over.state ?? "claimed",
        updated_at: num,
        priority: 0,
        target_agent: "",
        target_agent_uid: "",
        card: { num, pr_url: over.pr ?? "" },
        holder: { name: "x", block_id: block, state: "working" },
    });
    const waiting = (num: number, who: string) => ({ ...held(num, ""), state: "open", target_agent: who, holder: null });

    it("lists an agent's tasks under its name, held ones first, each a line that says its number and title", () => {
        workFor.board = [held(5, "b-ann"), waiting(9, "ann"), held(7, "b-ann")];
        const { getAllByTestId } = rig([agent("Ann", "local", { blockId: "b-ann" }), agent("Bo", "local")]);
        const [ann, bo] = getAllByTestId("atlas-node");
        const lines = [...ann.querySelectorAll("[data-testid=atlas-node-task]")];
        expect(lines.map((l) => [l.textContent, l.getAttribute("data-held")])).toEqual([
            ["#7 Task title 7", "true"],
            ["#5 Task title 5", "true"],
            ["#9 Task title 9", "false"],
        ]);
        expect(ann.style.height).toBe(`${nodeHeight(3)}px`);
        // A node with no task shows no empty row and keeps the height every node has.
        expect(bo.querySelector("[data-testid=atlas-node-tasks]")).toBeNull();
        expect(bo.style.height).toBe(`${NODE_H}px`);
    });

    it("keeps the name and the state where they were, whatever the tasks under them", () => {
        workFor.board = [held(5, "b-ann")];
        const { getAllByTestId } = rig([agent("Ann", "local", { blockId: "b-ann", state: "working" })]);
        const [ann] = getAllByTestId("atlas-node");
        expect(ann.querySelector(".atlas-node__head .atlas-node__name")!.textContent).toBe("Ann");
        expect(ann.className).toContain("atlas-node--working");
        expect(ann.getAttribute("aria-label")).toBe("Ann, Working, on desk");
    });

    it("lists three and says how many more, the rest on the card", () => {
        workFor.board = [1, 2, 3, 4, 5].map((n) => held(n, "b-ann"));
        const { getAllByTestId, getByTestId, queryByTestId } = rig([agent("Ann", "local", { blockId: "b-ann" })]);
        const [ann] = getAllByTestId("atlas-node");
        expect(ann.querySelectorAll("[data-testid=atlas-node-task]")).toHaveLength(3);
        expect(getByTestId("atlas-node-more").textContent).toBe("+2 more");
        expect(ann.style.height).toBe(`${nodeHeight(4)}px`);
        // A click on it is a click on the node: its card opens.
        expect(queryByTestId("atlas-card")).toBeNull();
        fireEvent.click(getByTestId("atlas-node-more"));
        expect(getByTestId("atlas-card")).toBeTruthy();
    });

    it("opens the task on the Kanban from its line, and the pull request from its own link, and neither opens the node's card", () => {
        workFor.board = [held(5, "b-ann", { pr: "https://github.com/o/r/pull/70" })];
        const { getAllByTestId, queryByTestId, getByText } = rig([agent("Ann", "local", { blockId: "b-ann" })]);
        const [line] = getAllByTestId("atlas-node-task");
        fireEvent.click(line.querySelector(".atlas-node__task")!);
        expect(opened.tasks).toEqual([5]);
        fireEvent.click(getByText("#70"));
        expect(opened.links).toEqual(["https://github.com/o/r/pull/70"]);
        expect(opened.tasks).toEqual([5]);
        expect(queryByTestId("atlas-card")).toBeNull();
    });

    it("starts no pan and draws no selection box from a press on a task link: a node is not the map's background", () => {
        workFor.board = [held(5, "b-ann")];
        const { getAllByTestId, getByTestId, queryByTestId, container, getByLabelText } = rig([agent("Ann", "local", { blockId: "b-ann" })]);
        const link = getAllByTestId("atlas-node-task")[0].querySelector(".atlas-node__task")!;
        const viewport = getByTestId("atlas-viewport");
        const world = container.querySelector<HTMLElement>(".atlas-pan")!;
        const before = world.style.transform;
        const press = () => {
            fireEvent.pointerDown(link, { button: 0, buttons: 1, pointerId: 1, clientX: 100, clientY: 100 });
            fireEvent.pointerMove(viewport, { buttons: 1, pointerId: 1, clientX: 180, clientY: 150 });
        };
        press();
        expect(world.style.transform).toBe(before);
        fireEvent.pointerUp(viewport, { button: 0, pointerId: 1, clientX: 180, clientY: 150 });
        // With Select on, a drag from the background draws a box, and one from a link does not.
        fireEvent.click(getByLabelText("Select agents (or hold Shift and drag)"));
        press();
        expect(queryByTestId("atlas-lasso")).toBeNull();
        expect(world.style.transform).toBe(before);
    });

    it("leaves Enter and Space on a task's link to the link, not the node", () => {
        workFor.board = [held(5, "b-ann")];
        const { getAllByTestId, queryByTestId } = rig([agent("Ann", "local", { blockId: "b-ann" })]);
        const link = getAllByTestId("atlas-node-task")[0].querySelector(".atlas-node__task")!;
        fireEvent.keyDown(link, { key: "Enter" });
        expect(queryByTestId("atlas-card")).toBeNull();
    });

    it("lists no task of an agent of another instance, whatever the board says of it", () => {
        workFor.board = [held(5, "b-cy"), waiting(6, "cy")];
        const { getAllByTestId } = rig([agent("Cy", "lab", { blockId: "b-cy" })]);
        expect(getAllByTestId("atlas-node")[0].querySelector("[data-testid=atlas-node-tasks]")).toBeNull();
    });

    it("lists the tasks of an agent on another computer as that computer says them, as text: the number may be another task's here", () => {
        workFor.board = [held(5, "b-ann")];
        others.said = {
            machines: {
                lab: [
                    {
                        agent: "cy",
                        total: 8,
                        tasks: [5, 6, 7, 8].map((num) => ({ num, title: `Theirs ${num}`, column: "progress", held: num < 7, ...(num === 5 && { pr_url: "https://github.com/o/r/pull/71" }) })),
                    },
                ],
            },
        };
        const { getAllByTestId, getByTestId, getByText, setVisibility } = rig([agent("Ann", "local", { blockId: "b-ann" }), agent("Cy", "lab")]);
        const cy = () => getAllByTestId("atlas-node").find((n) => n.getAttribute("aria-label")!.startsWith("Cy"))!;
        const lines = [...cy().querySelectorAll("[data-testid=atlas-node-task]")];
        expect(lines.map((l) => l.querySelector(".atlas-node__task")!.textContent)).toEqual(["#5 Theirs 5", "#6 Theirs 6", "#7 Theirs 7"]);
        expect(cy().querySelector("[data-testid=atlas-node-more]")!.textContent).toBe("+5 more");
        expect(cy().style.height).toBe(`${nodeHeight(4)}px`);
        // Its pull request opens; the task itself opens no task of this board, only the node's card.
        fireEvent.click(getByText("#71"));
        expect(opened.links).toEqual(["https://github.com/o/r/pull/71"]);
        expect(lines[0].querySelector("button.atlas-node__task")).toBeNull();
        fireEvent.click(lines[0].querySelector(".atlas-node__task")!);
        expect(opened.tasks).toEqual([]);
        expect(getByTestId("atlas-card-tasks").querySelectorAll(".atlas-card__task")).toHaveLength(4);
        expect(getByTestId("atlas-card-more-tasks").textContent).toBe("+4 more");
        // Off the screen the other computers are not asked, and what they said is gone.
        setVisibility("dormant");
        expect(others.looking()).toBe(false);
        expect(cy().querySelector("[data-testid=atlas-node-tasks]")).toBeNull();
        others.said = null;
    });

    it("says on the map and on the agent's card why another computer's tasks are not shown", () => {
        others.said = { machines: {}, unread: { lab: "no_answer" } };
        const { getAllByTestId, getByTestId } = rig([agent("Ann", "local"), agent("Cy", "lab")]);
        expect(getAllByTestId("atlas-frame")[1].textContent).toContain("tasks not shown: it isn't answering");
        const cy = getAllByTestId("atlas-node").find((n) => n.getAttribute("aria-label")!.startsWith("Cy"))!;
        expect(cy.querySelector("[data-testid=atlas-node-tasks]")).toBeNull();
        fireEvent.click(cy);
        expect(getByTestId("atlas-card").textContent).toContain("tasks not shown: it isn't answering");
        others.said = null;
    });

    it("asks no other computer when the map shows no agent of one", () => {
        rig([agent("Ann", "local")]);
        expect(others.looking()).toBe(false);
    });

    it("says only a state and a name in a pane too small for more, and all of it once the person zooms in", () => {
        size.w = 440;
        size.h = 260;
        const names = Array.from({ length: 45 }, (_, i) => `A${i}`);
        workFor.board = [held(1, "b-A0")];
        const { getAllByTestId, container, getByLabelText } = rig(names.map((n) => agent(n, "local", { blockId: `b-${n}`, state: "working" })));
        const words = () => getAllByTestId("atlas-node")[0].textContent;
        expect(getAllByTestId("atlas-node")).toHaveLength(45);
        expect(words()).toBe("A0");
        const [first] = getAllByTestId("atlas-node");
        expect(first.querySelector(".atlas-mark--working")).not.toBeNull();
        expect(first.className).toContain("atlas-node--working");
        // The rest is still said to a screen reader, and by the tooltip.
        expect(first.getAttribute("aria-label")).toBe("A0, Working, on desk");
        expect(parseFloat(container.querySelector<HTMLElement>(".atlas-world")!.style.getPropertyValue("--atlas-name-size"))).toBeGreaterThan(12);
        for (let i = 0; i < 4; i++) fireEvent.click(getByLabelText("Zoom in"));
        expect(words()).toContain("No seat");
        fireEvent.click(getByLabelText("Refit"));
        expect(words()).toBe("A0");
    });

    it("keeps whole cards with how many tasks where only compact ones would fit with the lines", () => {
        size.w = 512;
        size.h = 304;
        const names = Array.from({ length: 16 }, (_, i) => `A${i}`);
        workFor.board = names.flatMap((n, i) => [1, 2, 3].map((t) => held(i * 10 + t, `b-${n}`)));
        const { getAllByTestId, queryAllByTestId } = rig(names.map((n) => agent(n, "local", { blockId: `b-${n}` })));
        expect(getAllByTestId("atlas-node-count")).toHaveLength(16);
        expect(queryAllByTestId("atlas-node-tasks")).toHaveLength(0);
        expect(getAllByTestId("atlas-node")[0].textContent).toContain("No seat");
    });

    it("says only how many in a busy map that fits too small to read the lines, and lists them once the person zooms in", () => {
        size.w = 520;
        size.h = 320;
        const names = Array.from({ length: 20 }, (_, i) => `A${i}`);
        workFor.board = names.flatMap((n, i) => [1, 2, 3].map((t) => held(i * 10 + t, `b-${n}`)));
        const { getAllByTestId, queryAllByTestId, getByLabelText } = rig(names.map((n) => agent(n, "local", { blockId: `b-${n}` })));
        expect(queryAllByTestId("atlas-node-tasks")).toHaveLength(0);
        const counts = getAllByTestId("atlas-node-count");
        expect(counts).toHaveLength(20);
        expect(counts[0].textContent).toBe("3");
        expect(counts[0].getAttribute("aria-label")).toBe("Tasks: 3");
        for (let i = 0; i < 3; i++) fireEvent.click(getByLabelText("Zoom in"));
        expect(queryAllByTestId("atlas-node-count")).toHaveLength(0);
        expect(getAllByTestId("atlas-node-tasks")).toHaveLength(20);
    });
});
