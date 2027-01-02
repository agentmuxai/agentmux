// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Tests for AgentBundlesTab — the Bundles… modal: the agent's picks, saved on each change
 * (SPEC_RENAME_KNOWLEDGE_TO_MEMORY_2026_10_06.md §3.6).
 */

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const listBundles = vi.fn();
const getAgentBundles = vi.fn();
const setAgentBundles = vi.fn();
const openInstructionSets = vi.fn();

vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        ListBundlesCommand: (...args: unknown[]) => listBundles(...args),
        GetAgentBundlesCommand: (...args: unknown[]) => getAgentBundles(...args),
        SetAgentBundlesCommand: (...args: unknown[]) => setAgentBundles(...args),
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/section-panes", () => ({
    openInstructionSets: (...args: unknown[]) => openInstructionSets(...args),
}));

import { AgentBundlesTab } from "./AgentBundlesTab";
import type { Bundle } from "@/app/store/rpc-api";

function mkBundle(overrides: Partial<Bundle>): Bundle {
    return {
        id: "bundle-1",
        name: "Code Reviewer",
        is_blank: false,
        is_global: false,
        is_system: false,
        instructions: "Review the diff for bugs.",
        ...overrides,
    } as Bundle;
}

const BUNDLES = [
    mkBundle({ id: "blank", name: "Vanilla CLI", is_blank: true }),
    mkBundle({ id: "sys", name: "Operator Config", is_system: true }),
    mkBundle({ id: "b1", name: "Code Reviewer" }),
    mkBundle({ id: "b2", name: "Release Notes Writer" }),
];

/** What srv holds: a save replaces the agent's whole list. */
let stored: string[] = [];

const names = () => screen.queryAllByTestId("bundle-list-editor-item").map((row) => row.textContent);

/** The list has loaded and its controls are enabled. */
async function ready(expected: string[]) {
    await waitFor(() => expect(names()).toEqual(expected));
    await waitFor(() => expect((screen.getByTestId("bundle-list-editor-add") as HTMLSelectElement).disabled).toBe(false));
}

