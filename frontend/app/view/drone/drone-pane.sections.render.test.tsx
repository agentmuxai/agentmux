// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One Drone pane with Jobs in it (docs/specs/SPEC_FOLD_JOBS_INTO_THE_DRONE_PANE_2026_12_18.md §3, §8):
 * Jobs is its first (default) section, Drones the second; the Jobs view and the Drone cards/builder share the pane;
 * the naming sentence, the kind marks, the cross-links and the one-shot `drone:job` meta work in it.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { JobsListResult } from "@/types/rpc/JobsListResult";
import type { JobView } from "@/types/rpc/JobView";
import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

const rpc = vi.hoisted(() => ({
    jobs: vi.fn(),
    runs: vi.fn(),
    act: vi.fn(),
    templates: vi.fn(),
    drones: vi.fn(),
    cards: vi.fn(),
    getDrone: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        JobsListCommand: () => rpc.jobs(),
        JobsRunsCommand: (_c: unknown, d: unknown) => rpc.runs(d),
        JobsActCommand: (_c: unknown, d: unknown) => rpc.act(d),
        JobsTemplatesListCommand: () => rpc.templates(),
        JobsReportersListCommand: () => Promise.resolve({ reporters: [] }),
        JobsTemplatesApproveCommand: () => Promise.resolve({ templates: [] }),
        ListDronesCommand: () => rpc.drones(),
        ListDroneCardsCommand: () => rpc.cards(),
        ListDroneRunsCommand: () => Promise.resolve([]),
        GetDroneCommand: (_c: unknown, d: unknown) => rpc.getDrone(d),
        ListBundlesCommand: () => Promise.resolve([]),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/view/agent/use-agent-list", () => ({ useAgentList: () => [() => [], () => null] }));

const openDest = vi.hoisted(() => ({ fn: vi.fn() }));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: (dest: unknown, opts: unknown) => openDest.fn(dest, opts) }));

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

import { DEFAULTS, mkJob, mkRun, NOW } from "@/app/view/warden-jobs/jobs-fixtures";
import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";
import { create } from "./drone-instance";

const CLOUD = { reporter: "nightly-bot", reporter_pinned: true, grace_minutes: 30, max_run_minutes: 120, run_now_link: null, run_now_ask_owner: null, approved_at_ms: 0 };

function listOf(jobs: JobView[], pausedAll = false): JobsListResult {
    return { jobs, paused_all: pausedAll ? { value: "1", set_at_ms: NOW - 60_000, set_by: "operator" } : null, now_ms: NOW, defaults: DEFAULTS, dropped: [] };
}

function jobs(): JobView[] {
    return [
        mkJob({ id: "j-msg", name: "Nightly build", action: { kind: "message", name: "Builder" }, recent: [mkRun()] }),
        mkJob({ id: "j-task", name: "File the report", action: { kind: "task", name: "" }, recent: [mkRun({ id: "r-task" })] }),
        mkJob({ id: "j-spawn", name: "Wake a worker", action: { kind: "spawn", name: "Builder" }, recent: [mkRun({ id: "r-spawn" })] }),
        mkJob({ id: "d-graph", source: "drone", name: "Say hello", action: { kind: "drone", name: "Say hello" }, expression: "", owner: "", actions: false, next_run_ms: null, recent: [mkRun({ id: "r-drone", job_id: "d-graph", job_source: "drone" })] }),
        mkJob({ id: "c-cloud", source: "cloud", name: "Cloud backup", action: { kind: "cloud", name: "" }, trigger_kind: "manual", expression: "", target: "", actions: false, cloud: CLOUD }),
    ];
}

const drone = (id: string, name: string): DroneDefinition => ({
    id,
    name,
    description: "",
    graph: { nodes: [], edges: [] },
    viewport: { x: 0, y: 0, zoom: 1 },
    created_at: 1,
    updated_at: 1,
});

let cleanupView: (() => void) | null = null;
let hostApply: ((patch: Record<string, unknown>) => void) | null = null;

/** The pane's host: meta is a signal so section and one-shot meta changes are live. */
function hostFor(initialMeta: Record<string, unknown>) {
    const [meta, setMetaSignal] = createSignal<Record<string, unknown>>(initialMeta);
    const setMeta = vi.fn(async (patch: Record<string, unknown>) => {
        setMetaSignal((old) => {
            const next = { ...old };
            for (const [k, v] of Object.entries(patch)) {
                if (v === null) delete next[k];
                else next[k] = v;
            }
            return next;
        });
    });
    const host = () => ({
        blockId: "drone-pane-block",
        meta,
        setMeta,
        isFocused: () => false,
        visibility: () => "active" as const,
    });
    return { meta, setMeta, host: host as unknown as () => PaneTabHostContext };
}

