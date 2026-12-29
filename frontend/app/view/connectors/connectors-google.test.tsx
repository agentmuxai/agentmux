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
import { setOAuthNote } from "@/app/view/accounts/oauth-account-state";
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

    it("says in a service's row what is wrong with a sign-in that has lapsed, not that the service is on for it", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([
            { ...ME, status: "needs_reauth" },
            { ...WORK, status: "invalid" },
            google("g3", "ok@example.com", ["drive"]),
        ]);
        const region = await openTile();
        // Gmail's only sign-in lapsed: the row says so, as the Gemini row does.
        expect(rowState("gmail")).toBe("Needs sign-in again · me@example.com");
        // Drive still works with one of three.
        expect(rowState("drive")).toBe("On for ok@example.com, Needs sign-in again · me@example.com, Couldn't connect · work@example.com");
        expect(rowState("calendar")).toBe("Off");
        // The status dot is held in one unbreakable piece with the address's last letters, so it never wraps alone.
        const end = region.querySelector(".google-accounts .google-account-line .google-account-end")!;
        expect(end.textContent).toBe("com");
        expect(end.querySelector(".ui-status-dot")).toBeTruthy();
        // Each address is its own shortenable piece, in the order the words name them.
        const named = [...row("drive").querySelectorAll(".google-row-who")].map((n) => n.textContent);
        expect(named).toEqual(["ok@example.com", "me@example.com", "work@example.com"]);
        // It is still the service it was granted: the row manages it, and does not offer to turn it on.
        expect(within(region).getByRole("button", { name: "Manage Gmail" })).toBeTruthy();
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
        await waitFor(() => expect(copied).toHaveBeenCalledWith("AGY_VERTEX_CREDENTIALS_ENTRY=vault:<entry id>"));
        fireEvent.click(within(row("gemini")).getByRole("button", { name: "Copy the line for My Agents" }));
        await waitFor(() => expect(copied).toHaveBeenCalledWith("GEMINI_API_KEY=vault:<entry id>"));
        fireEvent.click(within(row("gemini")).getByRole("button", { name: "Open Vault" }));
        expect(openVault).toHaveBeenCalled();
    });
});

