// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The runtime menu of an ACP harness (Grok Build): the models and effort levels the harness reported, the model it runs, and
 * a pick that is moved onto the open session. It is the one menu Claude and Codex use, with no Mode, and the model routes that serve the harness.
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
const moveAgent = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        SetMetaCommand: (...a: unknown[]) => setMeta(...a),
        AgentHarnessSwitchCommand: (...a: unknown[]) => switchOption(...a),
        AgentModelPanelCommand: (...a: unknown[]) => modelPanel(...a),
        AgentModelSwitchCommand: (...a: unknown[]) => moveAgent(...a),
        // What srv last recorded of the harness, which the menu asks for as it opens.
        ProvidersModelsCommand: async () => ({ models: GROK_REPORTED }),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
// What srv says of the running process; nothing unless a test sets it.
const processSaid = vi.hoisted(() => ({ value: undefined as { running: boolean; observedModel?: string } | undefined }));
vi.mock("../process-runtime", async (importOriginal) => ({
    ...(await importOriginal<typeof import("../process-runtime")>()),
    useProcessRuntime: () => () => processSaid.value,
}));
const rememberRuntime = vi.fn();
vi.mock("../remembered-runtime", () => ({ rememberRuntime: (...a: unknown[]) => rememberRuntime(...a) }));
const patchRuntime = vi.fn();
vi.mock("../runtime-apply", () => ({ patchRuntime: (...a: unknown[]) => patchRuntime(...a), applyRuntimeChange: vi.fn() }));

const dropRouteRow = vi.fn();
vi.mock("../failure/unusable-route-row", () => ({ dropUnusableRouteFailure: (...a: unknown[]) => dropRouteRow(...a) }));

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

function renderDropup(meta: Record<string, unknown>, onMovedToRoute?: () => void) {
    return render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => ({ meta }) as Block} providerId="grok" onMovedToRoute={onMovedToRoute} />);
}

const labels = () => screen.getAllByRole("option").map((o) => o.textContent?.trim());

async function open() {
    await userEvent.click(screen.getByRole("button", { name: /Runtime settings/i }));
}

beforeEach(() => {
    processSaid.value = undefined;
    _resetHarnessRefreshForTests();
    patchRuntime.mockReset().mockResolvedValue({});
    rememberRuntime.mockReset();
    setMeta.mockReset().mockResolvedValue(undefined);
    switchOption.mockReset().mockResolvedValue(undefined);
    modelPanel.mockReset().mockResolvedValue({ harness: "grok", current: null, previous: null, routes: [] });
    moveAgent.mockReset().mockResolvedValue({ changed: true, restarted: 1, failed: [], fresh: 0 });
    reportGrokModels();
});
afterEach(() => cleanup());

