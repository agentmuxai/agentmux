// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The Vault pane's data. Every operation goes through the host
// (`approvals.vault`), which srv trusts and agents can't impersonate
// (docs/specs/SPEC_VAULT_PANE_AGENTS_USE_SECRETS_UNSEEN_2026_10_19.md §5.4).
// srv never sends a value back: the pane sees labels, plain fields, which
// parts are set, and the main value's last characters.

import { createRoot, createSignal } from "solid-js";

import { t } from "@/app/i18n/i18n";
import { getApi } from "@/util/app-api";
import { pushNotification, removeNotificationById } from "@/app/store/flash-notifications";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { noteSwitchActivity } from "@/app/store/switch-activity";
import type { ExportResult } from "@/types/rpc/ExportResult";
import type { ImportPreview } from "@/types/rpc/ImportPreview";
import type { ImportResult } from "@/types/rpc/ImportResult";
import type { MappingNeeded } from "@/types/rpc/MappingNeeded";
import type { AgentChange } from "@/types/rpc/AgentChange";
import type { VaultActivity } from "@/types/rpc/VaultActivity";
import type { VaultChain } from "@/types/rpc/VaultChain";
import type { VaultAgents } from "@/types/rpc/VaultAgents";
import type { VaultInfo } from "@/types/rpc/VaultInfo";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import type { VaultVersionInfo } from "@/types/rpc/VaultVersionInfo";
import type { UseRequest } from "@/types/rpc/UseRequest";
import type { VaultRequest } from "@/types/rpc/VaultRequest";
import { errorText } from "./vault-action";
import { sayActionFailed } from "@/app/notification/action-failed";
import { reasonText } from "@/app/util/error-code";
import { answeredInTime, isNoAnswer } from "@/app/util/press-answer";

export interface KeptSecret {
    label: string;
    what: string;
    /** Where it is managed: `accounts`, `muxbus`, `tower`, `browser`, or `vault-key` (the Vault key). */
    managed_in: string;
    /** For the Vault key: where it lives on this platform (`OS keychain` or `headless file store`). */
    key_home?: string;
    /** For the Vault key: true when this process already holds the key; absent when it was not read
     *  (drawing the list never reads the secret store, so it cannot ask for consent/unlock). */
    key_readable?: boolean;
}

/** An entry an agent archived: kept sealed until `removed_at`. Never a value. */
export interface ArchivedEntry {
    id: string;
    kind: string;
    label: string;
    vault_id: string;
    archived_at: number;
    removed_at: number;
    /** The agent that archived it. */
    by: string;
    reason: string;
}

export interface NewVaultEntry {
    kind: string;
    label: string;
    fields: Record<string, string>;
    tags?: string[];
    parts: Record<string, string>;
    /** The agent request this entry fills, if any. */
    request_id?: string;
    /** The Vault it goes in (id or name); Personal when left out. */
    vault?: string;
}

export interface VaultEntryChange {
    id: string;
    /** The entry's `updated_at` when the form was opened: the save is refused if it has changed since. */
    opened_at?: number;
    label: string;
    fields: Record<string, string>;
    tags?: string[];
    /** Only the parts to replace; a part left out keeps its value. */
    parts: Record<string, string>;
    clear?: string[];
}

export function vaultAvailable(): boolean {
    return typeof getApi()?.approvals?.vault === "function";
}

/** Whether an agent's request for a new entry can be answered on this page: through the host (the desktop app), or —
 *  on a Headless page, which has no host — through the person's own key-only route (`vaultKey`, the DeepSeek key's one
 *  entry). The Vault's other operations still need the desktop app, so this is narrower than `vaultAvailable()`. */
export function vaultRequestAnswerable(): boolean {
    return vaultAvailable() || typeof getApi()?.approvals?.vaultKey === "function";
}

async function call<T>(op: string, args: Record<string, unknown> = {}): Promise<T> {
    const relay = getApi()?.approvals?.vault;
    if (!relay) throw new Error("The Vault needs the AgentMux desktop app.");
    noteSwitchActivity("vault_op");
    return (await relay(op, args)) as T;
}

const store = createRoot(() => {
    const [entries, setEntries] = createSignal<VaultEntryInfo[] | null>(null);
    const [vaults, setVaults] = createSignal<VaultInfo[]>([]);
    const [signinVaults, setSigninVaults] = createSignal<Record<string, string>>({});
    const [requests, setRequests] = createSignal<VaultRequest[]>([]);
    const [uses, setUses] = createSignal<UseRequest[]>([]);
    const [useAccounts, setUseAccounts] = createSignal<Record<string, string>>({});
    const [changes, setChanges] = createSignal<AgentChange[]>([]);
    const [archived, setArchived] = createSignal<ArchivedEntry[]>([]);
    const [problem, setProblem] = createSignal<string | null>(null);
    const [error, setError] = createSignal<string | null>(null);
    const [loading, setLoading] = createSignal(false);
    const [changedMs, setChangedMs] = createSignal(0);
    // The `changedMs` the list in `vaults` was read at; -1 until it is read.
    const [listAsOf, setListAsOf] = createSignal(-1);
    // On a page with no host, the requests it may answer (the DeepSeek key's, one per agent): empty when none waits.
    const [answerable, setAnswerable] = createSignal<string[]>([]);
    return { entries, setEntries, vaults, setVaults, signinVaults, setSigninVaults, requests, setRequests, uses, setUses, useAccounts, setUseAccounts, changes, setChanges, archived, setArchived, problem, setProblem, error, setError, loading, setLoading, changedMs, setChangedMs, listAsOf, setListAsOf, answerable, setAnswerable };
});

export const vaultEntries = store.entries;
/** The person's Vaults, in their order: Personal first. */
export const vaultList = store.vaults;
/** The Vault each browser profile (`personal` or `profile:<id>`) keeps its sign-ins in, when not Personal. */
export const signinVaultOf = store.signinVaults;
export const vaultRequests = store.requests;
/** The requests a page with no host may answer (the DeepSeek key's, one per agent); empty when none waits. */
export const deepSeekKeyRequestIds = store.answerable;
/** What agents changed that the person has not looked at, proposals and replaced values first. */
export const vaultChanges = store.changes;
/** The entries archived in the last 30 days, the latest first. */
export const vaultArchived = store.archived;
/** Agents' uses of an entry (filling a web form) waiting for the person to allow them. */
export const vaultUses = store.uses;
/** The account each question about a password an agent typed is about, by the question's id. It is the person's only:
 *  it comes with the list read through the app window, never with the `vault` event, which an agent may read. */