describe("a sign-in starts only when it is asked for", () => {
    /** A sign-in that waits for the browser, so its panel has a Cancel. */
    const waiting = () => {
        const status = { status: "url-available", authUrl: "" };
        rpc.AccountOAuthStartCommand.mockResolvedValue({ sessionId: "s1", status });
        rpc.AccountOAuthPollCommand.mockResolvedValue(status);
        rpc.AccountOAuthCancelCommand.mockResolvedValue({});
    };

    it("opening a row with no Google sign-in yet offers Connect and starts nothing; Turn on starts it", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([AGY]);
        const region = await openTile();
        fireEvent.click(row("calendar").querySelector<HTMLElement>(".google-row-head")!);
        const connect = await within(row("calendar")).findByRole("button", { name: "Connect Google" });
        await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false));
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
        fireEvent.click(within(region).getByRole("button", { name: "Turn on Calendar" }));
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
    });

    it("Turn on starts again after the sign-in was cancelled", async () => {
        waiting();
        rpc.ListIdentityAccountsCommand.mockResolvedValue([ME]);
        await openTile();
        const turnOn = () => fireEvent.click(row("calendar").querySelector<HTMLElement>(".google-row-action")!);
        const inRow = () => within(row("calendar"));
        // The first Cancel ends the attempt and leaves the panel open; the second closes it.
        const cancelAttempt = async () => {
            await inRow().findByText(/Waiting for browser/);
            fireEvent.click(inRow().getByRole("button", { name: "Cancel" }));
            await inRow().findByRole("button", { name: "Reconnect" });
        };
        turnOn();
        await cancelAttempt();
        turnOn();
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(2));
        await cancelAttempt();
        fireEvent.click(inRow().getByRole("button", { name: "Cancel" }));
        await waitFor(() => expect(inRow().queryByRole("button", { name: "Cancel" })).toBeNull());
        turnOn();
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(3));
    });

    it("does not start again when a partly granted sign-in's account appears before the panel hears of it", async () => {
        const partial = google("g9", "partial@example.com", ["drive"]);
        const missingScopes = SERVICES.find((x) => x.service === "calendar")!.readScopes;
        rpc.ListIdentityAccountsCommand.mockResolvedValue([AGY]);
        rpc.AccountOAuthStartCommand.mockResolvedValue({ sessionId: "s1", status: { status: "url-available", authUrl: "" } });
        rpc.AccountOAuthPollCommand.mockResolvedValue({ status: "success", accountId: "g9", missingScopes, email: "partial@example.com" });
        rpc.AccountOAuthCancelCommand.mockResolvedValue({});
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Turn on Calendar" }));
        await within(row("calendar")).findByText(/Waiting for browser/);
        // srv announces the new account before the panel's next poll.
        rpc.ListIdentityAccountsCommand.mockResolvedValue([AGY, partial]);
        await refreshAccountCache();
        // The panel hears its success, records what was left out, and gives way to the account's row.
        await waitFor(() => expect(region.querySelector(".google-account-note")).toBeTruthy(), { timeout: 5000 });
        await waitFor(() => expect(within(row("calendar")).queryByText(/Waiting for browser/)).toBeNull());
        expect(row("calendar").querySelector(".google-row-body .identity-detail-field")).toBeTruthy();
        expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1);
    }, 10000);

    it("the Gmail row connects Gmail when Gmail is a connection of its own", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([WORK]);
        rpc.AccountOAuthClientGetCommand.mockResolvedValue({
            saved: false,
            hasSecret: false,
            builtinAvailable: true,
            offeredServices: ["gmail", "calendar", "drive"],
            gmailEarly: { available: true, open: true, clientId: "early" },
        });
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Turn on Gmail" }));
        const connect = await within(row("gmail")).findByRole("button", { name: "Connect Google" });
        await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false));
        // Early access: the person reads the notice first.
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
        fireEvent.click(connect);
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        expect(rpc.AccountOAuthStartCommand.mock.calls[0][1].accountId).toBeUndefined();
    });

    it("Turn on starts again after a sign-in that came back without the service", async () => {
        const partial = google("g9", "partial@example.com", ["drive"]);
        const missingScopes = SERVICES.find((x) => x.service === "calendar")!.readScopes;
        rpc.ListIdentityAccountsCommand.mockResolvedValue([partial]);
        rpc.AccountOAuthStartCommand.mockResolvedValue({
            sessionId: "s1",
            status: { status: "success", accountId: "g9", missingScopes, email: "partial@example.com" },
        });
        await openTile();
        const turnOn = () => fireEvent.click(row("calendar").querySelector<HTMLElement>(".google-row-action")!);
        turnOn();
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        // The panel has closed: the row's own button and the one in its body are both back.
        await waitFor(() =>
            expect(within(row("calendar")).getAllByRole("button", { name: "Turn on Calendar" })).toHaveLength(2)
        );
        turnOn();
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(2));
    });

    const early = () =>
        rpc.AccountOAuthClientGetCommand.mockResolvedValue({
            saved: false,
            hasSecret: false,
            builtinAvailable: true,
            offeredServices: ["gmail", "calendar", "drive"],
            gmailEarly: { available: true, open: true, clientId: "early" },
        });
    const openGmail = async () => {
        await openTile();
        fireEvent.click(row("gmail").querySelector<HTMLElement>(".google-row-head")!);
    };

    it("shows the early notice and one Connect in the opened Gmail row, however many sign-ins lack Gmail", async () => {
        early();
        rpc.ListIdentityAccountsCommand.mockResolvedValue([WORK, google("g3", "other@example.com", ["calendar"])]);
        await openGmail();
        await within(row("gmail")).findByRole("button", { name: "Connect Google" });
        expect(within(row("gmail")).getAllByRole("button", { name: "Connect Google" })).toHaveLength(1);
        expect(row("gmail").querySelector(".accounts-gmail-early")).toBeTruthy();
        // Above what each sign-in's section says.
        const body = row("gmail").querySelector(".google-row-body")!;
        expect(body.firstElementChild!.textContent).toContain("Gmail is its own connection");
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });

    it.each([
        ["with a sign-in that lacks Gmail", WORK],
        ["with no service sign-in", AGY],
    ])("Turn on for the open Gmail row goes to its Connect in early access, %s", async (_, only) => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([only]);
        rpc.AccountOAuthClientGetCommand.mockResolvedValue({
            saved: false,
            hasSecret: false,
            builtinAvailable: true,
            offeredServices: ["gmail", "calendar", "drive"],
            gmailEarly: { available: true, open: true, clientId: "early" },
        });
        const region = await openTile();
        fireEvent.click(row("gmail").querySelector<HTMLElement>(".google-row-head")!);
        const connect = await within(row("gmail")).findByRole("button", { name: "Connect Google" });
        await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false));
        fireEvent.click(within(region).getByRole("button", { name: "Turn on Gmail" }));
        expect(document.activeElement).toBe(connect);
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });

});

