// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// NOTE: Identity is NOT a standalone pane. It is embedded inside the agent
// pane as a tab in the floating settings panel (AgentCardSettingsPanel).
// The standalone identity widget was removed in
// v0.33.197. Do not re-register this as a block view — account management
// lives inside the agent pane's settings overlay.

import { BlockNodeModel } from "@/app/block/blocktypes";
import { createSignal, type Accessor, type Setter } from "solid-js";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { t } from "@/app/i18n/i18n";
import { Logger } from "@/util/logger";
import { brandForProvider } from "@/app/view/accounts/provider-brand";
import type { AgentDefinition, IdentityAccount } from "@/app/store/rpc-api";

import { WpsEvent } from "@/app/store/mps-events";
// ── Types ────────────────────────────────────────────────────────────────────

// `xai` is Grok Build's own browser sign-in (an account per sign-in, kept in a directory of its own).
export type AccountProvider = "github" | "openai" | "aws" | "anthropic" | "google" | "slack" | "custom" | "agentmux" | "xai";
export type AccountKind = "pat" | "role" | "api_key" | "env_ref" | "oauth";
/** `needs_reauth`: the provider refused a refresh (`invalid_grant`); the user must reconnect. */
export type AccountStatus = "valid" | "expired" | "invalid" | "unknown" | "checking" | "needs_reauth";
export type IdentityTab = "accounts" | "assignments";
export interface SecretRef {
    backend: "env" | "secrets_manager" | "plaintext_dev" | "keychain" | "vault" | "oauth_config_dir";
    env_var?: string;
    sm_path?: string;
    sm_json_path?: string;
    value?: string; // plaintext_dev only
    // keychain only — pointer into the OS secret store. The plaintext is
    // never carried here; resolved backend-side at spawn. See
    // docs/specs/archive/SPEC_TRUST_CENTER_2026_06_15.md §7/§12.2.
    service?: string;
    account?: string;
    // vault only — the id of the api-key entry of the Vault that holds the key.
    entry?: string;
    // oauth_config_dir only — the provider CLI's per-account config dir.
    // Tokens live in that dir (owned/refreshed by the CLI), never here.
    dir?: string;
}

export interface AccountContext {
    /**
     * The account's login email, recorded from the provider's own auth output
     * when it reports one (SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md).
     *
     * Absent — never empty — when the provider surfaces no email, so "nothing
     * to show" stays distinguishable from "signed in as ''".
     */
    email?: string;
    /**
     * An address typed for an account whose sign-in reports none, with the agent that added it (null: the person).
     * Nothing checked it. Set with `identity.account.set_address`; a reported `email` replaces it.
     */
    typed_email?: { address: string; by?: string | null } | null;
    /**
     * The organisation this login belongs to, filled in by srv only while two accounts of one provider
     * share the email (a personal and a Team sign-in): shown as `email (Organisation)`. There is one
     * login per email otherwise, so an account is just its email.
     */
    organization?: string;
    /**
     * Marked "never fail over to this": an agent out of quota is never moved onto this account by
     * itself (`agent:accountfailover`, srv's `account_episodes::failover`). Set with
     * `identity.account.set_failover`.
     */
    never_failover?: boolean;
    github_username?: string;
    github_scopes?: string[];
    aws_profile?: string;
    aws_role_arn?: string;
    aws_region?: string;
    anthropic_model?: string;
    endpoint?: string;
    description?: string;
    // Account key flow — non-secret display hint (e.g. "••••••••3f9a")
    // and per-service validation metadata. Populated by account.key.verify.
    masked_tail?: string;
    openai_model_count?: number;
    anthropic_model_count?: number;
    slack_team?: string;
    slack_user?: string;
    // Service OAuth (srv's oauth_client.rs): the scopes the provider granted,
    // and the client the account was connected with. Never a secret.
    granted_scopes?: string[];
    oauth_client?: { mode: "builtin" | "byo" | "workspace"; client_id?: string };
    // GitHub (srv's github_connect.rs): who is connected (GitHub's numeric id and login),
    // and whether AgentMux Cloud's broker refreshes the grant. Never a secret.
    github_user_id?: number;
    github_login?: string;
    broker?: boolean;
}

export interface Account {
    id: string;
    name: string;
    provider: AccountProvider;
    kind: AccountKind;
    display_name?: string;
    secret_ref: SecretRef;
    context: AccountContext;
    /**
     * @deprecated Derive from the agent-side reverse index instead.
     * Kept for backwards compatibility. Do not write new code that
     * reads this field — use parseAgentAccounts(agent) on AgentDefinition.
     * Scheduled for removal after SPEC_AGENT_IDENTITY_RESTRUCTURE Step 4
     * is fully rolled out.
     */
    assigned_agents: string[];
    status: AccountStatus;
    created_at: string;
    updated_at: string;
}