describe("AgentBundlesTab", () => {
    beforeEach(() => {
        listBundles.mockReset().mockResolvedValue(BUNDLES);
        stored = ["b2"];
        getAgentBundles.mockReset().mockImplementation(async () => ({ bundle_ids: [...stored] }));
        setAgentBundles.mockReset().mockImplementation(async (_c: unknown, d: { bundle_ids: string[] }) => {
            stored = [...d.bundle_ids];
            return { bundle_ids: [...stored] };
        });
        openInstructionSets.mockReset();
    });

    afterEach(() => cleanup());

    it("shows the picks in order", async () => {
        render(() => <AgentBundlesTab agentId="agent-1" />);
        await waitFor(() => expect(names()).toEqual(["Release Notes Writer"]));

        // Only what can still be added: not blank, system or picked.
        const add = screen.getByTestId("bundle-list-editor-add") as HTMLSelectElement;
        const options = Array.from(add.options).filter((o) => o.value).map((o) => o.textContent);
        expect(options).toEqual(["Code Reviewer"]);
    });

    it("can't be edited when the agent's list didn't load: a pick would replace all of its sets", async () => {
        getAgentBundles.mockRejectedValue(new Error("timed out"));
        render(() => <AgentBundlesTab agentId="agent-1" />);
        await waitFor(() => expect(screen.getByText(/timed out/)).toBeTruthy());
        await new Promise((resolve) => setTimeout(resolve, 0));

        expect((screen.getByTestId("bundle-list-editor-add") as HTMLSelectElement).disabled).toBe(true);
    });

    it("saves the list on each change", async () => {
        render(() => <AgentBundlesTab agentId="agent-1" />);
        await ready(["Release Notes Writer"]);

        fireEvent.change(screen.getByTestId("bundle-list-editor-add"), { target: { value: "b1" } });
        await waitFor(() =>
            expect(setAgentBundles).toHaveBeenCalledWith({}, { agent_id: "agent-1", bundle_ids: ["b2", "b1"] }),
        );
        await waitFor(() => expect(names()).toEqual(["Release Notes Writer", "Code Reviewer"]));

        fireEvent.click(screen.getAllByRole("button", { name: "Move up" })[1]);
        await waitFor(() =>
            expect(setAgentBundles).toHaveBeenLastCalledWith({}, { agent_id: "agent-1", bundle_ids: ["b1", "b2"] }),
        );

        fireEvent.click(screen.getAllByRole("button", { name: "Remove" })[0]);
        await waitFor(() =>
            expect(setAgentBundles).toHaveBeenLastCalledWith({}, { agent_id: "agent-1", bundle_ids: ["b2"] }),
        );
    });

    it("keeps the list it had when a save fails, and says why", async () => {
        setAgentBundles.mockRejectedValue(new Error("disk full"));
        render(() => <AgentBundlesTab agentId="agent-1" />);
        await ready(["Release Notes Writer"]);

        fireEvent.click(screen.getByRole("button", { name: "Remove" }));
        await waitFor(() => expect(screen.getByText(/disk full/)).toBeInTheDocument());
        expect(names()).toEqual(["Release Notes Writer"]);
    });

    it("names a listed bundle that was deleted, so it can be removed", async () => {
        getAgentBundles.mockResolvedValue({ bundle_ids: ["gone"] });
        render(() => <AgentBundlesTab agentId="agent-1" />);
        await waitFor(() => expect(names()).toEqual(["Deleted instruction set"]));
    });

    it("closes the modal it is hosted in, and before opening the instruction sets in Settings", async () => {
        const onClose = vi.fn();
        render(() => <AgentBundlesTab agentId="agent-1" onClose={onClose} />);
        fireEvent.click(await screen.findByText("Settings → Agents → Advanced → Instruction sets"));
        expect(onClose).toHaveBeenCalledTimes(1);
        expect(openInstructionSets).toHaveBeenCalledTimes(1);
        fireEvent.click(screen.getByRole("button", { name: "Close" }));
        expect(onClose).toHaveBeenCalledTimes(2);
    });

    it("has no Close button outside a modal", async () => {
        render(() => <AgentBundlesTab agentId="agent-1" />);
        await screen.findByText("Settings → Agents → Advanced → Instruction sets");
        expect(screen.queryByRole("button", { name: "Close" })).toBeNull();
    });

    it("links to the instruction sets in Settings for editing", async () => {
        render(() => <AgentBundlesTab agentId="agent-1" />);
        fireEvent.click(await screen.findByText("Settings → Agents → Advanced → Instruction sets"));
        expect(openInstructionSets).toHaveBeenCalledTimes(1);
    });

    describe("when the list was changed elsewhere while the panel was open", () => {
        const add = (id: string) => fireEvent.change(screen.getByTestId("bundle-list-editor-add"), { target: { value: id } });
        const press = (name: string, row: number) => fireEvent.click(screen.getAllByRole("button", { name })[row]);

        beforeEach(async () => {
            listBundles.mockResolvedValue([...BUNDLES, mkBundle({ id: "b3", name: "Security Checklist" })]);
            stored = ["b1", "b2"];
            render(() => <AgentBundlesTab agentId="agent-1" />);
            await ready(["Code Reviewer", "Release Notes Writer"]);
        });

        it("adding one keeps the one given elsewhere, and shows it", async () => {
            stored = ["b1"];
            add("b3");
            await waitFor(() => expect(stored).toEqual(["b1", "b3"]));
            await ready(["Code Reviewer", "Security Checklist"]);
        });

        it("removing one takes only that one away", async () => {
            stored = ["b3", "b1", "b2"];
            press("Remove", 0);
            await waitFor(() => expect(stored).toEqual(["b3", "b2"]));
        });

        it("moving one changes the order of those two only", async () => {
            stored = ["b1", "b3", "b2"];
            press("Move down", 0);
            await waitFor(() => expect(stored).toEqual(["b2", "b1", "b3"]));
        });

        it("doesn't give back one that was taken away", async () => {
            stored = ["b2"];
            press("Move up", 1);
            await waitFor(() => expect(setAgentBundles).toHaveBeenCalled());
            expect(stored).toEqual(["b2"]);
        });

        it("saves nothing when the list can't be read again, and says why", async () => {
            getAgentBundles.mockRejectedValue(new Error("timed out"));
            add("b3");
            await waitFor(() => expect(screen.getByText(/timed out/)).toBeTruthy());
            expect(setAgentBundles).not.toHaveBeenCalled();
            expect(names()).toEqual(["Code Reviewer", "Release Notes Writer"]);
        });
    });
});
