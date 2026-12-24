// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What the delete question of a Google account says it takes along: who loses Gmail, Calendar or Drive, and the
 *  record of what agents did with the account. */

import { cleanup, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const h = vi.hoisted(() => ({ relay: vi.fn(), desktop: true }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { ListAllAgentIdentitiesCommand: async () => [] } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/util/app-api", () => ({ getApi: () => (h.desktop ? { approvals: { google: h.relay } } : {}) }));
vi.mock("@/app/view/agent/components/AgentPicker", () => ({ useAgentDefinitions: () => [() => []] }));
vi.mock("./bind-to-agent-menu", () => ({ buildAccountRowMenu: vi.fn() }));

import { DeleteAccountPanel } from "./identity-accounts-tab";
import type { Account, IdentityViewModel } from "./identity-model";

function mount(provider: string) {
    const account = {
        id: "a1",
        name: "work",
        provider,
        kind: "oauth",
        secret_ref: { backend: "keychain" },
        context: { email: "me@example.com" },
        assigned_agents: [],
        status: "valid",
        created_at: "0",
        updated_at: "0",
    } as unknown as Account;
    const model = {
        accountsAtom: () => [account],
        formOpenAtom: () => false,
        editingAccountAtom: () => null,
        confirmDelete: vi.fn(),
        cancelDelete: vi.fn(),
    };
    return render(() => <DeleteAccountPanel model={model as unknown as IdentityViewModel} account={account} />);
}

const question = () => document.querySelector(".identity-delete-confirm")!.textContent;

beforeEach(() => {
    h.desktop = true;
    h.relay.mockReset();
});
afterEach(cleanup);

describe("deleting a Google account", () => {
    it("names the agents that were given its services, with no sign-in link, and says the record goes", async () => {
        h.relay.mockResolvedValue({
            agents: [
                { agentId: "g1", name: "Ada", levels: { gmail: "write", drive: "read" } },
                { agentId: "g2", name: "Bo", levels: {} },
            ],
            calls: [{ at: 1, agent_id: "g1", agent_name: "Ada", service: "gmail", action: "list", ids: "", outcome: "ok" }],
            services: [],
        });
        mount("google");
        await waitFor(() => expect(question()).toContain("Ada (Drive, Gmail)"));
        expect(question()).not.toContain("Bo");
        expect(question()).toContain("record of what agents did with it is deleted");
        expect(h.relay).toHaveBeenCalledWith("account", { account_id: "a1" });
    });

    it("adds nothing when no agent holds a service and there is no record", async () => {
        h.relay.mockResolvedValue({ agents: [], calls: [], services: [] });
        mount("google");
        await waitFor(() => expect(question()).not.toContain("Any agent given"));
        expect(question()).not.toContain("record of what agents did");
    });

    it("says it in general where the grants can't be asked for", () => {
        h.desktop = false;
        mount("google");
        expect(screen.getByText(/Any agent given Gmail, Calendar or Drive with it loses that access/)).toBeTruthy();
        expect(question()).toContain("record of what agents did with it is deleted");
    });

    it("asks nothing about Google for another provider", () => {
        mount("github");
        expect(question()).not.toContain("Gmail");
        expect(h.relay).not.toHaveBeenCalled();
    });
});
