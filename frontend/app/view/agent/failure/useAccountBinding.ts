// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Split out of agent-view.tsx (SPEC_LARGE_FILE_MODULE_ANALYSIS_2026_09_30.md §3.5 step 9).

import { useAccountEpisodes, episodeReason } from "@/app/store/account-availability";
import { ContextMenuModel } from "@/app/store/contextmenu";
import { pushNotification } from "@/app/store/flash-notifications";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import {
    accountLabel,
    boundAccountEmail,
    loadAccounts,
    subscribeAccountChanges,
    type Account,
} from "@/app/view/identity/identity-model";
import { notifyLinksChanged } from "@/app/view/identity/account-agents";
import { openPaneModal } from "@/app/store/pane-requests";
import { createEffect, createMemo, createSignal, on, onCleanup, type Accessor } from "solid-js";
import { resolveProviderAlias } from "../providers";
import { accountsCanAddAnother, providerHasAccounts } from "../providers/add-another-account";
import { getBlockMetaKeyAtom } from "@/app/store/global";
import { isContainerAgentMode } from "@/util/runtime-kind";
import { lastLinkedAccountId } from "../providers/provider-id-aliases";
import { accountPickerItems, planBind, type BindMode } from "./account-picker";
import { AnotherAccountLogin } from "./AnotherAccountLogin";
import { useAddressControl } from "./useAddressControl";
import type { AddressControl } from "../components/typed-address";
import type { RunIdentity } from "../components/run-identity";
import { computeAccountBindCandidates } from "./bind-account-candidates";
import { boundLabel, boundUser, chipLabel, currentAccountId, menuChoices, menuRow } from "./key-accounts";
import { usePrepWindow, type PrepMeta } from "./prep-window";
import { switchNotice } from "./switch-notice";
import { t } from "@/app/i18n/i18n";

/** Where the hook reads accounts and links from, and how it shows its picker; real ones by default. */
export interface AccountBindingDeps {
    loadAccounts: () => Account[];
    subscribeAccountChanges: (cb: (list: Account[]) => void) => () => void;
    listIdentities: (agentId: string) => Promise<Array<{ provider: string; account_id: string }>>;
    showPicker: (items: ContextMenuItem[], e: MouseEvent) => void;
    /** `agent.account.switch`: srv links the account and restarts the agent's panes, now or after its turn. */
    switchAccount: (agentId: string, accountId: string) => Promise<{ status: string; account_label: string; failed: string[] }>;
    /** `agent.prep.now`: the person pressed "Switch now" while the agent was given its window to prepare. */
    prepNow: (agentId: string) => Promise<unknown>;
    /** What the signed-in-accounts menu says about an account's quota, if anything ("out of quota until …"). */
    quotaNote: (accountId: string) => string | undefined;
    notify: (type: "info" | "warning" | "error", title: string, message?: string) => void;
    /** Run a fresh sign-in that adds an account, in the pane `blockId`; `onSignedIn` gets the new account's id. */
    signInAnother: (blockId: string, onSignedIn: (accountId: string) => void, providerId?: string) => void;
}

const defaultDeps: AccountBindingDeps = {
    loadAccounts,
    subscribeAccountChanges,
    listIdentities: (agentId) => RpcApi.ListAgentIdentitiesCommand(TabRpcClient, { agent_id: agentId }),
    showPicker: (items, e) => ContextMenuModel.showContextMenu(items, e),
    switchAccount: (agentId, accountId) =>
        RpcApi.AgentAccountSwitchCommand(TabRpcClient, { agent_id: agentId, account: accountId, when: "after_turn" }),
    prepNow: (agentId) => RpcApi.AgentPrepNowCommand(TabRpcClient, { agent_id: agentId }),
    quotaNote: () => undefined,
    signInAnother: (blockId, onSignedIn, providerId) =>
        void openPaneModal(blockId, AnotherAccountLogin, { onSignedIn, providerId }, { source: "signin", waits: false, operatorOnly: true }),
    notify: (type, title, message = "") =>
        pushNotification({
            icon: type === "info" ? "fa-check" : "fa-triangle-exclamation",
            title,
            message,
            timestamp: new Date().toISOString(),
            type,
            expiration: Date.now() + 8000,
        }),
};