// Whatever first acts on a press uses it up: nothing the tile mounts after may start a sign-in from it.
describe("one press of Turn on starts one sign-in", () => {
    const CALENDAR_ON = google("g1", "me@example.com", ["gmail", "drive", "calendar"]);
    const running = { status: "url-available", authUrl: "" };
    const succeeded = { status: "success", accountId: "g1", email: "me@example.com" };
    const signInAnswers = (status: object) => {
        rpc.AccountOAuthStartCommand.mockResolvedValue({ sessionId: "s1", status });
        rpc.AccountOAuthPollCommand.mockResolvedValue(status);
        rpc.AccountOAuthCancelCommand.mockResolvedValue({});
    };
    const accountsAre = async (...list: ReturnType<typeof account>[]) => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue(list);
        await refreshAccountCache();
    };
    /** Time for a panel mounted by the last change to start by itself, if it was going to. */
    const settle = () => new Promise((r) => setTimeout(r, 50));
    const turnOn = (name = "calendar") => fireEvent.click(row(name).querySelector<HTMLElement>(".google-row-action")!);
    const inRow = () => within(row("calendar"));
    /** The first Cancel ends the attempt and leaves the panel open. */
    const cancelAttempt = async (leaves = "Reconnect") => {
        fireEvent.click(await inRow().findByRole("button", { name: "Cancel" }));
        await inRow().findByRole("button", { name: leaves });
    };
    /** The last Google sign-in is deleted; an Antigravity one keeps the tile, and the row offers Connect. */
    const deleted = async () => {
        await accountsAre(AGY);
        await inRow().findByRole("button", { name: "Connect Google" });
    };
    const pressed = async (status: object, accounts: ReturnType<typeof account>[]) => {
        signInAnswers(status);
        rpc.ListIdentityAccountsCommand.mockResolvedValue(accounts);
        await openTile();
        turnOn();
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        await settle();
    };
    const onlyOnce = async () => {
        await settle();
        expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1);
    };

    it.each<[string, object, () => Promise<void>]>([
        [
            "succeeds, and the account is deleted",
            succeeded,
            async () => {
                await accountsAre(CALENDAR_ON, AGY);
                await deleted();
            },
        ],
        [
            "is cancelled, and the account is deleted",
            running,
            async () => {
                await cancelAttempt();
                await deleted();
            },
        ],
        ["fails, and the account is deleted", { status: "failed", error: "refused" }, deleted],
        [
            "comes back partly granted, and the account is deleted",
            { ...succeeded, missingScopes: SERVICES.find((x) => x.service === "calendar")!.readScopes },
            deleted,
        ],
        ["still waits when the account is deleted", running, deleted],
        [
            "is cancelled, and another account takes its place",
            running,
            async () => {
                await cancelAttempt();
                await accountsAre(ME, WORK, AGY);
                await accountsAre(WORK, AGY);
            },
        ],
        [
            "is cancelled, and a second account is added and then removed",
            running,
            async () => {
                await cancelAttempt();
                await accountsAre(ME, WORK, AGY);
                await accountsAre(ME, AGY);
            },
        ],
    ])("with one account, when it %s", async (_, status, then) => {
        await pressed(status, [ME, AGY]);
        await then();
        await onlyOnce();
    });

    it.each<[string, object, () => Promise<void>]>([
        [
            "succeeds, and the account it made is deleted",
            { ...succeeded, accountId: "g9" },
            async () => {
                await accountsAre(google("g9", "me@example.com", ["calendar"]), AGY);
                await deleted();
            },
        ],
        [
            "is cancelled, and the row is closed and opened again",
            running,
            async () => {
                await cancelAttempt("Connect Google");
                fireEvent.click(inRow().getByRole("button", { name: "Cancel" }));
                await waitFor(() => expect(row("calendar").querySelector(".google-row-body")).toBeNull());
                fireEvent.click(row("calendar").querySelector<HTMLElement>(".google-row-head")!);
                await inRow().findByRole("button", { name: "Connect Google" });
            },
        ],
    ])("with no account yet, when it %s", async (_, status, then) => {
        await pressed(status, [AGY]);
        await then();
        await onlyOnce();
    });

    /** Drive is connected from its own row; Calendar's row then shows that account, and its Turn on asks for it. */
    const turnsOnTheNewAccount = async () => {
        signInAnswers({ status: "success", accountId: "g9", email: "new@example.com" });
        rpc.AccountOAuthStartCommand.mockClear();
        turnOn("drive");
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        await accountsAre(google("g9", "new@example.com", ["drive"]), AGY);
        await waitFor(() => expect(row("calendar").querySelector(".google-row-body .identity-detail-field")).toBeTruthy());
        rpc.AccountOAuthStartCommand.mockClear();
        turnOn();
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        expect(rpc.AccountOAuthStartCommand.mock.calls[0][1].accountId).toBe("g9");
    };

    it.each<[string, object, () => Promise<unknown>]>([
        ["was cancelled", running, () => cancelAttempt("Connect Google")],
        ["failed", { status: "failed", error: "refused" }, settle],
    ])("with no account yet, a sign-in that %s gives way to an account that appears", async (_, status, then) => {
        await pressed(status, [AGY]);
        await then();
        await turnsOnTheNewAccount();
    });

    it("a sign-in srv would not start gives way to an account that appears", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([AGY]);
        await openTile();
        turnOn();
        await inRow().findByText("stopped by the test");
        await turnsOnTheNewAccount();
    });

    it("Turn on during a sign-in, once an account has appeared, asks for that account", async () => {
        await pressed(running, [AGY]);
        await accountsAre(google("g9", "new@example.com", ["drive"]), AGY);
        // The sign-in under way keeps its panel until the person presses again.
        expect(inRow().queryByText(/Waiting for browser/)).toBeTruthy();
        rpc.AccountOAuthStartCommand.mockClear();
        turnOn();
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        await settle();
        expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1);
        expect(rpc.AccountOAuthStartCommand.mock.calls[0][1].accountId).toBe("g9");
    });

    it("Try again after a failure keeps the panel while it runs, also when the account is announced first", async () => {
        const missingScopes = SERVICES.find((x) => x.service === "calendar")!.readScopes;
        await pressed({ status: "failed", error: "refused" }, [AGY]);
        fireEvent.click(await inRow().findByRole("button", { name: "Try again" }));
        signInAnswers(running);
        const connect = await inRow().findByRole("button", { name: "Connect Google" });
        await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false));
        fireEvent.click(connect);
        await inRow().findByText(/Waiting for browser/);
        await accountsAre(google("g7", "new@example.com", ["drive"]), AGY);
        expect(inRow().queryByText(/Waiting for browser/)).toBeTruthy();
        rpc.AccountOAuthPollCommand.mockResolvedValue({ ...succeeded, accountId: "g7", missingScopes });
        await waitFor(() => expect(document.querySelector(".google-account-note")).toBeTruthy(), { timeout: 5000 });
        await waitFor(() => expect(inRow().queryByText(/Waiting for browser/)).toBeNull());
        expect(row("calendar").querySelector(".google-row-body .identity-detail-field")).toBeTruthy();
    }, 10000);

    it("another row's Turn on leaves a sign-in that is under way alone", async () => {
        await pressed(running, [AGY]);
        await inRow().findByText(/Waiting for browser/);
        turnOn("drive");
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(2));
        await settle();
        expect(inRow().queryByText(/Waiting for browser/)).toBeTruthy();
        expect(rpc.AccountOAuthCancelCommand).not.toHaveBeenCalled();
    });
});