function mount(initialMeta: Record<string, unknown> = {}) {
    const h = hostFor(initialMeta);
    let instance!: ReturnType<typeof create>;
    cleanupView = createRoot((dispose) => {
        instance = create(h.host());
        return dispose;
    });
    const { container } = render(() => instance.component({ ctx: h.host() }));
    return { container, ...h, instance };
}

beforeEach(() => {
    rpc.jobs.mockResolvedValue(listOf(jobs()));
    rpc.runs.mockResolvedValue({ runs: [] });
    rpc.act.mockResolvedValue({ ok: true, run_id: "r9", outcome: "delivered", error: null });
    rpc.templates.mockResolvedValue({ templates: [], publishers: [], catalogs: [] });
    rpc.drones.mockResolvedValue([]);
    rpc.cards.mockResolvedValue([]);
    rpc.getDrone.mockImplementation(async ({ id }: { id: string }) => drone(id, "Say hello"));
    // The resolver applies the place's focus meta to the pane it reuses, as the real one does.
    openDest.fn.mockImplementation(async (dest: { view: string; place?: string; values?: Record<string, string> }) => {
        if (dest.place === "graph" && dest.values?.drone) hostApply?.({ "drone:section": "drones", "drone:open": dest.values.drone });
        if (dest.place === "run" && dest.values?.run) hostApply?.({ "drone:section": "runs", "drone:job": dest.values.run });
        return { outcome: "opened", label: "" };
    });
});

afterEach(() => {
    cleanupView?.();
    cleanupView = null;
    hostApply = null;
    cleanup();
    vi.clearAllMocks();
});

