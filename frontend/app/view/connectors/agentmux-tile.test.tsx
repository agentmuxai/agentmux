// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The AgentMux tile (docs/specs/SPEC_CONNECTORS_AGENTMUX_TILE_2026_12_28.md): the closed tile's line (§3), the rows and
// the account line in each state of the one sign-in (§3, §4), and the link and filter (§6).

import { cleanup, fireEvent, render, screen, waitFor } from "@solidjs/testing-library";
import { createSignal } from "solid-js";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const rpc = vi.hoisted(() => ({
    ListIdentityAccountsCommand: vi.fn(),
    ListAllAgentIdentitiesCommand: vi.fn(),
    ListAgentDefinitionsCommand: vi.fn(),
    ListAssistantsCommand: vi.fn(),
    MuxBusStatusCommand: vi.fn(),
    MuxBusCloudConfigCommand: vi.fn(),
    MuxBusLoginCommand: vi.fn(),
    MuxBusLoginCancelCommand: vi.fn(),
    MuxBusUnlockKeyringCommand: vi.fn(),
    GithubConnectionCommand: vi.fn(),
    AccountOAuthClientGetCommand: vi.fn(),
}));
const signInOffered = vi.hoisted(() => ({ now: true }));
const openSettingsAt = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@/app/store/rpc-api", () => ({ RpcApi: rpc }));
vi.mock("@/app/store/rpc-util", () => ({ TabRpcClient: {} }));
vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/store/server-caps", async (original) => ({
    ...(await original<typeof import("@/app/store/server-caps")>()),
    accountSignInOffered: () => signInOffered.now,
}));
vi.mock("@/app/view/settings/open-settings", async (original) => ({
    ...(await original<typeof import("@/app/view/settings/open-settings")>()),
    openSettingsAt,
}));
vi.mock("@/app/view/identity/bind-to-agent-menu", () => ({ buildAccountRowMenu: vi.fn(() => []) }));

import { acceptMuxbusDelivery } from "@/app/store/muxbus-delivery";
import { ConnectorsList } from "./connectors-list";

const EMAIL = "me@example.com";
const SIGNED_IN = { connected: true, valid: true, email: EMAIL, needsReauth: false };
const LAPSED = { connected: true, valid: false, email: EMAIL, needsReauth: true };
const SIGNED_OUT = { connected: false, valid: false, email: "", needsReauth: false };

function brokeredGithub(id: string, status = "valid") {
    return {
        id,
        name: `github-${id}`,
        provider: "github",
        kind: "oauth",
        secret_ref: { backend: "keychain" },
        context: { email: `${id}@example.com`, broker: true },
        assigned_agents: [],
        status,
        created_at: "2026-10-01T00:00:00Z",
        updated_at: "2026-10-01T00:00:00Z",
    };
}

beforeEach(() => {
    rpc.ListIdentityAccountsCommand.mockResolvedValue([]);
    rpc.ListAllAgentIdentitiesCommand.mockResolvedValue([]);
    rpc.ListAgentDefinitionsCommand.mockResolvedValue([]);
    rpc.ListAssistantsCommand.mockResolvedValue({ assistants: [{ id: "a", name: "Claude" }, { id: "b", name: "ChatGPT" }] });
    rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_IN);
    rpc.MuxBusCloudConfigCommand.mockResolvedValue({
        source: "discovered",
        clientId: "client",
        cognitoDomain: "auth.example.com",
        identityProviders: [],
    });
    rpc.MuxBusLoginCommand.mockResolvedValue({ success: false, error: "sign-in cancelled" });
    rpc.MuxBusUnlockKeyringCommand.mockResolvedValue(undefined);
    rpc.GithubConnectionCommand.mockResolvedValue({});
    rpc.AccountOAuthClientGetCommand.mockResolvedValue({ saved: false, hasSecret: false, builtinAvailable: true });
    acceptMuxbusDelivery({ state: "connected", since_ms: 1 });
});
afterEach(() => {
    cleanup();
    vi.clearAllMocks();
    signInOffered.now = true;
    acceptMuxbusDelivery({ state: "connected", since_ms: 2 });
});

const tile = () => document.querySelector<HTMLElement>('[data-connector="agentmux"]')!;
const line = () => tile()?.querySelector(".connector-card-line")?.textContent;
const row = (id: string) => document.querySelector<HTMLElement>(`[data-agentmux-row="${id}"]`)!;
const state = (id: string) => row(id).querySelector(".tile-row-state")?.textContent;
const button = (id: string) => row(id).querySelector<HTMLButtonElement>(".tile-row-action");
const account = () => document.querySelector<HTMLElement>(".tile-account")!;
const dot = () => account().querySelector('[role="img"]')?.getAttribute("aria-label");
const rowIds = () => [...document.querySelectorAll("[data-agentmux-row]")].map((r) => r.getAttribute("data-agentmux-row"));
const signOut = () => screen.queryByRole("button", { name: "Sign out" });

