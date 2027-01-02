// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { describe, expect, it } from "vitest";

import { edited, gateValue, planPatch, stepValue, type FactoryPlan } from "./factory-plan";

const plan: FactoryPlan = {
    stages: [
        { id: "specd", seat: "planner", wip: 2 },
        { id: "review", seat: "reviewer", wip: null },
    ],
    gates: [
        { id: "spec-approval", who: "computed", needs: "computed", resets_on: "none" },
        { id: "tried", who: "agent", needs: "marks", resets_on: "new_head", by: ["a", "b"] },
    ],
    workers: [{ seat: "planner" }, { seat: "reviewer" }],
};

describe("planPatch", () => {
    it("writes nothing when the page shows the plan as it is", () => {
        const steps = { specd: stepValue(plan.stages[0]) };
        const gates = { "spec-approval": gateValue(plan.gates[0]), tried: gateValue(plan.gates[1]) };
        expect(planPatch(plan, steps, gates)).toBeNull();
    });

    it("writes only what changed, and keeps the rest of every gate", () => {
        const patch = planPatch(plan, { review: { seat: "", wip: 3 } }, { tried: { ...gateValue(plan.gates[1]), again: false } });
        expect(patch).toEqual({
            limits: { review: { seat: null, wip: 3 } },
            gates: [plan.gates[0], { id: "tried", who: "agent", needs: "marks", resets_on: "none", by: ["a", "b"] }],
        });
    });

    it("leaves alone what someone else changed while the person's change waited", () => {
        const seat = edited(undefined, { seat: "reviewer" }, stepValue(plan.stages[0]));
        const again = edited(undefined, { again: false }, gateValue(plan.gates[1]));
        const reread: FactoryPlan = {
            ...plan,
            stages: [{ id: "specd", seat: "planner", wip: 5 }, plan.stages[1]],
            gates: [plan.gates[0], { ...plan.gates[1], by: ["c"] }],
        };
        expect(planPatch(reread, { specd: seat }, { tried: again })).toEqual({
            limits: { specd: { seat: "reviewer" } },
            gates: [plan.gates[0], { id: "tried", who: "agent", needs: "marks", resets_on: "none", by: ["c"] }],
        });
    });
});