/**
 * Per-provider account references stored on a AgentDefinition.
 * A null value means no account is assigned for that provider.
 */
export type AgentAccounts = Partial<Record<AccountProvider, string | null>>;

/** Parse the JSON-encoded accounts blob from a AgentDefinition. */
export function parseAgentAccounts(agent: AgentDefinition): AgentAccounts {
    if (!agent.accounts) return {};
    try {
        return JSON.parse(agent.accounts) as AgentAccounts;
    } catch {
        return {};
    }
}

/** Serialize AgentAccounts back to the JSON blob stored on AgentDefinition. */
export function serializeAgentAccounts(accounts: AgentAccounts): string {
    return JSON.stringify(accounts);
}

/**
 * Layer-4 delete truthfulness (SPEC_ACCOUNT_DELETE_DEAUTH_LAYERS_2_4
 * §4): the delete-time notice text, derived from the RPC response's
 * `affectedAgents` (the agent ids whose links were cascaded by the
 * delete). Returns null when no agent was using the account — the
 * notice must not fire for a linkless delete.
 *
 * Wording is deliberately phrased around *linked* agents ("were using
 * this account"), not process liveness — the backend captures the link
 * set, not which of those agents currently has a live CLI process. Any
 * that ARE running still hold working tokens until restarted; we
 * disclose that, we do not pretend to revoke (spec §3).
 */
export function deleteDisclosureNotice(affectedAgents: string[] | undefined): string | null {
    const n = affectedAgents?.length ?? 0;
    if (n === 0) return null;
    return t("identityModel.delete.disclosure", { n: String(n) });
}

/** What the backend's secret cleanup did (`deleteidentityaccount`'s `cleanup`). */
export interface DeleteCleanupReport {
    outcome: "removed" | "absent" | "skipped" | "failed" | "none";
    path?: string;
    detail?: string;
    historyKept?: boolean;
    historyPath?: string;
}

/** Revoking an OAuth grant at the provider before the delete (`deleteidentityaccount`'s `revoke`). */
export interface DeleteRevokeReport {
    outcome: "revoked" | "failed";
    detail?: string;
}

/** An account whose delete signs out at the provider first: connected with
 *  service OAuth, its tokens in the keychain (srv revokes Google's). */
export function revokesOnDelete(a: Pick<Account, "kind" | "secret_ref">): boolean {
    return a.kind === "oauth" && a.secret_ref?.backend === "keychain";
}

/** A delete kept the account because signing out at the provider failed. */
export interface RevokeFailure {
    account: Account;
    detail: string;
}

/** What the notice says when signing out failed and the account was kept. */
export function revokeFailureText(f: RevokeFailure): string {
    const provider = PROVIDER_LABELS[brandForProvider(f.account.provider)] ?? f.account.provider;
    const detail = f.detail.replace(/[.\s]+$/, "") || t("nativeMemory.unknownError");
    return t("identityModel.revokeFailed", { provider, detail });
}

/**
 * The notice shown after a delete, or null when the row disappearing is
 * feedback enough (SPEC_ARMORY_ACCOUNTS_DELETE_AND_INLINE_DETAIL_2026_10_04.md
 * §3.5). A cleanup failure is reported even though the row is gone: the
 * user asked for the login to go, and part of it is still on disk.
 */
export function deleteResultNotice(result: {
    deleted: boolean;
    affectedAgents?: string[];
    cleanup?: DeleteCleanupReport | null;
    revoke?: DeleteRevokeReport | null;
}): string | null {
    if (!result.deleted) return t("identityModel.alreadyRemoved");
    const parts: string[] = [];
    // Removed without signing out (Remove anyway): the grant may live on.
    if (result.revoke?.outcome === "failed") {
        parts.push(t("identityModel.delete.localOnly"));
    }
    const cleanup = result.cleanup;
    if (cleanup?.outcome === "failed") {
        parts.push(
            t("identityModel.delete.cleanupFailed", { detail: cleanup.detail ?? t("nativeMemory.unknownError") }) +
                (cleanup.path ? " " + t("identityModel.delete.removeYourself", { path: cleanup.path }) : ""),
        );
    } else if (cleanup?.outcome === "skipped") {
        parts.push(
            cleanup.path
                ? t("identityModel.delete.filesLeftAt", { path: cleanup.path })
                : t("identityModel.delete.filesLeft"),
        );
    }
    const disclosure = deleteDisclosureNotice(result.affectedAgents);
    if (disclosure) {
        // After another sentence the notice doesn't say "Account deleted" again.
        const n = String(result.affectedAgents?.length ?? 0);
        parts.push(parts.length > 0 ? t("identityModel.delete.stillUsing", { n }) : disclosure);
    }
    return parts.length > 0 ? parts.join(" ") : null;
}