async function openTile() {
    render(() => <ConnectorsList />);
    await waitFor(() => expect(tile()?.querySelector(".connector-card-disclosure")).toBeTruthy());
    fireEvent.click(tile().querySelector(".connector-card-disclosure")!);
    await waitFor(() => expect(account()).toBeTruthy());
}

describe("the closed tile's line", () => {
    // The address is its own part, as on an account's tile: the part that is shortened, with the whole in its tooltip.
    const address = () => tile()?.querySelector(".connector-card-address")?.textContent;

    it.each([
        ["Connected", SIGNED_IN],
        ["Needs sign-in again", LAPSED],
    ])("has the address apart when it says %s", async (word, status) => {
        rpc.MuxBusStatusCommand.mockResolvedValue(status);
        render(() => <ConnectorsList />);
        await waitFor(() => expect(address()).toBe(EMAIL));
        expect(line()).toBe(`${word} · ${EMAIL}`);
    });

    it("has the address apart when the keyring is locked", async () => {
        const delivery = { state: "keyring_locked", keyring_locked: true, account_email: EMAIL, since_ms: 5 };
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, delivery });
        acceptMuxbusDelivery(delivery);
        render(() => <ConnectorsList />);
        await waitFor(() => expect(address()).toBe(EMAIL));
        expect(line()).toBe(`Keyring locked · ${EMAIL}`);
    });
});

describe("signed out", () => {
    beforeEach(() => rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT));

    it("says whose account it is for, and a click opens the sign-in without starting one", async () => {
        render(() => <ConnectorsList />);
        await waitFor(() => expect(line()).toBe("Your AgentMux Cloud account"));
        fireEvent.click(tile());
        await screen.findByRole("group", { name: "Connect AgentMux" });
        expect(rowIds()).toEqual([]);
        expect(account()).toBeNull();
        expect(rpc.MuxBusLoginCommand).not.toHaveBeenCalled();
    });
});