export const vaultUseAccounts = store.useAccounts;
/** Why the values couldn't be opened, when they couldn't. */
export const vaultProblem = store.problem;
export const vaultError = store.error;
export const vaultLoading = store.loading;
/** When the Vault last changed, for sections that load on their own. */
export const vaultChangedMs = store.changedMs;
/** The person's Vaults when the list is current: read since the Vault last changed. `null` when it is not (the list is
 *  kept current only while a Vault view is on screen), and a caller shows what it was given instead. */
export const currentVaults = (): VaultInfo[] | null => (store.listAsOf() >= store.changedMs() ? store.vaults() : null);

/** How long a read of the Vault is taken as current for a pane that comes back with nothing changed (a window-tab switch away and back). */
export const VAULT_FRESH_MS = 30_000;

/** Remembers when one reader last read the Vault, so a pane that reappears reads it again only when srv says the Vault
 *  changed, or after `VAULT_FRESH_MS`. One per reader: each keeps what it read, so a reader that has read nothing is never fresh.
 *  It holds no value, only when and at which change the read was made. */
export function vaultReadMemo(now: () => number = () => Date.now()) {
    let at = Number.NEGATIVE_INFINITY;
    let changed = -1;
    let madeIn = 0;
    return {
        /** A read starts now: a change that arrives while it runs leaves it not fresh. */
        start() {
            at = now();
            changed = store.changedMs();
            madeIn = readEpoch;
        },
        /** The read failed: the next one is made. */
        failed() {
            at = Number.NEGATIVE_INFINITY;
        },
        fresh: () => now() - at < VAULT_FRESH_MS && store.changedMs() === changed && madeIn === readEpoch,
    };
}
/** Bumped by `dropVaultReads`: a read made before it is never fresh. */
let readEpoch = 0;
/** Takes every Vault read as stale, in every pane and section: the next time one appears it reads again. For what
 *  changes what the Vault shows without a `vault` event, such as an account's sign-in or sign-out (the Kept list), and
 *  for a lock or sign-out of the Vault itself, should srv gain one (it has none today: the key is the OS keychain's). */
export function dropVaultReads(): void {
    readEpoch++;
}
const listRead = vaultReadMemo();
/** Test seam: the list is read again the next time a Vault view appears. */
export const forgetListRead = () => listRead.failed();

export async function refreshVault(): Promise<void> {
    store.setLoading(true);
    // A change that arrives while the list is being read leaves it marked as older than the change.
    const asOf = store.changedMs();
    listRead.start();
    try {
        const data = await call<{
            entries: VaultEntryInfo[];
            vaults?: VaultInfo[];
            signin_vaults?: Record<string, string>;
            problem: string | null;
            requests: VaultRequest[];
            uses: UseRequest[];
            accounts?: Record<string, string>;
            archived?: ArchivedEntry[];
        }>("list");
        store.setEntries(data.entries);
        store.setVaults(data.vaults ?? []);
        store.setListAsOf(asOf);
        store.setSigninVaults(data.signin_vaults ?? {});
        store.setProblem(data.problem);
        store.setRequests(data.requests);
        store.setUses(data.uses ?? []);
        store.setUseAccounts(data.accounts ?? {});
        store.setArchived(data.archived ?? []);
        store.setError(null);
        await refreshChanges();
    } catch (e) {
        listRead.failed();
        store.setError(errorText(e));
    } finally {
        store.setLoading(false);
    }
}

/** The changes agents made that the person has not looked at. A failure leaves the strip as it was. */
export async function refreshChanges(): Promise<void> {
    try {
        store.setChanges((await call<{ changes?: AgentChange[] }>("agent_changes"))?.changes ?? []);
    } catch (e) {
        console.log("vault: could not load the agents' changes", e);
    }
}

const thenRefresh = async (done: Promise<unknown>) => {
    await done;
    await refreshChanges();
};
/** The person has looked at one change: it leaves the strip, and the value or place it set is trusted. */
export const markChangeSeen = (seq: number) => thenRefresh(call<unknown>("change_seen", { seq }));
/** Marks seen the changes listed here, and none made since: `through` is the newest of them. A proposal stays. */
export const markAllChangesSeen = () => {
    const shown = store.changes().filter((c) => c.kind !== "proposal");
    return thenRefresh(call<unknown>("changes_seen_all", { through: Math.max(0, ...shown.map((c) => c.seq)) }));
};
/** Puts back what a change replaced (its earlier value or details), or removes the entry it added. */
export const undoChange = (seq: number) => thenRefresh(call<unknown>("change_undo", { seq }));
/** Applies an agent's proposed site, realm or proxy for a login it did not make, or drops it. */
export const acceptProposal = (id: string, field: string, at: number) => thenRefresh(call<unknown>("proposal_accept", { id, field, at }));
export const dismissProposal = (id: string, field: string, at: number) => thenRefresh(call<unknown>("proposal_dismiss", { id, field, at }));
/** One entry's changes by agents, the ones marked seen too: what its History offers to undo. */
export const loadEntryChanges = (id: string) => call<{ changes: AgentChange[] }>("agent_changes", { id, include_seen: true }).then((r) => r.changes);

/** `vault.deepseek_key`'s answer: the new entry, the request declined, or the requests waiting. */
export interface DeepSeekKeyAnswer {
    id?: string;
    declined?: boolean;
    requests?: VaultRequest[];
}

/** The one notice that says the waiting key requests could not be read. */
const KEY_REQUESTS_UNREAD = "vault-key-requests-unread";

/** A page with no host reads back the requests it may answer. A read that fails is not "nobody is waiting": what was
 *  read before stays, and the person is told. A server from before the command has nothing to answer with, and says so
 *  only in the console. */
