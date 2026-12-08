// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The runtime menu of an ACP harness (Grok Build): the models and effort levels the harness reported, the model it runs, and
 * a pick that is moved onto the open session. It is the one menu Claude and Codex use, with no Mode and no model routes.
 */

import { cleanup, render, screen } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { replaceProviderModels } from "../providers";
import { _resetHarnessRefreshForTests } from "../harness-options";
import { AgentRuntimeDropup } from "./AgentRuntimeDropup";

const GROK_REPORTED = vi.hoisted(() => {
    const all = ["xhigh", "high", "medium", "low"];
    return [
        { id: "grok-4.7", display_name: "Grok 4.7", efforts: all, default_effort: "high" },
        { id: "grok-4.7-build-fast", display_name: "Grok 4.7 Fast", efforts: all, default_effort: "high" },
        { id: "grok-4.5", display_name: "Grok 4.5", efforts: ["high", "medium", "low"], default_effort: "high" },
    ];
});
const setMeta = vi.fn();
const switchOption = vi.fn();
const modelPanel = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SetMetaCommand: (...a: unknown[]) => setMeta(...a),
        AgentHarnessSwitchCommand: (...a: unknown[]) => switchOption(...a),
        AgentModelPanelCommand: (...a: unknown[]) => modelPanel(...a),
        // What srv last recorded of the harness, which the menu asks for as it opens.
        ProvidersModelsCommand: async () => ({ models: GROK_REPORTED }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
const rememberRuntime = vi.fn();
vi.mock("../remembered-runtime", () => ({ rememberRuntime: (...a: unknown[]) => rememberRuntime(...a) }));
const patchRuntime = vi.fn();
vi.mock("../runtime-apply", () => ({ patchRuntime: (...a: unknown[]) => patchRuntime(...a), applyRuntimeChange: vi.fn() }));

const LEVELS = [
    { value: "xhigh", label: "Extra High" },
    { value: "high", label: "High" },
    { value: "medium", label: "Medium" },
    { value: "low", label: "Low" },
];

/** Grok Build's list as it reported it: the last model takes no xhigh. */
function reportGrokModels() {
    replaceProviderModels(
        "grok",
        GROK_REPORTED.map((m) => ({ value: m.id, label: m.display_name, efforts: m.efforts, defaultEffort: m.default_effort })),
    );
}

function paneMeta(model: string, effort: string) {
    return {
        "agent:harness-options": {
            model: { config_id: "model", current: model },
            effort: { config_id: "reasoning_effort", current: effort, levels: LEVELS },
        },
    } as Record<string, unknown>;
}

function renderDropup(meta: Record<string, unknown>) {
    return render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => ({ meta }) as Block} providerId="grok" />);
}

const labels = () => screen.getAllByRole("option").map((o) => o.textContent?.trim());

async function open() {
    await userEvent.click(screen.getByRole("button", { name: /Runtime settings/i }));
}

beforeEach(() => {
    _resetHarnessRefreshForTests();
    patchRuntime.mockReset().mockResolvedValue({});
    rememberRuntime.mockReset();
    setMeta.mockReset().mockResolvedValue(undefined);
    switchOption.mockReset().mockResolvedValue(undefined);
    modelPanel.mockReset().mockResolvedValue({ harness: "grok", current: null, previous: null, routes: [] });
    reportGrokModels();
});
afterEach(() => cleanup());