interface AccountBinding {
    /** The bound account's login email, for the composer's sign-in chip. */
    authEmail: Accessor<string | undefined>;
    /** The linked account takes a typed address (it reports none). */
    address: Accessor<AddressControl | undefined>;
    /** The user name the linked account reports in place of an address. */
    userName: Accessor<string | undefined>;
    /** The account linked for this agent's provider, if any. */
    currentAccount: Accessor<Account | undefined>;
    /** Other signed-in accounts this agent could switch to, outside an open limit episode. */
    switchCandidates: Accessor<Account[]>;
    /** Switch to a named account (the panel's one-candidate primary). */
    switchToAccount: (account: Account) => void;
    /** Whether the in-app sign-in can add an account for this provider. */
    canSignInAnother: Accessor<boolean>;
    /** Add an account through the in-app sign-in, then move the agent to it. */
    signInAnother: () => void;
    /** Accounts this agent could bind to: valid OAuth accounts for its provider, not the linked one. */
    bindCandidates: Accessor<Account[]>;
    /** The failure row's "adopt": binds a lone candidate at once, else opens the picker. */
    onBindAccount: (e?: MouseEvent) => void;
    /** The composer chip's menu: every signed-in account of the provider, the current one checked, then
     *  "Log in" (when signed out) and "Sign in with another account…". */
    onSwitchAccount: (e: MouseEvent) => void;
    /** Whether the chip has a menu: another account, "Log in" or "Sign in with another account…". */
    canSwitchAccount: Accessor<boolean>;
    /** The account a queued switch is waiting to move to (after the current turn), as the chip names it. */
    pendingAccountLabel: Accessor<string | undefined>;
    /** While the agent has its window to reach a safe point before the switch: the chip's countdown line. */
    prepCountdown: Accessor<string | undefined>;
    /** "Switch now": ends that window, so the switch runs at once. */
    onSwitchNow: () => void;
    /** Re-read the linked account (the identity links changed). */
    refreshLinkedAccountId: () => Promise<void>;
}

// ---- Bind-account (SPEC_AGENT_LOGIN_FLOW_TIGHTENING_2026_09_04.md §2/§3) ----
interface AccountBindingOptions {
    /** The agent pane: its sign-in covers this pane only. */
    blockId: string;
    agentDefinitionId: Accessor<string | undefined>;
    providerId: Accessor<string | undefined>;
    bindExistingAccount: (account: Account) => Promise<void>;
    /** `agent:pending_account` of this pane: the account id a queued switch moves to. */
    pendingAccountId?: Accessor<string | undefined>;
    /** `agent:prep` of this pane: the window the agent has before a switch (srv writes it). */
    prep?: Accessor<PrepMeta | null | undefined>;
    /** The agent's name, for the countdown line. */
    agentName?: Accessor<string | undefined>;
    /** The agent is signed out: its chip menu offers "Log in" (`onLogin`) next to the accounts. */
    signedOut?: Accessor<boolean>;
    onLogin?: () => void;
    /** The pane is working (a turn is active): "Sign in again" is offered disabled, because its
     *  successful login restarts the controller at once, which would kill the turn. Account
     *  switches stay offered: srv queues them until the turn ends. */
    busy?: Accessor<boolean>;
    /** The run signed in with something other than the linked account: its chip has no address field to open. */
    runIdentity?: Accessor<RunIdentity | undefined>;
    /** The route the agent runs on when the person chose one by hand (agy's Google Cloud or API key): the menu says so and that signing in another account leaves it. */
    route?: Accessor<"vertex" | "key" | undefined>;
    deps?: Partial<AccountBindingDeps>;
}

/**
 * The two account lists the panel and the switch menu read: the one the pane is on, and the ones it may
 * move to (signed in, same provider, not the current one, not in an open limit episode).
 */