/** The brands accounts are grouped under, in order: one per tile of Connectors' gallery (a test holds the two together). */
export const ACCOUNT_BRAND_ORDER: readonly AccountProvider[] = [
    "github",
    "google",
    "aws",
    "openai",
    "anthropic",
    "xai",
    "slack",
    "custom",
    "agentmux",
];

export const PROVIDER_LABELS: Record<AccountProvider, string> = {
    github: "GitHub",
    openai: "OpenAI",
    aws: "AWS",
    anthropic: "Anthropic",
    google: "Google",
    slack: "Slack",
    get custom() {
        return t("identityModel.provider.custom");
    },
    agentmux: "AgentMux",
    xai: "xAI",
};

export const KIND_LABELS: Record<AccountKind, string> = {
    get pat() {
        return t("identityModel.kind.pat");
    },
    get role() {
        return t("accountForm.kind.iamRole");
    },
    get api_key() {
        return t("accountForm.kind.apiKey");
    },
    get env_ref() {
        return t("identityModel.kind.envRef");
    },
    get oauth() {
        return t("identityModel.kind.oauth");
    },
};

// ── Storage (DB-backed via RPC, in-memory cache) ─────────────────────────────
//
// As of v0.33.30x (PR #479 + this PR) accounts live in the SQLite
// `db_accounts` table on the sidecar, not in localStorage. This
// module keeps an in-memory cache so synchronous callers (e.g. agent
// startup payload assembly) can stay synchronous.
//
// Lifecycle:
// 1. `primeAccountCache()` runs at app startup and populates the cache
//    from the DB via `ListIdentityAccountsCommand`.
// 2. CRUD methods on `IdentityViewModel` go through RPCs and refresh the
//    cache afterwards.
// 3. `loadAccounts()` is a synchronous getter that returns whatever's
//    currently in the cache. First call after process start returns
//    `[]` if priming hasn't completed yet — callers that need
//    correctness over latency can `await refreshAccountCache()` first.

let _accountCache: Account[] = [];
const _cacheChangeListeners: Array<(accounts: Account[]) => void> = [];

/** Returns the current cache snapshot (synchronous). */
export function loadAccounts(): Account[] {
    return _accountCache;
}

/** Subscribe to cache updates. Returns an unsubscribe function. */
export function subscribeAccountChanges(fn: (accounts: Account[]) => void): () => void {
    _cacheChangeListeners.push(fn);
    return () => {
        const idx = _cacheChangeListeners.indexOf(fn);
        if (idx >= 0) _cacheChangeListeners.splice(idx, 1);
    };
}

function setCache(accounts: Account[]): void {
    _accountCache = accounts;
    for (const fn of _cacheChangeListeners) {
        try {
            fn(_accountCache);
        } catch {
            // listener errors must not break other listeners
        }
    }
}

/**
 * Translate the backend's `SecretRef` (discriminated union, `plaintext_dev`
 * field name) to the frontend's loose-shape `SecretRef` (`value` field for
 * the dev plaintext case). Reagent caught a real bug here in PR #480
 * review: a naked `as unknown as SecretRef` cast hid the field-name
 * mismatch, so editing a plaintext_dev account loaded from DB rendered
 * with an empty secret (read `value`, got `undefined`) and a save would
 * have round-tripped the wrong key back.
 */
function secretRefFromBackend(s: IdentityAccount["secret_ref"]): SecretRef {
    switch (s.backend) {
        case "env":
            return { backend: "env", env_var: s.env_var };
        case "secrets_manager":
            return {
                backend: "secrets_manager",
                sm_path: s.sm_path,
                sm_json_path: s.sm_json_path,
            };
        case "plaintext_dev":
            return { backend: "plaintext_dev", value: s.plaintext_dev };
        case "keychain":
            return { backend: "keychain", service: s.service, account: s.account };
        case "vault":
            return { backend: "vault", entry: s.entry };
        case "oauth_config_dir":
            return { backend: "oauth_config_dir", dir: s.dir };
    }
}

/** Reverse of `secretRefFromBackend`. Defaults plaintext_dev to "" if the
 * caller hasn't filled it in (the form uses controlled inputs and won't
 * leave it undefined in practice, but the cast through the loose local
 * type means TS can't enforce that for us). */
function secretRefToBackend(s: SecretRef): IdentityAccount["secret_ref"] {
    switch (s.backend) {
        case "env":
            return { backend: "env", env_var: s.env_var ?? "" };
        case "secrets_manager":
            return {
                backend: "secrets_manager",
                sm_path: s.sm_path ?? "",
                sm_json_path: s.sm_json_path,
            };
        case "plaintext_dev":
            return { backend: "plaintext_dev", plaintext_dev: s.value ?? "" };
        case "keychain":
            return { backend: "keychain", service: s.service ?? "", account: s.account ?? "" };
        case "vault":
            return { backend: "vault", entry: s.entry ?? "" };
        case "oauth_config_dir":
            return { backend: "oauth_config_dir", dir: s.dir ?? "" };
    }
}

