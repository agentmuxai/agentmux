// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import type { Account } from "@/app/view/identity/identity-model";
import { createRoot, createSignal } from "solid-js";
import { describe, expect, it, vi } from "vitest";
import { openPaneModal } from "@/app/store/pane-requests";
import { useAccountBinding, type AccountBindingDeps } from "./useAccountBinding";

vi.mock("@/app/store/pane-requests", () => ({ openPaneModal: vi.fn() }));

const oauth = (id: string, email: string, updated = "2026-09-01"): Account =>
    ({
        id,
        name: id,
        provider: "claude",
        kind: "oauth",
        secret_ref: { backend: "oauth_config_dir" },
        context: { email },
        status: "valid",
        updated_at: updated,
    }) as unknown as Account;

const flush = () => new Promise((r) => setTimeout(r, 0));

function mount(opts: {
    accounts: Account[];
    links?: Array<{ provider: string; account_id: string }>;
    listFails?: boolean;
    pending?: string;
    switchResult?: { status: string; account_label: string; failed: string[] };
    quota?: Record<string, string>;
    provider?: string;
    signedOut?: boolean;
    busy?: boolean;
    route?: "vertex" | "key";
}) {
    const switchAccount = vi.fn(async () => opts.switchResult ?? { status: "switched", account_label: "", failed: [] });
    const notify = vi.fn();
    const bind = vi.fn<(account: Account) => Promise<void>>(async () => {});
    const showPicker = vi.fn();
    const signInAnother = vi.fn<(blockId: string, onSignedIn: (accountId: string) => void, providerId?: string) => void>();
    const onLogin = vi.fn();
    let push: ((list: Account[]) => void) | undefined;
    const deps: AccountBindingDeps = {
        loadAccounts: () => opts.accounts,
        subscribeAccountChanges: (cb) => {
            push = cb;
            return () => {};
        },
        listIdentities: async () => {
            if (opts.listFails) throw new Error("down");
            return opts.links ?? [];
        },
        showPicker,
        switchAccount,
        quotaNote: (id) => opts.quota?.[id],
        notify,
        prepNow: async () => ({ ended: true }),
        signInAnother,
    };
    const root = createRoot((dispose) => {
        const [agentId, setAgentId] = createSignal<string | undefined>("agent-1");
        const b = useAccountBinding({
            blockId: "block-1",
            agentDefinitionId: agentId,
            providerId: () => opts.provider ?? "claude",
            bindExistingAccount: bind,
            pendingAccountId: () => opts.pending,
            signedOut: () => !!opts.signedOut,
            busy: () => !!opts.busy,
            onLogin,
            route: () => opts.route,
            deps,
        });
        return { ...b, setAgentId, dispose };
    });
    return { ...root, bind, showPicker, switchAccount, notify, signInAnother, onLogin, push: (l: Account[]) => push?.(l) };
}

