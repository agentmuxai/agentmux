// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Google tile: one tile with a row per service and a line per account, and what its first click does
// (docs/specs/SPEC_CONNECTORS_ONE_TILE_PER_VENDOR_2026_12_27.md §2, §3, §6).

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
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
const copied = vi.hoisted(() => vi.fn());
vi.mock("@/util/clipboard", () => ({ writeText: copied }));
const openVault = vi.hoisted(() => vi.fn());
vi.mock("@/app/view/vault/open-vault", () => ({ openVault }));

import { SERVICES, forgetOfferedServices, type GoogleService } from "@/app/view/accounts/google-services";
import { refreshAccountCache } from "@/app/view/identity/identity-model";
import { ConnectorsList } from "./connectors-list";

function account(id: string, provider: string, email: string, extra: Record<string, unknown> = {}) {
    return {
        id,
        name: `${provider}-${id}`,
        provider,
        kind: "oauth",
        secret_ref: { backend: provider === "google" ? "keychain" : "oauth_config_dir" },
        context: { email },
        assigned_agents: [],
        status: "valid",
        created_at: "2026-10-01T00:00:00Z",
        updated_at: "2026-10-01T00:00:00Z",
        ...extra,
    };
}

const scopes = (on: GoogleService[]) => SERVICES.filter((x) => on.includes(x.service)).flatMap((x) => x.readScopes);
const google = (id: string, email: string, on: GoogleService[]) =>
    account(id, "google", email, { context: { email, granted_scopes: scopes(on) } });

const ME = google("g1", "me@example.com", ["gmail", "drive"]);
const WORK = google("g2", "work@example.com", ["drive"]);
const AGY = account("a1", "agy", "gem@example.com");

beforeEach(() => {
    forgetOfferedServices();
    rpc.ListIdentityAccountsCommand.mockResolvedValue([ME, WORK, AGY]);
    rpc.ListAllAgentIdentitiesCommand.mockResolvedValue([]);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([]);
    rpc.MuxBusStatusCommand.mockResolvedValue({ connected: false, valid: false });
    rpc.MuxBusCloudConfigCommand.mockResolvedValue({});
    rpc.GithubConnectionCommand.mockResolvedValue({});
    rpc.AccountOAuthClientGetCommand.mockResolvedValue({
        saved: false,
        hasSecret: false,
        builtinAvailable: true,
        offeredServices: ["gmail", "calendar", "drive"],
    });
    // A sign-in that stops at once: what is asked of Google is what the test reads.
    rpc.AccountOAuthStartCommand.mockResolvedValue({ error: "stopped by the test" });
});
afterEach(() => {
    cleanup();
    vi.clearAllMocks();
});

const tile = () => document.querySelector<HTMLElement>('[data-connector="google"]')!;
const row = (name: string) => document.querySelector<HTMLElement>(`[data-google-row="${name}"]`)!;
const rowState = (name: string) => row(name).querySelector(".google-row-state")!.textContent;
const accountLines = (within_: ParentNode) =>
    [...within_.querySelectorAll<HTMLElement>(":scope .google-account-line .google-account-name")].map(
        (n) => n.textContent
    );

async function openTile() {
    render(() => <ConnectorsList />);
    await refreshAccountCache();
    await waitFor(() => expect(tile()?.querySelector(".connector-card-disclosure")).toBeTruthy());
    fireEvent.click(tile().querySelector<HTMLElement>(".connector-card-disclosure")!);
    return screen.findByRole("region", { name: "Google details" });
}