async function refreshKeyRequests(): Promise<void> {
    let waiting: VaultRequest[];
    try {
        waiting = await readDeepSeekKeyRequests();
    } catch (e) {
        console.log("vault: could not read the waiting key requests", e);
        if (!errorText(e).includes("unknown command")) {
            pushNotification({
                id: KEY_REQUESTS_UNREAD,
                icon: "fa-triangle-exclamation",
                title: t("vault.keyRequest.unreadTitle"),
                message: t("vault.keyRequest.unreadMessage", { error: errorText(e) }),
                timestamp: new Date().toISOString(),
                type: "warning",
            });
        }
        return;
    }
    removeNotificationById(KEY_REQUESTS_UNREAD);
    store.setRequests(waiting);
    store.setAnswerable(waiting.map((r) => r.id));
}

/** Only the agents' requests: needs no keychain read. */
export async function refreshVaultRequests(): Promise<void> {
    if (!vaultAvailable()) {
        // A page with no host cannot read the whole list, and would not be able to answer most of it: it reads back the
        // requests it may answer, so one already waiting when the page loads still gets its card.
        await refreshKeyRequests();
        return;
    }
    try {
        const data = await call<{ requests: VaultRequest[]; uses: UseRequest[]; accounts?: Record<string, string> }>("requests");
        store.setRequests(data.requests);
        store.setUses(data.uses ?? []);
        store.setUseAccounts(data.accounts ?? {});
    } catch (e) {
        console.log("vault: could not load agents' requests", e);
    }
}

let following = false;
/** How many Vault views are on screen. The list opens the Vault key and decrypts every entry, which can
 *  make the OS ask the person for it, so it is read again only while one is looking. */
let holders = 0;

/** Follow srv's `vault` event: the agents' requests and uses at once, and the list again on any change
 *  while a Vault view is on screen (what changed meanwhile is read when one next is). */
export function followVault(): void {
    if (following) return;
    following = true;
    // An account signing in or out changes what the Kept list names, and sends no `vault` event of its own.
    onMuxEvent(WpsEvent.IdentityAccountsChanged, () => dropVaultReads());
    // Events sent while the socket was down are lost, so every read made before it is stale.
    onReconnectRefresh(() => {
        dropVaultReads();
        store.setChangedMs(Math.max(Date.now(), store.changedMs() + 1));
        void refreshVaultRequests();
        if (holders > 0 && vaultAvailable()) void refreshVault();
    });
    onMuxEvent(WpsEvent.Vault, (data) => {
        if (!vaultAvailable()) {
            // A page with no host: the event carries every agent's requests, and only the DeepSeek key's can be answered
            // here. Read back that one, so a request that arrives live gets its card without the rest.
            void refreshVaultRequests();
            return;
        }
        store.setRequests(data.requests);
        store.setUses(data.uses);
        store.setChangedMs(data.changed_ms);
        // The event names no account: a question that needs one reads the list for it.
        if (data.uses.some((u) => u.agent_typed && store.useAccounts()[u.id] === undefined)) void refreshVaultRequests();
        if (holders > 0) void refreshVault();
    });
}

/** A Vault view is on screen until the returned function is called: the list is read when the first one
 *  appears (unless it was read a moment ago and the Vault has not changed since: a tab switched away and back),
 *  and kept current while any is. Opening the Vault's key happens only through this. */
export function holdVaultShown(): () => void {
    if (holders++ === 0 && !(store.entries() !== null && listRead.fresh())) void refreshVault();
    let released = false;
    return () => {
        if (released) return;
        released = true;
        holders--;
    };
}

/** Tells srv the Vault pane `pane` is showing, or no longer is: agents'
 *  whole-window captures of AgentMux are refused while one does (spec §5.3).
 *  Each pane has its own note, so one pane hiding can't clear another's. */
export const setVaultOnScreen = (pane: string, on: boolean) => call<unknown>("on_screen", { pane, on });

/** One part's value, after the OS (Windows Hello) confirms the person: the host
 *  asks, then fetches it from srv. Rejects with "cancelled" if they dismiss it. */
export async function revealVaultPart(id: string, part: string, label: string): Promise<string> {
    const relay = getApi()?.approvals?.vaultReveal;
    if (!relay) throw new Error("Reveal needs the AgentMux desktop app.");
    const res = (await relay({ id, part, label })) as { value?: string };
    if (typeof res?.value !== "string") throw new Error("AgentMux sent no value.");
    return res.value;
}

/** The part name the person's Show code and Copy code use: the one-time code a login's key makes now, not the key. */
export const CODE_PART = "code";

/** The login's one-time code of this moment and the seconds left in its step, after the person is confirmed. */
export async function revealVaultCode(id: string, label: string): Promise<{ value: string; left: number | null }> {
    const relay = getApi()?.approvals?.vaultReveal;
    if (!relay) throw new Error("Show code needs the AgentMux desktop app.");
    const res = (await relay({ id, part: CODE_PART, label })) as { value?: string; left_secs?: number };
    if (typeof res?.value !== "string") throw new Error("AgentMux sent no code.");
    return { value: res.value, left: typeof res.left_secs === "number" ? res.left_secs : null };
}

/** Copies one part's value on the host, which clears it later; the value never
 *  reaches this page. Answers how many seconds until it clears. */
export async function copyVaultPart(id: string, part: string, label: string): Promise<number> {
    const relay = getApi()?.approvals?.vaultCopy;
    if (!relay) throw new Error("Copy needs the AgentMux desktop app.");
    const res = (await relay({ id, part, label })) as { clears_in_secs?: number };
    return res?.clears_in_secs ?? 30;
}

/** What a confirmation is for: showing a value or copying it. */
export type ConfirmUse = "revealed" | "copied";
/** What the panel can confirm: one of those, or the unencrypted export, which is of no one entry. */
export type ConfirmAction = ConfirmUse | "exported";

/** How the person is confirmed: the system's own prompt (`os`), the login password checked through PAM (`password`), or the Vault passphrase. */
export type ConfirmWay = "os" | "polkit" | "password" | "passphrase";

