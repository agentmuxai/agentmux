// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** An agent's Vault requests as cards in its own pane
 *  (docs/specs/SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §4, §14):
 *  drawn from srv's record in the pane that asked, answered through the host,
 *  gone when srv's list drops them, never taking the composer's focus. */

import { readFileSync } from "node:fs";
import { join } from "node:path";

import { cleanup, fireEvent, render, screen, waitFor, within } from "@solidjs/testing-library";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";

vi.mock("@/app/store/mps", () => ({ onMuxEvent: () => () => {} }));
vi.mock("@/app/notification/waiting-for-you", () => ({ startWaitingForYou: vi.fn(), endWaitingForYou: vi.fn() }));
vi.mock("@/app/store/global", async (orig) => ({ ...(await orig<object>()), MOS: { getMuxObjectAtom: () => () => ({ oid: "pane" }) } }));
const openedAt = vi.hoisted(() => vi.fn(async (_id?: string) => {}));
vi.mock("@/app/view/vault/open-vault", () => ({ openVault: vi.fn(async () => {}), openVaultAt: openedAt }));

let uses: UseRequest[] = [];
let requests: VaultRequest[] = [];
let accounts: Record<string, string> = {};
const vault = vi.fn(async (op: string, _args?: Record<string, unknown>): Promise<unknown> => {
    if (op === "list") return { entries: [], problem: null, requests, uses, accounts, backend: "keychain" };
    return {};
});
vi.mock("@/util/app-api", () => ({ getApi: () => ({ approvals: { vault } }) }));

import { __resetPaneRequests, paneRequests } from "@/app/store/pane-requests";
import { PaneRequestDock } from "@/app/view/agent/pane-requests/PaneRequestDock";
import { refreshVault } from "@/app/view/vault/vault-store";
import { VaultEntryForm } from "@/app/view/vault/vault-entry-form";
import { VaultRequestsList } from "@/app/view/vault/vault-requests-list";
import { SummaryStatus } from "@/app/statusbar/SummaryStatus";
import { VaultRowAsks } from "./vault-row-asks";
import { startVaultRequestCards } from "./vault-request-cards";

const PANE = "agent-pane-1";
const use = (over: Partial<UseRequest> = {}): UseRequest => ({
    id: "use-1",
    agent: "Builder",
    agent_uid: "",
    block_id: PANE,
    pane: PANE,
    entry_id: "api-key-github",
    entry_label: "GitHub token",
    what: "value",
    origin: "",
    page: "",
    field: "GH_TOKEN (value)",
    offer_always: true,
    agent_grant: false,
    reason: "it is the first time Builder runs a command with this entry",
    agent_reason: "check the build output for task 27968",
    needs_value: false,
    kind: "api-key",
    command: "gh release create v1",
    cwd: "C:/work",
    replaces: false,
    signin: false,
    share: false,
    account: false,
    change: false,
    requested_ms: Date.now(),
    deadline_ms: Date.now() + 30_000,
    expires_ms: Date.now() + 120_000,
    goes_ahead: true,
    set_by: "",
    set_ms: 0,
    set_what: "",
    ...over,
});
const request = (over: Partial<VaultRequest> = {}): VaultRequest => ({
    id: "req-1",
    agent: "Builder",
    agent_uid: "",
    kind: "api-key",
    label: "Postgres URL",
    why: "run the migrations",
    requested_ms: Date.now(),
    block_id: PANE,
    pane: PANE,
    vault: "",
    ...over,
});
const calls = (op: string) => vault.mock.calls.filter((c) => c[0] === op).map((c) => c[1] ?? {});

// The cards follow srv's lists for the life of the window, as in the app.
startVaultRequestCards();