// The services are what the one tile is for, so a long address is what gives way (the styles shorten that part).
describe("the Google tile's line with a long address", () => {
    const LONG = "quarterly.planning.and.reports@longer-example-company.com";
    const line = () => tile().querySelector<HTMLElement>(".connector-card-line")!;
    const part = (name: string) => line().querySelector<HTMLElement>(`.connector-card-${name}`);

    async function closedTile(accounts: unknown[]) {
        rpc.ListIdentityAccountsCommand.mockResolvedValue(accounts);
        render(() => <ConnectorsList />);
        await refreshAccountCache();
        await waitFor(() => expect(tile()?.querySelector(".connector-card-disclosure")).toBeTruthy());
    }

    it("keeps the address apart from the service names, with the whole address in its tooltip", async () => {
        await closedTile([google("g1", LONG, ["calendar", "drive"])]);
        expect(part("address")!.textContent).toBe(LONG);
        expect(part("address")!.getAttribute("data-hover-tip")).toBe(LONG);
        expect(part("services")!.textContent).toBe("Calendar, Drive");
        expect(line().textContent).toContain(`Connected · ${LONG} · Calendar, Drive`);
    });

    it("with two accounts, gives the service names their own part too", async () => {
        await closedTile([google("g1", LONG, ["calendar"]), ME]);
        expect(part("address")).toBeNull();
        expect(part("services")!.textContent).toBe("Gmail, Calendar, Drive");
        expect(line().textContent).toContain("2 accounts · Gmail, Calendar, Drive");
    });

    it("shortens the address of a sign-in with no service on the same way", async () => {
        await closedTile([google("g1", LONG, [])]);
        expect(part("address")!.getAttribute("data-hover-tip")).toBe(LONG);
        expect(part("services")).toBeNull();
    });
});