/**
 * Convert a backend `IdentityAccount` (snake_case, JSON context blob) to
 * the frontend `Account` shape. Most fields map 1:1; `secret_ref` goes
 * through `secretRefFromBackend` to bridge the field-name mismatch
 * (`plaintext_dev` ↔ `value`). `assigned_agents` is synthesized empty —
 * it's deprecated and consumers should use the agent-side reverse index
 * via `agentsUsingAccount` (account-agents.ts).
 */
function backendToAccount(a: IdentityAccount): Account {
    const ts = (n: number) => new Date(n).toISOString();
    return {
        id: a.id,
        name: a.name,
        provider: a.provider as AccountProvider,
        kind: a.kind as AccountKind,
        display_name: a.display_name,
        secret_ref: secretRefFromBackend(a.secret_ref),
        context: (a.context as AccountContext) ?? {},
        assigned_agents: [],
        status: (a.status as AccountStatus) ?? "unknown",
        created_at: ts(a.created_at),
        updated_at: ts(a.updated_at),
    };
}

/** Convert frontend `Account` to backend payload. */
function accountToBackend(a: Account): Partial<IdentityAccount> {
    const toMs = (s: string) => {
        const n = Date.parse(s);
        return Number.isFinite(n) ? n : 0;
    };
    return {
        id: a.id,
        name: a.name,
        provider: a.provider,
        kind: a.kind,
        display_name: a.display_name,
        secret_ref: secretRefToBackend(a.secret_ref),
        context: a.context as Record<string, unknown>,
        status: a.status,
        created_at: toMs(a.created_at),
        updated_at: toMs(a.updated_at),
    };
}

/** Store the address typed for an account; "" takes it off. */
export async function saveTypedAddress(accountId: string, email: string): Promise<void> {
    await RpcApi.IdentityAccountSetAddressCommand(TabRpcClient, { account_id: accountId, email: email.trim() });
}

/** Pull the latest account list from the DB and update the cache.
 *
 * Latest-call-wins: two rapid `identityaccounts:changed` broadcasts (or a
 * broadcast racing a CRUD method's own refresh) launch overlapping RPCs,
 * and the backend handles requests on separate tasks — the request that
 * captured the OLDER account snapshot can resolve last. Without this
 * guard it would overwrite the newer result with no further broadcast to
 * correct it, leaving every consumer stale (codex P2 on #2474). A
 * superseded call skips the cache write and returns the live cache
 * (fresher than its own stale fetch) so awaiting callers still see the
 * newest data.
 */
let _refreshSeq = 0;
export async function refreshAccountCache(): Promise<Account[]> {
    const seq = ++_refreshSeq;
    try {
        const rows = await RpcApi.ListIdentityAccountsCommand(TabRpcClient, {});
        if (seq !== _refreshSeq) return _accountCache; // superseded by a newer refresh
        const mapped = rows.map(backendToAccount);
        setCache(mapped);
        return mapped;
    } catch (err) {
        Logger.warn("identity", `refreshAccountCache failed: ${(err as Error)?.message ?? err}`);
        return _accountCache;
    }
}

let _liveSyncInstalled = false;

/** Run once at app startup. Idempotent — repeated calls just refresh. */
export function primeAccountCache(): void {
    void refreshAccountCache();
    // Live sync: refresh the cache on every backend `identityaccounts:changed`
    // broadcast, so accounts created/edited/deleted by ANY path — the in-app
    // OAuth login persist, API-key verify, upsert/delete RPCs from another
    // tab, the spawn-time expiry probe — propagate to every cache consumer
    // (Connectors → Accounts, pickers) without a reload.
    // Previously the cache was only refreshed by its own CRUD methods'
    // explicit calls, so backend-originated account creation (e.g. completing
    // an in-app OAuth login) left Connectors stale until reopen/reload, and
    // each consumer that wanted liveness had to hand-roll its own event
    // subscription (the since-removed launch modal did exactly that).
    //
    // App-lifetime subscription, deliberately never unsubscribed — the cache
    // itself is module-level app-lifetime state. Guarded so repeated
    // primeAccountCache() calls don't stack duplicate handlers.
    if (!_liveSyncInstalled) {
        _liveSyncInstalled = true;
        onMuxEvent(WpsEvent.IdentityAccountsChanged, () => void refreshAccountCache());
        // A broadcast sent while the socket was down is lost.
        onReconnectRefresh(() => void refreshAccountCache());
    }
}