describe("the open Google tile", () => {
    it("has one row per service, in order, each saying which accounts have it on", async () => {
        const region = await openTile();
        expect([...region.querySelectorAll("[data-google-row]")].map((r) => r.getAttribute("data-google-row"))).toEqual(
            ["gmail", "calendar", "drive", "gemini", "vertex"]
        );
        expect(rowState("gmail")).toBe("On for me@example.com");
        expect(rowState("calendar")).toBe("Off");
        expect(rowState("drive")).toBe("On for me@example.com, work@example.com");
        expect(rowState("gemini")).toBe("Signed in: gem@example.com · or a Vault API key");
        expect(rowState("vertex")).toBe("Billed to your Google Cloud project");
        for (const name of ["Manage Gmail", "Turn on Calendar", "Manage Drive", "Manage Gemini", "Set up Vertex AI"]) {
            expect(within(region).getByRole("button", { name })).toBeTruthy();
        }
    });

    it("lists each Google sign-in once, with Details closed and Edit and Delete beside it, and the Gemini one in its row only", async () => {
        const region = await openTile();
        const accounts = region.querySelector<HTMLElement>(".google-accounts")!;
        expect(accountLines(accounts)).toEqual(["me@example.com", "work@example.com"]);
        const line = accounts.querySelector<HTMLElement>(".google-account")!;
        expect(within(line).getByRole("button", { name: "Details" }).getAttribute("aria-expanded")).toBe("false");
        expect(within(line).getByRole("button", { name: "Edit" })).toBeTruthy();
        expect(within(line).getByRole("button", { name: "Delete account…" })).toBeTruthy();
        expect(line.textContent).not.toContain("Provider");
        fireEvent.click(within(line).getByRole("button", { name: "Details" }));
        await waitFor(() => expect(line.textContent).toContain("Provider"));
        fireEvent.click(within(line).getByRole("button", { name: "Details" }));
        await waitFor(() => expect(line.textContent).not.toContain("Provider"));
        fireEvent.click(within(region).getByRole("button", { name: "Manage Gemini" }));
        await waitFor(() => expect(accountLines(row("gemini"))).toEqual(["gem@example.com"]));
    });

    it("asks before deleting, in a panel under the account's line", async () => {
        const region = await openTile();
        const line = region.querySelector<HTMLElement>(".google-accounts .google-account")!;
        fireEvent.click(within(line).getByRole("button", { name: "Delete account…" }));
        const asked = await within(line).findByRole("group", { name: "Delete me@example.com?" });
        expect(asked.classList.contains("ui-confirm-panel")).toBe(true);
    });

    it("with several accounts, Turn on opens the row to pick one and starts nothing", async () => {
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Turn on Calendar" }));
        await waitFor(() => expect(row("calendar").textContent).toContain("work@example.com"));
        expect(row("calendar").textContent).toContain("me@example.com");
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });

    it("with one account, Turn on goes straight to Google, once, for that service and account", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([ME]);
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Turn on Calendar" }));
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        const request = rpc.AccountOAuthStartCommand.mock.calls[0][1];
        expect(request.accountId).toBe("g1");
        expect(request.scopes).toEqual(
            expect.arrayContaining(SERVICES.find((x) => x.service === "calendar")!.readScopes)
        );
    });

    it("shows no variable name, and copies a key's line without showing it", async () => {
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Manage Gemini" }));
        fireEvent.click(within(region).getByRole("button", { name: "Set up Vertex AI" }));
        expect(region.textContent).not.toMatch(/GEMINI_API_KEY|AGY_|vault:/);
        fireEvent.click(within(row("vertex")).getByRole("button", { name: "Copy the line for My Agents" }));
        await waitFor(() => expect(copied).toHaveBeenCalledWith("AGY_VERTEX_CREDENTIALS_ENTRY=<entry id>"));
        fireEvent.click(within(row("gemini")).getByRole("button", { name: "Open Vault" }));
        expect(openVault).toHaveBeenCalled();
    });
});

describe("GitHub's tile", () => {
    it("keeps Copilot's sign-ins in their own group", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([
            account("h1", "github", "octo@example.com", { kind: "pat" }),
            account("c1", "copilot", "pilot@example.com"),
        ]);
        render(() => <ConnectorsList />);
        await refreshAccountCache();
        await waitFor(() =>
            expect(document.querySelector('[data-connector="github"] .connector-card-disclosure')).toBeTruthy()
        );
        fireEvent.click(document.querySelector<HTMLElement>('[data-connector="github"] .connector-card-disclosure')!);
        const region = await screen.findByRole("region", { name: "GitHub details" });
        const groups = [...region.querySelectorAll(".connector-accounts")];
        expect(groups.map((g) => g.getAttribute("aria-label"))).toEqual(["GitHub accounts", "Copilot accounts"]);
        expect(groups[0].textContent).toContain("octo@example.com");
        expect(groups[1].textContent).toContain("pilot@example.com");
        expect(groups[0].textContent).not.toContain("pilot@example.com");
    });
});

