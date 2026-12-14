// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent of the My Agents list on a harness AgentMux no longer offers keeps its row, with an Unavailable tag and the
 * one sentence that says why; an agent on an offered harness shows neither.
 */

import { cleanup, render, screen } from "@solidjs/testing-library";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { RecentSessionRow } from "@/types/rpc/RecentSessionRow";

const listRecent = vi.fn();
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: { ListRecentSessionsCommand: (...args: unknown[]) => listRecent(...args) },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/element/ProviderLogo", () => ({ ProviderLogo: () => null }));

vi.mock("./AgentSeatPanel", () => ({
    AgentSeatPanel: (p: { agentName: string; onClose?: () => void }) => (
        <div data-testid="seat-editor">
            {p.agentName}
            <button data-testid="seat-editor-close" onClick={() => p.onClose?.()} />
        </div>
    ),
}));
vi.mock("./AgentBundlesTab", () => ({ AgentBundlesTab: () => <div data-testid="bundles-editor" /> }));
vi.mock("./AgentEnvPanel", () => ({ AgentEnvPanel: () => <div data-testid="env-editor" /> }));

import { MyAgentsList } from "./MyAgentsList";

const row = (overrides: Partial<RecentSessionRow> = {}): RecentSessionRow => ({
    instance_id: "inst-1",
    instance_name: "AgentX",
    definition_id: "uid-x",
    definition_name: "AgentX",
    provider: "claude",
    working_directory: "/tmp/x",
    identity_id: "id-work",
    identity_name: "Work",
    memory_id: "",
    memory_name: "",
    block_id_hint: "",
    preview: "",
    node_count: 0,
    last_active_at: 0,
    has_snapshot: false,
    agent_created_at: 0,
    started_at: 0,
    model_vendor_base_url: "",
    session_id: "",
    snapshot_check_failed: false,
    agent_type: "host",
    ...overrides,
});

describe("MyAgentsList — an agent on a harness AgentMux no longer offers", () => {
    beforeEach(() => listRecent.mockReset());
    afterEach(() => cleanup());

    it("keeps its row, tagged Unavailable, with the sentence under the name", async () => {
        listRecent.mockResolvedValue({ rows: [row({ provider: "antigravity", instance_name: "ag-test" })], degraded: [] });
        render(() => <MyAgentsList onReattach={() => {}} />);
        await screen.findByText("ag-test");
        expect(screen.getByText("Unavailable")).toBeTruthy();
        expect(screen.getByTestId("agent-my-agents-unavailable-why").textContent).toMatch(/Google's own.*Antigravity CLI.*another harness/);
    });

    it("shows neither for an agent on an offered harness", async () => {
        listRecent.mockResolvedValue({ rows: [row()], degraded: [] });
        render(() => <MyAgentsList onReattach={() => {}} />);
        await screen.findByText("AgentX");
        expect(screen.queryByText("Unavailable")).toBeNull();
        expect(screen.queryByTestId("agent-my-agents-unavailable-why")).toBeNull();
    });
});
