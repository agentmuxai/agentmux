// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const fork = vi.fn();
const del = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { ForkAgentDefinitionCommand: (...a: unknown[]) => fork(...a), DeleteAgentDefinitionCommand: (...a: unknown[]) => del(...a) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import { offeredHarnesses, RemovedHarnessActions } from "./RemovedHarnessActions";

beforeEach(() => {
    fork.mockReset();
    del.mockReset();
});
afterEach(cleanup);

const mount = (onChanged = vi.fn()) => {
    render(() => <RemovedHarnessActions agentId="old-1" name="Scribe" onChanged={onChanged} />);
    return onChanged;
};

describe("RemovedHarnessActions", () => {
    it("offers every harness AgentMux offers and none that was removed", () => {
        const ids = offeredHarnesses().map((h) => h.value);
        for (const id of ["claude", "codex", "gemini", "pi", "opencode"]) expect(ids).toContain(id);
        for (const id of ["aider", "cline", "crush", "goose", "kilo", "kimi", "muxcode", "openclaw", "qwen"]) expect(ids).not.toContain(id);
    });

    it("moves the agent to the chosen harness, asking first inside the row", async () => {
        fork.mockResolvedValue({ id: "new-1" });
        const onChanged = mount();
        expect(fork).not.toHaveBeenCalled();
        fireEvent.click(screen.getByTestId("removed-harness-move"));
        expect(screen.getByText("Move Scribe to another harness?")).toBeTruthy();
        fireEvent.change(screen.getByLabelText("Harness to move to"), { target: { value: "gemini" } });
        fireEvent.click(screen.getByText("Make the copy"));
        await waitFor(() => expect(onChanged).toHaveBeenCalled());
        expect(fork).toHaveBeenCalledWith({}, { source_id: "old-1", branch_label: "", provider: "gemini" });
        expect(del).not.toHaveBeenCalled();
    });

    it("offers an agent on a replaced harness only the move, to its replacement, with no delete", async () => {
        fork.mockResolvedValue({ id: "new-1" });
        const onChanged = vi.fn();
        render(() => <RemovedHarnessActions agentId="gem-1" name="Vexa" replacedBy="agy" onChanged={onChanged} />);
        expect(screen.queryByTestId("removed-harness-delete")).toBeNull();
        expect(screen.getByTestId("removed-harness-move").textContent).toContain("Antigravity CLI");
        fireEvent.click(screen.getByTestId("removed-harness-move"));
        fireEvent.click(screen.getByText("Make the copy"));
        await waitFor(() => expect(onChanged).toHaveBeenCalled());
        expect(fork).toHaveBeenCalledWith({}, { source_id: "gem-1", branch_label: "", provider: "agy" });
    });

    it("deletes the agent only after the confirm, and Cancel deletes nothing", async () => {
        del.mockResolvedValue(undefined);
        const onChanged = mount();
        fireEvent.click(screen.getByTestId("removed-harness-delete"));
        fireEvent.click(screen.getByText("Cancel"));
        expect(del).not.toHaveBeenCalled();
        fireEvent.click(screen.getByTestId("removed-harness-delete"));
        fireEvent.click(screen.getByText("Delete agent"));
        await waitFor(() => expect(onChanged).toHaveBeenCalled());
        expect(del).toHaveBeenCalledWith({}, { id: "old-1" });
    });

    it("says why a move was refused, without srv's code in front, and keeps the panel", async () => {
        fork.mockRejectedValue(new Error("forkagentdefinition: an agent named \"Scribe (claude)\" already exists"));
        const onChanged = mount();
        fireEvent.click(screen.getByTestId("removed-harness-move"));
        fireEvent.click(screen.getByText("Make the copy"));
        const alert = await screen.findByRole("alert");
        expect(alert.textContent).toBe('an agent named "Scribe (claude)" already exists');
        expect(onChanged).not.toHaveBeenCalled();
    });
});
