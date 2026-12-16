// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The status pills on an entry's row: what needs a look, in a fixed order, two on the row and the rest as "+N" with their
// words in its tooltip (docs/specs/SPEC_VAULT_PANE_READABILITY_COLOUR_ESSENTIALS_AND_INSTANT_DETAILS_2026_12_05.md §4.1).
// Every status is an icon and a word: the colour only repeats it. The pill's text stays the main text colour, as the kit's
// Pill has it (pill-colors.test.ts measures every theme).

import { For, Show, type JSX } from "solid-js";

import { Pill, type PillTone } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import type { AgentChange } from "@/types/rpc/AgentChange";
import type { VaultEntryInfo } from "@/types/rpc/VaultEntryInfo";
import { markOf, proposalWaiting } from "./vault-changes";
import { EXPIRING_SOON_DAYS, expiryOf } from "./vault-format";
import { isLinked } from "./vault-linked";
import { sourceCheck } from "./vault-source";
import { vaultChanges } from "./vault-store";

/** How many pills the row shows; the rest are "+N". */
export const PILLS_SHOWN = 2;
/** An entry never used is called unused once it is this old, and one last used is once it was this long ago. */
export const UNUSED_NEVER_DAYS = 30;
export const UNUSED_SINCE_DAYS = 90;
const DAY_MS = 86_400_000;

export interface StatusPill {
    key: string;
    tone: PillTone;
    icon: string;
    text: string;
    /** What the pill adds to its words, for a tooltip. */
    title?: string;
}

/** The expiry as a pill: expired, within the warning 14 days, or within the 30 of the Expiring soon filter. */
export function expiryPill(expires: string | undefined, now = new Date()): StatusPill | null {
    const x = expiryOf(expires, now);
    if (!x || x.days > EXPIRING_SOON_DAYS) return null;
    if (x.days < 0) return { key: "expired", tone: "error", icon: "circle-exclamation", text: t("vault.status.expired"), title: x.text };
    const text = x.days === 0 ? t("vault.status.expiresToday") : x.days === 1 ? t("vault.status.expiresTomorrow") : t("vault.status.expiresIn", { count: x.days });
    return { key: x.warn ? "expiring" : "expiring-soon", tone: x.warn ? "warn" : "neutral", icon: "hourglass-half", text, title: expires };
}

/** Never used and made a while ago, or not used for a long while. */
export function unusedPill(e: Pick<VaultEntryInfo, "created_at" | "last_used_at">, now = Date.now()): StatusPill | null {
    if (e.last_used_at > 0) {
        return now - e.last_used_at > UNUSED_SINCE_DAYS * DAY_MS ? { key: "unused", tone: "neutral", icon: "clock", text: t("vault.status.unused"), title: t("vault.status.unusedSince", { days: UNUSED_SINCE_DAYS }) } : null;
    }
    return e.created_at > 0 && now - e.created_at > UNUSED_NEVER_DAYS * DAY_MS ? { key: "unused", tone: "neutral", icon: "clock", text: t("vault.status.unused"), title: t("vault.status.unusedNever", { days: UNUSED_NEVER_DAYS }) } : null;
}

/** The pills an entry's row has, in the spec's order: a proposal waiting, expired, expiring, new or changed by an agent, a
 *  machine copy that differs, unused, Default. A linked entry's own badges (vault-linked.tsx) stay beside them. */
export function statusPills(e: VaultEntryInfo, changes: AgentChange[] = vaultChanges(), now = Date.now()): StatusPill[] {
    const out: StatusPill[] = [];
    if (proposalWaiting(e.id, changes)) out.push({ key: "proposal", tone: "warn", icon: "triangle-exclamation", text: t("vault.changes.proposalWaiting") });
    const expiry = expiryPill(e.fields.expires, new Date(now));
    if (expiry) out.push(expiry);
    const mark = markOf(e.id, changes);
    if (mark) out.push({ key: "agent", tone: "accent", icon: "robot", text: mark });
    if (!isLinked(e.fields) && sourceCheck(e, now)?.state === "different") out.push({ key: "copy-differs", tone: "warn", icon: "triangle-exclamation", text: t("vault.status.copyDiffers") });
    const unused = unusedPill(e, now);
    if (unused) out.push(unused);
    if (e.kind === "card" && e.fields.default === "yes") out.push({ key: "default", tone: "neutral", icon: "star", text: t("vault.entries.default") });
    return out;
}

/** The pills on a row: two, and "+N" for the others. */
export function StatusPills(props: { entry: VaultEntryInfo }): JSX.Element {
    const all = () => statusPills(props.entry);
    const shown = () => all().slice(0, PILLS_SHOWN);
    const rest = () => all().slice(PILLS_SHOWN);
    return (
        <Show when={all().length > 0}>
            <span class="vault-status-pills">
                <For each={shown()}>
                    {(p) => (
                        <Pill tone={p.tone} icon={p.icon} title={p.title} class={`vault-status-pill vault-status-pill--${p.key}`}>
                            {p.text}
                        </Pill>
                    )}
                </For>
                <Show when={rest().length > 0}>
                    <Pill class="vault-status-pill vault-status-pill--more" title={rest().map((p) => p.text).join(", ")}>
                        {t("vault.status.more", { count: rest().length })}
                        <span class="vault-sr-only">{`: ${rest().map((p) => p.text).join(", ")}`}</span>
                    </Pill>
                </Show>
            </span>
        </Show>
    );
}

/** A login that holds a one-time code key says so, so the person sees which sign-ins can make codes (Show code, an agent's code
 *  step). Not a status that needs a look: it sits beside the pills and does not count against their two. */
export function CodeMark(props: { entry: VaultEntryInfo }): JSX.Element {
    return (
        <Show when={props.entry.kind === "login" && props.entry.parts_set.includes("totp")}>
            <Pill tone="neutral" icon="key" title={t("vault.status.codeTip")} class="vault-status-pill vault-status-pill--code">
                {t("vault.status.code")}
            </Pill>
        </Show>
    );
}
