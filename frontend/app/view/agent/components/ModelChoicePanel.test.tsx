// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * ModelChoicePanel: a first prompt held because the model the pane asked for is local and the harness would run a
 * hosted one instead (#49491). It names both models, sends nothing on its own, and answers "use hosted" or "stop"
 * through srv.
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { AgentModelChoiceCommand: vi.fn() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { RpcApi } from "@/app/store/rpc-api";
import { ModelChoicePanel, modelChoiceOf } from "./ModelChoicePanel";

beforeEach(() => vi.clearAllMocks());
afterEach(() => cleanup());

const meta = (asked = "ollama/llama3", hosted = "Grok 4.7") => ({ "agent:model-choice": { asked, hosted } });

function renderIt(initial: Record<string, unknown>) {
    const [blockMeta, setBlockMeta] = createSignal<MetaType | undefined>(initial as MetaType);
    render(() => <ModelChoicePanel blockId="blk-1" meta={blockMeta} />);
    return { setBlockMeta };
}

describe("ModelChoicePanel", () => {
    it("shows nothing when no choice is held", () => {
        renderIt({});
        expect(screen.queryByRole("alertdialog")).toBeNull();
        cleanup();
        renderIt({ "agent:model-choice": null });
        expect(screen.queryByRole("alertdialog")).toBeNull();
    });

    it("names both models and says nothing has been sent", () => {
        renderIt(meta());
        const panel = screen.getByRole("alertdialog");
        expect(panel.textContent).toContain("ollama/llama3");
        expect(panel.textContent).toContain("Grok 4.7");
        expect(panel.textContent).toContain("Nothing has been sent");
    });

    it("sends the held prompt on the hosted model when the person accepts it", async () => {
        vi.mocked(RpcApi.AgentModelChoiceCommand).mockResolvedValue({ sent: true });
        renderIt(meta());
        fireEvent.click(screen.getByRole("button", { name: "Use Grok 4.7 this time" }));
        await waitFor(() =>
            expect(RpcApi.AgentModelChoiceCommand).toHaveBeenCalledWith(expect.anything(), { block_id: "blk-1", choice: "accept_hosted" }),
        );
    });

    it("leaves the prompt unsent when the person stops", async () => {
        vi.mocked(RpcApi.AgentModelChoiceCommand).mockResolvedValue({ sent: false });
        renderIt(meta());
        fireEvent.click(screen.getByRole("button", { name: "Stop" }));
        await waitFor(() => expect(RpcApi.AgentModelChoiceCommand).toHaveBeenCalledWith(expect.anything(), { block_id: "blk-1", choice: "stop" }));
    });

    it("says so when the answer could not be given", async () => {
        vi.mocked(RpcApi.AgentModelChoiceCommand).mockRejectedValue(new Error("no agent runs in this pane"));
        renderIt(meta());
        fireEvent.click(screen.getByRole("button", { name: "Stop" }));
        const error = await screen.findByRole("alert");
        expect(error.textContent).toContain("could not answer the model choice");
        expect(error.textContent).toContain("no agent runs in this pane");
    });

    it("reads only a complete choice from the pane's meta", () => {
        expect(modelChoiceOf(undefined)).toBeUndefined();
        expect(modelChoiceOf({} as MetaType)).toBeUndefined();
        expect(modelChoiceOf({ "agent:model-choice": { asked: "x" } } as MetaType)).toBeUndefined();
        expect(modelChoiceOf(meta() as MetaType)).toEqual({ asked: "ollama/llama3", hosted: "Grok 4.7" });
    });
});