describe("the Gemini row", () => {
    it("says when an Antigravity sign-in has run out, instead of Signed in", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([ME, { ...AGY, status: "needs_reauth" }]);
        await openTile();
        expect(rowState("gemini")).toBe("Needs sign-in again · gem@example.com");
    });

    it("stays closed when the account selected in it is read again", async () => {
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Manage Gemini" }));
        fireEvent.click(await within(row("gemini")).findByRole("button", { name: "Details" }));
        const head = row("gemini").querySelector<HTMLElement>(".google-row-head")!;
        fireEvent.click(head);
        await waitFor(() => expect(head.getAttribute("aria-expanded")).toBe("false"));
        rpc.ListIdentityAccountsCommand.mockResolvedValue([ME, WORK, { ...AGY, updated_at: "2026-10-02T00:00:00Z" }]);
        await refreshAccountCache();
        await new Promise((r) => setTimeout(r, 50));
        expect(head.getAttribute("aria-expanded")).toBe("false");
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

    it("keeps the keyboard in the panel when picking a service replaces the choices", async () => {
        const panel = await connect();
        const calendar = within(panel).getByRole("button", { name: /^Calendar/ });
        calendar.focus();
        fireEvent.click(calendar);
        await waitFor(() => expect(panel.contains(document.activeElement)).toBe(true));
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
        expect(
            await within(panel).findByText("Calendar isn't available in this version of AgentMux yet.")
        ).toBeTruthy();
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
        rpc.ListIdentityAccountsCommand.mockResolvedValue([AGY]);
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
        // The row of a service with no sign-in yet offers Connect; the link presses nothing.
        if (["gmail", "calendar", "drive"].includes(name)) {
            const connect = await within(row(name)).findByRole("button", { name: "Connect Google" });
            await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false));
        }
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });
});

/** A sign-in that waits, then comes back with Calendar left out. */
const calendarMissing = (accountId: string) => ({
    status: "success",
    accountId,
    missingScopes: SERVICES.find((x) => x.service === "calendar")!.readScopes,
    email: "me@example.com",
});
const waitingStatus = { status: "url-available", authUrl: "" };
const signInWaits = () => {
    rpc.AccountOAuthStartCommand.mockResolvedValue({ sessionId: "s1", status: waitingStatus });
    rpc.AccountOAuthPollCommand.mockResolvedValue(waitingStatus);
    rpc.AccountOAuthCancelCommand.mockResolvedValue({});
};

