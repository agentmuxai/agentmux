// @vitest-environment jsdom
// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { beforeEach, describe, expect, it, vi } from "vitest";
import type { LocalModel } from "@/types/rpc/LocalModel";
import { formatExactNumber } from "@/util/format-count";
import { contextMeterNote, contextShortfallText } from "./local-context";

const rpc = vi.hoisted(() => ({ OmarchyDetectCommand: vi.fn(), MemoryLaunchCostCommand: vi.fn() }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("./AgentComposerStrip", () => ({
    AgentComposerStrip: (props: { contextWindow?: number; contextNote?: string; autoCompact?: unknown }) => (
        <div data-testid="strip" data-window={props.contextWindow ?? ""} data-note={props.contextNote ?? ""} data-compact={JSON.stringify(props.autoCompact ?? null)} />
    ),
}));

import { AgentLocalComposer, LocalContextNotice } from "./local-context-notice";

const small: LocalModel = { source: "ollama", id: "llama3.2:1b", baseUrl: "http://127.0.0.1:11434", contextTokens: 4096 };
const wide: LocalModel = { source: "ollama", id: "gemma3:4b", baseUrl: "http://127.0.0.1:11434", contextTokens: 131_072 };

beforeEach(() => {
    rpc.OmarchyDetectCommand.mockReset();
    rpc.MemoryLaunchCostCommand.mockReset();
});

function cost(tokens: number, delivered = true) {
    rpc.MemoryLaunchCostCommand.mockResolvedValue({ delivered_by_file: delivered, total_tokens_est: tokens });
}

describe("LocalContextNotice", () => {
    it("warns when the served context is smaller than the startup instructions", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ localModels: [small] });
        cost(40_000);
        const view = render(() => (
            <LocalContextNotice agentId="tpl-claude" baseUrl={() => "http://127.0.0.1:11434/v1"} model={() => "llama3.2:1b"} />
        ));
        await waitFor(() => expect(view.getByTestId("local-context-warning").textContent).toBe(contextShortfallText(4096, 40_000)));
        expect(rpc.MemoryLaunchCostCommand).toHaveBeenCalledWith(expect.anything(), { agent_id: "tpl-claude" });
    });

    it("says nothing when the instructions fit", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ localModels: [wide] });
        cost(40_000);
        const view = render(() => <LocalContextNotice agentId="tpl-claude" baseUrl={() => "http://127.0.0.1:11434"} model={() => "gemma3:4b"} />);
        await waitFor(() => expect(rpc.MemoryLaunchCostCommand).toHaveBeenCalled());
        expect(view.queryByTestId("local-context-warning")).toBeNull();
    });
});

describe("AgentLocalComposer", () => {
    const strip = { logOpen: false, onToggleLog: () => {}, contextWindow: 1_000_000, contextNote: "Window reported by the CLI", autoCompact: { kind: "at" as const, tokens: 967_000, source: "assumed" as const } };

    it("keeps the CLI window when the model is not a loopback Ollama model", async () => {
        const view = render(() => <AgentLocalComposer {...strip} agentId="korp" baseUrl="" model="claude-opus-4-5" />);
        await waitFor(() => expect(view.getByTestId("strip").getAttribute("data-window")).toBe("1000000"));
        expect(view.getByTestId("strip").getAttribute("data-note")).toBe("Window reported by the CLI");
        expect(view.queryByTestId("local-context-warning")).toBeNull();
        expect(rpc.OmarchyDetectCommand).not.toHaveBeenCalled();
        expect(rpc.MemoryLaunchCostCommand).not.toHaveBeenCalled();
    });

    it("uses the served window, drops the compact countdown, and warns when the instructions do not fit", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ localModels: [small] });
        cost(40_000);
        const view = render(() => <AgentLocalComposer {...strip} agentId="korp" baseUrl="http://localhost:11434" model="llama3.2:1b" />);
        await waitFor(() => expect(view.getByTestId("local-context-warning").textContent).toBe(contextShortfallText(4096, 40_000)));
        const row = view.getByTestId("strip");
        expect(row.getAttribute("data-window")).toBe("4096");
        expect(row.getAttribute("data-note")).toBe(contextMeterNote(4096));
        expect(row.getAttribute("data-compact")).toBe(JSON.stringify({ kind: "off" }));
    });

    it("uses a larger served window without a warning", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ localModels: [wide] });
        cost(40_000);
        const view = render(() => <AgentLocalComposer {...strip} agentId="korp" baseUrl="http://127.0.0.1:11434" model="gemma3:4b" />);
        await waitFor(() => expect(view.getByTestId("strip").getAttribute("data-window")).toBe("131072"));
        expect(view.queryByTestId("local-context-warning")).toBeNull();
        expect(view.getByTestId("strip").getAttribute("data-note")).toContain(formatExactNumber(131_072));
    });

    it("still shows the served window when the launch cost cannot be read", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ localModels: [small] });
        rpc.MemoryLaunchCostCommand.mockRejectedValue(new Error("offline"));
        const view = render(() => <AgentLocalComposer {...strip} agentId="korp" baseUrl="http://127.0.0.1:11434" model="llama3.2:1b" />);
        await waitFor(() => expect(view.getByTestId("strip").getAttribute("data-window")).toBe("4096"));
        expect(view.queryByTestId("local-context-warning")).toBeNull();
    });

    it("shows no warning when the startup file is the user's own", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ localModels: [small] });
        cost(40_000, false);
        const view = render(() => <AgentLocalComposer {...strip} agentId="korp" baseUrl="http://127.0.0.1:11434" model="llama3.2:1b" />);
        await waitFor(() => expect(rpc.MemoryLaunchCostCommand).toHaveBeenCalled());
        await waitFor(() => expect(view.getByTestId("strip").getAttribute("data-window")).toBe("4096"));
        expect(view.queryByTestId("local-context-warning")).toBeNull();
    });

    it("follows a model the user picks after the form opens", async () => {
        rpc.OmarchyDetectCommand.mockResolvedValue({ localModels: [small, wide] });
        cost(40_000);
        const [model, setModel] = createSignal("claude-opus-4-5");
        const view = render(() => <LocalContextNotice agentId="tpl-claude" baseUrl={() => "http://127.0.0.1:11434"} model={model} />);
        expect(view.queryByTestId("local-context-warning")).toBeNull();
        setModel("llama3.2:1b");
        await waitFor(() => expect(view.getByTestId("local-context-warning")).toBeTruthy());
    });
});
