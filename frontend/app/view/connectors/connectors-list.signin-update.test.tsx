// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The account list is refreshed whenever any account changes, and each refresh builds new objects. An account's open
// details stay mounted through it, so a sign-in running there goes on, and what changed shows in place.
import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { onCleanup } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    ListIdentityAccountsCommand: vi.fn(),
    ListAllAgentIdentitiesCommand: vi.fn(),
    ListAgentDefinitionsCommand: vi.fn(),
    MuxBusStatusCommand: vi.fn(),
    MuxBusCloudConfigCommand: vi.fn(),
    GithubConnectionCommand: vi.fn(),
    AccountOAuthClientGetCommand: vi.fn(),
    AccountOAuthStartCommand: vi.fn(),
    AccountOAuthPollCommand: vi.fn(),
    AccountOAuthCancelCommand: vi.fn(),
}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/view/identity/bind-to-agent-menu", () => ({ buildAccountRowMenu: vi.fn(() => []) }));
// A CLI's sign-in cancels its login when it unmounts, so what is counted is how often that happens.
const cli = vi.hoisted(() => ({ mounted: 0, unmounted: 0 }));
vi.mock("@/app/view/accounts/ProviderLoginPanel", () => ({
    ProviderLoginPanel: () => {
        cli.mounted++;
        onCleanup(() => cli.unmounted++);
        return <div data-testid="cli-sign-in" />;
    },
}));

import { SERVICES } from "@/app/view/accounts/google-services";
import { refreshAccountCache } from "@/app/view/identity/identity-model";
import { ConnectorsList } from "./connectors-list";

function account(id: string, provider: string, extra: Record<string, unknown> = {}) {
    return {
        id,
        name: `${provider}-${id}`,
        provider,
        kind: "oauth",
        secret_ref: { backend: "keychain" },
        context: { email: "me@example.com" },
        assigned_agents: [],
        status: "needs_reauth",
        created_at: "2026-10-01T00:00:00Z",
        updated_at: "2026-10-01T00:00:00Z",
        ...extra,
    };
}

/** A Google account with Gmail on. */
const GMAIL = { email: "me@example.com", granted_scopes: SERVICES.find((x) => x.service === "gmail")!.readScopes };

/** What srv answers now; every answer is a fresh copy, as over the wire. */
let rows: ReturnType<typeof account>[] = [];

beforeEach(() => {
    cli.mounted = 0;
    cli.unmounted = 0;
    rpc.ListIdentityAccountsCommand.mockImplementation(async () => structuredClone(rows));
    rpc.ListAllAgentIdentitiesCommand.mockResolvedValue([]);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([]);
    rpc.MuxBusStatusCommand.mockResolvedValue({ connected: true, valid: true, email: "cloud@example.com" });
    rpc.MuxBusCloudConfigCommand.mockResolvedValue({});
    rpc.GithubConnectionCommand.mockResolvedValue({});
    rpc.AccountOAuthClientGetCommand.mockResolvedValue({ saved: false, hasSecret: false, builtinAvailable: true, offeredServices: ["gmail", "calendar", "drive"] });
    rpc.AccountOAuthStartCommand.mockResolvedValue({ sessionId: "s1", status: { status: "pending" } });
    rpc.AccountOAuthPollCommand.mockResolvedValue({ status: "pending" });
    rpc.AccountOAuthCancelCommand.mockResolvedValue({});
});
afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

const panel = () => document.querySelector<HTMLElement>(".identity-account-panel");

/** The Connectors pane with a connector's one account open in its details. */
async function openDetails(connector: string) {
    render(() => <ConnectorsList pane={{ blockId: "conn", meta: () => ({}), setMeta: () => {} } as never} />);
    await refreshAccountCache();
    const disclosure = () => document.querySelector<HTMLElement>(`[data-connector="${connector}"] .connector-card-disclosure`);
    await waitFor(() => expect(disclosure()).not.toBeNull());
    // One account: its details open with the connector. Google's lines keep Details closed until pressed.
    fireEvent.click(disclosure()!);
    if (connector === "google") fireEvent.click(await screen.findByRole("button", { name: "Details" }));
    await waitFor(() => expect(panel()).not.toBeNull());
}

/** The Reconnect button in the open details (the card above has its own). */
const reconnect = () =>
    [...panel()!.querySelectorAll("button")].find((b) => b.textContent?.trim() === "Reconnect") as HTMLButtonElement;

describe("an account update while an account's details are open", () => {
    it("leaves a service sign-in running", async () => {
        rows = [account("g1", "google", { context: GMAIL })];
        await openDetails("google");
        fireEvent.click(reconnect());
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        const before = panel();

        await refreshAccountCache();

        expect(rpc.AccountOAuthCancelCommand).not.toHaveBeenCalled();
        expect(panel()).toBe(before);
        expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1);
    });

    it("leaves a CLI's sign-in running", async () => {
        rows = [account("c1", "claude", { secret_ref: { backend: "oauth_config_dir" } })];
        await openDetails("anthropic");
        fireEvent.click(reconnect());
        await waitFor(() => expect(screen.queryByTestId("cli-sign-in")).not.toBeNull());

        await refreshAccountCache();

        expect(cli.unmounted).toBe(0);
        expect(cli.mounted).toBe(1);
    });

    it("shows what changed in place", async () => {
        rows = [account("g1", "google", { status: "valid", context: GMAIL })];
        await openDetails("google");
        const before = panel();
        expect(before!.textContent).not.toContain("Renamed");

        rows = [account("g1", "google", { status: "valid", display_name: "Renamed", context: { ...GMAIL, description: "a note" } })];
        await refreshAccountCache();

        expect(panel()).toBe(before);
        expect(before!.querySelector(".identity-detail-subname")?.textContent).toBe("Renamed");
        expect(before!.textContent).toContain("a note");
    });
});
