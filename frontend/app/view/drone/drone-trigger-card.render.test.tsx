// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The Trigger card at the left of the canvas names what starts the drone: a run by hand, and each job that runs it
 * with its trigger kind, and opens the Jobs pane. It is a view of the jobs, not a node of the graph. Real
 * DroneViewModel and DroneView; only RPC and the pane opener are mocked.
 */

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListDronesCommand: () => Promise.resolve([]),
        ListDroneRunsCommand: () => Promise.resolve([]),
        ListBundlesCommand: () => Promise.resolve([]),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const openDroneJob = vi.fn(() => Promise.resolve());
vi.mock("./open-drone", () => ({ openDroneJob: (...a: unknown[]) => (openDroneJob as any)(...a) }));

import { DroneViewModel } from "./drone-model";
import { DroneView } from "./drone-view";
import { triggerKindIcon, triggerKindLabel } from "./drone-trigger-card";

let model: DroneViewModel | null = null;

vi.stubGlobal(
    "ResizeObserver",
    class {
        observe() {}
        unobserve() {}
        disconnect() {}
    }
);

afterEach(() => {
    cleanup();
    model?.dispose();
    model = null;
    openDroneJob.mockClear();
});

const field = (path: string, clean: boolean) => ({ path, kind: "text", clean, note: "" });

function mount(jobs: { job_id: string; job_name: string; trigger: string }[]) {
    model = new DroneViewModel({ blockId: "drone-test-block", meta: () => ({ "drone:section": "drones" }) } as any);
    model.showCanvas();
    model.setPayloadSchema({
        by_hand: [field("*", false)],
        triggers: jobs.map((j) => ({ trigger_id: j.job_id, trigger_name: j.job_name, kind: "cron", trigger: j.trigger, fields: [field("*", false)] })),
        jobs: jobs.map((j) => ({ ...j, fields: [field("*", false)] })),
    });
    return render(() => <DroneView model={model!} />);
}

const tiles = (root: HTMLElement) => [...root.querySelectorAll(".drone-trigger-tile")].map((r) => r.textContent?.replace(/\s+/g, " ").trim());

describe("the Trigger card", () => {
    it("offers a run by hand with no job, and is not a node of the graph", () => {
        const { container } = mount([]);
        expect(container.querySelector(".drone-trigger-title")?.textContent).toBe("Trigger");
        expect(tiles(container)).toEqual(["By hand▶ Run"]);
        expect(model!.draftAtom().graph.nodes).toHaveLength(0);
    });

    it("lists each start that runs the drone as a tile with how it is triggered", () => {
        const { container } = mount([
            { job_id: "a", job_name: "Nightly", trigger: "timer" },
            { job_id: "b", job_name: "Issues", trigger: "poll" },
            { job_id: "c", job_name: "Odd", trigger: "something_new" },
        ]);
        expect(tiles(container)).toEqual(["By hand▶ Run", "Nightlytimer", "Issuespoll", "Oddsomething_new"]);
    });

    it("gives each tile its kind's icon, and the by-hand tile a hand", () => {
        const { container } = mount([
            { job_id: "a", job_name: "Nightly", trigger: "timer" },
            { job_id: "b", job_name: "Issues", trigger: "poll" },
            { job_id: "c", job_name: "Odd", trigger: "something_new" },
        ]);
        const icons = [...container.querySelectorAll(".drone-trigger-tile-icon")].map((i) => i.className);
        expect(icons[0]).toContain("fa-hand");
        expect(icons[1]).toContain("fa-clock");
        expect(icons[2]).toContain("fa-arrows-rotate");
        expect(icons[3]).toContain("fa-circle-dot");
    });

    it("opens a start's settings in this pane's Jobs view from its tile", () => {
        const { container } = mount([{ job_id: "a", job_name: "Nightly", trigger: "timer" }]);
        const tile = [...container.querySelectorAll(".drone-trigger-tile")].find((b) => b.textContent?.includes("Nightly"))!;
        fireEvent.click(tile);
        expect(openDroneJob).toHaveBeenCalledWith("a", "drone-test-block");
    });

    it("keeps its Run in step with the bar's: off when the drone cannot run", () => {
        const { container } = mount([]);
        const run = container.querySelector(".drone-trigger-tile") as HTMLButtonElement;
        expect(run.disabled).toBe(!model!.validate().ok || model!.runningAtom());
    });

    it("names the kinds it knows and leaves another as it is", () => {
        expect(triggerKindLabel("file_watch")).toBe("file change");
        expect(triggerKindLabel("webhook_local")).toBe("local webhook");
        expect(triggerKindLabel("future_kind")).toBe("future_kind");
    });

    it("icons every kind it knows, and an unknown kind gets the neutral dot", () => {
        expect(triggerKindIcon("timer")).toBe("clock");
        expect(triggerKindIcon("webhook_local")).toBe("link");
        expect(triggerKindIcon("file_watch")).toBe("eye");
        expect(triggerKindIcon("poll")).toBe("arrows-rotate");
        expect(triggerKindIcon("app_event")).toBe("bell");
        expect(triggerKindIcon("expect")).toBe("circle-question");
        expect(triggerKindIcon("future_kind")).toBe("circle-dot");
    });
});
