// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { render } from "@solidjs/testing-library";
import { createRoot } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LocalModel } from "@/types/rpc/LocalModel";

const rpc = vi.hoisted(() => ({ OmarchyDetectCommand: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { LocalModelsField, localModelLabel, useLocalModels } from "./agent-create-local-models";

const ollama: LocalModel = { source: "ollama", id: "llama3.2:1b", baseUrl: "http://127.0.0.1:11434" };
const studio: LocalModel = { source: "lmstudio", id: "qwen2.5-7b-instruct", baseUrl: "http://127.0.0.1:1234" };

beforeEach(() => {
    rpc.OmarchyDetectCommand.mockReset();
});

describe("localModelLabel", () => {
    it("names the model and the program that serves it", () => {
        expect(localModelLabel(ollama)).toBe("llama3.2:1b (Ollama)");
        expect(localModelLabel(studio)).toBe("qwen2.5-7b-instruct (LM Studio)");
    });
});

describe("LocalModelsField", () => {
    it("shows nothing when no model is served", () => {
        const view = render(() => <LocalModelsField models={() => []} disabled={() => false} onUse={() => {}} />);
        expect(view.container.textContent).toBe("");
    });

    it("offers each model as a button that hands it back", () => {
        const used: LocalModel[] = [];
        const view = render(() => <LocalModelsField models={() => [ollama, studio]} disabled={() => false} onUse={(m) => used.push(m)} />);
        const buttons = view.container.querySelectorAll<HTMLButtonElement>('[data-testid="create-from-template-local-model"]');
        expect([...buttons].map((b) => b.textContent)).toEqual(["llama3.2:1b (Ollama)", "qwen2.5-7b-instruct (LM Studio)"]);
        buttons[1].click();
        expect(used).toEqual([studio]);
    });

    it("cannot be used while the form is submitting", () => {
        const used: LocalModel[] = [];
        const view = render(() => <LocalModelsField models={() => [ollama]} disabled={() => true} onUse={(m) => used.push(m)} />);
        view.container.querySelector<HTMLButtonElement>("button")!.click();
        expect(used).toEqual([]);
    });
});

describe("useLocalModels", () => {
    const flush = () => new Promise((r) => setTimeout(r, 0));

    it("reads the models from the detect answer once the harness takes an endpoint", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ present: true, agents: [], defaultAgent: null, version: null, localModels: [ollama] });
        await createRoot(async (dispose) => {
            const models = useLocalModels(() => true);
            await flush();
            expect(models()).toEqual([ollama]);
            dispose();
        });
    });

    it("asks nothing for a harness that cannot be pointed at an endpoint", async () => {
        await createRoot(async (dispose) => {
            const models = useLocalModels(() => false);
            await flush();
            expect(models()).toEqual([]);
            expect(rpc.OmarchyDetectCommand).not.toHaveBeenCalled();
            dispose();
        });
    });

    it("is empty, not an error, when the call fails", async () => {
        rpc.OmarchyDetectCommand.mockRejectedValue(new Error("srv restarting"));
        await createRoot(async (dispose) => {
            const models = useLocalModels(() => true);
            await flush();
            expect(models()).toEqual([]);
            dispose();
        });
    });
});