/** What the host said when a Reveal or Copy began: the system confirmed the person (`os`), or the panel is to ask. */
export interface ConfirmStart {
    way: ConfirmWay;
    /** With the login password: whether a Vault passphrase exists to offer instead. */
    passphrase_set?: boolean;
    confirmed: boolean;
    /** Whether a Vault passphrase exists; false means the panel is for setting one. */
    set?: boolean;
    /** Seconds this way is paused for. */
    wait_secs?: number;
}

/** What came of an answer in the panel. */
export interface ConfirmReply {
    confirmed: boolean;
    wrong?: boolean;
    /** Wrong answers left before the first wait. */
    free?: number;
    wait_secs?: number;
    /** The system gave no answer about the login password: the Vault passphrase is to ask instead. */
    unavailable?: boolean;
}

/** What confirms the person on this computer, for Settings and the pane's note. */
export interface ConfirmStatus {
    way: ConfirmWay;
    /** Why the desktop's own password prompt (polkit) can't be used, when it can't. */
    polkit_unavailable?: string | null;
    /** The shell command that installs its policy where no package did; null once installed. */
    polkit_install_command?: string | null;
    /** The PAM service the login password is checked through, or why it can't be. */
    password_service?: string | null;
    password_unavailable?: string | null;
    set?: boolean;
    wait_secs?: number;
    forgot_left_secs?: number | null;
    display?: "wayland" | "x11";
}

/** Whether this host has a step that confirms the person before it acts. */
export const canAskToConfirm = (): boolean => !!getApi()?.approvals?.vaultConfirmBegin;

/** Starts a confirmation of the person for one use of one part, or for the export (no entry, no part). Rejects
 *  "cancelled" if they dismiss the system's prompt. */
export async function beginConfirm(id: string, part: string, action: ConfirmAction, label: string, way?: "passphrase"): Promise<ConfirmStart> {
    const relay = getApi()?.approvals?.vaultConfirmBegin;
    if (!relay) throw new Error("Confirming it is you needs the AgentMux desktop app.");
    return (await relay({ id, part, action, label, ...(way ? { way } : {}) })) as ConfirmStart;
}

/** The panel's answer. The passphrase goes to the host and nowhere else. */
export async function answerConfirm(id: string, part: string, action: ConfirmAction, way: "password" | "passphrase", passphrase: string, repeat?: string): Promise<ConfirmReply> {
    const relay = getApi()?.approvals?.vaultConfirmAnswer;
    if (!relay) throw new Error("Confirming it is you needs the AgentMux desktop app.");
    return (await relay({ id, part, action, passphrase, ...(way === "passphrase" ? { way } : {}), ...(repeat === undefined ? {} : { repeat }) })) as ConfirmReply;
}

/** What confirms the person here; null where the host can't say. */
export async function confirmStatus(): Promise<ConfirmStatus | null> {
    const relay = getApi()?.approvals?.vaultConfirmStatus;
    return relay ? ((await relay()) as ConfirmStatus) : null;
}

/** Settings' Change passphrase, Forgot it, and the new passphrase after the wait. */
export async function passphraseStep(args: { op: "change" | "forgot" | "forgot_cancel" | "reset"; old?: string; new?: string; repeat?: string }): Promise<ConfirmReply & { forgot_left_secs?: number }> {
    const relay = getApi()?.approvals?.vaultConfirmPassphrase;
    if (!relay) throw new Error("Confirming it is you needs the AgentMux desktop app.");
    return (await relay(args)) as ConfirmReply & { forgot_left_secs?: number };
}

export type UseDecision = "once" | "always" | "deny";

/** The person's answer to an agent's use of an entry; srv takes it only from the host.
 *  `share` is whether an import's share was left ticked. */
export const answerUse = (id: string, decision: UseDecision, typed?: { value: string; save: boolean }, card?: string, share?: boolean) =>
    call<unknown>("answer_use", { id, decision, ...(typed ? { value: typed.value, save: typed.save } : {}), ...(card ? { choice: card } : {}), ...(share === undefined ? {} : { share }) });
/** The person is reading or acting in use `id`'s prompt: srv holds its countdown. */
export const holdUse = (id: string) => call<unknown>("hold_use", { id });
/** Stops an agent filling an entry on a site without asking. */
export const revokeGrant = (entryId: string, origin: string) => call<unknown>("revoke_grant", { entry_id: entryId, origin });
/** An entry the review names: its id and label, never a value. */
export interface ReviewItem {
    id: string;
    label: string;
}
export interface ReviewGroup {
    count: number;
    entries: ReviewItem[];
}
/** What in the Vault is worth the person's review, read from the entry rows with no key. */
export interface VaultReviewData {
    expired: ReviewGroup;
    refused: ReviewGroup;
    no_site: ReviewGroup;
    unused: ReviewGroup;
    never_used: ReviewGroup;
    proposals: ReviewGroup;
    duplicates: { count: number; groups: ReviewItem[][] };
    agent_changes: { count: number; seqs: number[] };
}
export const loadReview = () => call<VaultReviewData>("review");

/** An agent that has used the Vault in the last week, and the person's switch for it. */
export interface AgentUse {
    agent: string;
    lines: number;
    entries: number;
    last_at: number;
    /** Off for every entry. */
    off: boolean;
    /** Off for these entries only. */
    off_entries: { id: string; label: string }[];
}
/** The agents that used the Vault lately, newest first, and the agents the person turned off. */
export const loadAgentUse = () => call<{ agents: AgentUse[] }>("agent_use_list").then((r) => r.agents);
/** Stops an agent's next use of the Vault: of every entry, or of `entryId` only. */
export const turnAgentOff = (agent: string, entryId = "") => call<unknown>("agent_use_off", { agent, entry_id: entryId });
/** Lets the agent use the Vault again where the person turned it off. */
export const turnAgentOn = (agent: string, entryId = "") => call<unknown>("agent_use_on", { agent, entry_id: entryId });
/** A use of the Vault that stands out: an agent's first use of an entry, a burst of uses, or a use from another host. */
export interface UseNotice {
    kind: "first" | "burst" | "host";
    agent: string;
    entry_id: string;
    label: string;
    at: number;
    /** The other host (a host notice), or how many uses (a burst). */
    detail: string;
}
/** What the keyring that holds the Vault key is doing: looking asks the system nothing. */
export interface VaultKeyringState {
    keyring_locked: boolean;
    /** The Vault's entries open all the same: its key has been read. */
    vault_opens?: boolean;
    /** This keyring can lock at all, so is worth another look. */
    can_lock?: boolean;
}
export const loadVaultKeyring = () => call<VaultKeyringState>("keyring_state");