describe("signed in", () => {
    it("shows three rows with what each holds, and no row for review", async () => {
        await openTile();
        expect(line()).toContain(`Connected · ${EMAIL}`);
        expect(rowIds()).toEqual(["messages", "github", "assistants"]);
        expect(state("messages")).toBe("On");
        expect(state("github")).toBe("Off");
        await waitFor(() => expect(state("assistants")).toBe("Claude, ChatGPT"));
        expect(tile().closest("body")!.textContent).not.toMatch(/review/i);
    });

    it("sits in the same padded panel as the other tiles, so nothing touches its border", async () => {
        await openTile();
        expect(document.querySelector(".connector-details > .agentmux-details")).toBeTruthy();
    });

    it("shows the address with the signed-in dot, the gateway and the sign-in's end under Details, and Sign out", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue({
            ...SIGNED_IN,
            signInEndsAt: Date.UTC(2027, 5, 15, 12) / 1000,
            gateway: { label: "AgentMux Cloud" },
        });
        await openTile();
        expect(account().querySelector(".tile-account-name")?.textContent).toBe(EMAIL);
        expect(dot()).toBe("Connected");
        expect(account().querySelector(".tile-account-state")).toBeNull();
        expect(screen.queryByText("Sign-in ends")).toBeNull();
        fireEvent.click(account().querySelector(".tile-account-details-toggle")!);
        expect(screen.getByText("Gateway")).toBeTruthy();
        expect(screen.getByText("Sign-in ends")).toBeTruthy();
        expect(account().textContent).toContain("2027");
        expect(signOut()).toBeTruthy();
    });

    // The "about to end" notice opens this card while the sign-in is still good.
    it.each([
        ["offers", 1, 1],
        ["does not offer", 30, 0],
    ])("%s to sign in again with %i days left", async (_, days, offered) => {
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_IN, signInEndsAt: Math.floor(Date.now() / 1000) + days * 24 * 3600 });
        await openTile();
        await waitFor(() => expect(screen.queryAllByRole("button", { name: "Sign in again" })).toHaveLength(offered));
    });

    it("says when messages are reconnecting", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_IN, delivery: { state: "reconnecting", since_ms: 3 } });
        await openTile();
        await waitFor(() => expect(state("messages")).toBe("Reconnecting"));
    });

    it("counts the GitHub accounts that act through AgentMux's App, and the lapsed ones apart", async () => {
        rpc.ListIdentityAccountsCommand.mockResolvedValue([brokeredGithub("one"), brokeredGithub("two")]);
        await openTile();
        await waitFor(() => expect(state("github")).toBe("On for 2 accounts"));
        cleanup();
        rpc.ListIdentityAccountsCommand.mockResolvedValue([brokeredGithub("one"), brokeredGithub("two", "expired")]);
        await openTile();
        await waitFor(() => expect(state("github")).toMatch(/^On for 1 account · .*sign-in/i));
    });

    it("says when no assistant is connected, and when the list can't be read", async () => {
        rpc.ListAssistantsCommand.mockResolvedValue({ assistants: [] });
        await openTile();
        await waitFor(() => expect(state("assistants")).toBe("None connected"));
        cleanup();
        rpc.ListAssistantsCommand.mockRejectedValue(new Error("no answer"));
        await openTile();
        await waitFor(() => expect(state("assistants")).toBe("Couldn't check"));
    });

    it("reads the assistants again on coming back from another section, keeping the old answer until then", async () => {
        rpc.ListAssistantsCommand.mockResolvedValue({ assistants: [] });
        const [section, selectSection] = createSignal("accounts");
        const [meta] = createSignal<Record<string, unknown>>({});
        const pane = { blockId: "conn", meta, setMeta: vi.fn(), selectSection, sectionAtom: section };
        render(() => <ConnectorsList pane={pane as never} />);
        await waitFor(() => expect(tile()?.querySelector(".connector-card-disclosure")).toBeTruthy());
        fireEvent.click(tile().querySelector(".connector-card-disclosure")!);
        await waitFor(() => expect(state("assistants")).toBe("None connected"));
        fireEvent.click(button("assistants")!);
        expect(section()).toBe("assistants");
        let answer = (_: unknown) => {};
        rpc.ListAssistantsCommand.mockReturnValue(new Promise((resolve) => (answer = resolve)));
        selectSection("accounts");
        await waitFor(() => expect(rpc.ListAssistantsCommand).toHaveBeenCalledTimes(2));
        expect(state("assistants")).toBe("None connected");
        answer({ assistants: [{ id: "a", name: "Claude" }] });
        await waitFor(() => expect(state("assistants")).toBe("Claude"));
    });

    it("leads each row's button to where that thing is set up", async () => {
        const [meta] = createSignal<Record<string, unknown>>({});
        const pane = { blockId: "conn", meta, setMeta: vi.fn(), selectSection: vi.fn(), sectionAtom: () => "accounts" };
        render(() => <ConnectorsList pane={pane as never} />);
        await waitFor(() => expect(tile()?.querySelector(".connector-card-disclosure")).toBeTruthy());
        fireEvent.click(tile().querySelector(".connector-card-disclosure")!);
        await waitFor(() => expect(account()).toBeTruthy());
        fireEvent.click(button("messages")!);
        expect(openSettingsAt).toHaveBeenCalledWith("devices");
        fireEvent.click(button("assistants")!);
        expect(pane.selectSection).toHaveBeenCalledWith("assistants");
        fireEvent.click(button("github")!);
        await screen.findByRole("group", { name: "Connect GitHub" });
        expect(rpc.MuxBusLoginCommand).not.toHaveBeenCalled();
    });
});

describe("the sign-in has lapsed", () => {
    beforeEach(() => rpc.MuxBusStatusCommand.mockResolvedValue(LAPSED));

    it("says so on the tile, every row and the account line, with no signed-in dot", async () => {
        render(() => <ConnectorsList />);
        await waitFor(() => expect(line()).toContain(`Needs sign-in again · ${EMAIL}`));
        fireEvent.click(tile().querySelector(".connector-card-disclosure")!);
        await waitFor(() => expect(account()).toBeTruthy());
        for (const id of ["messages", "github", "assistants"]) {
            expect(state(id), id).toBe("Needs sign-in again");
            expect(button(id)!.textContent, id).toBe("Sign in");
        }
        expect(dot()).toBe("Needs sign-in again");
        expect(account().querySelector(".tile-account-state")?.textContent).toBe("Needs sign-in again");
    });

    it.each(["messages", "github", "assistants"])("starts the one sign-in from the %s row", async (id) => {
        await openTile();
        fireEvent.click(button(id)!);
        await waitFor(() => expect(rpc.MuxBusLoginCommand).toHaveBeenCalledTimes(1));
    });

    it("updates every row once the one sign-in succeeds", async () => {
        await openTile();
        rpc.MuxBusLoginCommand.mockImplementation(async () => {
            rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_IN);
            return { success: true };
        });
        fireEvent.click(button("github")!);
        await waitFor(() => expect(state("messages")).toBe("On"));
        expect(state("github")).toBe("Off");
        await waitFor(() => expect(state("assistants")).toBe("Claude, ChatGPT"));
        expect(dot()).toBe("Connected");
        expect(button("messages")!.textContent).toBe("Manage");
    });
});

