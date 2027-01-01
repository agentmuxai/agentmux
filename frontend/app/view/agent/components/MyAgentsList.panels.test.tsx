// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The My Agents tile and its panel. The tile is the grid item and owns the box; its panel is a
 * full-width row after the last tile of the tile's row, the New Agent panel's own look (AgentRowPanel),
 * holding the actions and every view they lead to. Where things land on screen is measured in
 * `MyAgentsList.layout.test.tsx`; this file pins the DOM contract and the open / close behaviour.
 */

import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";
import { cleanup, render, screen, within } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { MyAgentsList } from "./MyAgentsList";

vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListRecentSessionsCommand: vi.fn(), DeleteAgentDefinitionCommand: vi.fn() } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/element/ProviderLogo", () => ({ ProviderLogo: () => null }));

let RpcApi: typeof import("@/app/store/rpc-api").RpcApi;

beforeEach(async () => {
    vi.clearAllMocks();
    ({ RpcApi } = await import("@/app/store/rpc-api"));
});

afterEach(() => {
    cleanup();
});

const makeRow = (overrides: Partial<RecentSessionRow> = {}): RecentSessionRow => ({
    instance_id: "inst-1",
    instance_name: "Maks",
    definition_id: "def-claude",
    definition_name: "Claude Code",
    provider: "claude",
    working_directory: "/tmp/maks",
    identity_id: "id-work",
    identity_name: "Work",
    memory_id: "mem-notes",
    memory_name: "Notes",
    block_id_hint: "blk-1",
    preview: "fix the live-feed hover delay",
    node_count: 12,
    last_active_at: Date.now() - 60_000,
    has_snapshot: true,
    agent_created_at: Date.now() - 7_776_000_000,
    started_at: Date.now() - 3_600_000,
    model_vendor_base_url: "",
    session_id: "",
    snapshot_check_failed: false,
    agent_type: "",
    ...overrides,
});

const mount = async (rows: RecentSessionRow[] = [makeRow()], extra: Record<string, unknown> = {}) => {
    vi.mocked(RpcApi.ListRecentSessionsCommand).mockResolvedValue({ rows, degraded: [] } as never);
    render(() => <MyAgentsList onReattach={() => {}} {...extra} />);
    await screen.findAllByTestId("agent-my-agents-entry");
};

const tile = () => document.querySelector<HTMLElement>(".agent-recent-sessions-row")!;