describe("AgentRuntimeDropup for an ACP harness", () => {
    it("shows the model and effort the harness runs on its trigger, with the harness's own names", () => {
        renderDropup(paneMeta("grok-4.7", "high"));
        expect(screen.getByRole("button", { name: /Runtime settings: Grok 4\.7 · High/ })).toBeInTheDocument();
    });

    it("lists the models the harness reported and the levels of the running model, with no Mode and no routes", async () => {
        renderDropup(paneMeta("grok-4.7", "high"));
        await open();
        expect(labels()).toEqual(["Grok 4.7", "Grok 4.7 Fast", "Grok 4.5", "Extra High", "High", "Medium", "Low"]);
        expect(screen.queryByText("mode")).toBeNull();
        expect(modelPanel).not.toHaveBeenCalled();
        const [current] = screen.getAllByRole("option", { selected: true });
        expect(current.textContent).toContain("Grok 4.7");
    });

    it("offers the levels the running model takes: a model without xhigh has none", async () => {
        renderDropup(paneMeta("grok-4.5", "high"));
        await open();
        expect(labels().slice(3)).toEqual(["High", "Medium", "Low"]);
    });

    it("remembers a model pick on the pane, then moves the open session to it as the harness lists it", async () => {
        renderDropup(paneMeta("grok-4.7", "high"));
        await open();
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.7 Fast/ }));
        expect(setMeta).toHaveBeenCalledWith({}, { oref: "block:block-1", meta: { "agent:harness-choice": { model: "grok-4.7-build-fast" } } });
        expect(switchOption).toHaveBeenCalledWith({}, { block_id: "block-1", kind: "model", value: "grok-4.7-build-fast" }, { timeout: 20000 });
        expect(screen.getByRole("listbox")).toBeInTheDocument();
        // The pane's runtime names the model too, so a fork starts on it.
        expect(patchRuntime).toHaveBeenCalledWith("block-1", expect.anything(), { model: "grok-4.7-build-fast" }, expect.any(Function));
    });

    it("moves the session to an effort pick the same way, keeping the model pick beside it", async () => {
        renderDropup({ ...paneMeta("grok-4.7", "high"), "agent:harness-choice": { model: "grok-4.7" } });
        await open();
        await userEvent.click(screen.getByRole("option", { name: "Low" }));
        expect(setMeta).toHaveBeenCalledWith({}, { oref: "block:block-1", meta: { "agent:harness-choice": { model: "grok-4.7", effort: "low" } } });
        expect(switchOption).toHaveBeenCalledWith({}, { block_id: "block-1", kind: "effort", value: "low" }, { timeout: 20000 });
        expect(patchRuntime).not.toHaveBeenCalled();
    });

    it("remembers an effort pick for the agent, as the harness's own string, since the pane's runtime cannot hold it", async () => {
        renderDropup({ ...paneMeta("grok-4.7", "high"), agentId: "agent-9" });
        await open();
        await userEvent.click(screen.getByRole("option", { name: "Low" }));
        expect(rememberRuntime).toHaveBeenCalledWith("agent-9", { effort: "low" });
        expect(patchRuntime).not.toHaveBeenCalled();
    });

    it("does not remember an effort for a model pick (its runtime carries the model)", async () => {
        renderDropup({ ...paneMeta("grok-4.7", "high"), agentId: "agent-9" });
        await open();
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.7 Fast/ }));
        expect(rememberRuntime).not.toHaveBeenCalled();
    });

    it("writes quick picks in order, each on the choice before it, not on the pane's stale meta", async () => {
        renderDropup(paneMeta("grok-4.7", "high"));
        await open();
        await Promise.all([
            userEvent.click(screen.getByRole("option", { name: /Grok 4\.5/ })),
            userEvent.click(screen.getByRole("option", { name: "Low" })),
        ]);
        const written = setMeta.mock.calls.map((c) => (c[1] as { meta: Record<string, unknown> }).meta["agent:harness-choice"]);
        expect(written.at(-1)).toEqual({ model: "grok-4.5", effort: "low" });
    });

    it("says so when the harness refuses the switch", async () => {
        switchOption.mockRejectedValue(new Error("Invalid params"));
        renderDropup(paneMeta("grok-4.7", "high"));
        await open();
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.5/ }));
        expect(await screen.findByRole("button", { name: /last change failed to apply/ })).toBeInTheDocument();
    });

    it("keeps a pick made before the session opened, to apply when it does", async () => {
        switchOption.mockRejectedValue(new Error("the agent's session is not open yet"));
        renderDropup(paneMeta("grok-4.7", "high"));
        await open();
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.5/ }));
        expect(screen.queryByRole("button", { name: /failed to apply/ })).toBeNull();
        expect(setMeta).toHaveBeenCalled();
    });
});