describe("the sign-in, as srv reports it", () => {
    it("starts one sign-in however often the tile's Reconnect is pressed", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue(LAPSED);
        rpc.MuxBusLoginCommand.mockReturnValue(new Promise(() => {}));
        render(() => <ConnectorsList />);
        const reconnect = await screen.findByRole("button", { name: "Reconnect AgentMux" });
        fireEvent.click(reconnect);
        await waitFor(() => expect(rpc.MuxBusLoginCommand).toHaveBeenCalledTimes(1));
        fireEvent.click(screen.queryByRole("button", { name: "Reconnect AgentMux" }) ?? reconnect);
        await new Promise((r) => setTimeout(r, 20));
        expect(rpc.MuxBusLoginCommand).toHaveBeenCalledTimes(1);
    });

    it("says it needs a sign-in everywhere when only message delivery says so", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_IN, delivery: { state: "needs_sign_in", since_ms: 4 } });
        await openTile();
        await waitFor(() => expect(line()).toContain(`Needs sign-in again · ${EMAIL}`));
        for (const id of ["messages", "github", "assistants"]) {
            expect(state(id), id).toBe("Needs sign-in again");
            expect(button(id)!.textContent, id).toBe("Sign in");
        }
        expect(dot()).toBe("Needs sign-in again");
    });

    it("asks for no new sign-in when a token has only expired and can renew itself", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_IN, valid: false });
        await openTile();
        expect(line()).toContain(`Connected · ${EMAIL}`);
        expect(state("messages")).toBe("Reconnecting");
        expect(button("messages")!.textContent).toBe("Manage");
        expect(screen.queryByRole("button", { name: "Reconnect AgentMux" })).toBeNull();
        expect(screen.queryByRole("button", { name: /Sign in/ })).toBeNull();
    });

    it("asks for the assistants once, however often the status is read again", async () => {
        await openTile();
        await waitFor(() => expect(state("assistants")).toBe("Claude, ChatGPT"));
        for (const since_ms of [10, 11, 12]) acceptMuxbusDelivery({ state: "connected", since_ms });
        await new Promise((r) => setTimeout(r, 20));
        expect(rpc.ListAssistantsCommand).toHaveBeenCalledTimes(1);
    });
});

describe("the keyring is locked", () => {
    beforeEach(() => {
        const delivery = { state: "keyring_locked", keyring_locked: true, account_email: EMAIL, since_ms: 3 };
        rpc.MuxBusStatusCommand.mockResolvedValue({ ...SIGNED_OUT, delivery });
        acceptMuxbusDelivery(delivery);
    });

    it("says so on the tile, every row and the account line, with one Unlock and no Sign out", async () => {
        await openTile();
        expect(line()).toContain(`Keyring locked · ${EMAIL}`);
        for (const id of ["messages", "github", "assistants"]) expect(state(id), id).toBe("Keyring locked");
        expect(dot()).toBe("Keyring locked");
        expect(account().querySelector(".tile-account-state")?.textContent).toBe("Keyring locked");
        expect(screen.getAllByRole("button", { name: /^Unlock/ })).toHaveLength(1);
        expect(signOut()).toBeNull();
    });
});

describe("a workspace that gets its account from the Cloud", () => {
    beforeEach(() => {
        signInOffered.now = false;
    });

    it("offers no sign-in or sign-out, and says messages and assistants aren't available", async () => {
        await openTile();
        expect(line()).toContain("From this workspace");
        expect(state("messages")).toBe("Not available in this workspace");
        expect(button("messages")).toBeNull();
        expect(state("assistants")).toBe("Not available in this workspace");
        expect(button("assistants")).toBeNull();
        expect(rpc.ListAssistantsCommand).not.toHaveBeenCalled();
        expect(button("github")!.textContent).toBe("Open");
        expect(signOut()).toBeNull();
        expect(screen.queryByRole("button", { name: "Sign in" })).toBeNull();
    });
});

