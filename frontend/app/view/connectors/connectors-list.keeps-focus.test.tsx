// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A tile's details take the keyboard when the person opens the tile, and at no other time. The list is rebuilt by every
// refresh of the accounts and of the cloud's delivery status (which the status bar asks for once a minute), and none of
// that may move the focus or scroll.
import { cleanup, fireEvent, render, waitFor } from "@solidjs/testing-library";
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
const reveal = vi.hoisted(() => ({ detail: vi.fn(), question: vi.fn() }));
vi.mock("@/app/element/ui/detail-reveal", () => ({ revealDetail: reveal.detail, revealQuestion: reveal.question }));

import { acceptMuxbusDelivery } from "@/app/store/muxbus-delivery";
import { refreshAccountCache } from "@/app/view/identity/identity-model";
import { ConnectorsList } from "./connectors-list";

function account(id: string, provider: string) {
    return {
        id,
        name: `${provider}-${id}`,
        provider,
        kind: "oauth",
        secret_ref: { backend: "keychain" },
        context: { email: "me@example.com" },
        assigned_agents: [],
        status: "valid",
        created_at: "2026-10-01T00:00:00Z",
        updated_at: "2026-10-01T00:00:00Z",
    };
}

beforeEach(() => {
    rpc.ListIdentityAccountsCommand.mockImplementation(async () => structuredClone([account("a1", "github"), account("a2", "aws")]));
    rpc.ListAllAgentIdentitiesCommand.mockResolvedValue([]);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([]);
    rpc.MuxBusStatusCommand.mockResolvedValue({ connected: true, valid: true, email: "cloud@example.com" });
    rpc.MuxBusCloudConfigCommand.mockResolvedValue({});
    rpc.GithubConnectionCommand.mockResolvedValue({});
    rpc.AccountOAuthClientGetCommand.mockResolvedValue({ saved: false, hasSecret: false, builtinAvailable: true, offeredServices: [] });
});
afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

/** Past the next frames, where the grid reveals and focuses. */
const frames = () => new Promise<void>((done) => requestAnimationFrame(() => requestAnimationFrame(() => done())));

/** The Connectors pane beside another pane with a field to type in and a thing that holds the focus without being one. */
async function mount() {
    render(() => (
        <>
            <div data-blockid="other">
                <textarea aria-label="composer" />
                <div aria-label="page" tabIndex={-1} />
            </div>
            <div data-blockid="conn">
                <ConnectorsList pane={{ blockId: "conn", meta: () => ({}), setMeta: () => {} } as never} />
            </div>
        </>
    ));
    await refreshAccountCache();
    await waitFor(() => expect(disclosure("github")).not.toBeNull());
}

const disclosure = (key: string) => document.querySelector<HTMLElement>(`[data-connector="${key}"] .connector-card-disclosure`);
const details = () => document.querySelector<HTMLElement>(".ui-card-detail");
const composer = () => document.querySelector<HTMLTextAreaElement>('[aria-label="composer"]')!;
const page = () => document.querySelector<HTMLElement>('[aria-label="page"]')!;
const filter = () => document.querySelector<HTMLInputElement>(".connectors-section input")!;

/** Opens a tile as a click does: the button takes the focus, then the details. */
async function open(key: string) {
    disclosure(key)!.focus();
    fireEvent.click(disclosure(key)!);
    await waitFor(() => expect(document.activeElement).toBe(details()));
}

let since = 1;
/** What the status bar's minute poll brings: the same delivery status, as a new object. */
const statusPoll = async () => {
    acceptMuxbusDelivery({ state: "connected", since_ms: since++ });
    await frames();
};
const accountsRefresh = async () => {
    await refreshAccountCache();
    await frames();
};

describe("a tile's details and the keyboard", () => {
    it("take the focus when the person opens the tile", async () => {
        await mount();
        await open("github");
    });

    for (const [name, refresh] of [
        ["a status poll", statusPoll],
        ["an accounts refresh", accountsRefresh],
    ] as const) {
        it(`${name} leaves the caret in another pane's field, and scrolls nothing`, async () => {
            await mount();
            await open("github");
            composer().focus();
            reveal.detail.mockClear();
            await refresh();
            expect(document.activeElement).toBe(composer());
            expect(reveal.detail).not.toHaveBeenCalled();
        });

        it(`${name} leaves the focus on whatever else holds it`, async () => {
            await mount();
            await open("github");
            page().focus();
            await refresh();
            expect(document.activeElement).toBe(page());
        });
    }

    it("a filter that hides the open tile and shows it again moves no focus", async () => {
        await mount();
        await open("github");
        filter().focus();
        fireEvent.input(filter(), { target: { value: "aws" } });
        await frames();
        // The other connected tile keeps the group on screen, with its grid.
        expect(disclosure("aws")).not.toBeNull();
        expect(details()).toBeNull();
        page().focus();
        fireEvent.input(filter(), { target: { value: "" } });
        await frames();
        expect(details()).not.toBeNull();
        expect(document.activeElement).toBe(page());
    });

    it("take the focus on open although the pane has just put the caret in its filter", async () => {
        await mount();
        // Clicking a card selects the pane, and a selected pane with no caret gives it to its filter.
        fireEvent.click(disclosure("github")!);
        filter().focus();
        await waitFor(() => expect(document.activeElement).toBe(details()));
    });

    it("a tile opened while the caret is in another pane's text field leaves it there", async () => {
        await mount();
        composer().focus();
        // As an agent's click on the card does: the click, with no focus of its own.
        fireEvent.click(disclosure("github")!);
        await frames();
        expect(details()).not.toBeNull();
        expect(document.activeElement).toBe(composer());
    });
});
