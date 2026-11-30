// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// A link's Connectors card (SPEC_DEEP_LINK_FOCUS_2026_11_30.md step 6, F9): marked as a link's place and holding the
// pane's focus against the filter; a person's open opens its details, an agent's moves no focus.
import { cleanup, render, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    ListIdentityAccountsCommand: vi.fn(),
    ListAllAgentIdentitiesCommand: vi.fn(),
    ListAgentDefinitionsCommand: vi.fn(),
    UnlinkAgentIdentityCommand: vi.fn(),
    DeleteIdentityAccountCommand: vi.fn(),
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
const menu = vi.hoisted(() => ({ build: vi.fn(), show: vi.fn() }));
vi.mock("@/app/view/identity/bind-to-agent-menu", () => ({ buildAccountRowMenu: menu.build }));
vi.mock("@/app/element/ui/open-menu-at", async (original) => ({
    ...(await original<typeof import("@/app/element/ui/open-menu-at")>()),
    openMenuAt: menu.show,
}));

import { SERVICES } from "@/app/view/accounts/google-services";
import { refreshAccountCache } from "@/app/view/identity/identity-model";
import { ConnectorsList } from "./connectors-list";

function account(id: string, provider: string, email: string, extra: Record<string, unknown> = {}) {
    return {
        id,
        name: `${provider}-${id}`,
        provider,
        kind: "oauth",
        secret_ref: { backend: "oauth_config_dir" },
        context: { email },
        assigned_agents: [],
        status: "valid",
        created_at: "2026-10-01T00:00:00Z",
        updated_at: "2026-10-01T00:00:00Z",
        ...extra,
    };
}

/** A Google account that has Gmail on, as srv records it: the scopes its token was granted. */
const GOOGLE = account("g1", "google", "me@example.com", {
    context: { email: "me@example.com", granted_scopes: SERVICES.find((x) => x.service === "gmail")!.readScopes },
});

const ACCOUNTS = [
    account("a1", "github", "octo@example.com", { kind: "pat", status: "expired" }),
    account("a2", "claude", "me@example.com"),
    account("a3", "aws", "ops@example.com", { kind: "role", status: "invalid" }),
];

beforeEach(() => {
    rpc.ListIdentityAccountsCommand.mockResolvedValue(ACCOUNTS);
    rpc.ListAllAgentIdentitiesCommand.mockResolvedValue([
        { agent_id: "ag1", account_id: "a2" },
        { agent_id: "ag2", account_id: "a2" },
    ]);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([]);
    rpc.MuxBusStatusCommand.mockResolvedValue({ connected: true, valid: true, email: "cloud@example.com" });
    rpc.MuxBusCloudConfigCommand.mockResolvedValue({});
    rpc.GithubConnectionCommand.mockResolvedValue({});
    rpc.AccountOAuthClientGetCommand.mockResolvedValue({ saved: false, hasSecret: false, builtinAvailable: true, offeredServices: ["gmail", "calendar", "drive"] });
    // A sign-in that stops at once: what is asked of Google is what the test reads.
    rpc.AccountOAuthStartCommand.mockResolvedValue({ error: "stopped by the test" });
    menu.build.mockReturnValue([]);
});
afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

import { claimPaneFocus, focusClaimedAway, focusHeldPlace, onClaimEnded } from "@/util/link-focus";

/** A Connectors pane in a block, its meta holding the card a link asked for. */
function mountLinked(meta: Record<string, unknown>) {
    const [m, setM] = createSignal<Record<string, unknown>>(meta);
    const pane = {
        blockId: "conn",
        meta: () => m(),
        setMeta: (patch: Record<string, unknown>) => setM({ ...m(), ...patch }),
    };
    render(() => (
        <div data-blockid="conn">
            <input id="conn-dummy-focus" />
            <ConnectorsList pane={pane as never} />
        </div>
    ));
    const card = () => document.querySelector<HTMLElement>('[data-connector="github"]');
    const filter = () => document.querySelector<HTMLInputElement>(".ui-card-section-filter input, input.ui-card-section-filter")!;
    return { meta: m, card, filter };
}

describe("a link's Connectors card (step 6)", () => {
    it("on a person's open: marks the card, opens its details, and the pane's focus goes there, not to the filter", async () => {
        const { meta, card, filter } = mountLinked({ "connectors:card": "github", "deeplink:focus": true });
        await waitFor(() => expect(card()?.classList.contains("deeplink-place-mark")).toBe(true));
        expect(meta()["connectors:card"]).toBeNull();
        expect(document.querySelector(".ui-card-detail")).not.toBeNull();
        expect(focusClaimedAway(filter())).toBe(true);
        expect(focusHeldPlace("conn")).toBe(true);
        expect(document.activeElement).toBe(document.querySelector(".ui-card-detail"));
        document.dispatchEvent(new KeyboardEvent("keydown"));
    });

    it("on an agent's open: marks the card, leaves its details closed, and moves no focus", async () => {
        const before = document.activeElement;
        const { card } = mountLinked({ "connectors:card": "github" });
        await waitFor(() => expect(card()?.classList.contains("deeplink-place-mark")).toBe(true));
        expect(document.querySelector(".ui-card-detail")).toBeNull();
        expect(document.activeElement).toBe(before);
        // Selecting the pane in the mark's time focuses the card.
        expect(focusHeldPlace("conn")).toBe(true);
        expect(document.activeElement).toBe(card());
        document.dispatchEvent(new KeyboardEvent("keydown"));
    });

    it("leaves the pane as it is for a key no card has", async () => {
        const { meta } = mountLinked({ "connectors:card": "nowhere" });
        await waitFor(() => expect(meta()["connectors:card"]).toBeNull());
        expect(document.querySelector(".deeplink-place-mark")).toBeNull();
        expect(focusHeldPlace("conn")).toBe(false);
    });

    it("on a person's open of a key no card has, the filter takes the caret once the list has looked (F5)", async () => {
        onClaimEnded((id) => document.querySelector<HTMLInputElement>(`[data-blockid="${id}"] [data-pane-focus]`)?.focus());
        try {
            // The pane a person's click opens is selected: while the claim waits, its focus is on the pane itself.
            claimPaneFocus("conn");
            const { meta, filter } = mountLinked({ "connectors:card": "nowhere", "deeplink:focus": true });
            focusHeldPlace("conn");
            expect(document.activeElement?.id).toBe("conn-dummy-focus");
            await waitFor(() => expect(meta()["connectors:card"]).toBeNull());
            await waitFor(() => expect(document.activeElement).toBe(filter()));
            expect(document.querySelector(".deeplink-place-mark")).toBeNull();
        } finally {
            onClaimEnded(() => {});
        }
    });
});