describe("what is open in the tile", () => {
    const toggles = () => [
        ...["messages", "github", "assistants"].map((id) => row(id).querySelector("[aria-expanded]")!),
        account().querySelector(".tile-account-details-toggle")!,
    ];
    const expanded = () => toggles().map((b) => b.getAttribute("aria-expanded"));
    const unfoldAll = () => toggles().forEach((b) => fireEvent.click(b));
    const ALL_OPEN = ["true", "true", "true", "true"];

    afterEach(() => {
        vi.restoreAllMocks();
        vi.unstubAllGlobals();
    });

    it("stays open when the grid drops a column and rebuilds the panel, and when it gets the column back", async () => {
        let width = 900;
        const resized: (() => void)[] = [];
        vi.spyOn(HTMLElement.prototype, "clientWidth", "get").mockImplementation(() => width);
        vi.stubGlobal(
            "ResizeObserver",
            class {
                constructor(measure: () => void) {
                    resized.push(measure);
                }
                observe() {}
                disconnect() {}
            }
        );
        // A second connected tile, so the panel moves to another place in the grid with one column.
        rpc.ListIdentityAccountsCommand.mockResolvedValue([brokeredGithub("one")]);
        await openTile();
        await waitFor(() => expect(state("github")).toBe("On for 1 account"));
        unfoldAll();
        for (const next of [300, 900]) {
            const before = account();
            width = next;
            resized.forEach((measure) => measure());
            expect(account(), `rebuilt at ${next}`).not.toBe(before);
            expect(expanded(), `at ${next}`).toEqual(ALL_OPEN);
        }
    });

    it("stays open when the open tile's Reconnect is pressed", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue(LAPSED);
        rpc.MuxBusLoginCommand.mockReturnValue(new Promise(() => {}));
        await openTile();
        unfoldAll();
        fireEvent.click(screen.getByRole("button", { name: "Reconnect AgentMux" }));
        await waitFor(() => expect(rpc.MuxBusLoginCommand).toHaveBeenCalledTimes(1));
        expect(expanded()).toEqual(ALL_OPEN);
    });

    it("starts folded again after the tile is closed", async () => {
        await openTile();
        unfoldAll();
        fireEvent.click(tile().querySelector(".connector-card-disclosure")!);
        await waitFor(() => expect(document.querySelector(".tile-account")).toBeNull());
        fireEvent.click(tile().querySelector(".connector-card-disclosure")!);
        await waitFor(() => expect(account()).toBeTruthy());
        expect(expanded()).toEqual(["false", "false", "false", "false"]);
    });
});

describe("links and the filter", () => {
    function followLink() {
        const [meta, setMeta] = createSignal<Record<string, unknown>>({
            "connectors:card": "agentmux",
            "deeplink:focus": true,
        });
        const pane = {
            blockId: "conn",
            meta,
            setMeta: (p: Record<string, unknown>) => setMeta({ ...meta(), ...p }),
            sectionAtom: () => "accounts",
        };
        render(() => (
            <div data-blockid="conn">
                <ConnectorsList pane={pane as never} />
            </div>
        ));
    }

    it("opens the tile from a link", async () => {
        followLink();
        await waitFor(() => expect(rowIds()).toEqual(["messages", "github", "assistants"]));
    });

    it("opens the sign-in from a link when signed out, and starts nothing", async () => {
        rpc.MuxBusStatusCommand.mockResolvedValue(SIGNED_OUT);
        followLink();
        await screen.findByRole("group", { name: "Connect AgentMux" });
        expect(rpc.MuxBusLoginCommand).not.toHaveBeenCalled();
    });

    // The notice opens Connectors itself, so the card can be shown before the sign-in's status is read.
    it("keeps the card open when the status is read after the link", async () => {
        let read = (_: unknown) => {};
        const status = new Promise((resolve) => (read = resolve));
        rpc.MuxBusStatusCommand.mockReturnValue(status);
        followLink();
        await new Promise((r) => setTimeout(r, 100));
        read({ ...SIGNED_IN, signInEndsAt: Math.floor(Date.now() / 1000) + 24 * 3600 });
        await screen.findByRole("button", { name: "Sign in again" });
    });

    it.each(["AgentMux", "Cloud", "messages", "GitHub", "assistants", EMAIL])("is found by %s", async (word) => {
        render(() => <ConnectorsList />);
        await waitFor(() => expect(line()).toContain(EMAIL));
        fireEvent.input(screen.getByPlaceholderText(/filter/i), { target: { value: word } });
        await waitFor(() => expect(tile()).toBeTruthy());
    });

    it("is not found by review", async () => {
        render(() => <ConnectorsList />);
        await waitFor(() => expect(line()).toContain(EMAIL));
        fireEvent.input(screen.getByPlaceholderText(/filter/i), { target: { value: "review" } });
        await waitFor(() => expect(tile()).toBeNull());
    });
});