describe("AgentRuntimeDropup for an ACP harness", () => {
    it("shows the model and effort the harness runs on its trigger, with the harness's own names", () => {
        renderDropup(paneMeta("grok-4.7", "high"));
        expect(screen.getByRole("button", { name: /Runtime settings: Grok 4\.7 · High/ })).toBeInTheDocument();
    });

    it("never says the harness answered with another model than the one asked for: nothing asked it for Claude's default", () => {
        processSaid.value = { running: true, observedModel: "grok-4.7" };
        render(() => <AgentRuntimeDropup blockId="block-1" blockAtom={() => ({ meta: paneMeta("grok-4.7", "high") }) as Block} providerId="grok" lastReplyModel="grok-4.7" />);
        const trigger = screen.getByRole("button", { name: /Runtime settings/i });
        expect(trigger).toHaveAccessibleName("Runtime settings: Grok 4.7 · High");
        expect(trigger.textContent).not.toContain("⚠");
    });

    it("lists the models the harness reported and the levels of the running model, with no Mode, and no routes when none serve it", async () => {
        renderDropup(paneMeta("grok-4.7", "high"));
        await open();
        expect(labels()).toEqual(["Grok 4.7", "Grok 4.7 Fast", "Grok 4.5", "Extra High", "High", "Medium", "Low"]);
        expect(screen.queryByText("mode")).toBeNull();
        expect(screen.queryByText(/fresh session/i)).not.toBeInTheDocument();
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

const GLM = "z-ai/glm-5";

/** What srv answers for a Grok agent that a route serves; `on` marks the model as the one the agent is on. */
function routed(extra: Record<string, unknown> = {}, on = false) {
    const model = { id: GLM, label: "GLM 5", free: true, context: 200_000, price_in: 0, price_out: 0, tools: true, thinking: false, images: false, current: on, unavailable: null, compact_first: null, reread_cost_usd: null, ...extra };
    return {
        harness: "grok",
        current: on ? { route: "openrouter", model: GLM } : null,
        previous: null,
        routes: [{ id: "openrouter", label: "OpenRouter", key_present: true, key_label: "OpenRouter API key", models: [model] }],
    };
}

const onRoute = () => ({
    ...paneMeta("agentmux-route", "high"),
    "agent:route_model": { route: "openrouter", route_label: "OpenRouter", model: GLM, label: "GLM 5" },
});

async function openRoute() {
    await open();
    await userEvent.click(await screen.findByRole("option", { name: /^OpenRouter/ }));
}

describe("AgentRuntimeDropup model routes for an ACP harness", () => {
    it("moves the agent to a route's model through srv, leaving the harness's session alone", async () => {
        modelPanel.mockResolvedValue(routed());
        renderDropup(paneMeta("grok-4.7", "high"));
        await openRoute();
        expect(screen.getByText(/moving onto or off a route starts a new session/)).toBeInTheDocument();
        await userEvent.click(screen.getByRole("option", { name: /GLM 5/ }));
        expect(moveAgent).toHaveBeenCalledWith({}, { blockid: "block-1", route: "openrouter", model: GLM, restart: true, fresh: false, handoff: null }, { timeout: 120_000 });
        expect(switchOption).not.toHaveBeenCalled();
    });

    it("names the route's model, not the harness's alias for it, and marks no model of the harness's own", async () => {
        modelPanel.mockResolvedValue(routed({}, true));
        renderDropup(onRoute());
        expect(screen.getByRole("button", { name: /Runtime settings: GLM 5 · High/ })).toBeInTheDocument();
        await open();
        expect(await screen.findByText("Running: GLM 5 on OpenRouter")).toBeInTheDocument();
        expect(screen.queryByRole("option", { name: /agentmux-route/ })).toBeNull();
        expect(screen.getByRole("option", { name: /Grok 4\.7 Fast/ })).toHaveAttribute("aria-selected", "false");
    });

    it("starts a fresh session on an ACP harness's own model with the switch on, saving without moving the open session", async () => {
        modelPanel.mockResolvedValue(routed());
        renderDropup(paneMeta("grok-4.7", "high"));
        await openRoute();
        await userEvent.click(screen.getByRole("option", { name: /Start a fresh session/ }));
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.5/ }));
        expect(setMeta).toHaveBeenCalledWith({}, { oref: "block:block-1", meta: { "agent:harness-choice": { model: "grok-4.5" } } });
        expect(switchOption).not.toHaveBeenCalled();
        expect(patchRuntime).toHaveBeenCalledWith("block-1", expect.anything(), { model: "grok-4.5" }, expect.any(Function), { restart: false });
        expect(moveAgent).toHaveBeenCalledTimes(1);
        expect(moveAgent).toHaveBeenCalledWith(
            {},
            { blockid: "block-1", route: "", model: "grok-4.5", restart: false, fresh: true, handoff: null },
            { timeout: 120_000 }
        );
        expect(screen.getByRole("option", { name: /Start a fresh session/ })).toHaveAttribute("aria-selected", "false");
    });

    it("makes no switch call when an ACP harness runtime save fails with the fresh choice on", async () => {
        modelPanel.mockResolvedValue(routed());
        patchRuntime.mockRejectedValueOnce(new Error("rpc down"));
        renderDropup(paneMeta("grok-4.7", "high"));
        await openRoute();
        await userEvent.click(screen.getByRole("option", { name: /Start a fresh session/ }));
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.5/ }));
        expect(switchOption).not.toHaveBeenCalled();
        expect(moveAgent).not.toHaveBeenCalled();
        expect(await screen.findByRole("button", { name: /last change failed to apply/ })).toBeInTheDocument();
        expect(screen.getByRole("option", { name: /Start a fresh session/ })).toHaveAttribute("aria-selected", "true");
    });

    it("leaves a route for the harness's own model by saving the pick and restarting off the route", async () => {
        modelPanel.mockResolvedValue(routed({}, true));
        renderDropup(onRoute());
        await open();
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.5/ }));
        expect(setMeta).toHaveBeenCalledWith({}, { oref: "block:block-1", meta: { "agent:harness-choice": { model: "grok-4.5" } } });
        expect(moveAgent).toHaveBeenCalledWith({}, { blockid: "block-1", route: "", model: "", restart: true, fresh: false, handoff: null }, { timeout: 120_000 });
        // The open session is the route's: it can't take the harness's own model.
        expect(switchOption).not.toHaveBeenCalled();
    });

    it("says when it is moved onto a route, so a pane waiting for a sign-in can start; not when it leaves one", async () => {
        modelPanel.mockResolvedValue(routed());
        const moved = vi.fn();
        renderDropup(paneMeta("grok-4.7", "high"), moved);
        await openRoute();
        await userEvent.click(screen.getByRole("option", { name: /GLM 5/ }));
        expect(moved).toHaveBeenCalledTimes(1);
        await userEvent.click(screen.getByRole("option", { name: /Grok 4\.5/ }));
        expect(moved).toHaveBeenCalledTimes(1);
    });

    it("takes down the pane's saved-route failure once a model is picked", async () => {
        modelPanel.mockResolvedValue(routed());
        dropRouteRow.mockClear();
        renderDropup(paneMeta("grok-4.7", "high"));
        await openRoute();
        expect(dropRouteRow).not.toHaveBeenCalled();
        await userEvent.click(screen.getByRole("option", { name: /GLM 5/ }));
        expect(dropRouteRow).toHaveBeenCalledWith("block-1");
    });

    it("offers the routes to a harness that has reported no model of its own", async () => {
        replaceProviderModels("grok", []);
        _resetHarnessRefreshForTests();
        modelPanel.mockResolvedValue(routed());
        renderDropup({});
        await openRoute();
        expect(screen.getByRole("option", { name: /GLM 5/ })).toBeInTheDocument();
    });

    it("takes a model too small for the conversation only with a fresh session, as the harness can't be compacted here", async () => {
        modelPanel.mockResolvedValue(routed({ compact_first: "Holds 200K and the conversation is 300K" }));
        renderDropup(paneMeta("grok-4.7", "high"));
        await openRoute();
        const small = () => screen.getByRole("option", { name: /GLM 5/ });
        expect(small()).toHaveAttribute("aria-disabled", "true");
        expect(small().textContent).toContain("start a fresh session to switch");
        await userEvent.click(screen.getByRole("option", { name: /Start a fresh session/ }));
        await userEvent.click(small());
        expect(moveAgent).toHaveBeenCalledWith({}, { blockid: "block-1", route: "openrouter", model: GLM, restart: true, fresh: true, handoff: null }, { timeout: 120_000 });
    });
});
