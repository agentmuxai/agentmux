// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Accounts agents can use without asking": the leases that hold now, in the Vault pane above the list: which agent, which
// login, on which sites, how long is left, how much of today's allowance is used, and Turn off
// (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §5.1). No section while no lease holds. Never a value.

import { For, Show, type JSX } from "solid-js";

import { Button, Pill } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createAsyncAction } from "./vault-action";
import { endLease, vaultLeases, type VaultLease } from "./vault-store";

const MINUTE_MS = 60_000;

/** How long is left, in the largest whole unit. */
export function timeLeft(expiresAt: number, now: number): string {
    const minutes = Math.max(0, Math.round((expiresAt - now) / MINUTE_MS));
    if (minutes >= 48 * 60) return t("vault.leases.daysLeft", { count: Math.round(minutes / (24 * 60)) });
    if (minutes >= 60) return t("vault.leases.hoursLeft", { count: Math.round(minutes / 60) });
    return t("vault.leases.minutesLeft", { count: Math.max(1, minutes) });
}

function LeaseRow(props: { lease: VaultLease }): JSX.Element {
    const l = () => props.lease;
    const off = createAsyncAction({ keepError: true });
    return (
        <li class="vault-leases__row" data-lease={l().id}>
            <div class="vault-leases__what">
                <span class="vault-leases__name">{l().label}</span>
                <Show when={l().test}>
                    <Pill>{t("vault.leases.test")}</Pill>
                </Show>
            </div>
            <div class="warden-manager-dim">
                {t("vault.leases.who", { agent: l().agent, sites: l().sites.join(", ") })} {timeLeft(l().expires_at, Date.now())}.{" "}
                {t("vault.leases.used", { used: l().used_today, cap: l().cap_per_day })}
            </div>
            <Button density="compact" busy={off.busy()} aria-label={t("vault.leases.offLabel", { label: l().label, agent: l().agent })} onClick={() => void off.run(() => endLease(l().id))}>
                {t("vault.leases.off")}
            </Button>
            <Show when={off.error()}>
                <div class="warden-manager-error" role="alert">
                    {off.error()}
                </div>
            </Show>
        </li>
    );
}

/** The list; nothing while no lease holds. */
export function VaultLeases(): JSX.Element {
    return (
        <Show when={vaultLeases().length > 0}>
            <section class="vault-manage vault-leases" aria-label={t("vault.leases.title")} data-section="leases">
                <h4 class="vault-manage-title">{t("vault.leases.title")}</h4>
                <p class="warden-manager-dim">{t("vault.leases.about")}</p>
                <ul class="vault-leases__list">
                    <For each={vaultLeases()}>{(l) => <LeaseRow lease={l} />}</For>
                </ul>
            </section>
        </Show>
    );
}