function accountChoices(
    opts: AccountBindingOptions,
    accounts: Accessor<Account[]>,
    linked: Accessor<string | undefined>,
    openEpisodeIds: Accessor<Set<string>>
) {
    const currentAccount = createMemo(() => accounts().find((a) => a.id === linked()));
    const switchCandidates = createMemo(() => {
        const providerId = opts.providerId();
        if (!providerId) return [];
        return computeAccountBindCandidates(providerId, accounts(), linked()).filter((a) => !openEpisodeIds().has(a.id));
    });
    return { currentAccount, switchCandidates };
}

/** Moving the pane to another account: the switch, the post-sign-in move, and the sign-in itself. */
function accountSwitching(args: {
    opts: AccountBindingOptions;
    deps: AccountBindingDeps;
    accounts: Accessor<Account[]>;
    linked: Accessor<string | undefined>;
    refreshLinked: () => Promise<void>;
    canSignInAnother: Accessor<boolean>;
}) {
    const { opts, deps, accounts, linked } = args;
    const switchToId = async (accountId: string, label: string) => {
        const agentId = opts.agentDefinitionId();
        if (!agentId) return;
        try {
            const r = await deps.switchAccount(agentId, accountId);
            // Connectors' account cards and open detail list agents from the links.
            notifyLinksChanged();
            const notice = switchNotice(r, label);
            if (notice) deps.notify(...notice);
            await args.refreshLinked();
        } catch (e: any) {
            deps.notify("error", t("accountBinding.switchFailed", { name: label }), String(e?.message ?? e));
        }
    };
    const switchTo = async (account: Account) => {
        // Picking the account it is on cancels a queued switch; with none queued there is nothing to do.
        if (account.id === linked() && !opts.pendingAccountId?.()) return;
        await switchToId(account.id, chipLabel(account, accounts()));
    };
    // A sign-in that just added an account: the agent moves to it (now, or after its turn).
    const switchToNewAccount = (accountId: string) => {
        const all = deps.loadAccounts();
        const account = accounts().find((a) => a.id === accountId) ?? all.find((a) => a.id === accountId);
        void switchToId(accountId, account ? chipLabel(account, all) : t("accountBinding.newAccount"));
    };
    const signInAnother = () => {
        if (args.canSignInAnother()) {
            deps.signInAnother(opts.blockId, switchToNewAccount, resolveProviderAlias(opts.providerId() ?? ""));
        }
    };
    return { switchTo, switchToNewAccount, signInAnother };
}

/** A provider with accounts always has the menu (even with one account, it is the way to sign in again or add another).
 *  The sign-in rows at the foot of the chip menu: Log in (signed out) or Sign in again (signed in), then another account. */
function menuActions(have: { logIn?: () => void; signInAgain?: () => void; signInAgainBusy?: boolean; signInAnother?: () => void; route?: "vertex" | "key"; address?: AddressControl }): ContextMenuItem[] {
    const out: ContextMenuItem[] = [];
    if (have.logIn) out.push({ label: t("failureRow.logIn"), click: () => have.logIn?.() });
    // Signed in: a way back in when the sign-in was refused or has run out before the agent noticed.
    // While a turn runs the row is disabled with the reason: signing in restarts the controller
    // the moment it succeeds, mid-turn.
    if (have.signInAgain) {
        out.push(have.signInAgainBusy
            ? { label: t("accountBinding.signInAgain"), sublabel: t("accountBinding.signInAgainBusy"), enabled: false }
            : { label: t("accountBinding.signInAgain"), click: () => have.signInAgain?.() });
    }
    if (have.route) out.unshift({ label: t(have.route === "vertex" ? "accountBinding.routeVertex" : "accountBinding.routeKey"), enabled: false });
    if (have.signInAnother) {
        out.push({ label: t("accountBinding.signInAnother"), sublabel: have.route ? t("accountBinding.routeKept") : undefined, click: () => have.signInAnother?.() });
    }
    // A typed address is changed from here; with none, the chip's click opens its field itself.
    if (have.address && !have.address.missing) out.push({ label: t("composerStrip.addressChange"), click: have.address.openPanel });
    return out;
}

