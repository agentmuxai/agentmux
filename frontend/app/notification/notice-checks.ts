// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Notices (docs/specs/SPEC_NOTIFICATIONS_STATUS_BAR_ITEM_2026_12_17.md §6): a thing that is true now, that the person should look
 * at, and that no other status item or panel already keeps live. A check asks for its facts and returns a finding, or nothing
 * when there is nothing to say; the notice is the finding less what the person has already handled:
 *
 * - a subject (an entry id, say) that was dismissed is never raised again, and one that was not there when it was dismissed raises
 *   a notice that counts only the new ones;
 * - a snooze hides the notice for a day, a week or until the next version of the app;
 * - a notice whose check no longer finds it is gone.
 *
 * Nothing here opens anything or takes focus. A finding carries ids, counts and plain words, never a value.
 */
import { t } from "@/app/i18n/i18n";
import type { NoticeStateRow } from "@/types/rpc/NoticeStateRow";
import { srvOnWindows } from "@/app/store/srv-info";
import type { MuseSandboxState } from "@/app/view/agent/defaults/muse-sandbox-state";
import type { DurableAction } from "./durable-action";

export type SnoozeChoice = "1d" | "1w" | "version";

export type Finding = {
    /** The kind of notice, `vault-review`: what srv keeps the person's choices under. */
    key: string;
    /** What it is about, as ids: dismissing records these, and only a subject not in the record makes the notice new. */
    subjects: string[];
    severity: "info" | "warning";
    titleKey: string;
    messageKey: string;
    /** `count` is set to the number of subjects still to look at. */
    params: Record<string, string | number>;
    action: DurableAction;
    snooze: SnoozeChoice[];
    /** The second line as parts, each the subjects it counts: it is worded again from the subjects still to look at, so a dismissed one is not reported. */
    breakdown?: { key: string; subjects: string[] }[];
};

/** A finding as the person sees it now: the subjects that are not dismissed, and which of them they have not been told about. */
export type Notice = Finding & { visible: string[]; fresh: string[] };

type Check = { id: string; run: () => Promise<Finding | null> };

const DAY_MS = 24 * 60 * 60 * 1000;

/** What srv is told for a snooze choice: a time, or the version the app is now. */
export function snoozeArgs(choice: SnoozeChoice, now: number, version: string): { until_ms?: number; version?: string } {
    if (choice === "1d") return { until_ms: now + DAY_MS };
    if (choice === "1w") return { until_ms: now + 7 * DAY_MS };
    return { version };
}

function snoozed(state: NoticeStateRow | undefined, now: number, version: string): boolean {
    if (!state) return false;
    return state.snooze_until_ms > now || (state.snooze_version !== "" && state.snooze_version === version);
}

/** The notices the person should see: each finding less its dismissed subjects, and none that is snoozed or has nothing left. */
export function visibleNotices(findings: readonly Finding[], states: readonly NoticeStateRow[], now: number, version: string): Notice[] {
    const out: Notice[] = [];
    for (const f of findings) {
        const state = states.find((s) => s.key === f.key);
        if (snoozed(state, now, version)) continue;
        const dismissed = new Set(state?.dismissed ?? []);
        const told = new Set(state?.told ?? []);
        const visible = [...new Set(f.subjects)].filter((s) => !dismissed.has(s));
        if (visible.length === 0) continue;
        const shown = new Set(visible);
        const parts = f.breakdown?.flatMap((p) => {
            const count = new Set(p.subjects.filter((x) => shown.has(x))).size;
            return count > 0 ? [t(p.key, { count })] : [];
        });
        const params = { ...f.params, ...(parts ? { parts: parts.join(", ") } : {}), count: visible.length };
        out.push({ ...f, params, visible, fresh: visible.filter((s) => !told.has(s)) });
    }
    return out;
}

// ---- The Vault review ------------------------------------------------------------------------------------------------

type Group = { count: number; entries: { id: string; label: string }[] };

/** What the Vault's `review` op answers (the entry rows read with no key; ids and labels, never a value). */
export type VaultReview = {
    expired: Group;
    refused: Group;
    no_site: Group;
    unused: Group;
    never_used: Group;
    proposals: Group;
    duplicates: { count: number; groups: { id: string; label: string }[][] };
    agent_changes: { count: number; seqs: number[] };
};

/** The subjects each part of the breakdown counts, in the order the second line words them. */
function reviewParts(r: VaultReview): { key: string; subjects: string[] }[] {
    const ids = (g: Group | undefined) => (g?.entries ?? []).map((e) => e.id);
    return [
        { key: "notices.vaultReview.part.expired", subjects: ids(r.expired) },
        { key: "notices.vaultReview.part.refused", subjects: ids(r.refused) },
        { key: "notices.vaultReview.part.noSite", subjects: ids(r.no_site) },
        { key: "notices.vaultReview.part.duplicates", subjects: (r.duplicates?.groups ?? []).flat().map((e) => e.id) },
        { key: "notices.vaultReview.part.unused", subjects: ids(r.unused) },
        { key: "notices.vaultReview.part.neverUsed", subjects: ids(r.never_used) },
        { key: "notices.vaultReview.part.proposals", subjects: ids(r.proposals).map((id) => `proposal:${id}`) },
        { key: "notices.vaultReview.part.agentChanges", subjects: (r.agent_changes?.seqs ?? []).map((seq) => `change:${seq}`) },
    ];
}

