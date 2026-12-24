// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * One Drone pane with Runs in it (docs/specs/SPEC_DRONES_OWN_TRIGGERS_RUNS_2026_12_20.md §4):
 * Drones is its first (default) section, Runs the second; the history reads from `runs.list`, a
 * run's detail opens its drone here, and the one-shot `drone:job` meta resolves a run, a trigger
 * id, or an older job id to its run.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createRoot, createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { DroneDefinition } from "@/types/rpc/DroneDefinition";
import type { NextRunEntry } from "@/types/rpc/NextRunEntry";
import type { RunRow } from "@/types/rpc/RunRow";
import type { PaneTabHostContext } from "@/app/store/pane-tab-registry";

const rpc = vi.hoisted(() => ({
    runsList: vi.fn(),
    act: vi.fn(),
    templates: vi.fn(),
    drones: vi.fn(),
    cards: vi.fn(),
    getDrone: vi.fn(),
    getDroneRun: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        RunsListCommand: (_c: unknown, d: unknown) => rpc.runsList(d),
        JobsActCommand: (_c: unknown, d: unknown) => rpc.act(d),
        JobsTemplatesListCommand: () => rpc.templates(),
        JobsReportersListCommand: () => Promise.resolve({ reporters: [] }),
        JobsTemplatesApproveCommand: () => Promise.resolve({ templates: [] }),
        ListDronesCommand: () => rpc.drones(),
        ListDroneCardsCommand: () => rpc.cards(),
        ListDroneRunsCommand: () => Promise.resolve([]),
        GetDroneCommand: (_c: unknown, d: unknown) => rpc.getDrone(d),
        GetDroneRunCommand: (_c: unknown, d: unknown) => rpc.getDroneRun(d),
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

import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";
import { create } from "./drone-instance";

const NOW = 1_800_000_000_000;

function runRow(over: Partial<RunRow> = {}): RunRow {
    return {
        result: "done",
        failing: false,
        source: "trigger",
        trigger_name: "",
        drone_id: "d1",
        drone_name: "Nightly build",
        drone_gone: false,
        drone_run_id: null,
        has_steps: false,
        cloud_run_now_link: null,
        cloud_run_now_ask_owner: null,
        id: "r-1",
        job_id: "t-1",
        job_source: "drone",
        job_name: "Nightly build",
        template_id: "",
        template_version: "",
        trigger: "cron",
        scheduled_for_ms: null,
        triggered_by: "",
        attempt: 1,
        state: "done",
        reason: "",
        infra: "",
        outcome: "",
        summary: "",
        target_agent_uid: "",
        block_id: "",
        turn_id: null,
        account_id: "",
        provider: "",
        started_at_ms: NOW - 3_600_000,
        ended_at_ms: NOW - 3_480_000,
        cost_usd: 0.5,
        cost_known: true,
        cost_partial: false,
        output_tokens: 0,
        steps: 0,
        links: {},
        skip_count: 0,
        last_skip_at_ms: null,
        reporter: "",
        recorded_by: "",
        ...over,
    };
}

const NEXT: NextRunEntry = {
    drone_id: "d1",
    drone_name: "Nightly build",
    trigger_id: "t-weekday",
    trigger_name: "Weekday build",
    trigger_kind: "cron",
    next_run_ms: NOW + 60_000,
    event_only: false,
    running: false,
    paused: false,
    paused_reason: "",
};

function runsResult(runs: RunRow[], nextRuns: NextRunEntry[] = [NEXT]) {
    return { next_runs: nextRuns, runs, paused_all: null, now_ms: NOW, dropped: [], has_more: false };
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

function unmount() {
    cleanupView?.();
    cleanupView = null;
    cleanup();
}

beforeEach(() => {
    rpc.runsList.mockResolvedValue(
        runsResult([
            runRow({ id: "r-weekday", job_id: "t-weekday", trigger_name: "Weekday build" }),
            runRow({ id: "r-manual", job_id: "m-1", source: "manual", trigger_name: "", started_at_ms: NOW - 7_200_000, ended_at_ms: NOW - 7_140_000 }),
            runRow({ id: "r-agent", job_id: "a-1", source: "agent", drone_id: "d2", drone_name: "Helper", result: "failed", failing: true }),
            runRow({
                id: "r-cloud",
                job_id: "c-1",
                source: "cloud",
                drone_id: "",
                drone_name: "",
                job_name: "Cloud backup",
                reporter: "nightly-bot",
                cloud_run_now_ask_owner: "the nightly-bot owner",
            }),
        ])
    );
    rpc.act.mockResolvedValue({ ok: true, run_id: "r9", outcome: "delivered", error: null });
    rpc.templates.mockResolvedValue({ templates: [], publishers: [], catalogs: [] });
    rpc.drones.mockResolvedValue([]);
    rpc.cards.mockResolvedValue([]);
    rpc.getDrone.mockImplementation(async ({ id }: { id: string }) => drone(id, "Say hello"));
    rpc.getDroneRun.mockResolvedValue(null);
    // The resolver applies the place's focus meta to the pane it reuses, as the real one does.
    openDest.fn.mockImplementation(async (dest: { view: string; place?: string; values?: Record<string, string> }) => {
        if (dest.place === "graph" && dest.values?.drone) hostApply?.({ "drone:section": "drones", "drone:open": dest.values.drone });
        if (dest.place === "run" && dest.values?.run) hostApply?.({ "drone:section": "runs", "drone:job": dest.values.run });
        return { outcome: "opened", label: "" };
    });
});

afterEach(() => {
    unmount();
    hostApply = null;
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

    it("switches to Runs with the next-run strip and the run history, keeping the section row", async () => {
        mount();
        fireEvent.click(screen.getByRole("tab", { name: "Runs" }));
        await waitFor(() => expect(screen.getByRole("tab", { name: "Runs" })).toHaveAttribute("aria-selected", "true"));
        await waitFor(() => expect(rpc.runsList).toHaveBeenCalled());
        await waitFor(() => expect(screen.getByText("Next runs")).toBeInTheDocument());
        expect(screen.getByText("Weekday build")).toBeInTheDocument();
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
        unmount();

        rpc.runsList.mockResolvedValue(runsResult([runRow({ result: "failed", failing: true })], []));
        const failing = mount({ "drone:section": "runs" });
        await waitFor(() => expect(failing.instance.liveTitle!().text).toBe("Runs · 1 failing"));

        fireEvent.click(screen.getByRole("tab", { name: "Drones" }));
        await waitFor(() => expect(failing.instance.liveTitle!().text).toBe("Drones"));
        expect(failing.meta()["drone:section"]).toBe("drones");
        unmount();

        const opened = mount({ "drone:section": "drones", "drone:open": "d1" });
        await waitFor(() => expect(opened.instance.liveTitle!().text).toBe("Say hello"));
    });

    it("labels each run by what started it, and marks cloud runs instead of naming a drone", async () => {
        mount({ "drone:section": "runs" });
        await waitFor(() => expect(rpc.runsList).toHaveBeenCalled());
        // Trigger run: the trigger's name. Manual run: By hand. Agent run: Agent.
        await waitFor(() => expect(screen.getByText(/Weekday build/)).toBeInTheDocument());
        expect(screen.getAllByText(/By hand/).length).toBeGreaterThan(0);
        expect(screen.getAllByText(/Agent/).length).toBeGreaterThan(0);
        // Cloud run: the Cloud mark and its reporter, no drone name.
        const cloudRow = [...document.querySelectorAll(".drone-runs-row")].find((r) => r.textContent?.includes("nightly-bot"))!;
        expect(cloudRow).toBeTruthy();
        expect(cloudRow.textContent).toContain("Cloud");
    });

    it("says why a Run now from the next-run strip was refused", async () => {
        rpc.act.mockRejectedValue(new Error("this trigger's maker may not run it"));
        mount({ "drone:section": "runs" });
        await waitFor(() => expect(screen.getByText("Weekday build")).toBeInTheDocument());
        fireEvent.click(screen.getAllByRole("button", { name: /Run now/ })[0]);
        await waitFor(() => expect(screen.getByRole("alert")).toHaveTextContent("maker may not run it"));
    });

    it("opens a run's drone from its detail, in this pane's Drones section", async () => {
        rpc.runsList.mockResolvedValue(
            runsResult([runRow({ id: "r-drone", drone_id: "d-graph", drone_name: "Say hello", drone_run_id: "drun-1", has_steps: true })], [])
        );
        const m = mount({ "drone:section": "runs" });
        hostApply = (patch) => void m.setMeta(patch);
        await waitFor(() => expect(document.querySelector(".drone-runs-row")).toBeTruthy());
        fireEvent.click(document.querySelector(".drone-runs-row")!);
        const open = await screen.findByRole("button", { name: "Open drone" });
        fireEvent.click(open);
        await waitFor(() => expect(m.container.querySelector(".drone-bar")).toBeTruthy());
        expect(screen.getByRole("tab", { name: "Drones" })).toHaveAttribute("aria-selected", "true");
        expect(m.meta()["drone:section"]).toBe("drones");
    });

    it("loads a run's step trace by id, beyond the newest 200 executions of its drone", async () => {
        rpc.runsList.mockResolvedValue(
            runsResult([runRow({ id: "r-old", drone_id: "d1", drone_run_id: "trace-old", has_steps: true })], [])
        );
        rpc.getDroneRun.mockResolvedValue({
            id: "trace-old",
            drone_id: "d1",
            status: "done",
            started_at: Math.floor((NOW - 10_000_000) / 1000),
            ended_at: Math.floor((NOW - 9_999_000) / 1000),
            block_states: { collect: { status: "done", output: "42 seeds", error: "" } },
            output: "",
            error: "",
        });
        mount({ "drone:section": "runs" });
        await waitFor(() => expect(document.querySelector(".drone-runs-row")).toBeTruthy());
        fireEvent.click(document.querySelector(".drone-runs-row")!);
        await waitFor(() => expect(rpc.getDroneRun).toHaveBeenCalledWith({ run_id: "trace-old" }));
        await waitFor(() => expect(document.querySelector(".drone-runs-step")).toBeTruthy());
        expect(document.querySelector(".drone-runs-step")?.textContent).toContain("collect");
        expect(document.querySelector(".drone-runs-step")?.textContent).toContain("42 seeds");
    });

    it("resolves a one-shot drone:job request by run id and by trigger id, and clears the meta", async () => {
        const byRun = mount({ "drone:section": "runs", "drone:job": "r-weekday" });
        await waitFor(() => expect(byRun.meta()["drone:job"]).toBeUndefined());
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeTruthy());
        unmount();

        const byTrigger = mount({ "drone:section": "runs", "drone:job": "t-weekday" });
        await waitFor(() => expect(byTrigger.meta()["drone:job"]).toBeUndefined());
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeTruthy());
        unmount();

        const unknown = mount({ "drone:section": "runs", "drone:job": "ghost" });
        await waitFor(() => expect(unknown.meta()["drone:job"]).toBeUndefined());
        expect(document.querySelector(".drone-runs-detail")).toBeNull();
    });

    it("runs Pause all and a trigger's Run now from the Runs section, with no New job", async () => {
        const m = mount({ "drone:section": "runs" });
        await waitFor(() => expect(screen.getByText("Next runs")).toBeInTheDocument());
        expect(screen.queryByRole("button", { name: /New/ })).toBeNull();
        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        const strip = document.querySelector(".drone-runs-next")!;
        fireEvent.click([...strip.querySelectorAll("button")].find((b) => b.textContent?.includes("Run now"))!);
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "run_now", job_id: "t-weekday" }));
        expect(m.meta()["drone:section"]).toBe("runs");
    });

    it("pages to older runs after the last shown run", async () => {
        rpc.runsList.mockResolvedValueOnce({ ...runsResult([runRow({ id: "r-new" })], []), has_more: true });
        rpc.runsList.mockResolvedValue(runsResult([runRow({ id: "r-old", started_at_ms: NOW - 90_000_000, ended_at_ms: NOW - 89_880_000 })], []));
        mount({ "drone:section": "runs" });
        await waitFor(() => expect(screen.getByRole("button", { name: "Older runs" })).toBeInTheDocument());
        fireEvent.click(screen.getByRole("button", { name: "Older runs" }));
        await waitFor(() => expect(rpc.runsList).toHaveBeenCalledWith(expect.objectContaining({ before: NOW - 3_600_000, limit: 50 })));
        await waitFor(() => expect([...document.querySelectorAll(".drone-runs-row")].length).toBe(2));
        // A refresh (here after Pause all) merges the fresh first page over the loaded older rows.
        // The page is partial (has_more): a complete page would hold every matching run, r-old included.
        rpc.runsList.mockResolvedValueOnce({ ...runsResult([runRow({ id: "r-new" })], []), has_more: true });
        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        await waitFor(() => expect([...document.querySelectorAll(".drone-runs-row")].length).toBe(2));
    });

    it("drops a retained run that finished under the Running filter, and closes its detail", async () => {
        const newer = runRow({ id: "r-newer", result: "running", state: "running", ended_at_ms: null, started_at_ms: NOW - 1_000_000 });
        const older = runRow({ id: "r-older", result: "running", state: "running", ended_at_ms: null, started_at_ms: NOW - 2_000_000 });
        let olderFinished = false;
        // The server honors the result filter: a finished run stops matching Running, and a complete
        // page (has_more false) holds every run that still matches.
        rpc.runsList.mockImplementation(async (req: { result?: string }) => {
            if (req.result !== "running") return runsResult([newer, older]);
            return runsResult(olderFinished ? [newer] : [newer, older]);
        });
        mount({ "drone:section": "runs" });
        await waitFor(() => expect([...document.querySelectorAll(".drone-runs-row")].length).toBe(2));
        const resultSelect = [...document.querySelectorAll("select")].find((s) => [...s.options].some((o) => o.value === "running"))!;
        fireEvent.change(resultSelect, { target: { value: "running" } });
        await waitFor(() => expect(rpc.runsList).toHaveBeenCalledWith(expect.objectContaining({ result: "running" })));
        await waitFor(() => expect([...document.querySelectorAll(".drone-runs-row")].length).toBe(2));
        // Open the older run's detail, then let it finish; the next refresh (here via Pause all) excludes it.
        fireEvent.click(document.querySelectorAll(".drone-runs-row")[1]);
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeTruthy());
        olderFinished = true;
        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect([...document.querySelectorAll(".drone-runs-row")].length).toBe(1));
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeNull());
    });

    it("shows the refusal when Run now answers ok:false instead of throwing", async () => {
        rpc.act.mockResolvedValue({ ok: false, run_id: null, outcome: null, error: "Admission refused: the daily cap is reached" });
        mount({ "drone:section": "runs" });
        await waitFor(() => expect(screen.getByText("Next runs")).toBeInTheDocument());
        const strip = document.querySelector(".drone-runs-next")!;
        fireEvent.click([...strip.querySelectorAll("button")].find((b) => b.textContent?.includes("Run now"))!);
        await waitFor(() => expect(screen.getByText(/Admission refused/)).toBeInTheDocument());
    });

    it("resolves a deep-linked cloud run on a later page and keeps the newest page across a refresh", async () => {
        const newest1 = runRow({ id: "r-new1", job_id: "j-new1", drone_name: "Newest one", started_at_ms: NOW - 1_000, ended_at_ms: NOW - 900 });
        const newest2 = runRow({ id: "r-new2", job_id: "j-new2", drone_name: "Newest two", started_at_ms: NOW - 2_000, ended_at_ms: NOW - 1_900 });
        const deep = runRow({
            id: "r-deep",
            job_id: "c-deep",
            source: "cloud",
            drone_id: "",
            drone_name: "",
            job_name: "Cloud deep",
            reporter: "nightly-bot",
            summary: "deep hit summary",
            started_at_ms: NOW - 3_000,
            ended_at_ms: NOW - 2_900,
        });
        const older = runRow({ id: "r-older", job_id: "j-older", drone_name: "Older two pages down", started_at_ms: NOW - 4_000, ended_at_ms: NOW - 3_900 });
        const fresh0 = runRow({ id: "r-fresh0", job_id: "j-fresh0", drone_name: "Fresh zero", started_at_ms: NOW, ended_at_ms: NOW + 100 });
        const fresh1 = runRow({ id: "r-fresh1", job_id: "j-fresh1", drone_name: "Fresh one", started_at_ms: NOW - 500, ended_at_ms: NOW - 400 });
        const drones = () => [...document.querySelectorAll(".drone-runs-row .drone-runs-drone")].map((el) => el.textContent?.trim());
        rpc.runsList
            .mockResolvedValueOnce(runsResult([], []))
            .mockResolvedValueOnce({ ...runsResult([newest1, newest2], []), has_more: true })
            .mockResolvedValueOnce({ ...runsResult([deep, older], []), has_more: false })
            // A complete page (has_more false): every matching run, retained ones included.
            .mockResolvedValueOnce(runsResult([fresh0, fresh1, newest1, newest2], []));

        mount({ "drone:section": "runs", "drone:job": "r-deep" });
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeTruthy());
        expect(document.querySelector(".drone-runs-detail")?.textContent).toContain("deep hit summary");
        // The deeper page only found the hit: the history is the first (newest) wide page.
        expect(drones()).toEqual(["Newest one", "Newest two"]);

        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        // The refresh keeps the newest page's rows under the fresh page, not the deep page's.
        await waitFor(() => expect(drones()).toEqual(["Fresh zero", "Fresh one", "Newest one", "Newest two"]));
        expect(drones()).not.toContain("Older two pages down");
    });

    it("keeps a deep-linked run's detail open across a refresh when the run is outside the loaded page", async () => {
        const newest1 = runRow({ id: "r-new1", job_id: "j-new1", drone_name: "Newest one", started_at_ms: NOW - 1_000, ended_at_ms: NOW - 900 });
        const newest2 = runRow({ id: "r-new2", job_id: "j-new2", drone_name: "Newest two", started_at_ms: NOW - 2_000, ended_at_ms: NOW - 1_900 });
        const deep = runRow({
            id: "r-deep",
            job_id: "c-deep",
            source: "cloud",
            drone_id: "",
            drone_name: "",
            job_name: "Cloud deep",
            reporter: "nightly-bot",
            summary: "deep hit summary",
            started_at_ms: NOW - 3_000,
            ended_at_ms: NOW - 2_900,
        });
        const fresh0 = runRow({ id: "r-fresh0", job_id: "j-fresh0", drone_name: "Fresh zero", started_at_ms: NOW, ended_at_ms: NOW + 100 });
        const fresh1 = runRow({ id: "r-fresh1", job_id: "j-fresh1", drone_name: "Fresh one", started_at_ms: NOW - 500, ended_at_ms: NOW - 400 });
        rpc.runsList
            .mockResolvedValueOnce(runsResult([], []))
            .mockResolvedValueOnce({ ...runsResult([newest1, newest2], []), has_more: true })
            .mockResolvedValueOnce({ ...runsResult([deep], []), has_more: false })
            // A complete poll page: the deep run is older than this page, so it is not in the history.
            .mockResolvedValueOnce(runsResult([fresh0, fresh1, newest1, newest2], []));

        mount({ "drone:section": "runs", "drone:job": "r-deep" });
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeTruthy());
        expect(document.querySelector(".drone-runs-detail")?.textContent).toContain("deep hit summary");

        // The poll refresh lands: the hit was never in the loaded history, so its detail stays open.
        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")?.textContent).toContain("deep hit summary"));
    });

    it("closes the open detail when a filter change leaves the selected run out of the new history", async () => {
        const newer = runRow({ id: "r-newer", result: "running", state: "running", ended_at_ms: null, started_at_ms: NOW - 1_000_000 });
        const older = runRow({ id: "r-older", result: "running", state: "running", ended_at_ms: null, started_at_ms: NOW - 2_000_000 });
        // The server honors the result filter: under Failed, neither running run matches.
        rpc.runsList.mockImplementation(async (req: { result?: string }) =>
            req.result === "failed" ? runsResult([], []) : runsResult([newer, older]),
        );
        mount({ "drone:section": "runs" });
        await waitFor(() => expect([...document.querySelectorAll(".drone-runs-row")].length).toBe(2));
        fireEvent.click(document.querySelectorAll(".drone-runs-row")[1]);
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeTruthy());
        // setFilter clears the loaded history before refreshing: the detail must still close.
        const resultSelect = [...document.querySelectorAll("select")].find((s) => [...s.options].some((o) => o.value === "failed"))!;
        fireEvent.change(resultSelect, { target: { value: "failed" } });
        await waitFor(() => expect(document.querySelector(".drone-runs-detail")).toBeNull());
    });

    it("keeps the loaded history contiguous across a refresh that spans more than one page", async () => {
        const old1 = runRow({ id: "r-a", job_id: "j-a", drone_name: "Run A", started_at_ms: NOW - 1_000, ended_at_ms: NOW - 900 });
        const old2 = runRow({ id: "r-b", job_id: "j-b", drone_name: "Run B", started_at_ms: NOW - 2_000, ended_at_ms: NOW - 1_900 });
        const fresh0 = runRow({ id: "r-0", job_id: "j-0", drone_name: "Run 0", started_at_ms: NOW, ended_at_ms: NOW + 100 });
        const fresh1 = runRow({ id: "r-1", job_id: "j-1", drone_name: "Run 1", started_at_ms: NOW - 500, ended_at_ms: NOW - 400 });
        const gap1 = runRow({ id: "r-gap1", job_id: "j-gap1", drone_name: "Run gap1", started_at_ms: NOW - 700, ended_at_ms: NOW - 600 });
        const gap2 = runRow({ id: "r-gap2", job_id: "j-gap2", drone_name: "Run gap2", started_at_ms: NOW - 900, ended_at_ms: NOW - 800 });
        const drones = () => [...document.querySelectorAll(".drone-runs-row .drone-runs-drone")].map((el) => el.textContent?.trim());
        rpc.runsList
            .mockResolvedValueOnce({ ...runsResult([old1, old2], []), has_more: true })
            .mockResolvedValueOnce({ ...runsResult([fresh0, fresh1], []), has_more: true })
            .mockResolvedValueOnce({ ...runsResult([gap1, gap2, old1], []), has_more: true });

        mount({ "drone:section": "runs" });
        await waitFor(() => expect(drones()).toEqual(["Run A", "Run B"]));
        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        // The fresh page stopped above the retained rows: the intervening page is fetched before them.
        await waitFor(() => expect(drones()).toEqual(["Run 0", "Run 1", "Run gap1", "Run gap2", "Run A", "Run B"]));
        expect(rpc.runsList).toHaveBeenCalledWith(expect.objectContaining({ before: NOW - 500, limit: 50 }));
    });

    it("keeps the loaded rows when a refresh's fresh page still overlaps them, without paging for a bridge", async () => {
        const old1 = runRow({ id: "r-a", job_id: "j-a", drone_name: "Run A", started_at_ms: NOW - 1_000, ended_at_ms: NOW - 900 });
        const old2 = runRow({ id: "r-b", job_id: "j-b", drone_name: "Run B", started_at_ms: NOW - 2_000, ended_at_ms: NOW - 1_900 });
        const fresh0 = runRow({ id: "r-0", job_id: "j-0", drone_name: "Run 0", started_at_ms: NOW, ended_at_ms: NOW + 100 });
        const drones = () => [...document.querySelectorAll(".drone-runs-row .drone-runs-drone")].map((el) => el.textContent?.trim());
        rpc.runsList
            .mockResolvedValueOnce({ ...runsResult([old1, old2], []), has_more: true })
            .mockResolvedValueOnce({ ...runsResult([fresh0, old1], []), has_more: true });

        mount({ "drone:section": "runs" });
        await waitFor(() => expect(drones()).toEqual(["Run A", "Run B"]));
        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        await waitFor(() => expect(drones()).toEqual(["Run 0", "Run A", "Run B"]));
        expect(rpc.runsList).toHaveBeenCalledTimes(2);
        expect(rpc.runsList).not.toHaveBeenCalledWith(expect.objectContaining({ before: expect.anything() }));
    });

    it("resets the loaded history to the fresh page when the gap cannot be bridged", async () => {
        const old1 = runRow({ id: "r-a", job_id: "j-a", drone_name: "Run A", started_at_ms: NOW - 1_000, ended_at_ms: NOW - 900 });
        const old2 = runRow({ id: "r-b", job_id: "j-b", drone_name: "Run B", started_at_ms: NOW - 2_000, ended_at_ms: NOW - 1_900 });
        const fresh0 = runRow({ id: "r-0", job_id: "j-0", drone_name: "Run 0", started_at_ms: NOW, ended_at_ms: NOW + 100 });
        const fresh1 = runRow({ id: "r-1", job_id: "j-1", drone_name: "Run 1", started_at_ms: NOW - 500, ended_at_ms: NOW - 400 });
        const drones = () => [...document.querySelectorAll(".drone-runs-row .drone-runs-drone")].map((el) => el.textContent?.trim());
        rpc.runsList
            .mockResolvedValueOnce({ ...runsResult([old1, old2], []), has_more: true })
            .mockResolvedValueOnce({ ...runsResult([fresh0, fresh1], []), has_more: true })
            .mockResolvedValueOnce(runsResult([], []));

        mount({ "drone:section": "runs" });
        await waitFor(() => expect(drones()).toEqual(["Run A", "Run B"]));
        fireEvent.click(screen.getByRole("button", { name: "Pause all runs" }));
        await waitFor(() => expect(rpc.act).toHaveBeenCalledWith({ action: "pause_all" }));
        // No intervening page came back: drop the old rows instead of leaving a gap above them.
        await waitFor(() => expect(drones()).toEqual(["Run 0", "Run 1"]));
    });

    it("edits a trigger saved with the drone from the builder's When to run card, in place", async () => {
        const h = hostFor({ "drone:section": "drones" });
        const model = new DroneViewModel(h.host());
        cleanupView = () => model.dispose();
        model.showCanvas();
        model.upsertTrigger({
            id: "j-task",
            name: "File the report",
            enabled: true,
            paused_reason: "",
            kind: "cron",
            cron: "0 9 * * *",
            tz: "UTC",
            source: "",
            delay: 0,
            max_per_hour: 0,
            policy: { overlap: "skip", catch_up: "skip", retries: 0, approval: "none", results: ["ledger", "task_on_failure"] },
            owner: "",
            created_by: "",
            created_by_uid: "",
            last_written_by: "",
            outputs: [],
            secrets: [],
        });
        hostApply = (patch) => void h.setMeta(patch);
        const { container } = render(() => <DroneView model={model} />);
        await waitFor(() => expect(container.querySelector(".drone-trigger")).toBeTruthy());
        const tile = [...container.querySelectorAll(".drone-trigger-tile")].find((b) => b.textContent?.includes("File the report"))!;
        fireEvent.click(tile.querySelector(".drone-trigger-tile-main")!);
        await waitFor(() => expect(container.querySelector(".drone-when-editor")).toBeTruthy());
        expect(openDest.fn).not.toHaveBeenCalled();
        expect(h.meta()["drone:section"]).toBe("drones");
    });
});
