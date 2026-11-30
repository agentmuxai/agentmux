// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it, vi } from "vitest";

const resolve = vi.hoisted(() => vi.fn(async (_req: unknown, _opts: unknown) => ({ outcome: "opened", label: "" }) as Record<string, unknown>));
vi.mock("@/app/deeplinks/open", () => ({ openDestination: resolve }));

import { isPlanProblem, planDestination } from "@/app/deeplinks/destination-meta";
import type { DestinationRequest } from "@/app/deeplinks/open-types";
import { formatLink, parseLink } from "@/app/deeplinks/parse";
import { droneOpenRequest, openDroneGraph } from "./open-drone";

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
