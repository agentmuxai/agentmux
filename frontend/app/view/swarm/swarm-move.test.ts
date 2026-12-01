// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * What "Move N agents to…" works from: which selected agents can be moved, and the one-after-another run where a failure stops
 * the rest.
 */
import { describe, expect, it, vi } from "vitest";
import type { FleetTargetInfo } from "./swarm-fleet-targets";
import { moveTargets, runMoves, type MoveProgress, type MoveTarget } from "./swarm-move";

const info = (key: string, name: string, remote = false): FleetTargetInfo => ({
    key,
    name,
    where: null,
    badge: null,
    platform: null,
    remote,
    otherMachine: remote,
    stale: false,
    actionable: true,
    messageable: true,
});
const known = (...items: FleetTargetInfo[]) => new Map(items.map((i) => [i.key, i]));
const target = (n: number): MoveTarget => ({ key: `b${n}`, agentId: `a${n}`, name: `Agent${n}` });

describe("moveTargets", () => {
    it("takes the selected agents of this computer by the id of the agent each pane runs", () => {
        const ids: Record<string, string> = { b1: "a1", b2: "a2" };
        const r = moveTargets(["b1", "b2"], known(info("b1", "One"), info("b2", "Two")), (k) => ids[k] ?? null);
        expect(r.targets).toEqual([
            { key: "b1", agentId: "a1", name: "One" },
            { key: "b2", agentId: "a2", name: "Two" },
        ]);
        expect(r.skipped).toEqual([]);
    });

    it("leaves out an agent on another computer or channel, and a pane that carries no agent, and says why", () => {
        const r = moveTargets(["b1", "far", "bare"], known(info("b1", "One"), info("far", "Far", true), info("bare", "Bare")), (k) => (k === "b1" ? "a1" : null));
        expect(r.targets.map((t) => t.name)).toEqual(["One"]);
        expect(r.skipped).toEqual([
            { name: "Far", why: "runs on another computer" },
            { name: "Bare", why: "not an agent of this AgentMux" },
        ]);
    });

    it("moves an agent once when two of its panes are selected", () => {
        const r = moveTargets(["b1", "b2"], known(info("b1", "One"), info("b2", "One")), () => "same");
        expect(r.targets).toHaveLength(1);
    });

    it("leaves out a key the Swarm no longer lists", () => {
        const r = moveTargets(["gone"], known(), () => "a");
        expect(r.targets).toEqual([]);
        expect(r.skipped[0].name).toBe("gone");
    });
});

describe("runMoves", () => {
    it("moves the agents one after another and says where each went", async () => {
        const order: string[] = [];
        const seen: MoveProgress[][] = [];
        const rows = await runMoves(
            [target(1), target(2)],
            async (t) => {
                order.push(`start ${t.agentId}`);
                await Promise.resolve();
                order.push(`end ${t.agentId}`);
                return `Moved ${t.name}.`;
            },
            (r) => seen.push(r)
        );
        expect(order).toEqual(["start a1", "end a1", "start a2", "end a2"]);
        expect(rows.map((r) => r.state)).toEqual(["moved", "moved"]);
        expect(rows[1].line).toBe("Moved Agent2.");
        expect(seen.some((r) => r[0].state === "asking" && r[1].state === "waiting")).toBe(true);
    });

    it("stops at a move that fails, names the failure, and says the rest were not started", async () => {
        const move = vi.fn(async (t: MoveTarget) => {
            if (t.agentId === "a2") throw new Error("charlie refused: the person there said no");
            return "ok";
        });
        const rows = await runMoves([target(1), target(2), target(3), target(4)], move, () => {});
        expect(rows.map((r) => r.state)).toEqual(["moved", "failed", "not-started", "not-started"]);
        expect(rows[1].line).toBe("charlie refused: the person there said no");
        expect(rows[2].line).toBe("not started: an earlier move failed");
        expect(move).toHaveBeenCalledTimes(2);
    });
});