// ── ViewModel ────────────────────────────────────────────────────────────────

/**
 * The address an account is known by: the one its provider reports, else the one typed for it (`typed`, with the
 * agent that added it, or null for the person). A user name standing in `email` (Copilot's) is not an address.
 */
export function accountAddress(a: Pick<Account, "context">): { email: string; typed: boolean; by?: string | null } | undefined {
    const reported = a.context?.email?.trim();
    if (reported?.includes("@")) return { email: reported, typed: false };
    const typed = a.context?.typed_email;
    return typed?.address ? { email: typed.address, typed: true, by: typed.by ?? null } : undefined;
}

/** An API key: called by the name the person gave it, never by an address. A GitHub token is shown as its account. */
export function isApiKey(a: Partial<Pick<Account, "kind" | "provider">>): boolean {
    return a.kind === "api_key" && a.provider !== "github";
}

/** A key's name; one saved before names were required goes by its provider and the masked end of the key. */
export function keyName(a: Pick<Account, "name" | "context"> & Partial<Pick<Account, "provider" | "display_name">>): string {
    const given = a.display_name?.trim() || a.name?.trim();
    if (given) return given;
    const provider = a.provider ? (PROVIDER_LABELS[a.provider] ?? a.provider) : "";
    return `${provider} ${a.context?.masked_tail ?? ""}`.trim();
}

/**
 * What an account is called in Connectors: its address (`accountAddress`), else
 * the user name its provider reports, else its generic name (`claude-oauth`) — the
 * address is what tells two accounts on one provider apart
 * (SPEC_ACCOUNT_EMAIL_IN_ARMORY_2026_09_23.md §3).
 */
export function accountLabel(
    a: Pick<Account, "name" | "context"> & Partial<Pick<Account, "provider" | "kind" | "display_name">>,
    all?: readonly (Pick<Account, "context"> & Partial<Pick<Account, "provider">>)[]
): string {
    if (isApiKey(a)) return keyName(a);
    const base = accountAddress(a)?.email || a.context?.email || a.name;
    return all ? sharedEmailLabel(a, base, all) : base;
}

/** `label (Organisation)` when another account of `all` shares `a`'s provider and email (case-folded). */
export function sharedEmailLabel(
    a: Pick<Account, "context"> & Partial<Pick<Account, "provider">>,
    label: string,
    all: readonly (Pick<Account, "context"> & Partial<Pick<Account, "provider">>)[]
): string {
    const email = accountAddress(a)?.email.toLowerCase();
    const organization = a.context?.organization?.trim();
    if (!email || !organization) return label;
    const shared = all.filter(
        (o) => accountAddress(o)?.email.toLowerCase() === email && (!a.provider || !o.provider || o.provider === a.provider)
    );
    return shared.length >= 2 ? `${label} (${organization})` : label;
}

/** The login email of the account an agent is bound to (`linkedAccountId`),
 *  if that account recorded one — what the agent composer's sign-in chip shows. */
export function boundAccountEmail(
    accounts: readonly (Pick<Account, "id" | "name" | "context"> & Partial<Pick<Account, "provider">>)[],
    linkedAccountId: string | undefined
): string | undefined {
    if (!linkedAccountId) return undefined;
    const a = accounts.find((x) => x.id === linkedAccountId);
    if (!a || !accountAddress(a)) return undefined;
    return accountLabel(a, accounts);
}

/** Keep `s`'s first `head` characters and its last `tail`, joined by "…". */
function ellipsizeMiddle(s: string, head: number, tail: number): string {
    if (head + 1 + tail >= s.length) return s;
    return `${s.slice(0, head)}…${s.slice(s.length - tail)}`;
}

/**
 * An email shortened to at most `max` characters for tight UI — the agent
 * composer's sign-in chip — with the full address kept for its tooltip.
 *
 * The part before the @ shortens first, in the middle, down to its first
 * character + last two (the tail is what tells `…one@` from `…two@`). Only
 * when that minimum still doesn't fit does the domain shorten the same way,
 * keeping its TLD. E.g. at the default 22, `jonathan.ross@anthropic.com` →
 * `jonat…ss@anthropic.com`; at 12, `alice@example.com` → `a…ce@e…e.com`.
 * A part already at or below its minimum is never shortened, so a
 * pathological address can still exceed `max` rather than lose its shape.
 */