describe("the Drone pane's sections", () => {
    it("opens on Drones (its default) with the Drones | Runs tab row", async () => {
        const { container } = mount();
        expect(screen.getByRole("tab", { name: "Drones" })).toHaveAttribute("aria-selected", "true");
        expect(screen.getByRole("tab", { name: "Runs" })).toHaveAttribute("aria-selected", "false");
        expect(container.querySelector(".drone-trigger-title")).toBeNull();
        await waitFor(() => expect(container.querySelector('[data-testid="drone-landing"]')).toBeTruthy());
    });

    it("switches to Runs with the run history (old manager), keeping the section row", async () => {
        const { container } = mount();
        fireEvent.click(screen.getByRole("tab", { name: "Runs" }));
        await waitFor(() => expect(screen.getByRole("tab", { name: "Runs" })).toHaveAttribute("aria-selected", "true"));
        await waitFor(() => expect(screen.getByText("Nightly build")).toBeInTheDocument());
        expect(screen.getByText("Everything that runs by itself is a job: a job is when it runs, a drone is what runs. A schedule is read in its own time zone.")).toBeInTheDocument();
        expect(screen.getByRole("tab", { name: "Drones" })).toBeInTheDocument();
    });

    it("keeps the section row on the builder as well", async () => {
        const { container } = mount({ "drone:section": "drones", "drone:open": "d1" });
        await waitFor(() => expect(container.querySelector(".drone-bar")).toBeTruthy());
        expect(screen.getByRole("tab", { name: "Runs" })).toBeInTheDocument();
        expect(screen.getByRole("tab", { name: "Drones" })).toHaveAttribute("aria-selected", "true");
    });

    it("titles the pane Drones, Runs, Runs · N failing, Drones and the open drone's name", async () => {
        const plain = mount();
        expect(plain.instance.liveTitle!().text).toBe("Drones");
        cleanupView?.();
        cleanupView = null;
        cleanup();

        rpc.jobs.mockResolvedValue(listOf([mkJob({ failing: true, recent: [mkRun({ failed: true, infra: "error" })] })]));
        const failing = mount({ "drone:section": "runs" });
        await waitFor(() => expect(failing.instance.liveTitle!().text).toBe("Runs · 1 failing"));

        fireEvent.click(screen.getByRole("tab", { name: "Drones" }));
        await waitFor(() => expect(failing.instance.liveTitle!().text).toBe("Drones"));
        expect(failing.meta()["drone:section"]).toBe("drones");
        cleanupView?.();
        cleanupView = null;
        cleanup();

        const opened = mount({ "drone:section": "drones", "drone:open": "d1" });
        await waitFor(() => expect(opened.instance.liveTitle!().text).toBe("Say hello"));
    });

    it("shows all three job kinds and what each does in words, with the Drone pill only on a drone action", async () => {
        mount({ "drone:section": "runs" });
        await waitFor(() => expect(screen.getByText("Nightly build")).toBeInTheDocument());
        expect(screen.getByText("Messages Builder")).toBeInTheDocument();
        expect(screen.getByText("Files a task")).toBeInTheDocument();
        expect(screen.getByText("Starts a worker")).toBeInTheDocument();
        expect(screen.getByText("Runs Say hello")).toBeInTheDocument();

        const droneRow = screen.getByText("Say hello").closest("tr")!;
        expect(droneRow.textContent).toContain("Drone");
        const cloudRow = screen.getByText("Cloud backup").closest("tr")!;
        expect(cloudRow.textContent).toContain("Cloud");
        expect(cloudRow.textContent).not.toContain("Drone");
        const msgRow = screen.getByText("Nightly build").closest("tr")!;
        expect(msgRow.textContent).not.toContain("Drone");
    });

    it("opens a drone job's graph in this pane's Drones section", async () => {
        const m = mount({ "drone:section": "runs" });
        hostApply = (patch) => void m.setMeta(patch);
        await waitFor(() => expect(screen.getByText("Say hello")).toBeInTheDocument());
        fireEvent.click(screen.getByText("Say hello"));
        const open = await screen.findByRole("button", { name: /Open graph/ });
        fireEvent.click(open);
        await waitFor(() => expect(openDest.fn).toHaveBeenCalledWith({ view: "drone", place: "graph", values: { drone: "d-graph" } }, expect.anything()));
        await waitFor(() => expect(m.container.querySelector(".drone-bar")).toBeTruthy());
        expect(screen.getByRole("tab", { name: "Drones" })).toHaveAttribute("aria-selected", "true");
    });

    it("opens a job's history from a one-shot drone:job request, marks it, and clears the meta; an unknown id says so", async () => {
        const m = mount({ "drone:section": "runs", "drone:job": "j-task" });
        await waitFor(() => expect(rpc.runs).toHaveBeenCalledWith({ job_id: "j-task", limit: 50 }));
        const row = m.container.querySelector('tr[data-job-id="j-task"]') as HTMLElement;
        await waitFor(() => expect(row.dataset.selected).toBe("true"));
        expect(row.dataset.marked).toBe("true");
        await waitFor(() => expect(m.meta()["drone:job"]).toBeUndefined());
        cleanupView?.();
        cleanupView = null;
        cleanup();

        const unknown = mount({ "drone:section": "runs", "drone:job": "ghost" });
        await waitFor(() => expect(screen.getByText(/That job is not on this computer any more\./)).toBeInTheDocument());
        expect(screen.getByText("Nightly build")).toBeInTheDocument();
        await waitFor(() => expect(unknown.meta()["drone:job"]).toBeUndefined());
    });

    it("runs the same jobs actions from the moved view: Run now, Pause all, New job", async () => {
        const m = mount({ "drone:section": "runs" });
        await waitFor(() => expect(screen.getByText("Nightly build")).toBeInTheDocument());
        fireEvent.click(screen.getByText("Nightly build"));
        const run = await screen.findByRole("button", { name: /Run now/ });
        fireEvent.click(run);
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "run_now", job_id: "j-msg" }));
        fireEvent.click(screen.getByRole("button", { name: /Pause all jobs/ }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        fireEvent.click(screen.getByRole("button", { name: /New job/ }));
        await waitFor(() => expect(screen.getByRole("heading", { name: "New job" })).toBeInTheDocument());
        expect(m.meta()["drone:section"]).toBe("runs");
    });

    it("opens a job in this pane's Jobs view from the builder's Trigger card", async () => {
        const h = hostFor({ "drone:section": "drones" });
        const model = new DroneViewModel(h.host());
        cleanupView = () => model.dispose();
        model.showCanvas();
        model.setPayloadSchema({
            by_hand: [{ path: "*", kind: "text", clean: false, note: "" }],
            triggers: [{ trigger_id: "j-task", trigger_name: "File the report", kind: "cron", trigger: "timer", fields: [{ path: "*", kind: "text", clean: false, note: "" }] }],
            jobs: [{ job_id: "j-task", job_name: "File the report", trigger: "timer", fields: [{ path: "*", kind: "text", clean: false, note: "" }] }],
        });
        hostApply = (patch) => void h.setMeta(patch);
        const { container } = render(() => <DroneView model={model} />);
        await waitFor(() => expect(container.querySelector(".drone-trigger")).toBeTruthy());
        const open = [...container.querySelectorAll(".drone-trigger-tile")].find((b) => b.textContent?.includes("File the report")) as HTMLButtonElement;
        fireEvent.click(open);
        await waitFor(() => expect(openDest.fn).toHaveBeenCalledWith({ view: "drone", place: "run", values: { run: "j-task" } }, expect.anything()));
        await waitFor(() => expect(h.meta()["drone:section"]).toBe("runs"));
        await waitFor(() => expect(rpc.runs).toHaveBeenCalledWith({ job_id: "j-task", limit: 50 }));
        expect(screen.getByRole("tab", { name: "Runs" })).toHaveAttribute("aria-selected", "true");
    });
});