// srv announces the account before the sign-in reads as done, so what the account's state shows changes first.
describe("a sign-in outlives the change it makes to its account", () => {
    it("a Reconnect with Details closed stays until it is done, and says what was left out", async () => {
        const lost = { ...google("g6", "me@example.com", ["drive"]), status: "needs_reauth" };
        rpc.ListIdentityAccountsCommand.mockResolvedValue([lost]);
        signInWaits();
        const region = await openTile();
        const line = () => region.querySelector<HTMLElement>(".google-accounts .google-account")!;
        fireEvent.click(await within(line()).findByRole("button", { name: "Reconnect" }));
        await within(line()).findByText(/Waiting for browser/);
        rpc.ListIdentityAccountsCommand.mockResolvedValue([google("g6", "me@example.com", ["drive"])]);
        await refreshAccountCache();
        expect(within(line()).queryByText(/Waiting for browser/)).toBeTruthy();
        rpc.AccountOAuthPollCommand.mockResolvedValue(calendarMissing("g6"));
        await waitFor(() => expect(line().textContent).toContain("Partly granted"), { timeout: 5000 });
        expect(within(line()).getByRole("button", { name: "Details" }).getAttribute("aria-expanded")).toBe("false");
    }, 10000);

    it("a first connect records what was left out though its card has moved on", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([]);
        signInWaits();
        render(() => <ConnectorsList />);
        await refreshAccountCache();
        fireEvent.click(await screen.findByRole("button", { name: "Connect Google" }));
        const panel = await screen.findByRole("group", { name: "Connect Google" });
        fireEvent.click(within(panel).getByRole("button", { name: /^Calendar/ }));
        await within(panel).findByText(/Waiting for browser/);
        // By now srv has finished: the account is there, and a poll says so. The panel has not polled yet.
        rpc.AccountOAuthPollCommand.mockResolvedValue(calendarMissing("g5"));
        rpc.ListIdentityAccountsCommand.mockResolvedValue([google("g5", "me@example.com", ["drive"])]);
        await refreshAccountCache();
        // The card is under Connected now, closed, and the section the sign-in ran in is gone.
        await waitFor(() => expect(tile().classList.contains("is-connected")).toBe(true));
        expect(screen.queryByRole("group", { name: "Connect Calendar" })).toBeNull();
        fireEvent.click(tile().querySelector<HTMLElement>(".connector-card-disclosure")!);
        const region = await screen.findByRole("region", { name: "Google details" });
        await waitFor(() => expect(region.querySelector(".google-account-note")?.textContent).toContain("Partly granted"));
    });
});

describe("a sign-in Google refused", () => {
    it("says so and offers Reconnect, on the card and on the account's line", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([{ ...google("g8", "me@example.com", ["drive"]), status: "invalid" }]);
        // What an earlier consent left out does not stand in for saying that it failed.
        setOAuthNote("g8", { missingScopes: SERVICES.find((x) => x.service === "calendar")!.readScopes });
        render(() => <ConnectorsList />);
        await refreshAccountCache();
        await waitFor(() => expect(within(tile()).getByRole("button", { name: /Reconnect/ })).toBeTruthy());
        fireEvent.click(tile().querySelector<HTMLElement>(".connector-card-disclosure")!);
        const region = await screen.findByRole("region", { name: "Google details" });
        const line = region.querySelector<HTMLElement>(".google-accounts .google-account")!;
        expect(await within(line).findByRole("button", { name: "Reconnect" })).toBeTruthy();
        expect(line.textContent).toContain("Couldn't connect");
        expect(line.textContent).toContain("Reconnect needed");
        setOAuthNote("g8", null);
    });
});