/** The notices of the last week the person has not said are fine, newest first. */
export const loadUseNotices = () => call<{ notices: UseNotice[] }>("notice_list").then((r) => r.notices);
/** "This is fine": hides one kind of notice about an agent and an entry until something newer stands out. */
export const noticeIsFine = (n: Pick<UseNotice, "agent" | "entry_id" | "kind" | "detail">) => call<unknown>("notice_fine", { agent: n.agent, entry_id: n.entry_id, kind: n.kind, detail: n.detail });
/** The person's pick of the entry a setting reads its key from: the grant that lets srv read it for that setting. */
export const allowSetting = (entryId: string, setting: string) => call<unknown>("allow_setting", { entry_id: entryId, setting });

/** What the host needs to export: which entries (all when left out) and the
 *  passphrase; the host asks where to save. `null` if the person closed the dialog. */
export async function exportVault(args: { ids?: string[]; passphrase: string; defaultName: string; format?: "vault" | "kdbx"; linksOnly?: boolean }): Promise<ExportResult | null> {
    const relay = getApi()?.approvals?.vaultExport;
    if (!relay) throw new Error("Export needs the AgentMux desktop app.");
    // `links_only`: a `.vault` file of the linked entries, which hold no value; srv leaves every other entry out.
    const res = (await relay({ ids: args.ids, passphrase: args.passphrase, default_name: args.defaultName, format: args.format, links_only: args.linksOnly || undefined })) as {
        cancelled?: boolean;
        count?: number;
        file_name?: string;
        links_only?: boolean;
    };
    if (res?.cancelled) return null;
    // `links_only` is what srv wrote. An answer that does not say so is a whole export, whatever was asked for.
    return { count: res?.count ?? 0, file_name: res?.file_name ?? "", links_only: res?.links_only === true };
}

/** The two unencrypted formats, for taking the Vault to another manager. */
export type PlainFormat = "csv" | "json";

/** Where an unencrypted export will be written, before anything is. */
export interface PlainPlace {
    pickId: string;
    fileName: string;
    folder: string;
    /** The cloud service that syncs that folder, if one does. */
    syncedFolder: string | null;
}

/** Step one of an unencrypted export: the host asks where to save. `null` if the person closed the dialog. */
export async function choosePlainPlace(args: { format: PlainFormat; defaultName: string }): Promise<PlainPlace | null> {
    const relay = getApi()?.approvals?.vaultExport;
    if (!relay) throw new Error("Export needs the AgentMux desktop app.");
    const res = (await relay({ format: args.format, default_name: args.defaultName })) as { cancelled?: boolean; pick_id?: string; file_name?: string; folder?: string; synced_folder?: string | null };
    if (res?.cancelled || !res?.pick_id) return null;
    return { pickId: res.pick_id, fileName: res.file_name ?? "", folder: res.folder ?? "", syncedFolder: res.synced_folder ?? null };
}

/** Step two: after the person typed the confirmation, the host has the OS confirm them and srv writes the file. */
export async function exportPlain(args: { format: PlainFormat; pickId: string; ids?: string[] }): Promise<{ count: number; file_name: string }> {
    const relay = getApi()?.approvals?.vaultExport;
    if (!relay) throw new Error("Export needs the AgentMux desktop app.");
    const res = (await relay({ format: args.format, pick_id: args.pickId, ids: args.ids, confirmed: true })) as { count?: number; file_name?: string };
    return { count: res?.count ?? 0, file_name: res?.file_name ?? "" };
}

/** The person backed out after choosing the place: the host forgets it. */
export async function cancelPlainPlace(format: PlainFormat): Promise<void> {
    await getApi()?.approvals?.vaultExport?.({ format, cancel: true }).catch(() => undefined);
}

/** Where a Vault key backup will be written, as the host chose it (a `.vaultkey` file). */
export interface KeyBackupPlace {
    pickId: string;
    fileName: string;
    folder: string;
    syncedFolder: string | null;
}

/** Asks the host where to save a Vault key backup. `null` if the person closed the dialog. */
export async function chooseKeyBackupPlace(defaultName: string): Promise<KeyBackupPlace | null> {
    const relay = getApi()?.approvals?.vaultKeyBackup;
    if (!relay) throw new Error("Backing up the Vault key needs the AgentMux desktop app.");
    const res = (await relay({ default_name: defaultName })) as {
        cancelled?: boolean;
        pick_id?: string;
        file_name?: string;
        folder?: string;
        synced_folder?: string | null;
    };
    if (res?.cancelled || !res?.pick_id) return null;
    return {
        pickId: res.pick_id,
        fileName: res.file_name ?? "",
        folder: res.folder ?? "",
        syncedFolder: res.synced_folder ?? null,
    };
}

/** Writes the Vault key backup to the place already chosen, encrypted to `passphrase`. */
export async function writeKeyBackup(place: KeyBackupPlace, passphrase: string): Promise<{ file_name: string }> {
    const relay = getApi()?.approvals?.vaultKeyBackup;
    if (!relay) throw new Error("Backing up the Vault key needs the AgentMux desktop app.");
    const res = (await relay({ pick_id: place.pickId, passphrase })) as { file_name?: string };
    return { file_name: res?.file_name ?? place.fileName };
}

/** The person backed out after choosing where to save: the host forgets it. */
export async function cancelKeyBackup(): Promise<void> {
    await getApi()?.approvals?.vaultKeyBackup?.({ cancel: true }).catch(() => undefined);
}

/** A Vault key backup file the person picked, by the host's id (the path stays in the host). */
export interface KeyRestoreFile {
    pickId: string;
    fileName: string;
}