describe("MyAgentsList — tile and panels", () => {
    it("keeps the chevron and the open button in the tile, as separate controls", async () => {
        await mount();
        const entry = screen.getByTestId("agent-my-agents-entry");
        const toggle = screen.getByTestId("agent-my-agents-menu-toggle");
        expect(tile().contains(entry)).toBe(true);
        expect(tile().contains(toggle)).toBe(true);
        expect(entry.contains(toggle)).toBe(false);
        expect(toggle.contains(entry)).toBe(false);
    });

    const panel = () => screen.queryByTestId("agent-row-panel");

    it("opens the actions panel in the list, right under the tile, and marks the tile expanded", async () => {
        await mount();
        expect(panel()).toBeNull();
        await userEvent.click(screen.getByTestId("agent-my-agents-menu-toggle"));
        const open = await screen.findByTestId("agent-row-panel");
        expect(open.dataset.view).toBe("actions");
        expect(tile().contains(open)).toBe(false);
        expect(open.parentElement).toBe(tile().parentElement);
        expect(tile().nextElementSibling).toBe(open);
        expect(open).toHaveClass("ui-card-detail");
        expect(tile()).toHaveClass("is-expanded");
        expect(screen.getByTestId("agent-my-agents-menu-toggle")).toHaveAttribute("aria-expanded", "true");
        expect(within(open).getAllByRole("button").map((b) => b.textContent?.trim())).toEqual(
            expect.arrayContaining(["Rename", "Duplicate", "View History", "Seat…", "Advanced", "Environment…", "Delete"]),
        );
    });

    it("closes on a second chevron click, on its close button and on Escape, not on an outside press", async () => {
        await mount();
        const toggle = screen.getByTestId("agent-my-agents-menu-toggle");
        await userEvent.click(toggle);
        await screen.findByTestId("agent-row-panel");
        await userEvent.click(toggle);
        expect(panel()).toBeNull();

        await userEvent.click(toggle);
        await screen.findByTestId("agent-row-panel");
        await userEvent.click(document.body);
        expect(panel()).not.toBeNull();

        await userEvent.click(screen.getByTestId("agent-row-panel-close"));
        expect(panel()).toBeNull();

        await userEvent.click(toggle);
        await screen.findByTestId("agent-row-panel");
        await userEvent.keyboard("{Escape}");
        expect(panel()).toBeNull();
    });

    it("Rename swaps the actions for a focused name input in the panel; Escape in it goes back to the actions, and Escape again closes", async () => {
        await mount([makeRow({ instance_name: "Maks" })]);
        await userEvent.click(screen.getByTestId("agent-my-agents-menu-toggle"));
        await userEvent.click(await screen.findByRole("button", { name: "Rename" }));
        expect(screen.queryByTestId("agent-row-actions")).toBeNull();
        const input = (await screen.findByTestId("agent-rename-input")) as HTMLInputElement;
        expect(screen.getByTestId("agent-row-panel").contains(input)).toBe(true);
        expect(input.value).toBe("Maks");
        expect(input).toHaveFocus();
        expect(tile()).toHaveClass("is-expanded");
        await userEvent.keyboard("{Escape}");
        expect(screen.queryByTestId("agent-rename-prompt")).toBeNull();
        expect(screen.getByTestId("agent-row-panel").dataset.view).toBe("actions");
        expect(tile()).toHaveClass("is-expanded");
        await userEvent.keyboard("{Escape}");
        expect(panel()).toBeNull();
        expect(tile()).not.toHaveClass("is-expanded");
    });

    it("Back returns a sub-view to the actions", async () => {
        await mount();
        await userEvent.click(screen.getByTestId("agent-my-agents-menu-toggle"));
        await userEvent.click(await screen.findByRole("button", { name: "Rename" }));
        await screen.findByTestId("agent-rename-input");
        await userEvent.click(screen.getByTestId("agent-row-panel-back"));
        expect(screen.getByTestId("agent-row-panel").dataset.view).toBe("actions");
        expect(screen.queryByTestId("agent-rename-input")).toBeNull();
    });

    it("Duplicate opens the naming step in the panel", async () => {
        await mount();
        await userEvent.click(screen.getByTestId("agent-my-agents-menu-toggle"));
        await userEvent.click(await screen.findByRole("button", { name: "Duplicate" }));
        const input = await screen.findByTestId("agent-fork-name-input");
        expect(screen.getByTestId("agent-row-panel").contains(input)).toBe(true);
        expect(screen.getByTestId("agent-fork-prompt")).toBeInTheDocument();
        expect(screen.getByTestId("agent-row-panel").dataset.view).toBe("fork-name");
    });

    it("Delete asks in the panel, not in a modal, and Cancel goes back to the actions", async () => {
        await mount();
        await userEvent.click(screen.getByTestId("agent-my-agents-menu-toggle"));
        await userEvent.click(await screen.findByTestId("agent-my-agents-delete"));
        const confirm = await screen.findByTestId("agent-delete-confirm");
        expect(screen.getByTestId("agent-row-panel").contains(confirm)).toBe(true);
        expect(screen.queryByRole("dialog")).toBeNull();
        await userEvent.click(within(confirm).getByRole("button", { name: "Cancel" }));
        expect(screen.getByTestId("agent-row-panel").dataset.view).toBe("actions");
        expect(RpcApi.DeleteAgentDefinitionCommand).not.toHaveBeenCalled();
    });

    it("expands one tile only, and puts the panel after it", async () => {
        await mount([
            makeRow({ instance_id: "a", definition_id: "def-a", instance_name: "Alpha" }),
            makeRow({ instance_id: "b", definition_id: "def-b", instance_name: "Beta" }),
        ]);
        const toggles = screen.getAllByTestId("agent-my-agents-menu-toggle");
        await userEvent.click(toggles[1]);
        await screen.findByTestId("agent-row-panel");
        expect(screen.getAllByTestId("agent-row-panel")).toHaveLength(1);
        const rows = [...document.querySelectorAll(".agent-recent-sessions-row")];
        expect(rows.map((r) => r.classList.contains("is-expanded"))).toEqual([false, true]);
        expect(rows[1].nextElementSibling).toBe(screen.getByTestId("agent-row-panel"));
        // Another tile's chevron moves the panel to it: the panels are alternatives.
        await userEvent.click(toggles[0]);
        expect(screen.getAllByTestId("agent-row-panel")).toHaveLength(1);
        expect(rows.map((r) => r.classList.contains("is-expanded"))).toEqual([true, false]);
    });

    it("marks an open agent's tile, not its button, as active", async () => {
        await mount([makeRow({ definition_id: "def-claude" })], {
            openDefinitions: () => new Map([["def-claude", "blk-1"]]),
        });
        expect(tile()).toHaveClass("agent-recent-sessions-row--active");
        expect(screen.getByTestId("agent-my-agents-entry")).not.toHaveClass("agent-recent-sessions-entry--active");
    });

    it("Open waits for the fresh read of where the agent is open, and offers Switch instead of starting a second one", async () => {
        const onReattach = vi.fn();
        let resolveOpen: (m: Map<string, string>) => void = () => {};
        await mount([makeRow({ definition_id: "def-claude" })], {
            onReattach,
            resolveOpenDefinitions: () => new Promise<Map<string, string>>((r) => (resolveOpen = r)),
        });
        await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
        await userEvent.click(await screen.findByTestId("agent-my-agents-open"));
        resolveOpen(new Map([["def-claude", "blk-other"]]));
        expect(await screen.findByTestId("agent-fork-switch")).toBeInTheDocument();
        expect(onReattach).not.toHaveBeenCalled();
    });

    it("starting a fork from the panel closes the panel", async () => {
        await mount([makeRow({ definition_id: "def-claude" })], {
            openDefinitions: () => new Map([["def-claude", "blk-other"]]),
            onFork: async () => {},
        });
        await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
        await userEvent.click(await screen.findByTestId("agent-fork-open-new"));
        const input = await screen.findByTestId("agent-fork-name-input");
        await userEvent.type(input, "{Enter}");
        await vi.waitFor(() => expect(screen.queryByTestId("agent-row-panel")).toBeNull());
    });

    it("changing view keeps the same panel element (no teardown and rebuild between views)", async () => {
        await mount();
        await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
        const first = await screen.findByTestId("agent-row-panel");
        await userEvent.click(within(first).getByRole("button", { name: /Rename/ }));
        expect(screen.getByTestId("agent-row-panel")).toBe(first);
        expect(first.dataset.view).toBe("rename");
        await userEvent.click(within(first).getByTestId("agent-row-panel-back"));
        expect(screen.getByTestId("agent-row-panel")).toBe(first);
        expect(first.dataset.view).toBe("actions");
    });

    it("says a signed-out agent needs a sign-in and Login opens (starts) it with its sign-in panel", async () => {
        const onAttach = vi.fn().mockResolvedValue(undefined);
        const onSwitchToExisting = vi.fn().mockResolvedValue({ ok: true });
        await mount([makeRow({ definition_id: "def-claude" })], {
            onAttach,
            onSwitchToExisting,
            openDefinitions: () => new Map(),
            resolveOpenDefinitions: async () => new Map(),
            runtimeOf: () => ({
                agent_id: "def-claude",
                state: "signed_out",
                desired: "running",
                name: "Maks",
                block_id: "blk-signed-out",
            }),
        });
        await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
        expect(await screen.findByTestId("agent-signed-out-note")).toHaveTextContent(
            "Maks is signed out and needs you to sign in again."
        );
        const login = screen.getByTestId("agent-login");
        expect(login).toHaveTextContent("Login");
        await userEvent.click(login);
        await vi.waitFor(() => expect(onAttach).toHaveBeenCalled());
        expect(onSwitchToExisting).not.toHaveBeenCalled();
    });

    it("brings the other window to the front before starting a signed-out agent's sign-in", async () => {
        const order: string[] = [];
        const onAttach = vi.fn(async () => {
            order.push("attach");
        });
        const onSwitchToExisting = vi.fn(async (blockId: string) => {
            order.push(`switch:${blockId}`);
            return { ok: true } as const;
        });
        await mount([makeRow({ definition_id: "def-claude" })], {
            onAttach,
            onSwitchToExisting,
            openDefinitions: () => new Map([["def-claude", "blk-other"]]),
            openLocations: () => new Map([["def-claude", { blockId: "blk-other", here: false, label: "open in another window" }]]),
            resolveOpenDefinitions: async () => new Map([["def-claude", "blk-other"]]),
            runtimeOf: () => ({
                agent_id: "def-claude",
                state: "signed_out",
                desired: "running",
                name: "Maks",
                block_id: "blk-other",
            }),
        });
        await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
        await userEvent.click(await screen.findByTestId("agent-login"));
        await vi.waitFor(() => expect(onAttach).toHaveBeenCalled());
        expect(onSwitchToExisting).toHaveBeenCalledWith("blk-other");
        expect(order).toEqual(["switch:blk-other", "attach"]);
        expect(panel()).toBeNull();
    });

    it("leaves focus on the revealed pane after the panel closes", async () => {
        const revealed = document.createElement("button");
        revealed.textContent = "revealed pane";
        document.body.append(revealed);
        const onSwitchToExisting = vi.fn(async () => {
            revealed.focus();
            return { ok: true } as const;
        });
        try {
            await mount([makeRow({ definition_id: "def-claude" })], {
                onSwitchToExisting,
                openDefinitions: () => new Map([["def-claude", "blk-other"]]),
                resolveOpenDefinitions: async () => new Map([["def-claude", "blk-other"]]),
                runtimeOf: () => ({ agent_id: "def-claude", state: "idle", desired: "running", name: "Maks" }),
            });
            await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
            const sw = await screen.findByTestId("agent-fork-switch");
            sw.focus();
            await userEvent.click(sw);
            await vi.waitFor(() => expect(screen.queryByTestId("agent-row-panel")).toBeNull());
            expect(document.activeElement).toBe(revealed);
            expect(screen.getByTestId("agent-my-agents-entry")).not.toBe(document.activeElement);
        } finally {
            revealed.remove();
        }
    });

    it("says in the panel when Switch could not find the pane, and offers Open here", async () => {
        const onSwitchToExisting = vi.fn().mockResolvedValue({
            ok: false,
            message: "Couldn't switch to its pane: it is no longer open.",
        });
        const onReattach = vi.fn();
        const reads = [new Map([["def-claude", "blk-other"]]), new Map<string, string>()];
        await mount([makeRow({ definition_id: "def-claude" })], {
            onReattach,
            onSwitchToExisting,
            // The panel opened with the pane open; by the click the fresh read no longer sees it.
            openDefinitions: () => new Map([["def-claude", "blk-other"]]),
            resolveOpenDefinitions: async () => reads.shift() ?? new Map(),
            // Working: Open here is not normally offered, but a failed Switch still offers it.
            runtimeOf: () => ({ agent_id: "def-claude", state: "working", desired: "running", name: "Maks" }),
        });
        await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
        await userEvent.click(await screen.findByTestId("agent-fork-switch"));
        expect(await screen.findByTestId("agent-switch-error")).toHaveTextContent(
            "Couldn't switch to its pane: it is no longer open."
        );
        // The panel stayed open and offers Open here beside the reason.
        expect(screen.getByTestId("agent-row-panel")).toBeInTheDocument();
        await userEvent.click(screen.getByTestId("agent-open-here"));
        expect(onReattach).toHaveBeenCalledTimes(1);
    });

    it("Switch to existing goes to the pane the agent is in when clicked, not where it was when the panel opened", async () => {
        const onSwitchToExisting = vi.fn();
        const reads = [new Map([["def-claude", "blk-old"]]), new Map([["def-claude", "blk-new"]])];
        await mount([makeRow({ definition_id: "def-claude" })], {
            onSwitchToExisting,
            openDefinitions: () => new Map([["def-claude", "blk-old"]]),
            resolveOpenDefinitions: async () => reads.shift() ?? new Map([["def-claude", "blk-new"]]),
        });
        await userEvent.click(screen.getByTestId("agent-my-agents-entry"));
        await userEvent.click(await screen.findByTestId("agent-fork-switch"));
        await vi.waitFor(() => expect(onSwitchToExisting).toHaveBeenCalledWith("blk-new"));
    });

    it("while a delete is on its way it cannot be confirmed again or dismissed", async () => {
        let finish: () => void = () => {};
        vi.mocked(RpcApi.DeleteAgentDefinitionCommand).mockReturnValue(new Promise<void>((r) => (finish = r)) as never);
        await mount();
        await userEvent.click(screen.getByTestId("agent-my-agents-menu-toggle"));
        await userEvent.click(await screen.findByTestId("agent-my-agents-delete"));
        const confirm = await screen.findByTestId("agent-delete-confirm");
        const yes = within(confirm).getByTestId("agent-delete-confirm-yes");
        await userEvent.click(yes);
        await userEvent.click(yes);
        expect(RpcApi.DeleteAgentDefinitionCommand).toHaveBeenCalledTimes(1);
        expect(within(confirm).getByRole("button", { name: "Cancel" })).toBeDisabled();
        await userEvent.click(screen.getByTestId("agent-row-panel-close"));
        expect(screen.getByTestId("agent-row-panel")).toBeInTheDocument();
        finish();
    });
});
