// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { beforeEach, describe, expect, it, vi } from "vitest";
import { getProvider, replaceProviderModels } from "./providers";
import {
    _resetHarnessRefreshForTests,
    harnessChoiceOf,
    harnessEffortLevels,
    harnessOffersChoice,
    harnessPaneOf,
    isHarnessProvider,
    refreshHarnessModels,
} from "./harness-options";

const models = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ProvidersModelsCommand: (...a: unknown[]) => models(...a) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

beforeEach(() => {
    models.mockReset();
    _resetHarnessRefreshForTests();
    replaceProviderModels("grok", []);
});

describe("harness options", () => {
    it("knows which providers are ACP harnesses with a menu of their own", () => {
        expect(isHarnessProvider("grok")).toBe(true);
        expect(isHarnessProvider("opencode")).toBe(true);
        expect(isHarnessProvider("claude")).toBe(false);
        expect(isHarnessProvider("codex")).toBe(false);
        expect(isHarnessProvider(undefined)).toBe(false);
    });

    it("offers a choice only once the harness has reported a model", () => {
        expect(harnessOffersChoice("grok", {})).toBe(false);
        expect(harnessOffersChoice("grok", { "agent:harness-options": { model: { config_id: "model", current: "grok-4.7" } } })).toBe(true);
        replaceProviderModels("grok", [{ value: "grok-4.7", label: "Grok 4.7" }]);
        expect(harnessOffersChoice("grok", {})).toBe(true);
        expect(harnessOffersChoice("claude", { "agent:harness-options": { model: { config_id: "model", current: "x" } } })).toBe(false);
    });

    it("reads the pane's reported options and takes the levels of the running model over the pane's own", () => {
        const pane = harnessPaneOf({ "agent:harness-options": { effort: { config_id: "e", current: "high", levels: [{ value: "xhigh", label: "Extra High" }, { value: "high", label: "High" }] } } });
        replaceProviderModels("grok", [{ value: "m1", label: "M1", efforts: ["high"] }, { value: "m2", label: "M2" }]);
        expect(harnessEffortLevels("grok", pane, "m1")).toEqual([{ value: "high", label: "High" }]);
        expect(harnessEffortLevels("grok", pane, "m2").map((l) => l.value)).toEqual(["xhigh", "high"]);
        expect(harnessEffortLevels("grok", undefined, "m2")).toEqual([]);
    });

    it("puts the list the harness last reported in the catalog, once per interval", async () => {
        models.mockResolvedValue({ models: [{ id: "grok-4.7", display_name: "Grok 4.7", efforts: ["high"], default_effort: "high" }] });
        refreshHarnessModels("grok", 1_000_000);
        refreshHarnessModels("grok", 1_000_100);
        await vi.waitFor(() => expect(getProvider("grok")?.models?.map((m) => m.value)).toEqual(["grok-4.7"]));
        expect(models).toHaveBeenCalledTimes(1);
        expect(getProvider("grok")?.models?.[0]).toMatchObject({ label: "Grok 4.7", efforts: ["high"], defaultEffort: "high" });
        refreshHarnessModels("claude", 5_000_000);
        expect(models).toHaveBeenCalledTimes(1);
    });

    it("asks again after a failure", async () => {
        models.mockRejectedValueOnce(new Error("down")).mockResolvedValue({ models: [] });
        refreshHarnessModels("grok", 1_000_000);
        await vi.waitFor(() => expect(models).toHaveBeenCalledTimes(1));
        await Promise.resolve();
        refreshHarnessModels("grok", 1_000_050);
        await vi.waitFor(() => expect(models).toHaveBeenCalledTimes(2));
    });
});


describe("harnessChoiceOf", () => {
    it("reads the model and effort picked on a pane, as strings", () => {
        expect(harnessChoiceOf({ "agent:harness-choice": { model: "grok-4", effort: "minimal", extra: "x" } })).toEqual({
            model: "grok-4",
            effort: "minimal",
        });
        expect(harnessChoiceOf({ "agent:harness-choice": { effort: "high" } })).toEqual({ effort: "high" });
    });

    it("is undefined when nothing usable was picked", () => {
        expect(harnessChoiceOf(undefined)).toBeUndefined();
        expect(harnessChoiceOf({})).toBeUndefined();
        expect(harnessChoiceOf({ "agent:harness-choice": {} })).toBeUndefined();
        expect(harnessChoiceOf({ "agent:harness-choice": { model: "", effort: 5 } })).toBeUndefined();
        expect(harnessChoiceOf({ "agent:harness-choice": ["model"] })).toBeUndefined();
        expect(harnessChoiceOf({ "agent:harness-choice": "grok-4" })).toBeUndefined();
    });
});