export function shortenEmail(email: string, max = 22): string {
    // A trailing ` (Organisation)` (two accounts sharing an email) is kept whole.
    const withOrganization = /^(.*?)( \(.+\))$/.exec(email);
    if (withOrganization) return shortenEmail(withOrganization[1], max) + withOrganization[2];
    if (email.length <= max) return email;
    const at = email.lastIndexOf("@");
    if (at <= 0) {
        const keep = max - 1;
        return ellipsizeMiddle(email, Math.ceil(keep / 2), Math.floor(keep / 2));
    }
    const local = email.slice(0, at);
    const domain = email.slice(at + 1);

    const localTail = Math.min(2, Math.max(0, local.length - 2));
    const localBudget = max - 1 - domain.length;
    if (localBudget >= 1 + 1 + localTail) {
        return `${ellipsizeMiddle(local, localBudget - 1 - localTail, localTail)}@${domain}`;
    }

    const shortLocal = ellipsizeMiddle(local, 1, localTail);
    const dot = domain.lastIndexOf(".");
    // The TLD plus the character before it (`l.com`), else the last two characters.
    const domainTail = dot > 0 ? domain.length - dot + 1 : 2;
    const domainHead = Math.max(1, max - 1 - shortLocal.length - 1 - domainTail);
    return `${shortLocal}@${ellipsizeMiddle(domain, domainHead, domainTail)}`;
}

export class IdentityViewModel implements ViewModel {
    viewType = "identity";
    blockId: string;
    nodeModel: BlockNodeModel | null;

    viewIcon: Accessor<string> = () => "id-card";
    viewName: Accessor<string> = () => t("identity.pane.label");
    viewText: Accessor<string | HeaderElem[]> = () => [];
    noPadding: Accessor<boolean> = () => false;

    get viewComponent(): ViewComponent {
        return null; // set by barrel to avoid circular import
    }

    // Tab state
    private _tab = createSignal<IdentityTab>("accounts");
    tabAtom: Accessor<IdentityTab> = this._tab[0];
    setTab: Setter<IdentityTab> = this._tab[1];

    // Accounts list
    private _accounts = createSignal<Account[]>([]);
    accountsAtom: Accessor<Account[]> = this._accounts[0];
    private setAccounts: Setter<Account[]> = this._accounts[1];

    // Selected account for detail panel
    private _selectedAccount = createSignal<Account | null>(null);
    selectedAccountAtom: Accessor<Account | null> = this._selectedAccount[0];
    setSelectedAccount: Setter<Account | null> = this._selectedAccount[1];

    // Account awaiting delete confirmation. One confirmation, reached from
    // the row's right-click menu and from the detail panel's Delete button
    // (SPEC_ARMORY_ACCOUNTS_DELETE_AND_INLINE_DETAIL_2026_10_04.md §3.3).
    private _pendingDelete = createSignal<Account | null>(null);
    pendingDeleteAtom: Accessor<Account | null> = this._pendingDelete[0];
    private setPendingDelete: Setter<Account | null> = this._pendingDelete[1];

    // Add/edit form state
    private _formOpen = createSignal<boolean>(false);
    formOpenAtom: Accessor<boolean> = this._formOpen[0];
    private setFormOpen: Setter<boolean> = this._formOpen[1];

    private _editingAccount = createSignal<Account | null>(null);
    editingAccountAtom: Accessor<Account | null> = this._editingAccount[0];
    private setEditingAccount: Setter<Account | null> = this._editingAccount[1];

    // Preset provider/kind for a fresh Add form, set when the user clicks a
    // brand tile in the Accounts gallery (→ openAddFormFor). The AccountForm
    // reads this for its initial Provider/Kind when not editing.
    private _addPreset = createSignal<{ provider: AccountProvider; kind: AccountKind } | null>(null);
    addPresetAtom: Accessor<{ provider: AccountProvider; kind: AccountKind } | null> = this._addPreset[0];
    private setAddPreset: Setter<{ provider: AccountProvider; kind: AccountKind } | null> = this._addPreset[1];

    private _formError = createSignal<string | null>(null);
    formErrorAtom: Accessor<string | null> = this._formError[0];
    private setFormError: Setter<string | null> = this._formError[1];

    // Delete-time disclosure notice (layer 4, spec §4). Transient —
    // set from the delete RPC's `affectedAgents`, cleared by the user
    // (dismiss) or the next delete. No persistent state: the account
    // row is gone (correct); this is disclosure at delete time only.
    private _deleteNotice = createSignal<string | null>(null);
    deleteNoticeAtom: Accessor<string | null> = this._deleteNotice[0];
    private setDeleteNotice: Setter<string | null> = this._deleteNotice[1];

    dismissDeleteNotice = (): void => {
        this.setDeleteNotice(null);
    };

    // A delete that kept the account because signing out at the provider
    // failed (spec SPEC_GOOGLE_CONNECTORS_GMAIL_CALENDAR_DRIVE_2026_10_14.md
    // §7 "Disconnect"): the notice offers Try again and Remove anyway.
    private _revokeFailure = createSignal<RevokeFailure | null>(null);
    revokeFailureAtom: Accessor<RevokeFailure | null> = this._revokeFailure[0];
    private setRevokeFailure: Setter<RevokeFailure | null> = this._revokeFailure[1];