/** Asks the host which `.vaultkey` file to restore. `null` if the person closed the dialog. */
export async function chooseKeyRestoreFile(): Promise<KeyRestoreFile | null> {
    const relay = getApi()?.approvals?.vaultKeyRestore;
    if (!relay) throw new Error("Restoring the Vault key needs the AgentMux desktop app.");
    const res = (await relay({})) as { cancelled?: boolean; pick_id?: string; file_name?: string };
    if (res?.cancelled || !res?.pick_id) return null;
    return { pickId: res.pick_id, fileName: res.file_name ?? "" };
}

/** Restores the Vault key from the picked backup file: srv checks it against the sealed data first. */
export async function restoreVaultKey(
    file: KeyRestoreFile,
    passphrase: string
): Promise<{ status: "restored" | "already"; replaced?: boolean; checked?: number }> {
    const relay = getApi()?.approvals?.vaultKeyRestore;
    if (!relay) throw new Error("Restoring the Vault key needs the AgentMux desktop app.");
    const res = (await relay({ pick_id: file.pickId, passphrase })) as {
        status?: "restored" | "already";
        replaced?: boolean;
        checked?: number;
    };
    return { status: res?.status === "restored" ? "restored" : "already", replaced: res?.replaced, checked: res?.checked };
}

/** The person backed out after picking the backup file: the host forgets it. */
export async function cancelKeyRestore(): Promise<void> {
    await getApi()?.approvals?.vaultKeyRestore?.({ pick_id: "", cancel: true }).catch(() => undefined);
}

export type Duplicates = "skip" | "replace" | "keep_both";

/** Where an import is: the file needs its passphrase, or is read and described. */
export type ImportStep =
    | { kind: "needs_passphrase"; pickId: string; fileName: string; keyFileName: string | null }
    /** A CSV no reader knows: the person says which column is which. */
    | { kind: "needs_mapping"; pickId: string; fileName: string; columns: string[]; rows: number }
    | { kind: "preview"; pickId: string; preview: ImportPreview; syncedFolder: string | null };

/** The person's column choices for a CSV no reader knows. */
export interface CsvMapping {
    kind: string;
    label: number;
    value: number;
    site?: number;
    username?: number;
}

/** Asks the host which file (no `pickId`) or reads the same one again with its
 *  passphrase. `null` if the person closed the file dialog. */
export async function pickImport(pickId?: string, passphrase?: string, mapping?: CsvMapping, keyFile?: "choose" | "clear"): Promise<ImportStep | null> {
    const relay = getApi()?.approvals?.vaultImport;
    if (!relay) throw new Error("Import needs the AgentMux desktop app.");
    const res = (await relay({ pick_id: pickId, passphrase, mapping, choose_key_file: keyFile === "choose" || undefined, clear_key_file: keyFile === "clear" || undefined })) as {
        cancelled?: boolean;
        /** The key file the person chose for a KeePass database, by name only. */
        key_file_name?: string | null;
        needs_passphrase?: boolean;
        needs_mapping?: MappingNeeded;
        preview?: ImportPreview;
        synced_folder?: string | null;
        pick_id: string;
        file_name: string;
    };
    if (res?.cancelled) return null;
    if (res.needs_passphrase) return { kind: "needs_passphrase", pickId: res.pick_id, fileName: res.file_name, keyFileName: res.key_file_name ?? null };
    if (res.needs_mapping) return { kind: "needs_mapping", pickId: res.pick_id, fileName: res.file_name, columns: res.needs_mapping.columns, rows: res.needs_mapping.rows };
    if (!res.preview) throw new Error("AgentMux sent no preview of the file.");
    return { kind: "preview", pickId: res.pick_id, preview: res.preview, syncedFolder: res.synced_folder ?? null };
}

/** Deletes the file the person picked, by its id (the host holds the path). Not a
 *  secure erase: on an SSD an overwrite doesn't reliably reach the old blocks. */
export async function deleteImportFile(pickId: string): Promise<void> {
    const relay = getApi()?.approvals?.vaultImportDelete;
    if (!relay) throw new Error("Deleting needs the AgentMux desktop app.");
    await relay({ pick_id: pickId });
}

export const commitImport = (token: string, duplicates: Duplicates, vault?: string, profile?: string) =>
    call<{ result: ImportResult }>("import_commit", { token, duplicates, ...(vault ? { vault } : {}), ...(profile ? { profile } : {}) }).then((r) => r.result);
export const cancelImport = (token: string) => call<unknown>("import_cancel", { token }).catch(() => {});
export const suggestPassphrase = () => call<{ passphrase: string }>("suggest_passphrase").then((r) => r.passphrase);

export const createEntry = (entry: NewVaultEntry) => call<{ id: string }>("create", { ...entry });
export const updateEntry = (change: VaultEntryChange) => call<unknown>("update", { ...change });
/** The withheld value behind a Move in Vault request, for the person's form only. */
export const loadMoveInSecret = (requestId: string) => call<{ value: string }>("move_in_secret", { request_id: requestId });
export const deleteEntry = (id: string) => call<unknown>("delete", { id });

/** A login an authenticator account may belong to. Never a key. */
export interface CodeMatch {
    entry: string;
    label: string;
    site: string;
    username: string;
    /** It holds a one-time code key already: adding replaces it. */
    has_code: boolean;
    /** Flagged master: it takes no code key. */
    master: boolean;
}

/** An account found in what the person gave: the issuer and account name only, never its key. */
export interface CodeAccount {
    id: string;
    issuer: string;
    account: string;
    /** Why it can't be added; empty when it can. */
    skipped: string;
    matches: CodeMatch[];
    /** The login that clearly fits, or empty. */
    suggested: string;
}

export interface CodeFound {
    token: string;
    accounts: CodeAccount[];
}

export interface CodeCommitted {
    added: { id: string; entry: string; label: string; replaced: boolean }[];
    refused: { id: string; why: string }[];
}

/** The person's own "Add one-time code": what the pane read (links, exports, a pasted key) goes to srv, which keeps the
 *  keys and answers with the accounts they belong to. No agent can reach these. */