describe("useAccountBinding", () => {
    it("opens Sign in with another account as a pane modal that nothing waits on", async () => {
        // No signInAnother override: the real one, with the pane-requests module doubled.
        const m = mount({ accounts: [oauth("acc-a", "a@x")] });
        const real = await import("./useAccountBinding");
        const b = createRoot(() =>
            real.useAccountBinding({
                blockId: "block-9",
                agentDefinitionId: () => "agent-1",
                providerId: () => "claude",
                bindExistingAccount: async () => {},
                deps: { loadAccounts: () => [oauth("acc-a", "a@x")], subscribeAccountChanges: () => () => {}, listIdentities: async () => [], showPicker: m.showPicker },
            })
        );
        b.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        items.find((i) => i.label === "Sign in with another account…")!.click!();
        // The person opened it themselves: no waiting tone, badge or OS notification for it.
        expect(openPaneModal).toHaveBeenCalledWith("block-9", expect.any(Function), expect.any(Object), { source: "signin", waits: false, operatorOnly: true });
        m.dispose();
    });

    it("offers the other valid OAuth accounts, never the one already linked", async () => {
        const m = mount({
            accounts: [oauth("acc-a", "a@x"), oauth("acc-b", "b@x")],
            links: [{ provider: "claude", account_id: "acc-a" }],
        });
        await flush();
        expect(m.bindCandidates().map((a) => a.id)).toEqual(["acc-b"]);
        expect(m.authEmail()).toBe("a@x");
        m.dispose();
    });

    it("offers the linked account too while the agent is signed out, and binding it starts the agent", async () => {
        const m = mount({
            accounts: [oauth("acc-a", "a@x")],
            links: [{ provider: "claude", account_id: "acc-a" }],
            signedOut: true,
        });
        await flush();
        expect(m.bindCandidates().map((a) => a.id)).toEqual(["acc-a"]);
        m.onBindAccount();
        expect(m.bind).toHaveBeenCalledWith(expect.objectContaining({ id: "acc-a" }));
        m.dispose();
    });

    it("reads a failed identity lookup as no linked account", async () => {
        const m = mount({ accounts: [oauth("acc-a", "a@x")], listFails: true });
        await flush();
        expect(m.authEmail()).toBeUndefined();
        expect(m.bindCandidates().map((a) => a.id)).toEqual(["acc-a"]);
        m.dispose();
    });

    it("adopt with a single candidate binds it at once", async () => {
        const m = mount({ accounts: [oauth("acc-a", "a@x")] });
        await flush();
        m.onBindAccount();
        expect(m.bind).toHaveBeenCalledWith(expect.objectContaining({ id: "acc-a" }));
        expect(m.showPicker).not.toHaveBeenCalled();
        m.dispose();
    });

    it("switch never binds directly: it opens the picker at the click", async () => {
        const m = mount({ accounts: [oauth("acc-a", "a@x")] });
        await flush();
        const ev = new MouseEvent("click");
        m.onSwitchAccount(ev);
        expect(m.bind).not.toHaveBeenCalled();
        expect(m.showPicker).toHaveBeenCalledTimes(1);
        expect(m.showPicker.mock.calls[0][1]).toBe(ev);
        m.dispose();
    });

    it("the switch menu lists every signed-in account of the provider, the current one checked, with quota notes", async () => {
        const m = mount({
            accounts: [oauth("acc-a", "a@x", "2026-09-02"), oauth("acc-b", "b@x"), { ...oauth("acc-c", "c@x"), status: "expired" } as Account],
            links: [{ provider: "claude", account_id: "acc-a" }],
            quota: { "acc-b": "out of quota until Sun 7:00 PM" },
        });
        await flush();
        expect(m.canSwitchAccount()).toBe(true);
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        expect(items.map((i) => [i.label, i.checked, i.sublabel])).toEqual([
            ["a@x", true, undefined],
            ["b@x", false, "out of quota until Sun 7:00 PM"],
            [undefined, undefined, undefined],
            ["Sign in again", undefined, undefined],
            ["Sign in with another account…", undefined, undefined],
        ]);
        expect(items[2].type).toBe("separator");
        m.dispose();
    });

    it("a lone linked account has nothing to switch to, except signing in again or another (a provider with accounts only)", async () => {
        const claude = mount({ accounts: [oauth("acc-a", "a@x")], links: [{ provider: "claude", account_id: "acc-a" }] });
        await flush();
        expect(claude.canSwitchAccount()).toBe(true);
        claude.onSwitchAccount(new MouseEvent("click"));
        const items = claude.showPicker.mock.calls[0][0] as ContextMenuItem[];
        expect(items.map((i) => i.label)).toEqual(["a@x", undefined, "Sign in again", "Sign in with another account…"]);
        claude.dispose();

        const other = mount({ accounts: [], provider: "opencode" });
        await flush();
        expect(other.canSwitchAccount()).toBe(false);
        other.onSwitchAccount(new MouseEvent("click"));
        expect(other.showPicker).not.toHaveBeenCalled();
        other.dispose();
    });

    it("\"Sign in with another account…\" signs in, then switches the agent to the new account", async () => {
        const m = mount({
            accounts: [oauth("acc-a", "a@x"), oauth("acc-new", "n@x")],
            links: [{ provider: "claude", account_id: "acc-a" }],
        });
        await flush();
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        items.find((i) => i.label === "Sign in with another account…")!.click!();
        expect(m.signInAnother).toHaveBeenCalledTimes(1);
        // It runs in this agent's pane, not the window.
        expect(m.signInAnother.mock.calls[0][0]).toBe("block-1");
        expect(m.switchAccount).not.toHaveBeenCalled();
        // The sign-in completes with the new account's id.
        m.signInAnother.mock.calls[0][1]("acc-new");
        await flush();
        expect(m.switchAccount).toHaveBeenCalledWith("agent-1", "acc-new");
        m.dispose();
    });

    it("an Antigravity agent's chip menu offers Sign in with another account…, and says which provider to sign in to (task #49920)", async () => {
        const m = mount({ accounts: [], provider: "agy" });
        await flush();
        expect(m.canSwitchAccount()).toBe(true);
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        items.find((i) => i.label === "Sign in with another account…")!.click!();
        expect(m.signInAnother).toHaveBeenCalledTimes(1);
        expect(m.signInAnother.mock.calls[0][2]).toBe("agy");
        m.dispose();
    });

    it("a Copilot agent with one account has the menu: its account checked and Sign in again (adding another waits for the keychain check)", async () => {
        const gh = { ...oauth("acc-gh", "octo"), provider: "copilot" } as unknown as Account;
        const m = mount({ accounts: [gh], provider: "copilot", links: [{ provider: "copilot", account_id: "acc-gh" }] });
        await flush();
        expect(m.canSwitchAccount()).toBe(true);
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        expect(items.map((i) => i.label)).toEqual(["octo", undefined, "Sign in again"]);
        expect(items[0].checked).toBe(true);
        items.find((i) => i.label === "Sign in again")!.click!();
        expect(m.onLogin).toHaveBeenCalledTimes(1);
        expect(m.signInAnother).not.toHaveBeenCalled();
        m.dispose();
    });

    it("while the pane is working, Sign in again is disabled until the turn ends; account switches stay offered", async () => {
        const m = mount({
            accounts: [oauth("acc-a", "a@x"), oauth("acc-b", "b@x")],
            links: [{ provider: "claude", account_id: "acc-a" }],
            busy: true,
        });
        await flush();
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        const again = items.find((i) => i.label === "Sign in again")!;
        expect(again.enabled).toBe(false);
        expect(again.sublabel).toBe("when this turn ends");
        expect(again.click).toBeUndefined();
        expect(m.onLogin).not.toHaveBeenCalled();
        // Switching accounts is srv's to queue until the turn ends, so its row stays live.
        const other = items.find((i) => i.label === "b@x")!;
        expect(other.enabled).not.toBe(false);
        other.click!();
        await flush();
        expect(m.switchAccount).toHaveBeenCalledWith("agent-1", "acc-b");
        m.dispose();
    });

    it("an agent on a hand-chosen route says so in its menu, and that another account leaves it; no value is shown", async () => {
        const m = mount({ accounts: [], provider: "agy", route: "vertex" });
        await flush();
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        const route = items.find((i) => i.label === "Running via Google Cloud (Vertex)")!;
        expect(route.enabled).toBe(false);
        expect(items.find((i) => i.label === "Sign in with another account…")!.sublabel).toBe("Doesn't change the route");
        const plain = mount({ accounts: [], provider: "agy" });
        await flush();
        plain.onSwitchAccount(new MouseEvent("click"));
        const rows = plain.showPicker.mock.calls[0][0] as ContextMenuItem[];
        expect(rows.find((i) => i.label === "Sign in with another account…")!.sublabel).toBeUndefined();
        expect(rows.some((i) => i.enabled === false)).toBe(false);
        m.dispose();
        plain.dispose();
    });

    it("a signed-out agent's chip menu has Log in and the accounts it could use", async () => {
        const m = mount({
            accounts: [oauth("acc-b", "b@x")],
            signedOut: true,
        });
        await flush();
        expect(m.canSwitchAccount()).toBe(true);
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        expect(items.map((i) => i.label)).toEqual(["b@x", undefined, "Log in", "Sign in with another account…"]);
        items.find((i) => i.label === "Log in")!.click!();
        expect(m.onLogin).toHaveBeenCalledTimes(1);
        items.find((i) => i.label === "b@x")!.click!();
        await flush();
        expect(m.switchAccount).toHaveBeenCalledWith("agent-1", "acc-b");
        m.dispose();
    });

    it("a signed-in agent's menu has no Log in", async () => {
        const m = mount({ accounts: [oauth("acc-a", "a@x"), oauth("acc-b", "b@x")], links: [{ provider: "claude", account_id: "acc-a" }] });
        await flush();
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        expect(items.map((i) => i.label)).not.toContain("Log in");
        m.dispose();
    });

    it("picking an account asks srv to switch and says so when it waits for the turn", async () => {
        const m = mount({
            accounts: [oauth("acc-a", "a@x"), oauth("acc-b", "b@x")],
            links: [{ provider: "claude", account_id: "acc-a" }],
            switchResult: { status: "queued", account_label: "b@x", failed: [] },
        });
        await flush();
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        items.find((i) => i.label === "b@x")!.click!();
        await flush();
        expect(m.switchAccount).toHaveBeenCalledWith("agent-1", "acc-b");
        expect(m.notify).toHaveBeenCalledWith("info", "Switching to b@x after this turn", expect.any(String));
        // The account it is on is not a switch.
        items.find((i) => i.label === "a@x")!.click!();
        await flush();
        expect(m.switchAccount).toHaveBeenCalledTimes(1);
        m.dispose();
    });

    it("picking the account it is on, while a switch waits, cancels the switch", async () => {
        const m = mount({
            accounts: [oauth("acc-a", "a@x"), oauth("acc-b", "b@x")],
            links: [{ provider: "claude", account_id: "acc-a" }],
            pending: "acc-b",
            switchResult: { status: "unchanged", account_label: "a@x", failed: [] },
        });
        await flush();
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        items.find((i) => i.label === "a@x")!.click!();
        await flush();
        expect(m.switchAccount).toHaveBeenCalledWith("agent-1", "acc-a");
        expect(m.notify).toHaveBeenCalledWith("info", "Staying on a@x", expect.any(String));
        m.dispose();
    });

    it("names same-email accounts with their organisation, in the chip and the menu", async () => {
        const inOrg = (id: string, organization: string): Account => ({ ...oauth(id, "me@x"), context: { email: "me@x", organization } }) as Account;
        const m = mount({
            accounts: [inOrg("acc-1", "Personal"), inOrg("acc-2", "Acme Team")],
            links: [{ provider: "claude", account_id: "acc-2" }],
            pending: "acc-1",
        });
        await flush();
        expect(m.authEmail()).toBe("me@x (Acme Team)");
        expect(m.pendingAccountLabel()).toBe("me@x (Personal)");
        m.onSwitchAccount(new MouseEvent("click"));
        const items = m.showPicker.mock.calls[0][0] as ContextMenuItem[];
        expect(items.filter((i) => i.type === "checkbox").map((i) => i.label).sort()).toEqual(["me@x (Acme Team)", "me@x (Personal)"]);
        m.dispose();
    });

    it("follows live account changes", async () => {
        const m = mount({ accounts: [] });
        await flush();
        expect(m.bindCandidates()).toEqual([]);
        m.push([oauth("acc-new", "n@x")]);
        expect(m.bindCandidates().map((a) => a.id)).toEqual(["acc-new"]);
        m.dispose();
    });

    it("re-resolves the linked account when the agent id changes", async () => {
        const m = mount({ accounts: [oauth("acc-a", "a@x")], links: [{ provider: "claude", account_id: "acc-a" }] });
        await flush();
        expect(m.authEmail()).toBe("a@x");
        m.setAgentId(undefined);
        await flush();
        expect(m.authEmail()).toBeUndefined();
        m.dispose();
    });
});
