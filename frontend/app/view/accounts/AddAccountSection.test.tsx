// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** A cloud workspace can't connect GitHub: the add card offers neither the App nor a token there. */

import { cleanup, render, screen } from "@solidjs/testing-library";
import { afterEach, describe, expect, it, vi } from "vitest";

const accountSignInOffered = vi.hoisted(() => vi.fn(() => true));

vi.mock("@/app/store/server-caps", async (original) => ({ ...(await original<Record<string, unknown>>()), accountSignInOffered }));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: { GithubConnectionCommand: async () => ({}) } }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));

import type { IdentityViewModel } from "@/app/view/identity/identity-model";
import { SERVICE_CATALOG } from "./accounts-catalog";
import { AddAccountSection } from "./AddAccountSection";
import type { MuxBusController } from "./AgentMuxConnectPanel";

const model = {
    accountsByProvider: () => new Map(),
    formOpenAtom: () => false,
    editingAccountAtom: () => null,
    addPresetAtom: () => null,
    openAddFormFor: vi.fn(),
    cancelForm: vi.fn(),
} as unknown as IdentityViewModel;

const card = () => (
    <AddAccountSection tile={SERVICE_CATALOG.find((s) => s.id === "github")!} model={model} muxbus={{} as MuxBusController} onClose={() => {}} />
);

describe("AddAccountSection, GitHub", () => {
    afterEach(() => cleanup());

    it("offers both ways to connect where an account can be signed in", () => {
        accountSignInOffered.mockReturnValue(true);
        const { container } = render(card);
        expect(container.querySelectorAll(".accounts-chooser-mode")).toHaveLength(2);
        expect(screen.queryByText(/can't be connected from a cloud workspace/)).toBeNull();
    });

    it("says only that it can't be connected yet in a cloud workspace", () => {
        accountSignInOffered.mockReturnValue(false);
        const { container } = render(card);
        expect(screen.getByText(/GitHub can't be connected from a cloud workspace yet/)).toBeTruthy();
        expect(container.querySelectorAll("button:not(.accounts-add-header button)")).toHaveLength(0);
    });
});