export const inspectCodes = (texts: string[], password?: string) => call<CodeFound>("code_inspect", password ? { texts, password } : { texts });
export const commitCodes = (token: string, picks: { id: string; entry: string }[]) => call<CodeCommitted>("code_commit", { token, picks });
export const cancelCodes = (token: string) => call<unknown>("code_cancel", { token }).catch(() => {});
/** Puts an archived entry back where it was. */
export const restoreArchived = (id: string) => call<unknown>("restore_archived", { id });
/** The wire form of a Vault's agents setting (`VaultAgents` is the form srv sends back). */
const agentsBody = (agents: VaultAgents) =>
    agents.mode === "named" ? { agents: "named", agent_ids: agents.agents } : { agents: agents.mode };
export const createVault = (name: string, agents: VaultAgents) => call<{ vault: VaultInfo }>("vault_create", { name, ...agentsBody(agents) }).then((r) => r.vault);
/** Renames a Vault and sets who may use it; with no `agents`, that stays as stored. */
export const updateVault = (id: string, name: string, agents?: VaultAgents) => call<unknown>("vault_update", { id, name, ...(agents && agentsBody(agents)) });
/** Turns LAN on for a Vault: it is offered to the person's other machines that are proven to be theirs. */
export const shareLan = (id: string) => call<unknown>("share_lan", { id });
/** Stops this machine taking part in a shared Vault: a Vault that arrived loses its copy here, one made here stays. */
export const stopSync = (id: string) => call<unknown>("stop_sync", { id });
/** How many entries a shared Vault has and how many would stay here if this computer stopped now; nothing changes. */
export const stopPreview = (id: string) => call<{ entries: number; stay: number }>("sync_stop_preview", { id });

/** The person allows a machine that asked to join the shared Vault `id`. */
export const allowJoin = (id: string, machine: string) => call<unknown>("sync_join_allow", { id, machine });
/** What removing a machine from a shared Vault did: the machine's name, the key epoch the Vault is at, and the entries it could read. */
export type MachineRemoved = { machine: string; epoch: number; held: { id: string; label: string }[] };
/** Takes another machine out of a shared Vault: a new key it is never given. It keeps what it already has. */
export const removeMachine = (id: string, machine: string) => call<MachineRemoved>("sync_remove_machine", { id, machine });
/** Keeps a machine whose removal didn't go through and nobody can sign again, so what waited is shared. */
export const keepMachine = (id: string, machine: string) => call<unknown>("sync_keep_machine", { id, machine });
/** The person's answer to which computers leave a Vault the computers disagree about. */
export const answerQuestion = (id: string, asked: string[], out: string[]) => call<unknown>("sync_answer", { id, asked, out });
/** A machine that was removed from a shared Vault asks to join it again: a person on a machine that is in it allows it. */
export const askRejoin = (id: string) => call<unknown>("sync_rejoin", { id });
/** The answer for an entry only this computer still has: kept, the others get it again; deleted, it goes here. */
export const answerOnlyHere = (id: string, entry: string, keep: boolean) => call<unknown>("sync_only_here", { id, entry, keep });
/** Deletes an empty Vault; srv refuses one that still holds entries. */
export const deleteVault = (id: string) => call<unknown>("vault_delete", { id });
/** Puts an entry in another Vault. Only the person does this: a move can open a value to more agents. */
export const moveEntry = (id: string, vaultId: string) => call<unknown>("move_entry", { id, vault_id: vaultId });

/** One share of a login, as the person reads it: `agent` is the agent's permanent uid, or `*` for every agent. */
export interface LoginShare {
    agent: string;
    name: string;
    uses: number;
    last_used_ms: number;
    /** The person chose "Always" for this agent: its browser answers the site's sign-in prompt without asking. */
    always?: boolean;
}

/** An agent a login could be shared with. */
export interface ShareableAgent {
    uid: string;
    name: string;
}

/** Who a login is shared with, and the agents it could still be shared with. */
export const loadShares = (id: string) => call<{ shares: LoginShare[]; agents: ShareableAgent[] }>("share_list", { id });
/** Shares a login with an agent (its uid), or `*` for every agent. Only the person does this. */
export const shareLogin = (id: string, agent: string) => call<{ changed: boolean }>("share_add", { id, agent });
/** Stops sharing a login with an agent: the agent's own "Always" for it ends with the share. */
export const unshareLogin = (id: string, agent: string) => call<{ changed: boolean }>("share_remove", { id, agent });

/** What a check of an entry's machine copy found: `same`, `different` or `could not read` with why. No value. */
export interface SourceChecked {
    id: string;
    label: string;
    outcome: "same" | "different" | "could not read";
    why?: string;
    source: string;
    checked_at: number;
}

/** Has srv read the entry's machine copy and compare it with the entry's value. The list shows the outcome. */
export const checkSource = async (id: string) => (await call<{ checked: SourceChecked }>("check_source", { id })).checked;
/** The Vault a browser profile saves its sign-ins to and offers them from. */
export const setSigninVault = (profile: string, vaultId: string) => call<unknown>("signin_vault", { profile, vault_id: vaultId });
/** An entry's earlier values, kept 7 days: when and by whom each was replaced, and its last characters. */
export const loadVersions = (id: string) => call<{ versions: VaultVersionInfo[] }>("versions", { id }).then((r) => r.versions);
/** Puts an earlier value back; the current one is kept in its place. */
export const restoreVersion = (id: string, seq: number) => call<unknown>("restore", { id, seq });
/** Settles a sync conflict by keeping the entry as it is: the value the conflict kept is let go. */
export const keepCurrent = (id: string, seq: number) => call<unknown>("keep_current", { id, seq });
/** How long a page waits for an answer to a key call. A call over the page's connection has no end of its own, so one
 *  lost with the connection would leave the form busy for good. The limit is the page's alone: the server is not told to
 *  give up, which could leave an entry saved and its request still waiting. */
export const KEY_CALL_WAIT_MS = 10_000;

/** What to do when no answer came. A save may have arrived with only its answer lost, or may still go out. */
const NO_ANSWER = {
    save: "AgentMux didn't answer. If the request's card is gone, the key was saved. If it is still there, press Save again.",
    decline: "AgentMux didn't answer. If the request's card is still there, try again.",
    request: "AgentMux didn't answer.",
};