describe("a Google tile with nothing connected", () => {
    beforeEach(() => rpc.ListIdentityAccountsCommand.mockResolvedValue([]));

    async function connect() {
        render(() => <ConnectorsList />);
        await refreshAccountCache();
        fireEvent.click(await screen.findByRole("button", { name: "Connect Google" }));
        return screen.findByRole("group", { name: "Connect Google" });
    }

    it("asks which service first, and starts nothing by itself", async () => {
        const panel = await connect();
        for (const name of [/^Gmail/, /^Calendar/, /^Drive/, /^Antigravity/, /^Gemini API key or Vertex/]) {
            expect(within(panel).getByRole("button", { name })).toBeTruthy();
        }
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });

    it("starts that service's sign-in as soon as it is picked, once, for a new account", async () => {
        const panel = await connect();
        fireEvent.click(within(panel).getByRole("button", { name: /^Calendar/ }));
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        const request = rpc.AccountOAuthStartCommand.mock.calls[0][1];
        expect(request.accountId).toBeUndefined();
        expect(request.scopes).toEqual(SERVICES.find((x) => x.service === "calendar")!.readScopes);
    });

    it("becomes that service's panel: its name, and the sign-in with no other choice beside it", async () => {
        const panel = await connect();
        fireEvent.click(within(panel).getByRole("button", { name: /^Calendar/ }));
        await waitFor(() => expect(panel.getAttribute("aria-label")).toBe("Connect Calendar"));
        expect(within(panel).queryByRole("button", { name: /^Drive/ })).toBeNull();
        expect(within(panel).queryByRole("button", { name: /^Antigravity/ })).toBeNull();
    });

    it("waits for a press for Gmail while it is early access", async () => {
        rpc.AccountOAuthClientGetCommand.mockResolvedValue({
            saved: false,
            hasSecret: false,
            builtinAvailable: true,
            offeredServices: ["gmail"],
            gmailEarly: { available: true, open: true, clientId: "early" },
        });
        const panel = await connect();
        fireEvent.click(within(panel).getByRole("button", { name: /^Gmail/ }));
        await within(panel).findByRole("button", { name: "Connect Google" });
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });

    it("says a service this build doesn't offer yet, with no sign-in to start", async () => {
        rpc.AccountOAuthClientGetCommand.mockResolvedValue({
            saved: false,
            hasSecret: false,
            builtinAvailable: true,
            offeredServices: ["drive"],
        });
        const panel = await connect();
        fireEvent.click(within(panel).getByRole("button", { name: /^Calendar/ }));
        expect(await within(panel).findByText("Calendar isn't available in this version of AgentMux yet.")).toBeTruthy();
        expect(within(panel).queryByRole("button", { name: "Connect Google" })).toBeNull();
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });

    it("says how Antigravity and the keys are set up, with no sign-in to start", async () => {
        const panel = await connect();
        fireEvent.click(within(panel).getByRole("button", { name: /^Antigravity/ }));
        expect(panel.textContent).toContain("sign in there");
        fireEvent.click(within(panel).getByRole("button", { name: /^Gemini API key or Vertex/ }));
        expect(within(panel).getAllByRole("button", { name: "Copy the line for My Agents" })).toHaveLength(2);
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });
});

describe("a link to a Google card", () => {
    it.each(["gmail", "calendar", "drive", "gemini", "vertex"])("opens the tile with the %s row open", async (name) => {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({
            "connectors:card": name,
            "deeplink:focus": true,
        });
        const pane = { blockId: "conn", meta, setMeta: (p: Record<string, unknown>) => setMeta({ ...meta(), ...p }) };
        render(() => (
            <div data-blockid="conn">
                <ConnectorsList pane={pane as never} />
            </div>
        ));
        await waitFor(() =>
            expect(row(name)?.querySelector(".google-row-head")?.getAttribute("aria-expanded")).toBe("true")
        );
        expect(tile().getAttribute("data-connector")).toBe("google");
    });
});
