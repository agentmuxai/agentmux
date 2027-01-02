// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { RunRow } from "@/types/rpc/RunRow";

const shown = vi.hoisted(() => ({ row: null as unknown, steps: null as unknown, next: [] as unknown[] }));

vi.mock("./drone-runs-model", () => ({
    DroneRunsModel: class {
        nextRuns = () => shown.next;
        runs = () => [];
        hasMore = () => false;
        pausedAll = () => null;
        dropped = () => [];
        nowMs = () => 100_000;
        error = () => null;
        filters = () => ({ droneId: "", source: "all", result: "all" });
        selectedId = () => "r1";
        selectedRow = () => shown.row;
        steps = () => shown.steps;
        busyKey = () => "";
        setVisible() {}
        stop() {}
    },
}));

import { noteSrvConnectionOpened, onSrvInfo } from "@/app/store/srv-info";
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

afterEach(() => {
    cleanup();
    shown.steps = null;
});

describe("a run's details", () => {
    it("say a stopped or replaced run as that", () => {
        for (const [over, word] of [
            [{ result: "stopped", state: "missed", reason: "stopped" }, "Shed · Stopped"],
            [{ result: "replaced", state: "finished", infra: "interrupted", reason: "overlap" }, "Shed · Replaced"],
        ] as const) {
            const text = detailOf({ ...over, ended_at_ms: 2_000, failing: false });
            expect(text).toContain(word);
            expect(text).not.toContain("previous run still going");
            cleanup();
        }
    });

    it("not say delivered for a message the agent gave back", () => {
        shown.steps = { block_states: { act: { status: "done", output: { delivered: true, to: "x", id: "m1" } } } };
        const links = { kept: { since_ms: 1_000 } };
        const waiting = detailOf({ result: "pending", state: "pending", reason: "held", ended_at_ms: null, links });
        expect(waiting).toContain("it is held for the agent");
        cleanup();
        const paused = detailOf({ result: "skipped", state: "pending", reason: "paused", ended_at_ms: 2_000, links });
        expect(paused).toContain("ended without sending it");
        cleanup();
        const done = detailOf({ result: "done", state: "finished", ended_at_ms: 2_000, links });
        expect(done).not.toContain("ended without sending it");
    });

    it("say that a run waits for an answer, and what to do", () => {
        const text = detailOf({ links: { needs_answer: { since: 1, asked: 1 } } });
        expect(text).toContain("Waiting for an answer");
        expect(text).toContain("Run it again, skip it or cancel the run, or ask an agent to.");
        expect(text).not.toContain("Still running");
        expect(text).not.toContain("unknown");
    });

    it("say a message run waits for its agent, not that its step failed", () => {
        shown.steps = { block_states: { act: { status: "error", error: "message to x wasn't delivered: agent not found" } } };
        const text = detailOf({ result: "pending", reason: "target_stopped" });
        expect(text).toContain("Waiting for the agent");
        expect(text).not.toContain("wasn't delivered");
        expect(text).not.toContain("Still running");
        expect(text).not.toContain("unknown");
    });

    it("keep a failed step's error once the run no longer waits", () => {
        shown.steps = { block_states: { act: { status: "error", error: "message to x wasn't delivered: agent not found" } } };
        const text = detailOf({ result: "skipped", reason: "paused", ended_at_ms: 2_000 });
        expect(text).toContain("wasn't delivered");
        expect(text).not.toContain("Waiting for the agent");
    });

    it("say a message held and then delivered was delivered, not that its step failed", () => {
        shown.steps = { block_states: { act: { status: "error", error: "message to x wasn't delivered: held (not_running)" } } };
        const text = detailOf({ result: "done", ended_at_ms: 2_000, links: { sent_from_hold: true } });
        expect(text).toContain("Held for the agent, then delivered.");
        expect(text).not.toContain("wasn't delivered");
        expect(text).not.toContain("error");
    });

    it("say a run still waiting on a held message waits on that, not on a stopped agent", () => {
        shown.steps = { block_states: { act: { status: "error", error: "message to x wasn't delivered: held (needs_login)" } } };
        const text = detailOf({ result: "pending", reason: "held", ended_at_ms: null });
        expect(text).toContain("it is held for the agent");
        expect(text).not.toContain("isn't running");
    });

    it("say a held message was not delivered, and a delivered one is done", () => {
        const held = { delivered: false, held: true, held_reason: "not_running", to: "x", id: "m1" };
        const sent = { delivered: true, held: false, to: "y", id: "m2" };
        shown.steps = { block_states: { kept: { status: "done", output: held }, sent: { status: "done", output: sent } } };
        detailOf({ result: "done", ended_at_ms: 2_000 });
        const [kept, delivered] = [...document.querySelectorAll(".drone-runs-step")].map((s) => s.textContent);
        expect(kept).toContain("Not delivered when this run ended. It is held for the agent for up to 24 hours.");
        expect(kept).toContain("held");
        expect(kept).not.toContain("done");
        expect(kept).not.toContain("held_reason");
        expect(delivered).toContain("done");
        expect(delivered).toContain(JSON.stringify(sent));
    });

    it("offer the run's Kanban task on another board, where the run carries no number for it", () => {
        const text = detailOf({ links: { kanban_task: { id: "w1", num: null } } });
        expect(text).toContain("Kanban task");
        expect(text).not.toContain("null");
    });

    it("offer the Kanban task a task job filed, which its run carries as a bare number", () => {
        const text = detailOf({ links: { kanban_task: 17, work_id: "w1" } });
        expect(text).toMatch(/Kanban task.*17/);
    });

    it("count a run that waited from when it first started", () => {
        const text = detailOf({ result: "done", started_at_ms: 51_000, ended_at_ms: 52_000, links: { waited_since_ms: 1_000 } });
        expect(text).toContain("51s");
    });

    it("offer the person the answers on a run that stopped mid-step", () => {
        const text = detailOf({ drone_run_id: "dr1", links: { needs_answer: { since: 1, asked: 1 } } });
        expect(text).toContain("Run the step again");
        expect(text).toContain("Skip the step");
        expect(text).toContain("Cancel the run");
    });

    it("offer no answer on a run that waits for an event, or that has ended", () => {
        expect(detailOf({ result: "waiting", drone_run_id: "dr1" })).not.toContain("Skip the step");
        cleanup();
        expect(detailOf({ drone_run_id: "dr1", ended_at_ms: 2_000 })).not.toContain("Skip the step");
    });

    it("say a run is still running once its question is answered", () => {
        const text = detailOf({ result: "running", links: { needs_answer: null } });
        expect(text).toContain("Still running");
        expect(text).not.toContain("Waiting for an answer");
    });
});

describe("the next runs", () => {
    const next = { drone_id: "d1", drone_name: "Shed", trigger_id: "t1", trigger_kind: "schedule", next_run_ms: 200_000, paused: false, paused_reason: "", running: false };
    const stripOn = (who: string): string => {
        onSrvInfo({ version: "1.0.0", serverKind: "headless", caps: { "update.who": who } });
        shown.row = null;
        shown.next = [next];
        const { container } = render(() => <DroneRunsSection model={model} />);
        return container.querySelector(".drone-runs-next")!.textContent!;
    };
    afterEach(() => {
        shown.next = [];
        noteSrvConnectionOpened();
    });

    it("say in a cloud workspace that runs happen only while it is on", () => {
        expect(stripOn("cloud")).toContain("Scheduled runs happen only while this workspace is on.");
    });

    it("say nothing about a workspace anywhere else", () => {
        expect(stripOn("person")).not.toContain("workspace");
    });
});