/** One call of the page's key-only way in, with that limit. */
async function keyCall(args: { op: keyof typeof NO_ANSWER; key?: string; request_id?: string }) {
    const relay = getApi()?.approvals?.vaultKey;
    if (!relay) throw new Error("The Vault needs the AgentMux desktop app.");
    let timer: ReturnType<typeof setTimeout>;
    const noAnswer = new Promise<never>((_, reject) => {
        timer = setTimeout(() => reject(new Error(NO_ANSWER[args.op])), KEY_CALL_WAIT_MS);
    });
    try {
        return await Promise.race([relay(args), noAnswer]);
    } finally {
        clearTimeout(timer);
    }
}

/** The DeepSeek key, typed in a page with no host: the one entry such a page may make (`POST /api/v1/person/vault_key`,
 *  srv's `vault_person_key`). It goes to srv and stays there; it is never returned, logged or put in a transcript. */
export async function saveDeepSeekKey(key: string, requestId: string): Promise<void> {
    noteSwitchActivity("vault_op");
    await keyCall({ op: "save", key, request_id: requestId });
}

/** The person's Not now on a request, from a page with no host: only the DeepSeek key's request can be declined there. */
export async function declineDeepSeekRequest(requestId: string): Promise<void> {
    noteSwitchActivity("vault_op");
    await keyCall({ op: "decline", request_id: requestId });
}

/** Every DeepSeek key request waiting, read from a page with no host: their records only (agent, kind, label, why, id),
 *  never an entry or a value. Empty when none waits. Two DeepSeek agents may wait at once, so all of them are read. */
async function readDeepSeekKeyRequests(): Promise<VaultRequest[]> {
    if (!getApi()?.approvals?.vaultKey) return [];
    const answer = await keyCall({ op: "request" });
    return (answer?.requests as VaultRequest[] | undefined) ?? [];
}

export const declineRequest = (requestId: string) =>
    vaultAvailable() ? call<unknown>("decline_request", { request_id: requestId }) : declineDeepSeekRequest(requestId);

/** Who asked: the agent's permanent id, and the name a person reads. */
export type Asker = { agent: string; agent_uid: string };

/** The same for every request of one agent: its permanent id, never its name, which two agents can share. A request
 *  with no id (nothing verified who asked, or a drone) goes with the others of its name that have none, case aside. */
export const askerKey = (r: Asker) => (r.agent_uid ? `uid:${r.agent_uid}` : `name:${r.agent.toLowerCase()}`);

const usesOf = (key: string) => vaultUses().filter((u) => askerKey(u) === key);
const asksOf = (key: string) => vaultRequests().filter((r) => askerKey(r) === key);

/** How many requests of the agent that asked `of` wait: its uses of entries and its asks for new ones. */
export const pendingFrom = (of: Asker) => usesOf(askerKey(of)).length + asksOf(askerKey(of)).length;

/** What a Deny that did not get through says. Only a use with a countdown may still go ahead: one that waits for a
 *  yes never does by itself, and an ask for a new entry has nothing to run. */
export function denyLostLine(e: unknown, mayGoAhead: boolean): string {
    if (!isNoAnswer(e)) return t("vaultDeny.failed", { reason: reasonText(e) });
    return t(mayGoAhead ? "vaultDeny.noAnswer" : "vaultDeny.noAnswerYet");
}

/** Denies these uses and declines these asks for new entries. Silence is a yes for a use with a countdown, so one that
 *  did not arrive is reported: resolves to its failure, a use with a countdown first, or to nothing when all did. One
 *  already answered elsewhere is not one. */
export async function denyAsks(
    uses: readonly { id: string; goes_ahead?: boolean }[],
    requests: readonly { id: string }[]
): Promise<{ reason: unknown; mayGoAhead: boolean } | undefined> {
    // Read before the answers: srv's list drops what it has answered.
    const counting = uses.map((u) => !!u.goes_ahead);
    // Each has a limit: the host waits longer for srv than a countdown lasts.
    const outcomes = await Promise.allSettled([
        ...uses.map((u) => answeredInTime(answerUse(u.id, "deny"))),
        ...requests.map((r) => answeredInTime(declineRequest(r.id))),
    ]);
    const lost = outcomes.flatMap((o, i) =>
        o.status === "rejected" && !/no longer waiting/i.test(errorText(o.reason))
            ? [{ reason: o.reason as unknown, mayGoAhead: !!counting[i] }]
            : []
    );
    return lost.find((l) => l.mayGoAhead) ?? lost[0];
}

/** Denies every use `agent` waits on and declines every entry it asked for
 *  (docs/specs/SPEC_VAULT_REQUESTS_AS_CARDS_IN_THE_AGENT_PANE_2026_11_01.md §7). */
export async function denyAllFrom(of: Asker): Promise<void> {
    const lost = await denyAsks(usesOf(askerKey(of)), asksOf(askerKey(of)));
    if (!lost) return;
    const why = isNoAnswer(lost.reason) ? denyLostLine(lost.reason, lost.mayGoAhead) : t("vaultDeny.again", { reason: reasonText(lost.reason) });
    sayActionFailed(t("vaultDeny.failedTitle"), why);
}

/** An entry's history, newest first. */
export const loadHistory = (id: string) => call<{ history: VaultActivity[] }>("history", { id, limit: 500 }).then((r) => r.history);
/** The picture a sign-in step left (a file name from its row's `shot:` reference), as base64 PNG: for this view only. */
export const loadAuditShot = (file: string) => call<{ png_base64: string }>("audit_shot", { file }).then((r) => r.png_base64);
/** Whether the activity record still holds together. */
export const loadChain = () => call<{ chain: VaultChain }>("history_check").then((r) => r.chain);
export const loadActivity = (limit = 200) => call<{ activity: VaultActivity[] }>("activity", { limit }).then((r) => r.activity);
/** An entry with standing permissions, from a read that needs no key (Warden's view). */
export interface GrantedEntry {
    id: string;
    label: string;
    kind: string;
    grants: string[];
}
export const loadGrants = () => call<{ granted: GrantedEntry[] }>("grants").then((r) => r.granted);
export const loadKept = () => call<{ kept: KeptSecret[] }>("kept").then((r) => r.kept);
