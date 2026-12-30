// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

const resolve = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" }) as Record<string, unknown>));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: resolve }));

import { isPlanProblem, planDestination } from "@/app/deeplinks/destination-meta";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import { formatLink, parseLink } from "@/app/deeplinks/parse";
import { DRONE_JOB_META_KEY, DRONE_SECTION_META_KEY, droneJobRequest, droneOpenRequest, openDroneGraph, openDroneJob } from "./open-drone";

const PERSON = { source: { kind: "person", via: "click" } };

describe("open-drone", () => {
    it("opens the drone's graph by its link, through the resolver, which the pane reads as the drone to show", async () => {
        await openDroneGraph("d-7");
        const [req, opts] = resolve.mock.calls[0] as [DestinationRequest, unknown];
        expect(opts).toEqual(PERSON);
        const read = parseLink(formatLink({ ...req, values: req.values ?? {}, params: req.params ?? {} }));
        if (read.ok === false) throw new Error(read.code);
        expect(read.link.canonical).toBe("agentmux://drone/graph/d-7");
        const plan = planDestination(read.link);
        expect(!isPlanProblem(plan) && droneOpenRequest(plan.meta)).toBe("d-7");
        expect(!isPlanProblem(plan) && plan.meta["drone:section"]).toBe("drones");
    });

    it("switches the Drone pane to Runs and asks for that run (or old job id) once, through the resolver", async () => {
        resolve.mockClear();
        await openDroneJob("j-9");
        const [req, opts] = resolve.mock.calls[0] as [DestinationRequest, unknown];
        expect(opts).toEqual(PERSON);
        const read = parseLink(formatLink({ ...req, values: req.values ?? {}, params: req.params ?? {} }));
        if (read.ok === false) throw new Error(read.code);
        expect(read.link.canonical).toBe("agentmux://drone/run/j-9");
        const plan = planDestination(read.link);
        expect(isPlanProblem(plan)).toBe(false);
        if (isPlanProblem(plan)) return;
        expect(plan.meta[DRONE_SECTION_META_KEY]).toBe("runs");
        expect(droneJobRequest(plan.meta)).toBe("j-9");
        expect(plan.meta[DRONE_JOB_META_KEY]).toBe("j-9");
    });

    it("names the Drone pane it was clicked in, so a second Drone pane keeps the run", async () => {
        resolve.mockClear();
        await openDroneJob("j-9", "drone-2");
        expect(resolve.mock.calls[0][1]).toEqual({
            source: { kind: "person", via: "click" },
            target: { kind: "pane", blockId: "drone-2" },
        });
        // A refused id falls back to the bare Drone view in the same originating pane.
        resolve.mockResolvedValueOnce({ outcome: "refused", label: "", reason: { code: "invalid_link", text: "" } });
        await openDroneJob("Not An Id", "drone-2");
        expect(resolve.mock.calls[1][1]).toEqual({
            source: { kind: "person", via: "click" },
            target: { kind: "pane", blockId: "drone-2" },
        });
    });

    it("reads a job request only when the meta holds a job id", () => {
        expect(droneJobRequest({ "drone:job": "j-9" })).toBe("j-9");
        for (const meta of [undefined, null, {}, { "drone:job": null }, { "drone:job": "" }, { "drone:job": 7 }]) {
            expect(droneJobRequest(meta as Record<string, unknown> | null | undefined)).toBeNull();
        }
    });

    it("opens the Drone pane as it is for an id a link can't carry", async () => {
        resolve.mockClear();
        resolve.mockResolvedValueOnce({ outcome: "refused", label: "", reason: { code: "invalid_link", text: "" } });
        await openDroneGraph("Not An Id");
        expect(resolve.mock.calls[1]).toEqual([{ view: "drone" }, PERSON]);
    });

    it("reads a request only when the meta holds a drone id", () => {
        expect(droneOpenRequest({ "drone:open": "d-7" })).toBe("d-7");
        for (const meta of [undefined, null, {}, { "drone:open": null }, { "drone:open": "" }, { "drone:open": 7 }]) {
            expect(droneOpenRequest(meta as Record<string, unknown> | null | undefined)).toBeNull();
        }
    });
});