describe("the open tile with a long address", () => {
    const LONG = "quarterly.planning.and.reports@longer-example-company.com";

    it("keeps the whole address in a tooltip where a row or a heading shortens it", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([google("g7", LONG, ["drive"]), ME]);
        await openTile();
        const state = row("drive").querySelector(".google-row-state")!;
        expect(state.textContent).toContain(LONG);
        expect(state.getAttribute("data-hover-tip")).toBe(state.textContent);
        // Each address is a part of its own, so it is shortened once, whole, not where the line happens to break.
        expect([...state.querySelectorAll(".google-row-who")].map((n) => n.textContent)).toEqual(
            expect.arrayContaining([LONG, "me@example.com"].filter((who) => state.textContent!.includes(who)))
        );
        expect([...state.querySelectorAll(".google-row-who")].map((n) => n.textContent)).toContain(LONG);
        // A state that names no account has nothing to shorten.
        expect(row("calendar").querySelector(".google-row-state")!.hasAttribute("data-hover-tip")).toBe(false);
        fireEvent.click(row("drive").querySelector<HTMLElement>(".google-row-head")!);
        await waitFor(() => expect(row("drive").querySelectorAll(".google-row-account")).toHaveLength(2));
        const heading = [...row("drive").querySelectorAll(".google-row-account")].find((h) => h.textContent === LONG)!;
        expect(heading.getAttribute("data-hover-tip")).toBe(LONG);
    });
});

describe("a link to a Google card with nothing Google connected", () => {
    beforeEach(() => rpc.ListIdentityAccountsCommand.mockResolvedValue([]));

    function followLink(name: string) {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({ "connectors:card": name, "deeplink:focus": true });
        const pane = { blockId: "conn", meta, setMeta: (p: Record<string, unknown>) => setMeta({ ...meta(), ...p }) };
        render(() => (
            <div data-blockid="conn">
                <ConnectorsList pane={pane as never} />
            </div>
        ));
        return (next: string) => setMeta({ ...meta(), "connectors:card": next, "deeplink:focus": true });
    }
    const ready = async (panel: HTMLElement) => {
        const connect = await within(panel).findByRole("button", { name: "Connect Google" });
        await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false));
        await new Promise((r) => setTimeout(r, 50));
        return connect;
    };

    it.each([
        ["gmail", "Gmail"],
        ["calendar", "Calendar"],
        ["drive", "Drive"],
    ])("to %s opens Connect at that service and starts nothing", async (name, label) => {
        followLink(name);
        const panel = await screen.findByRole("group", { name: `Connect ${label}` });
        await ready(panel);
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
    });

    it("to gemini says how Antigravity is signed in", async () => {
        followLink("gemini");
        const panel = await screen.findByRole("group", { name: "Connect Google" });
        await waitFor(() => expect(panel.textContent).toContain("sign in there"));
    });

    it("to vertex shows the lines for a key", async () => {
        followLink("vertex");
        const panel = await screen.findByRole("group", { name: "Connect Google" });
        await waitFor(() =>
            expect(within(panel).getAllByRole("button", { name: "Copy the line for My Agents" })).toHaveLength(2)
        );
    });

    it("a later link moves the open section to its service, but not while a sign-in is under way", async () => {
        signInWaits();
        const follow = followLink("gmail");
        await screen.findByRole("group", { name: "Connect Gmail" });
        follow("drive");
        const panel = await screen.findByRole("group", { name: "Connect Drive" });
        fireEvent.click(await ready(panel));
        await within(panel).findByText(/Waiting for browser/);
        follow("calendar");
        await new Promise((r) => setTimeout(r, 50));
        expect(panel.getAttribute("aria-label")).toBe("Connect Drive");
        expect(within(panel).queryByText(/Waiting for browser/)).toBeTruthy();
        expect(rpc.AccountOAuthCancelCommand).not.toHaveBeenCalled();
    });
});

