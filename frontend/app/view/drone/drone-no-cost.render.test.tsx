// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The trigger editor's line for a step whose agent runs on a provider that reports no cost, and the timeout a saved
// trigger gets where the timeout is what limits the spending.

import { cleanup, fireEvent, render } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const agents = [
    { id: "u-codex", slug: "coda", name: "Coda", provider: "codex" },
    { id: "u-claude", slug: "cleo", name: "Cleo", provider: "claude-code" },
    { id: "u-blank", slug: "blank", name: "Blank", provider: "" },
    { id: "u-new", slug: "newt", name: "Newt", provider: "made-up-cli" },
];

vi.mock("@/app/view/agent/use-agent-list", () => ({ useAgentList: () => [() => agents, () => null] }));

import type { DroneTrigger } from "@/types/rpc/DroneTrigger";
import type { DroneGraph } from "@/types/rpc/DroneGraph";
import { noCostStep } from "./drone-no-cost";
import { TriggerEditor } from "./drone-trigger-editor";
import type { DroneViewModel } from "./drone-model";

const node = (id: string, data: Record<string, unknown> & { kind: string }) => ({ id, position: { x: 0, y: 0 }, data });
const graph = (...nodes: ReturnType<typeof node>[]): DroneGraph => ({ nodes, edges: [] });
/** The shape a Schedule entry is made of. */
const oneStep = (to: string) => graph(node("act", { kind: "message", to, body: "go" }), node("response", { kind: "response" }));

afterEach(cleanup);

describe("a step on a provider that reports no cost", () => {
    const named = (g: DroneGraph) => noCostStep(g, agents as never);

    it("is a message or a spawn naming such an agent, by id, slug or name", () => {
        for (const to of ["u-codex", "CODA", " coda "]) expect(named(oneStep(to))?.agent).toBe("Coda");
        expect(named(graph(node("n1", { kind: "spawn", leader: "coda" })))?.agent).toBe("Coda");
    });

    it("is not one on Claude, on an unknown provider, on no known agent, or a step that starts none", () => {
        expect(named(oneStep("cleo"))).toBeNull();
        expect(named(oneStep("blank"))).toBeNull();
        expect(named(oneStep("newt"))).toBeNull();
        expect(named(oneStep("nobody"))).toBeNull();
        expect(named(graph(node("act", { kind: "task", target: "coda" })))).toBeNull();
        expect(named(graph(node("act", { kind: "agent", task: "x" })))).toBeNull();
    });

    it("is limited by the timeout only in a drone of that one step", () => {
        expect(named(oneStep("coda"))?.timeoutLimitsIt).toBe(true);
        expect(named(graph(node("n1", { kind: "message", to: "coda" })))?.timeoutLimitsIt).toBe(false);
        expect(named(graph(node("act", { kind: "message", to: "coda" }), node("w", { kind: "wait" }), node("response", { kind: "response" })))?.timeoutLimitsIt).toBe(false);
    });
});

function editor(g: DroneGraph) {
    const saved: DroneTrigger[] = [];
    const model = {
        draftAtom: () => ({ name: "D", graph: g }),
        triggersAtom: () => [],
        upsertTrigger: (t: DroneTrigger) => saved.push(t),
        watchTriggerForm: () => () => {},
    } as unknown as DroneViewModel;
    const { container } = render(() => <TriggerEditor model={model} trigger={null} onClose={() => {}} />);
    const save = () => fireEvent.click([...container.querySelectorAll(".drone-when-actions button")].find((b) => b.textContent?.includes("Save trigger"))!);
    return { container, save, saved };
}

describe("the trigger editor", () => {
    const stops = "Coda runs on Codex CLI, which doesn't report what a run costs, so the spending caps can't stop it";

    it("says so, and saves the trigger with a timeout, where the timeout is the limit", () => {
        const { container, save, saved } = editor(oneStep("coda"));
        expect(container.textContent).toContain(`${stops}: only the timeout does. Left blank, the timeout is 60 minutes.`);
        save();
        expect(saved[0].policy.timeout_minutes).toBe(60);
    });

    it("says only that the caps can't stop it, and sets no timeout, for any other drone", () => {
        const { container, save, saved } = editor(graph(node("n1", { kind: "message", to: "coda" })));
        expect(container.textContent).toContain(`${stops}.`);
        expect(container.textContent).not.toContain("Left blank");
        save();
        expect(saved[0].policy.timeout_minutes).toBeNull();
    });

    it("says nothing for an agent that reports its cost", () => {
        const { container, save, saved } = editor(oneStep("cleo"));
        expect(container.textContent).not.toContain("spending caps");
        save();
        expect(saved[0].policy.timeout_minutes).toBeNull();
    });
});