/** The account rows, then the rows below them, in one menu; nothing when there is neither. */
function showAccountMenu(rows: ContextMenuItem[], actions: ContextMenuItem[], show: AccountBindingDeps["showPicker"], e: MouseEvent): void {
    const items: ContextMenuItem[] = rows.length > 0 && actions.length > 0 ? [...rows, { type: "separator" }, ...actions] : [...rows, ...actions];
    if (items.length > 0) show(items, e);
}

/** Whether the pane can sign in another account: that sign-in is this computer's, which never reaches a container. */
function canAddFromPane(opts: AccountBindingOptions): boolean {
    return accountsCanAddAnother(opts.providerId()) && !isContainerAgentMode(getBlockMetaKeyAtom(opts.blockId, "agentMode")());
}

export function useAccountBinding(opts: AccountBindingOptions): AccountBinding {
    const deps = { ...defaultDeps, ...opts.deps };
    // Quota notes come from srv's account episodes, the same source as the Swarm strip.
    const episodes = opts.deps?.quotaNote ? undefined : useAccountEpisodes();
    const quotaNote = (accountId: string): string | undefined => {
        if (!episodes) return deps.quotaNote(accountId);
        const ep = episodes().find((e) => e.account_id === accountId);
        return ep ? episodeReason(ep) : undefined;
    };

    // Cross-pane/cross-tab live account cache. Seeded synchronously (no network
    // round trip; the app-wide cache is already warm) then kept live.
    const [accountCache, setAccountCache] = createSignal<Account[]>(deps.loadAccounts());
    createEffect(() => {
        const unsub = deps.subscribeAccountChanges((list) => setAccountCache(list));
        onCleanup(unsub);
    });

    // This agent's own currently-linked account for its provider, if any —
    // excluded from bind candidates (nothing to adopt). Refreshed on mount
    // and whenever this agent's identity links change — the same event that
    // also drives the auto-unblock check, since both concerns become stale
    // for the identical reason.
    const [linkedAccountId, setLinkedAccountId] = createSignal<string | undefined>(undefined);
    const refreshLinkedAccountId = async () => {
        const agentDefinitionId = opts.agentDefinitionId();
        const providerId = opts.providerId();
        if (!agentDefinitionId || !providerId) {
            setLinkedAccountId(undefined);
            return;
        }
        try {
            const links = await deps.listIdentities(agentDefinitionId);
            setLinkedAccountId(currentAccountId(links, providerId));
        } catch {
            setLinkedAccountId(undefined);
        }
    };
    // Re-resolve whenever the agent id or provider resolves or changes — both
    // come from block meta, which may not have loaded on the first run, and a
    // one-shot mount-time call left the link (and the chip's email) unset.
    createEffect(
        on(
            () => [opts.agentDefinitionId(), opts.providerId()] as const,
            () => void refreshLinkedAccountId(),
        ),
    );

    // The bound account's login email for the composer's sign-in chip
    // (SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md) — live across logins and
    // rebinds via accountCache + linkedAccountId.
    const authEmail = createMemo(() => boundLabel(accountCache(), linkedAccountId()));

    const bindCandidates = createMemo(() => {
        const providerId = opts.providerId();
        if (!providerId) return [];
        return computeAccountBindCandidates(providerId, accountCache(), opts.signedOut?.() ? undefined : linkedAccountId());
    });

    // The account the pane is on, and the ones it could move to: signed in, for the same provider,
    // not the current one, and not already in an open limit episode (the account strip's own source).
    const openEpisodeIds = createMemo(() => new Set((episodes?.() ?? []).map((e) => e.account_id)));
    const { currentAccount, switchCandidates } = accountChoices(opts, accountCache, linkedAccountId, openEpisodeIds);

    // A flat picker of accounts to bind, anchored at the click — same
    // ContextMenuModel primitive Connectors → Accounts' Bind-to-Agent menu uses
    // (SPEC_ARMORY_BIND_TO_AGENT_CONTEXT_MENU_2026_08_09.md), just a flat
    // list here (the trigger IS the button — no outer submenu to nest under).
    // What to do for a given candidate list is `planBind` (account-picker.ts,
    // unit-tested): the failure row's "adopt" binds a lone candidate at once; the
    // composer chip's "switch" never does — the agent works and a switch restarts
    // it, so the user picks a named destination
    // (SPEC_COMPOSER_ACCOUNT_SWITCH_AND_JEKT_HEIGHT_CAP_2026_09_26.md Part A).
    const runBind = (mode: BindMode, e: MouseEvent | undefined, labelPrefix = "") => {
        const plan = planBind(mode, bindCandidates());
        if (plan.kind === "none") return;
        if (plan.kind === "bind") {
            void opts.bindExistingAccount(plan.account);
            return;
        }
        // No event to anchor on (shouldn't happen — PaneRow's render call site
        // always passes one) → no-op rather than guessing a position.
        if (!e) return;
        deps.showPicker(
            accountPickerItems(plan.candidates, (acct) => void opts.bindExistingAccount(acct), labelPrefix),
            e,
        );
    };
    const onBindAccount = (e?: MouseEvent) => runBind("adopt", e);

    // The composer chip (SPEC_ACCOUNT_SWITCH_FROM_THE_COMPOSER_NO_BIND_2026_10_26.md §3.2): every
    // signed-in account of the agent's provider, the current one checked, with its quota state.
    // srv does the switch (`agent.account.switch`): at once when the agent is idle, else when its
    // turn ends.
    const switchChoices = createMemo(() => {
        const providerId = opts.providerId();
        return providerId ? menuChoices(accountCache(), providerId) : [];
    });
    // Signing in a new account is the in-app login panel of the providers that have one (providers/add-another-account.ts).
    const canSignInAnother = createMemo(() => canAddFromPane(opts));
    const canLogIn = () => !!opts.signedOut?.() && !!opts.onLogin;
    const canSignInAgain = () => !canLogIn() && !!opts.onLogin && providerHasAccounts(opts.providerId());
    const canSwitchAccount = createMemo(
        () => switchChoices().some((a) => a.id !== linkedAccountId()) || canSignInAnother() || canLogIn() || canSignInAgain(),
    );
    const pendingAccountLabel = createMemo(() => {
        const id = opts.pendingAccountId?.();
        const a = id ? accountCache().find((x) => x.id === id) : undefined;
        return a ? chipLabel(a, accountCache()) : undefined;
    });
    const { prepCountdown, onSwitchNow } = usePrepWindow(opts, deps);
    const { switchTo, signInAnother } = accountSwitching({
        opts,
        deps,
        accounts: accountCache,
        linked: linkedAccountId,
        refreshLinked: refreshLinkedAccountId,
        canSignInAnother,
    });
    const address = useAddressControl(accountCache, linkedAccountId);
    const onSwitchAccount = (e: MouseEvent) => {
        const current = linkedAccountId();
        const rows = switchChoices().map((a) => menuRow(a, accountCache(), current, quotaNote(a.id), () => void switchTo(a)));
        const [logIn, signInAgain] = [canLogIn(), canSignInAgain()].map((on) => (on ? opts.onLogin : undefined));
        const actions = menuActions({ logIn, signInAgain, signInAgainBusy: opts.busy?.(), signInAnother: canSignInAnother() ? signInAnother : undefined, route: opts.route?.(), address: opts.runIdentity?.() ? undefined : address() });
        showAccountMenu(rows, actions, deps.showPicker, e);
    };

    return {
        authEmail,
        address, userName: () => boundUser(accountCache(), linkedAccountId()),
        currentAccount,
        switchCandidates,
        switchToAccount: (account: Account) => void switchTo(account),
        canSignInAnother,
        signInAnother,
        bindCandidates,
        onBindAccount,
        onSwitchAccount,
        canSwitchAccount,
        pendingAccountLabel,
        prepCountdown,
        onSwitchNow,
        refreshLinkedAccountId,
    };
}