describe("early-access Gmail with a second sign-in", () => {
    beforeEach(() =>
        rpc.AccountOAuthClientGetCommand.mockResolvedValue({
            saved: false,
            hasSecret: false,
            builtinAvailable: true,
            offeredServices: ["gmail", "calendar", "drive"],
            gmailEarly: { available: true, open: true, clientId: "early" },
        })
    );
    const onEarly = (id: string, email: string) =>
        account(id, "google", email, {
            context: { email, granted_scopes: scopes(["gmail"]), oauth_client: { client_id: "early" } },
        });

    async function openGmail(accounts: unknown[]) {
        rpc.ListIdentityAccountsCommand.mockResolvedValue(accounts);
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Manage Gmail" }));
        await waitFor(() => expect(row("gmail").querySelector(".google-row-account")).toBeTruthy());
    }
    const offer = async () => {
        const connect = await within(row("gmail")).findByRole("button", { name: "Connect Google" });
        await waitFor(() => expect((connect as HTMLButtonElement).disabled).toBe(false));
        return connect;
    };

    it("offers the connection for an address that has none, and starts nothing by itself", async () => {
        await openGmail([onEarly("g1", "me@example.com"), WORK]);
        const connect = await offer();
        expect(row("gmail").textContent).toContain("Gmail is its own connection");
        expect(rpc.AccountOAuthStartCommand).not.toHaveBeenCalled();
        fireEvent.click(connect);
        await waitFor(() => expect(rpc.AccountOAuthStartCommand).toHaveBeenCalledTimes(1));
        expect(rpc.AccountOAuthStartCommand.mock.calls[0][1].accountId).toBeUndefined();
    });

    it("says where Gmail is for the other sign-in of an address that has it, with nothing to connect", async () => {
        await openGmail([onEarly("g1", "me@example.com"), google("g2", "me@example.com", ["drive"])]);
        await waitFor(() =>
            expect(row("gmail").textContent).toContain("Gmail is on for this address through its other connection.")
        );
        await new Promise((r) => setTimeout(r, 50));
        expect(within(row("gmail")).queryByRole("button", { name: "Connect Google" })).toBeNull();
    });

    it("keeps the offered sign-in until it is done, though its account appears first", async () => {
        signInWaits();
        await openGmail([onEarly("g1", "me@example.com"), WORK]);
        fireEvent.click(await offer());
        await within(row("gmail")).findByText(/Waiting for browser/);
        rpc.ListIdentityAccountsCommand.mockResolvedValue([
            onEarly("g1", "me@example.com"),
            WORK,
            onEarly("g3", "work@example.com"),
        ]);
        await refreshAccountCache();
        await new Promise((r) => setTimeout(r, 50));
        expect(within(row("gmail")).queryByText(/Waiting for browser/)).toBeTruthy();
        expect(rpc.AccountOAuthCancelCommand).not.toHaveBeenCalled();
    });
});

describe("an older sign-in beside the address's own Gmail connection", () => {
    const signIn = (id: string, client: string) =>
        account(id, "google", "me@example.com", {
            context: { email: "me@example.com", granted_scopes: scopes(["gmail"]), oauth_client: { client_id: client } },
        });
    afterEach(() => {
        delete (window as unknown as { api?: unknown }).api;
    });

    async function gmailSignIns(levels: Record<string, string>) {
        rpc.AccountOAuthClientGetCommand.mockResolvedValue({
            saved: false,
            hasSecret: false,
            builtinAvailable: true,
            offeredServices: ["gmail"],
            gmailEarly: { available: true, open: true, clientId: "early" },
        });
        const panel = { agents: [{ agentId: "d1", name: "Naki", levels }], calls: [], services: ["gmail"] };
        const google = vi.fn(async () => panel);
        (window as unknown as { api: unknown }).api = { approvals: { google } };
        rpc.ListIdentityAccountsCommand.mockResolvedValue([signIn("g1", "early"), signIn("g9", "main")]);
        const region = await openTile();
        fireEvent.click(within(region).getByRole("button", { name: "Manage Gmail" }));
        await waitFor(() => expect(google).toHaveBeenCalled());
        await new Promise((r) => setTimeout(r, 50));
        return row("gmail").querySelectorAll(".google-row-account").length;
    }

    it("is left out once no agent reads Gmail through it", async () => {
        expect(await gmailSignIns({})).toBe(0);
    });

    it("stays listed while an agent does, so the person can turn it off", async () => {
        expect(await gmailSignIns({ gmail: "read" })).toBe(2);
        // Two sign-ins, one address: the row names it once.
        const state = row("gmail").querySelector(".google-row-state")!.textContent!;
        expect(state.split("me@example.com").length - 1).toBe(1);
    });
});
