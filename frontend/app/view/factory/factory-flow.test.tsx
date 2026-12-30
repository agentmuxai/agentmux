// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A template's chart: its stages in order, the points where work stops on the line, and nothing live. */

import { cleanup, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const plan = vi.hoisted(() => vi.fn());
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { FactoryTemplateCommand: plan } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { factoryPreview, FactoryTemplateFlow } from "./factory-flow";

afterEach(() => {
    cleanup();
    plan.mockReset();
});

const stage = (id: string, name: string, takes: string[]) => ({ id, name, colour: "muted", takes });

const PERSONAL = {
    stages: [
        stage("capture", "Capture", ["backlog"]),
        stage("digest", "Digest", ["research", "specd", "progress"]),
        stage("needs", "Needs me", ["needs"]),
        stage("filed", "Filed", ["review", "merged", "released"]),
    ],
    gates: [{ id: "keep-or-discard", label: "Keep or discard", after: "progress", who: "person", needs: "marks" }],
};

describe("factoryPreview", () => {
    it("orders the stages with the stop after its stage, and keeps the waiting stage beside the line", () => {
        const preview = factoryPreview(PERSONAL);
        expect(preview?.steps.map((s) => [s.kind, s.name])).toEqual([
            ["stage", "Capture"],
            ["stage", "Digest"],
            ["person", "Keep or discard"],
            ["stage", "Filed"],
        ]);
        expect(preview?.aside).toBe("Needs me");
    });

    it("marks a spec approval as a stop for the person, and a check as a check", () => {
        const preview = factoryPreview({
            stages: [stage("specd", "Spec approved", ["specd"]), stage("progress", "Building", ["progress"])],
            gates: [
                { id: "spec-approval", label: "Spec approval", after: "specd", who: "computed", needs: "computed" },
                { id: "checks", label: "Checks", after: "progress", who: "computed", needs: "computed" },
            ],
        });
        expect(preview?.steps.map((s) => s.kind)).toEqual(["stage", "person", "stage", "check"]);
    });

    it("has nothing to draw for a plan with no stages", () => {
        expect(factoryPreview({})).toBeNull();
        expect(factoryPreview(undefined)).toBeNull();
    });
});

describe("the chart", () => {
    it("shows the stages at once, then the stops in words", async () => {
        plan.mockResolvedValue({ template: PERSONAL });
        const view = render(() => <FactoryTemplateFlow id="personal" stages={[{ id: "capture", name: "Capture" }]} />);
        expect(view.container.textContent).toContain("Capture");
        await vi.waitFor(() => expect(view.container.textContent).toContain("Stops for you: Keep or discard"));
        expect(view.container.textContent).toContain("Anything stuck waits in “Needs me” for you.");
        expect(plan).toHaveBeenCalledWith({}, { id: "personal" });
    });

    it("says so when the stops cannot be loaded, and keeps the stages", async () => {
        plan.mockRejectedValue(new Error("gone"));
        const view = render(() => <FactoryTemplateFlow id="personal" stages={[{ id: "capture", name: "Capture" }]} />);
        await vi.waitFor(() => expect(view.container.textContent).toContain("only the stages are shown"));
        expect(view.container.textContent).toContain("Capture");
    });
});
