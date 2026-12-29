// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Reconnect on a Google sign-in made before Gmail had a client of its own, through the account's details.

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({ poll: vi.fn(), cancel: vi.fn(), clientGet: vi.fn(), start: vi.fn() }));
vi.mock("@/app/view/identity/identity-model", async (real) => ({
    ...(await real<typeof import("@/app/view/identity/identity-model")>()),
    loadAccounts: () => [],
    subscribeAccountChanges: () => () => {},
}));
vi.mock("@/app/store/rpc-api", () => ({
    RpcApi: {
        AccountOAuthPollCommand: rpc.poll,
        AccountOAuthCancelCommand: rpc.cancel,
        AccountOAuthClientGetCommand: rpc.clientGet,
        AccountOAuthStartCommand: rpc.start,
    },
}));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));

import type { Account } from "@/app/view/identity/identity-model";
import { forgetOfferedServices } from "./google-services";
import { OAuthAccountSection } from "./OAuthAccountSection";

const P = "https://www.googleapis.com/auth/";
const early = { available: true, open: true, clientId: "early.apps.googleusercontent.com" };

function account(scopes: string[]): Account {
    return {
        id: "g1",
        name: "google",
        provider: "google",
        kind: "oauth",
        display_name: "me@example.com",
        secret_ref: { backend: "keychain", service: "agentmux", account: "g1" },
        context: {
            email: "me@example.com",
            granted_scopes: ["openid", ...scopes.map((s) => P + s)],
            oauth_client: { mode: "builtin", client_id: "main.apps.googleusercontent.com" },
        },
        status: "needs_reauth",
        created_at: 0,
        updated_at: 0,
    } as unknown as Account;
}

const offer = (saved: boolean) =>
    rpc.clientGet.mockResolvedValue({ saved, hasSecret: saved, builtinAvailable: true, offeredServices: ["calendar", "drive", "gmail"], gmailEarly: early });

const reconnect = (scopes: string[]) => {
    render(() => <OAuthAccountSection account={account(scopes)} services={false} />);
    fireEvent.click(screen.getByRole("button", { name: "Reconnect" }));
};

const asked = async () => {
    await waitFor(() => expect(rpc.start).toHaveBeenCalledTimes(1));
    return rpc.start.mock.calls[0][1];
};

beforeEach(() => {
    forgetOfferedServices();
    vi.clearAllMocks();
    offer(false);
    rpc.start.mockResolvedValue({ error: "stopped here by the test" });
});
afterEach(cleanup);

describe("Reconnect on a Google sign-in made before Gmail had its own client", () => {
    it("reconnects it without the Gmail scopes, and says so", async () => {
        reconnect(["gmail.readonly", "drive.file"]);
        const start = await asked();
        expect(start.accountId).toBe("g1");
        expect(start.scopes).toEqual([P + "drive.file"]);
        expect(screen.getByText(/this reconnect doesn't ask for it/)).toBeTruthy();
    });

    it("connects Gmail as its own connection when it held nothing else", async () => {
        reconnect(["gmail.readonly"]);
        expect(await screen.findByText(/sign in again for me@example.com/)).toBeTruthy();
        expect(await screen.findByTestId("gmail-early-notice")).toBeTruthy();
        expect(rpc.start).not.toHaveBeenCalled();
        fireEvent.click(await screen.findByRole("button", { name: /^(Connect|Sign in)/ }));
        const start = await asked();
        expect(start.accountId).toBeUndefined();
        expect(start.loginHint).toBe("me@example.com");
        expect(start.scopes).toEqual([P + "gmail.readonly"]);
    });

    it("asks for all of it when the person saved a client of their own", async () => {
        offer(true);
        reconnect(["gmail.readonly", "drive.file"]);
        const start = await asked();
        expect(start.accountId).toBe("g1");
        expect(start.scopes).toEqual([P + "gmail.readonly", P + "drive.file"]);
        expect(screen.queryByText(/doesn't ask for it/)).toBeNull();
    });
});