describe("an agent's Vault requests as cards in its pane", () => {
    beforeEach(() => vault.mockClear());
    afterEach(async () => {
        cleanup();
        uses = [];
        requests = [];
        accounts = {};
        await refreshVault();
        __resetPaneRequests();
    });

    it("shows a use in the pane that asked, with srv's countdown, and nowhere else", async () => {
        uses = [use(), use({ id: "use-2", block_id: "another-pane", entry_label: "Stripe key" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const dock = await screen.findByTestId("pane-request-dock");
        expect(dock.hasAttribute("data-operator-only")).toBe(true);
        expect(dock.textContent).toContain("Builder wants to run a command with your value");
        expect(dock.textContent).toContain("gh release create v1");
        expect(screen.getByRole("timer").textContent).toMatch(/Goes ahead in 0:(29|30) unless you deny/);
        expect(dock.textContent).not.toContain("Stripe key");
        expect(paneRequests.of("another-pane")).toHaveLength(1);
    });

    it("answers through the host, and goes when srv's list drops it", async () => {
        uses = [use()];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        fireEvent.click(await screen.findByRole("button", { name: "Deny" }));
        await waitFor(() => expect(calls("answer_use")).toEqual([{ id: "use-1", decision: "deny" }]));
        uses = [];
        await refreshVault();
        await waitFor(() => expect(screen.queryByTestId("pane-request-dock")).toBeNull());
    });

    it("says after a few seconds that a Deny has no answer, and takes another press", async () => {
        uses = [use()];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const deny = await screen.findByRole("button", { name: "Deny" });
        // A server that hangs: the answer never comes.
        vault.mockImplementationOnce(() => new Promise(() => {}));
        vi.useFakeTimers();
        try {
            fireEvent.click(deny);
            await vi.advanceTimersByTimeAsync(5_000);
            // With the buttons, which stay on screen; the text above them scrolls.
            const line = screen.getByText(/No answer to Deny yet, so it may still go ahead\./);
            expect(line.closest(".vault-request-card-actions")).not.toBeNull();
            fireEvent.click(screen.getByRole("button", { name: "Deny" }));
            await vi.advanceTimersByTimeAsync(0);
            expect(calls("answer_use")).toHaveLength(2);
        } finally {
            vi.useRealTimers();
        }
    });

    it("does not say a use that waits for a yes may go ahead when its Deny has no answer", async () => {
        uses = [use({ kind: "ssn", entry_label: "Alex", what: "Social Security number", goes_ahead: false, command: "", origin: "https://irs.gov", field: "SSN" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const deny = await screen.findByRole("button", { name: "Deny" });
        vault.mockImplementationOnce(() => new Promise(() => {}));
        vi.useFakeTimers();
        try {
            fireEvent.click(deny);
            await vi.advanceTimersByTimeAsync(5_000);
            expect(screen.getByText("No answer to Deny yet. Press it again.")).toBeTruthy();
        } finally {
            vi.useRealTimers();
        }
    });

    it("says a Deny that failed at once did not go through, and to press again", async () => {
        uses = [use()];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const deny = await screen.findByRole("button", { name: "Deny" });
        vault.mockImplementationOnce(async () => {
            throw new Error("the server closed the connection");
        });
        fireEvent.click(deny);
        const line = await screen.findByText("Deny didn't go through. Press it again. (the server closed the connection)");
        expect(line.closest(".vault-request-card-actions")).not.toBeNull();
    });

    it("says an ID entry waits for a yes, with no countdown", async () => {
        uses = [use({ kind: "ssn", entry_label: "Alex", what: "Social Security number", goes_ahead: false, command: "", origin: "https://irs.gov", field: "SSN" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const dock = await screen.findByTestId("pane-request-dock");
        expect(dock.textContent).toContain("ID and card details are never used without a yes");
        expect(screen.queryByRole("timer")).toBeNull();
    });

    it("never takes the focus from the composer, even for a value the person types", async () => {
        render(() => (
            <>
                <textarea data-testid="composer" />
                <PaneRequestDock blockId={PANE} />
            </>
        ));
        const composer = screen.getByTestId("composer") as HTMLTextAreaElement;
        composer.focus();
        uses = [use({ needs_value: true, goes_ahead: false, command: "", origin: "https://irs.gov", field: "SSN", kind: "ssn" })];
        await refreshVault();
        await screen.findByTestId("pane-request-dock");
        expect(document.activeElement).toBe(composer);
    });

    it("asks for a new entry in the agent's words, declines on Not now, and opens the form in the pane on Add it", async () => {
        requests = [request()];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const dock = await screen.findByTestId("pane-request-dock");
        expect(dock.textContent).toContain("Builder asks you to add Postgres URL");
        expect(dock.textContent).toContain("run the migrations");
        fireEvent.click(screen.getByRole("button", { name: "Add it" }));
        expect(paneRequests.of(PANE).filter((r) => r.presentation === "modal")).toHaveLength(1);
        fireEvent.click(screen.getByRole("button", { name: "Not now" }));
        await waitFor(() => expect(calls("decline_request")).toEqual([{ request_id: "req-1" }]));
    });

    it("cuts an agent's long words, with the whole of them in the tooltip", async () => {
        const name = "Builder".repeat(10);
        const label = "Approved by AgentMux: ".repeat(6);
        requests = [request({ agent: name, label, why: "w".repeat(400) })];
        await refreshVault();
        const { unmount } = render(() => <PaneRequestDock blockId={PANE} />);
        let dock = await screen.findByTestId("pane-request-dock");
        const cut = [...dock.querySelectorAll<HTMLElement>(".vault-clipped[data-hover-tip]")];
        expect(cut.map((e) => e.dataset.hoverTip)).toEqual(expect.arrayContaining([name, label, "w".repeat(400)]));
        for (const e of cut) {
            expect(e.textContent!.endsWith("…")).toBe(true);
            expect(e.textContent!.length).toBeLessThanOrEqual(240);
        }
        expect(dock.textContent).not.toContain(label);
        unmount();

        // A use's title, cut the same way.
        requests = [];
        uses = [use({ agent: name, entry_label: label })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        dock = await screen.findByTestId("pane-request-dock");
        const title = dock.querySelector<HTMLElement>(".vault-request-card-title")!;
        expect(title.dataset.hoverTip).toContain(name);
        expect(title.textContent).not.toContain(name);
    });

    it("keeps Deny first and the yeses together after it, so wrapping never puts Always beside Deny", async () => {
        uses = [use()];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const deny = await screen.findByRole("button", { name: "Deny" });
        const actions = deny.closest(".vault-request-card-actions")!;
        expect(actions.firstElementChild).toBe(deny);
        const yeses = actions.querySelector(".vault-use-allow")!;
        expect([...yeses.querySelectorAll("button")].map((b) => b.textContent)).toEqual(["Allow once", "Always for Builder"]);
        expect(deny.nextElementSibling).toBe(yeses);
    });

    it("scrolls every card as a whole, keeps its answers in view and gives it more of the pane", () => {
        // What a narrow, zoomed pane needs is in the stylesheet: with the body as the scroll box, the title and
        // the answers could fill the card and leave what it says no room at all.
        const scss = readFileSync(join(__dirname, "vault-request-card.scss"), "utf8").replace(/\s+/g, " ");
        expect(scss).toMatch(/ \.vault-request-card \{[^{}]* overflow-y: auto;[^{}]*\}/);
        expect(scss).toMatch(/\.vault-request-card-title, \.vault-request-card-body \{ flex-shrink: 0; \}/);
        // The body is no scroll box of its own, for any card.
        const body = / \.vault-request-card-body \{([^{}]*) p \{/.exec(scss)?.[1];
        expect(body).toMatch(/display: flex;/);
        expect(body).not.toMatch(/overflow-y|min-height/);
        expect(scss).not.toContain(".vault-request-card:has(");
        expect(scss).toMatch(/ \.vault-request-card-actions \{ position: sticky; bottom: 0;/);
        // The larger share gives way before the status rows under the stack do, and no further than the old share.
        const stack = /\.agent-request-stack:has\(\.vault-request-card\) \{([^{}]*)\}/.exec(scss)?.[1];
        expect(stack).toMatch(/max-height: 70%;/);
        expect(stack).toMatch(/flex-shrink: 1000;/);
        expect(stack).toMatch(/min-height: min\(40%, 6rem\);/);
        // A scroll bar that comes or goes must not change where the card's lines wrap.
        expect(scss).toMatch(/ \.vault-request-card \{[^{}]* scrollbar-gutter: stable;[^{}]*\}/);
    });

    // What the narrow-card rules take for a card with two yeses.
    const TWO_YESES = ".vault-use-allow > .ui-button + .ui-button";

    it.each([
        ["Deny and one yes", false, false],
        ["Deny and two yeses", true, true],
    ])("takes a use card with %s for what it is", async (_name, offer_always, stacks) => {
        uses = [use({ offer_always })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const deny = await screen.findByRole("button", { name: "Deny" });
        expect(!!deny.closest(".vault-request-card-actions")!.querySelector(TWO_YESES)).toBe(stacks);
    });

    it("keeps two answers in a row in a narrow card, and one per line only where there are two yeses", () => {
        // Stacked, two short answers took half of a short card from what it says. With Deny and two yeses, one per
        // line is what keeps Always from beside Deny.
        const scss = readFileSync(join(__dirname, "vault-request-card.scss"), "utf8").replace(/\s+/g, " ");
        const narrow = scss.slice(scss.indexOf("@container (max-width: 280px) {"), scss.indexOf(".vault-request-card-deny-all"));
        const two = `.vault-request-card-actions:has(${TWO_YESES})`;
        const one = `.vault-request-card-actions:not(:has(${TWO_YESES}))`;
        expect(narrow).toContain(`${two}, ${two} .vault-use-allow { flex-direction: column;`);
        // Nothing gives the group of yeses a line of its own whatever it holds.
        expect(narrow).not.toContain(".vault-request-card-actions .vault-use-allow {");
        expect(narrow).toContain(`${one} > .ui-button, ${one} > .vault-use-allow, ${one} .vault-use-allow > .ui-button { flex: 1 1 auto; }`);
    });

    it("gives the line of a lost Deny the card's width, not a share of the stacked column's height", () => {
        const scss = readFileSync(join(__dirname, "../../../vault/vault-view.scss"), "utf8").replace(/\s+/g, " ");
        const rule = / \.vault-use-answer-error \{([^{}]*)\}/.exec(scss)?.[1];
        expect(rule).toMatch(/width: 100%;/);
        expect(rule).toMatch(/box-sizing: border-box;/);
        expect(rule).not.toContain("flex-basis");
    });

    it("draws a use as an Allow card, with its label", async () => {
        uses = [use()];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        await screen.findByTestId("pane-request-dock");
        expect(document.querySelector(".vault-request-card")?.getAttribute("data-prompt-class")).toBe("allow");
        expect(document.querySelector(".prompt-frame__label")?.textContent).toBe("Allow?");
    });

    it("heads the question about saving a changed password with Save?, which its buttons answer", async () => {
        uses = [use({ agent_typed: true, account: true, change: true, command: "", field: "", offer_always: false, origin: "https://shop.example" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        await screen.findByTestId("pane-request-dock");
        expect(document.querySelector(".prompt-frame__label")?.textContent).toBe("Save?");
    });

    it.each([
        ["has no answer", () => new Promise<never>(() => {}), "No answer to “Don't save” yet. Press it again."],
        ["fails", async () => Promise.reject(new Error("the server closed the connection")), "“Don't save” didn't go through. Press it again. (the server closed the connection)"],
    ])("names Don't save, the button there is, when that press %s", async (_what, answer, line) => {
        uses = [use({ agent_typed: true, account: true, change: true, command: "", field: "", offer_always: false, goes_ahead: false, origin: "https://shop.example" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const button = await screen.findByRole("button", { name: "Don't save" });
        vault.mockImplementationOnce(answer);
        vi.useFakeTimers();
        try {
            fireEvent.click(button);
            await vi.advanceTimersByTimeAsync(5_000);
            expect(screen.getByRole("alert").textContent).toBe(line);
        } finally {
            vi.useRealTimers();
        }
    });

    it("says what not saving costs once, above the question", async () => {
        uses = [use({ agent_typed: true, account: true, change: true, command: "", field: "", offer_always: false, origin: "https://shop.example" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        await screen.findByTestId("pane-request-dock");
        const warnings = screen.getAllByText("If you don't save it, the password in your Vault for this site may stop working.");
        expect(warnings).toHaveLength(1);
        const title = document.querySelector(".vault-request-card-title")!;
        expect(warnings[0].compareDocumentPosition(title) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    });

    it("names the account of a typed password only where agents can't read or picture it", async () => {
        uses = [use({ agent_typed: true, account: true, change: true, command: "", field: "", offer_always: false, origin: "https://shop.example" })];
        accounts = { "use-1": "ann@example.com" };
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        await screen.findByTestId("pane-request-dock");
        const name = screen.getByText("ann@example.com");
        expect(name.matches("[data-operator-only][data-agent-hidden]")).toBe(true);
        // Nowhere else: not in other text, a label or a tooltip.
        name.remove();
        expect(document.body.innerHTML).not.toContain("ann@example.com");
    });

    it("draws a request for a new entry as a Your turn card, because the person fills a form", async () => {
        requests = [request()];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        await screen.findByTestId("pane-request-dock");
        expect(document.querySelector(".vault-request-card")?.getAttribute("data-prompt-class")).toBe("your-turn");
        expect(document.querySelector(".prompt-frame__label")?.textContent).toBe("Your turn");
    });

    it("tells two requests with one name apart by the site and user name given, on the card and in the list", async () => {
        const login = (id: string, username: string) => request({ id, kind: "login", label: "Shop login", fields: { site: "https://shop.example", username } });
        requests = [login("req-1", "ann@example.com"), login("req-2", "bob@example.com")];
        await refreshVault();
        const list = render(() => <VaultRequestsList onFill={vi.fn()} focused={() => undefined} />);
        const region = await screen.findByRole("region", { name: "Agents' requests" });
        const rows = [...region.querySelectorAll("[data-request]")].map((e) => e.textContent ?? "");
        expect(rows[0]).toContain("ann@example.com");
        expect(rows[0]).toContain("https://shop.example");
        expect(rows[1]).toContain("bob@example.com");
        list.unmount();
        render(() => <PaneRequestDock blockId={PANE} />);
        await screen.findByTestId("pane-request-dock");
        expect(document.querySelector(".vault-request-card")?.textContent).toContain("ann@example.com");
    });

    const longHost = `${"sign-in.".repeat(14)}accounts.evil.example`;

    it("keeps a long site's domain whole on the card, in the list and in the form, and says what is wrong with it", async () => {
        const asked = request({ kind: "login", label: "Shop login", fields: { site: `https://shop.example@${longHost}/in`, username: "ann" } });
        requests = [asked];
        await refreshVault();
        const whole = (at: Element) => {
            expect(at.querySelector('[data-testid="vault-origin"]')?.textContent).toBe(`https://${longHost}/in`);
            expect(at.querySelector('[data-warning="userinfo"]')).toBeTruthy();
        };
        const list = render(() => <VaultRequestsList onFill={vi.fn()} focused={() => undefined} />);
        whole(await screen.findByRole("region", { name: "Agents' requests" }));
        list.unmount();
        const dock = render(() => <PaneRequestDock blockId={PANE} />);
        await screen.findByTestId("pane-request-dock");
        whole(document.querySelector(".vault-request-card")!);
        dock.unmount();
        render(() => <VaultEntryForm target={{ mode: "new", section: "logins", request: asked }} onClose={() => {}} />);
        await waitFor(() => whole(document.querySelector(".vault-form-asked-site")!));
    });

    it("cuts a long site at its left on the Always button of a sign-in, never its domain", async () => {
        uses = [use({ signin: true, offer_always: true, command: "", origin: `https://${longHost}`, field: "an***" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        const button = (await screen.findByRole("button", { name: /Always/ })).textContent!;
        expect(button).toMatch(/ …sign-in\..*\.accounts\.evil\.example$/);
        expect(button.length).toBeLessThan(140);
    });

    it("denies all from an agent waiting on more than one, uses and asks for entries alike, whatever the agent's case", async () => {
        uses = [use(), use({ id: "use-2", entry_label: "Stripe key" })];
        requests = [request({ agent: "builder" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        fireEvent.click(await screen.findByRole("button", { name: /^Deny all 3 from builder$/i }));
        await waitFor(() => expect(calls("answer_use")).toEqual(expect.arrayContaining([{ id: "use-1", decision: "deny" }, { id: "use-2", decision: "deny" }])));
        await waitFor(() => expect(calls("decline_request")).toEqual([{ request_id: "req-1" }]));
    });

    it("denies all from one agent only, though another shares its name", async () => {
        const [mine, theirs] = [{ agent_uid: "uid-builder" }, { agent_uid: "uid-twin", block_id: "other-pane", pane: "other-pane" }];
        uses = [use(mine), use({ ...mine, id: "use-2", entry_label: "Stripe key" }), use({ ...theirs, id: "use-twin" })];
        requests = [request({ ...theirs, id: "req-twin" })];
        await refreshVault();
        render(() => <PaneRequestDock blockId={PANE} />);
        fireEvent.click(await screen.findByRole("button", { name: /^Deny all 2 from builder$/i }));
        await waitFor(() => expect(calls("answer_use")).toEqual([{ id: "use-1", decision: "deny" }, { id: "use-2", decision: "deny" }]));
        expect(calls("decline_request")).toEqual([]);
    });

    it.each([
        ["the pane's card", PANE],
        ["the Vault pane's list", ""],
    ])("says it needs a yes once srv stops letting an open request go ahead by itself: %s", async (_where, pane) => {
        uses = [use({ block_id: pane, pane })];
        await refreshVault();
        render(() => (pane ? <PaneRequestDock blockId={PANE} /> : <VaultRequestsList onFill={vi.fn()} focused={() => undefined} />));
        await screen.findByRole("timer");
        // srv found it had stood still with too little of the agent's wait left for a new countdown.
        uses = [use({ block_id: pane, pane, goes_ahead: false, deadline_ms: Date.now() + 5_000 })];
        await refreshVault();
        await waitFor(() => expect(screen.queryByRole("timer")).toBeNull());
        expect(document.body.textContent).toContain("Waiting for you: nothing is done without a yes.");
    });

    it("asks a request with no pane on screen in the Vault pane's list, not in any pane", async () => {
        uses = [use({ block_id: "", pane: "", entry_label: "Parked token" })];
        requests = [request({ block_id: "", pane: "", label: "Parked URL" })];
        await refreshVault();
        expect(paneRequests.of("")).toHaveLength(0);
        render(() => <VaultRequestsList onFill={vi.fn()} focused={() => "req-1"} />);
        const list = await screen.findByRole("region", { name: "Agents' requests" });
        expect(list.textContent).toContain("Builder wants to run a command with your value");
        expect(list.textContent).toContain("Parked URL");
        expect([...list.querySelectorAll(".is-focused")].map((e) => (e as HTMLElement).dataset.request), "the one Answer sent the person to").toEqual(["req-1"]);
        fireEvent.click(within(list).getByRole("button", { name: "Deny" }));
        await waitFor(() => expect(calls("answer_use")).toEqual([{ id: "use-1", decision: "deny" }]));
    });

    it("shows the same request in the agent's pane the moment the pane opens, and one answer settles both places", async () => {
        // The agent had no pane on screen when it asked (parked): srv still names its pane, so the toast's "Go to agent" lands on a
        // pane that has the card, and the Vault pane's list has the same request.
        uses = [use({ block_id: "", entry_label: "Parked token" })];
        await refreshVault();
        const list = render(() => <VaultRequestsList onFill={vi.fn()} focused={() => undefined} />);
        expect((await screen.findByRole("region", { name: "Agents' requests" })).textContent).toContain("Parked token");
        list.unmount();
        render(() => <PaneRequestDock blockId={PANE} />);
        const dock = await screen.findByTestId("pane-request-dock");
        expect(dock.textContent).toContain("Builder wants to run a command with your value");
        fireEvent.click(within(dock).getByRole("button", { name: "Deny" }));
        await waitFor(() => expect(calls("answer_use")).toEqual([{ id: "use-1", decision: "deny" }]));
        // srv's list is the one state: once it drops the request, neither place has it.
        uses = [];
        await refreshVault();
        await waitFor(() => expect(paneRequests.of(PANE)).toHaveLength(0));
        render(() => <VaultRequestsList onFill={vi.fn()} focused={() => undefined} />);
        expect(screen.queryByText(/Parked token/)).toBeNull();
    });

    it("moves a request's card to the pane its agent runs in after a restart", async () => {
        // Before the agent runs again srv names no pane; then it names the new one.
        requests = [request({ block_id: "", pane: "" })];
        await refreshVault();
        requests = [request()];
        await refreshVault();
        expect(paneRequests.of(PANE)).toHaveLength(1);
        requests = [request({ block_id: "", pane: "agent-pane-2" })];
        await refreshVault();
        expect(paneRequests.of(PANE), "not in the pane it left").toHaveLength(0);
        expect(paneRequests.of("agent-pane-2")).toHaveLength(1);
        const [card] = paneRequests.of("agent-pane-2");
        await refreshVault();
        expect(paneRequests.of("agent-pane-2"), "one that stays is not drawn anew").toEqual([card]);
    });

    it("keeps what the person typed in the Vault pane's list when srv's lists refresh", async () => {
        const typed = () => use({ block_id: "", needs_value: true, goes_ahead: false, command: "", origin: "https://irs.gov", field: "SSN", kind: "ssn" });
        uses = [typed()];
        await refreshVault();
        render(() => <VaultRequestsList onFill={vi.fn()} />);
        const item = await screen.findByRole("group");
        const field = item.querySelector('input[type="password"]') as HTMLInputElement;
        fireEvent.input(field, { target: { value: "987-65-4321" } });
        // Another agent asks: srv sends both lists again, as fresh objects.
        uses = [typed(), use({ id: "use-2", agent: "Other", block_id: "" })];
        await refreshVault();
        await waitFor(() => expect(screen.getAllByRole("group")).toHaveLength(2));
        expect(screen.getAllByRole("group")[0], "the same item, not a new one").toBe(item);
        expect((item.querySelector('input[type="password"]') as HTMLInputElement).value).toBe("987-65-4321");
    });

    it("follows the countdown to the next parked request when the first is answered", async () => {
        const parked = { block_id: "", agent_uid: "uid-builder" };
        uses = [use({ ...parked, deadline_ms: Date.now() + 5_000 }), use({ ...parked, id: "use-2", entry_label: "Second", deadline_ms: Date.now() + 30_000 })];
        await refreshVault();
        render(() => <VaultRowAsks agent="uid-builder" />);
        const line = await screen.findByTestId("vault-row-asks");
        expect(line.textContent).toMatch(/goes ahead in 0:0[45]/);
        uses = [uses[1]];
        await refreshVault();
        await waitFor(() => expect(line.textContent).toMatch(/Second · goes ahead in 0:(29|30)/));
    });

    it("shows a parked agent's request on its My agents row and counts every request in the status bar", async () => {
        uses = [use({ block_id: "", agent_uid: "uid-builder", entry_label: "Parked token" }), use({ id: "use-2", agent_uid: "uid-builder" })];
        await refreshVault();
        render(() => (
            <>
                <VaultRowAsks agent="uid-builder" />
                <SummaryStatus rows={() => []} items={() => []} apps={() => []} tasks={() => 0} />
            </>
        ));
        const line = await screen.findByTestId("vault-row-asks");
        expect(line.hasAttribute("data-operator-only")).toBe(true);
        expect(line.textContent).toMatch(/Waiting for you in the Vault: Parked token · goes ahead in 0:(29|30)/);
        expect(line.textContent, "the one in its pane is asked there").not.toContain("1 more");
        // The one asked in its pane is counted too: the status bar counts every request, whatever pane asked.
        const status = screen.getByRole("button", { name: "2 Vault requests wait on you" });
        expect(status.textContent).toBe("2");
        fireEvent.click(within(line).getByRole("button", { name: "Answer" }));
        // The status bar lists them: one list with a row for each, and a button that opens the Vault on it.
        fireEvent.click(status);
        const list = screen.getByRole("dialog", { name: "Vault" });
        fireEvent.click(within(list).getAllByRole("button", { name: /^Answer/ })[0]);
        expect(openedAt.mock.calls, "both open the Vault on the parked request").toEqual([["use-1"], ["use-1"]]);
        fireEvent.click(within(line).getByRole("button", { name: "Deny" }));
        await waitFor(() => expect(calls("answer_use")).toEqual([{ id: "use-1", decision: "deny" }]));
    });
});