    dismissRevokeFailure = (): void => {
        this.setRevokeFailure(null);
    };

    /** Try signing out at the provider again, then delete. */
    retryRevoke = async (): Promise<void> => {
        const f = this.revokeFailureAtom();
        if (f) await this.deleteAccount(f.account.id, accountLabel(f.account), { account: f.account, requireRevoke: true });
    };

    /** Delete without signing out at the provider. */
    removeWithoutRevoke = async (): Promise<void> => {
        const f = this.revokeFailureAtom();
        if (f) await this.deleteAccount(f.account.id, accountLabel(f.account), { account: f.account, requireRevoke: false });
    };

    /** Surface a transient notice in the Accounts tab's banner row (the
     *  same dismissible UI the delete disclosure uses). Added for the
     *  Bind-to-Agent menu's failure feedback (reagentx P1 on #2485) —
     *  a failed bind RPC must not vanish into logs only. */
    showNotice = (text: string): void => {
        this.setDeleteNotice(text);
    };

    /** Unsubscribe from the account cache; assigned in the constructor,
     *  invoked in dispose() so direct callers don't leak a listener. */
    private _unsubAccounts: (() => void) | null = null;

    constructor(blockId: string, nodeModel: BlockNodeModel | null) {
        this.blockId = blockId;
        this.nodeModel = nodeModel;
        // Initial paint from cache (may be empty on first launch).
        this.setAccounts(loadAccounts());
        // Stay in sync with module-level cache updates from any source
        // (other panes, RPC events, etc.). The unsubscribe is stashed and
        // invoked in dispose() so callers that mount this model directly
        // (e.g. Connectors → Accounts) don't leak a listener per
        // open/close.
        this._unsubAccounts = subscribeAccountChanges((accounts) => {
            this.setAccounts(accounts);
            // Keep the selected account fresh if it was edited externally.
            const sel = this.selectedAccountAtom();
            if (sel) {
                const updated = accounts.find((a) => a.id === sel.id);
                if (updated && updated !== sel) this.setSelectedAccount(updated);
                if (!updated) this.setSelectedAccount(null);
            }
        });
        // Force a refresh in case the cache hasn't been primed yet.
        void refreshAccountCache();
    }

    // ── Derived helpers ──────────────────────────────────────────────────────

    // Group by *brand*, not raw provider, so a CLI-OAuth account (e.g.
    // provider "claude" — the Claude CLI's `~/.claude` login) surfaces under
    // its brand tile ("anthropic"). Display-only: the account's stored
    // `provider` is unchanged, so spawn-time env injection is unaffected.
    // See docs/specs/archive/SPEC_TRUST_CENTER_CLI_AUTH_BINDING_2026_06_17.md.
    accountsByProvider = (): Map<AccountProvider, Account[]> => {
        const map = new Map<AccountProvider, Account[]>();
        for (const p of ACCOUNT_BRAND_ORDER) {
            const group = this.accountsAtom().filter((a) => brandForProvider(a.provider) === p);
            if (group.length > 0) map.set(p, group);
        }
        return map;
    };

    // ── CRUD ────────────────────────────────────────────────────────────────

    createAccount = async (data: Omit<Account, "id" | "status" | "created_at" | "updated_at">): Promise<void> => {
        const now = new Date().toISOString();
        // Build a frontend-shape Account, then ship to backend. Backend mints
        // the canonical id + timestamps; we accept whatever it returns.
        const draft: Account = {
            ...data,
            id: "", // backend mints
            status: "unknown",
            created_at: now,
            updated_at: now,
        };
        try {
            const saved = await RpcApi.UpsertIdentityAccountCommand(
                TabRpcClient,
                accountToBackend(draft),
            );
            await refreshAccountCache();
            this.setFormOpen(false);
            this.setEditingAccount(null);
            this.setFormError(null);
            // Find the round-tripped row in the freshly-refreshed cache
            // (server timestamps will differ from the draft).
            const fresh = this.accountsAtom().find((a) => a.id === saved.id);
            this.setSelectedAccount(fresh ?? backendToAccount(saved));
        } catch (err) {
            this.setFormError((err as Error)?.message ?? String(err));
        }
    };

