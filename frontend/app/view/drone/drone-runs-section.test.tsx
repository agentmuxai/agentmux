// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { RunRow } from "@/types/rpc/RunRow";

const shown = vi.hoisted(() => ({ row: null as unknown }));

vi.mock("./drone-runs-model", () => ({
    DroneRunsModel: class {
        nextRuns = () => [];
        runs = () => [];
        hasMore = () => false;
        pausedAll = () => null;
        dropped = () => [];
        nowMs = () => 100_000;
        error = () => null;
        filters = () => ({ droneId: "", source: "all", result: "all" });
        selectedId = () => "r1";
        selectedRow = () => shown.row;
        steps = () => null;
        busyKey = () => "";
        setVisible() {}
        stop() {}
    },
}));

import { DroneRunsSection } from "./drone-runs-section";
import type { DroneViewModel } from "./drone-model";

const model = {
    shown: () => true,
    sectionAtom: () => "runs",
    jobRequest: () => "",
    setJobsFailing: () => {},
    zoom: () => 1,
} as unknown as DroneViewModel;

function detailOf(over: Partial<RunRow>): string {
    shown.row = {
        id: "r1",
        result: "needs_attention",
        source: "manual",
        drone_id: "d1",
        drone_name: "Shed",
        started_at_ms: 1_000,
        ended_at_ms: null,
        outcome: "unknown",
        summary: "",
        reason: "",
        cost_known: false,
        cost_usd: 0,
        links: {},
        ...over,
    };
    const { container } = render(() => <DroneRunsSection model={model} />);
    return container.querySelector(".drone-runs-detail")!.textContent!;
}

afterEach(cleanup);

describe("a run's details", () => {
    it("say that a run waits for an answer, and what to do", () => {
        const text = detailOf({ drone_run_id: "dr1", links: { needs_answer: { since: 1, asked: 1 } } });
        expect(text).toContain("Waiting for an answer");
        expect(text).toContain("A step was running when AgentMux stopped.");
        expect(text).not.toContain("Still running");
        expect(text).not.toContain("unknown");
    });

    it("say that a run whose step asks something waits for an answer", () => {
        const text = detailOf({ result: "needs_attention" });
        expect(text).toContain("Waiting for an answer");
        expect(text).not.toContain("Still running");
        expect(text).not.toContain("unknown");
    });

    it("offer the answers to a run that asks, and only to one that asks", () => {
        expect(detailOf({ drone_run_id: "dr1" })).toContain("Run the step again");
        cleanup();
        expect(detailOf({ drone_run_id: "dr1", result: "waiting" })).not.toContain("Run the step again");
        cleanup();
        expect(detailOf({ drone_run_id: "dr1", ended_at_ms: 2_000 })).not.toContain("Run the step again");
    });

    it("warn that running a step again may repeat it wherever the buttons show", () => {
        const text = detailOf({ drone_run_id: "dr1", result: "needs_attention" });
        expect(text).toContain("Run the step again");
        expect(text).toContain("may repeat what it already did");
    });

    it("say that a waiting run is waiting, not running", () => {
        const text = detailOf({ result: "waiting" });
        expect(text).toContain("Waiting");
        expect(text).not.toContain("Still running");
        expect(text).not.toContain("unknown");
    });

    it("say a run is still running once its question is answered", () => {
        const text = detailOf({ result: "running", links: { needs_answer: null } });
        expect(text).toContain("Still running");
        expect(text).not.toContain("Waiting for an answer");
    });
});