/** The entry ids a review names, and the ids of its proposals and changes, once each. */
export function reviewSubjects(r: VaultReview): string[] {
    const ids = new Set<string>();
    for (const g of [r.expired, r.refused, r.no_site, r.unused, r.never_used]) for (const e of g?.entries ?? []) ids.add(e.id);
    for (const grp of r.duplicates?.groups ?? []) for (const e of grp) ids.add(e.id);
    for (const e of r.proposals?.entries ?? []) ids.add(`proposal:${e.id}`);
    for (const seq of r.agent_changes?.seqs ?? []) ids.add(`change:${seq}`);
    return [...ids];
}

/** The one notice the Vault's review makes: "Vault: 7 entries to review", with the breakdown as its second line. */
export function vaultReviewFinding(r: VaultReview): Finding | null {
    const subjects = reviewSubjects(r);
    if (subjects.length === 0) return null;
    return {
        key: "vault-review",
        subjects,
        severity: "info",
        titleKey: "notices.vaultReview.title",
        messageKey: "notices.vaultReview.message",
        params: {},
        breakdown: reviewParts(r),
        action: { kind: "open-vault" },
        snooze: ["1d", "1w", "version"],
    };
}

async function vaultReviewCheck(): Promise<Finding | null> {
    const { loadReview } = await import("@/app/view/vault/vault-store");
    return vaultReviewFinding(await loadReview());
}

// ---- Muse Code's Windows sandbox setup -------------------------------------------------------------------------------

/**
 * The notice for a computer where Muse Code is installed and its sandbox setup was never done (a Muse agent made before the
 * setup was required): its shell cannot run commands. Only the check's own "setup_required" raises it, so a computer whose
 * answer cannot be read, or that is set up, has none; it clears by itself once the setup is done.
 */
export function museSandboxFinding(state: MuseSandboxState): Finding | null {
    if (state !== "setup_required") return null;
    return {
        key: "muse-sandbox-setup",
        subjects: ["muse-sandbox"],
        severity: "warning",
        titleKey: "notices.museSandbox.title",
        messageKey: "notices.museSandbox.message",
        params: {},
        action: { kind: "open-connectors", section: "accounts" },
        snooze: ["1d", "1w"],
    };
}

async function museSandboxCheck(): Promise<Finding | null> {
    if (!srvOnWindows()) return null;
    const { readMuseSandboxState } = await import("@/app/view/agent/defaults/muse-sandbox-state");
    return museSandboxFinding(await readMuseSandboxState());
}

// ---- The AgentMux Cloud sign-in is about to end ----------------------------------------------------------------------

export const CLOUD_SIGN_IN_NOTICE = "cloud-sign-in-ending";
/** The last day's warning has a key of its own, so a snooze of the earlier notice does not hold it back. */
export const CLOUD_SIGN_IN_LAST_DAY_NOTICE = "cloud-sign-in-last-day";
/** How long before the sign-in ends the notice appears. */
const CLOUD_SIGN_IN_AHEAD_MS = 3 * DAY_MS;

/**
 * The notice for a Cloud sign-in that ends within three days. On the last day it is another notice, so a person who
 * snoozed or dismissed the first one is told once more, and it can't be snoozed past the end. One that already ended has
 * its own "sign in" state elsewhere.
 */
export function cloudSignInFinding(
    status: { connected: boolean; needsReauth?: boolean; signInEndsAt?: number } | null | undefined,
    now: number
): Finding | null {
    if (!status?.connected || status.needsReauth || !status.signInEndsAt) return null;
    const ends = status.signInEndsAt * 1000;
    const left = ends - now;
    if (left <= 0 || left > CLOUD_SIGN_IN_AHEAD_MS) return null;
    const lastDay = left <= DAY_MS;
    const date = new Date(ends).toLocaleString(undefined, { weekday: "long", month: "short", day: "numeric", hour: "numeric", minute: "2-digit" });
    return {
        key: lastDay ? CLOUD_SIGN_IN_LAST_DAY_NOTICE : CLOUD_SIGN_IN_NOTICE,
        subjects: [`${lastDay ? "last-day" : "ending"}:${status.signInEndsAt}`],
        severity: lastDay ? "warning" : "info",
        titleKey: "notices.cloudSignIn.title",
        messageKey: "notices.cloudSignIn.message",
        params: { date },
        action: { kind: "cloud-sign-in" },
        snooze: lastDay ? [] : ["1d"],
    };
}

async function cloudSignInCheck(): Promise<Finding | null> {
    const [{ RpcApi }, { TabRpcClient }] = await Promise.all([import("@/app/store/rpc-api"), import("@/app/store/rpc-util")]);
    return cloudSignInFinding(await RpcApi.MuxBusStatusCommand(TabRpcClient), Date.now());
}

/** Every check, in the order the notices show. */
const CHECKS: readonly Check[] = [
    { id: CLOUD_SIGN_IN_NOTICE, run: cloudSignInCheck },
    { id: "vault-review", run: vaultReviewCheck },
    { id: "muse-sandbox-setup", run: museSandboxCheck },
];

/** Run the checks. One that fails (the Vault is not there, srv is away) says nothing; the others still run. */
export async function runChecks(checks: readonly Check[] = CHECKS): Promise<Finding[]> {
    const found = await Promise.all(checks.map((c) => c.run().catch(() => null)));
    return found.filter((f): f is Finding => f !== null);
}