    updateAccount = async (id: string, data: Partial<Omit<Account, "id" | "created_at">>): Promise<void> => {
        const existing = this.accountsAtom().find((a) => a.id === id);
        if (!existing) {
            this.setFormError(t("identityModel.notFound", { id }));
            return;
        }
        const merged: Account = { ...existing, ...data, updated_at: new Date().toISOString() };
        try {
            await RpcApi.UpsertIdentityAccountCommand(TabRpcClient, accountToBackend(merged));
            await refreshAccountCache();
            this.setFormOpen(false);
            this.setEditingAccount(null);
            this.setFormError(null);
            const fresh = this.accountsAtom().find((a) => a.id === id);
            this.setSelectedAccount(fresh ?? null);
        } catch (err) {
            this.setFormError((err as Error)?.message ?? String(err));
        }
    };

    /** Ask for confirmation before deleting `account`. Re-resolves it by id
     *  first: a menu built before the account was deleted elsewhere must
     *  not open a confirmation for a row that is already gone. */
    requestDelete = (account: Account): void => {
        if (!this.accountsAtom().some((a) => a.id === account.id)) {
            this.setDeleteNotice(t("identityModel.alreadyRemoved"));
            return;
        }
        this.setPendingDelete(account);
    };

    cancelDelete = (): void => {
        this.setPendingDelete(null);
    };

    /** Delete the account awaiting confirmation; resolves when done. */
    confirmDelete = async (): Promise<void> => {
        const account = this.pendingDeleteAtom();
        if (!account) return;
        // An edit form open on this account would save into a deleted row.
        if (this.formOpenAtom() && this.editingAccountAtom()?.id === account.id) {
            this.cancelForm();
        }
        try {
            await this.deleteAccount(account.id, accountLabel(account), {
                account,
                requireRevoke: revokesOnDelete(account),
            });
        } finally {
            // Only this account's question: another may have been asked while this delete ran.
            this.setPendingDelete((asked) => (asked?.id === account.id ? null : asked));
        }
    };

    /**
     * Delete an account. `requireRevoke` keeps it when signing out at the
     * provider fails, and `account` is what the Try again / Remove anyway
     * notice then acts on.
     */
    deleteAccount = async (
        id: string,
        label?: string,
        opts?: { account?: Account; requireRevoke?: boolean },
    ): Promise<void> => {
        try {
            const result = await RpcApi.DeleteIdentityAccountCommand(
                TabRpcClient,
                opts?.requireRevoke ? { id, require_revoke: true } : { id },
            );
            if (result && !result.deleted && result.revoke?.outcome === "failed") {
                const account = opts?.account ?? this.accountsAtom().find((a) => a.id === id);
                if (account) {
                    this.setDeleteNotice(null);
                    this.setRevokeFailure({ account, detail: result.revoke.detail ?? t("nativeMemory.unknownError") });
                    return;
                }
            }
            this.setRevokeFailure(null);
            // Layer-4 disclosure (spec §4) plus the cleanup outcome. null
            // (nothing to say) also clears any stale notice from a
            // previous delete.
            this.setDeleteNotice(result ? deleteResultNotice(result) : null);
            await refreshAccountCache();
            if (this.selectedAccountAtom()?.id === id) {
                this.setSelectedAccount(null);
            }
        } catch (err) {
            // The notice row, not formError: the form is usually closed
            // when a delete runs, and an error there would never be seen.
            this.setDeleteNotice(
                t("identityModel.deleteFailed", {
                    account: label ?? t("identityModel.theAccount"),
                    message: (err as Error)?.message ?? String(err),
                }),
            );
        }
    };

    // ── Form controls ────────────────────────────────────────────────────────

    openAddForm = (): void => {
        this.setEditingAccount(null);
        this.setAddPreset(null);
        this.setFormError(null);
        this.setFormOpen(true);
    };

    /** Open a fresh Add form pre-set to a provider + auth kind (brand tile). */
    openAddFormFor = (provider: AccountProvider, kind: AccountKind): void => {
        this.setEditingAccount(null);
        this.setAddPreset({ provider, kind });
        this.setFormError(null);
        this.setFormOpen(true);
    };

    openEditForm = (account: Account): void => {
        this.setSelectedAccount(null); // close the detail panel before opening the form
        this.setEditingAccount(account);
        this.setAddPreset(null);
        this.setFormError(null);
        this.setFormOpen(true);
    };

    cancelForm = (): void => {
        this.setEditingAccount(null);
        this.setAddPreset(null);
        this.setFormError(null);
        this.setFormOpen(false);
    };

    // ── View interface ───────────────────────────────────────────────────────

    giveFocus(): boolean {
        return false;
    }

    dispose(): void {
        // Drop the account-cache subscription so direct callers (Trust
        // Center Accounts tab) don't leak a listener per open/close.
        this._unsubAccounts?.();
        this._unsubAccounts = null;
    }
}

// Test-only hook for the (deliberately un-exported) SecretRef translators —
// the pattern identity-model.test.ts's header asks for. Not part of the
// public surface; do not import outside tests.
export const __internal__ = { secretRefFromBackend, secretRefToBackend };
