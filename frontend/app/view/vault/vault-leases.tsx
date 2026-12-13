// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// "Accounts agents can use without asking": the leases that hold now, in the Vault pane above the list: which agent, which
// login, on which sites, how long is left, how much of today's allowance is used, and Turn off
// (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §5.1). No section while no lease holds. Never a value.

import { createSignal, For, onCleanup, Show, type JSX } from "solid-js";

import { Button, Pill } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createAsyncAction } from "./vault-action";
import { endLease, vaultLeases, type VaultLease } from "./vault-store";

const MINUTE_MS = 60_000;
/** How often the time left, and what has run out, are looked at again while the pane stays open. */
const TICK_MS = 30_000;

/** How long is left, in the largest whole unit. */
export function timeLeft(expiresAt: number, now: number): string {
    const minutes = Math.max(0, Math.round((expiresAt - now) / MINUTE_MS));
    if (minutes >= 48 * 60) return t("vault.leases.daysLeft", { count: Math.round(minutes / (24 * 60)) });
    if (minutes >= 60) return t("vault.leases.hoursLeft", { count: Math.round(minutes / 60) });
    return t("vault.leases.minutesLeft", { count: Math.max(1, minutes) });
}

function LeaseRow(props: { lease: VaultLease; now: number }): JSX.Element {
    const l = () => props.lease;
    // The day's count is over when its day is: the pane need not be told.
    const used = () => (props.now < l().used_until ? l().used_today : 0);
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
                {t("vault.leases.who", { agent: l().agent, sites: l().sites.join(", ") })} {timeLeft(l().expires_at, props.now)}.{" "}
                {t("vault.leases.used", { used: used(), cap: l().cap_per_day })}
            </div>
            <Button density="compact" busy={off.busy()} aria-label={t("vault.leases.offLabel", { label: l().label, agent: l().agent })} onClick={() => off.run(() => endLease(l().id))}>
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
    // A lease that runs out while the pane stays open leaves the list, and the time left is kept current.
    const [now, setNow] = createSignal(Date.now());
    const timer = setInterval(() => setNow(Date.now()), TICK_MS);
    onCleanup(() => clearInterval(timer));
    const holding = () => vaultLeases().filter((l) => l.expires_at > now());
    return (
        <Show when={holding().length > 0}>
            <section class="vault-manage vault-leases" aria-label={t("vault.leases.title")} data-section="leases">
                <h4 class="vault-manage-title">{t("vault.leases.title")}</h4>
                <p class="warden-manager-dim">{t("vault.leases.about")}</p>
                <ul class="vault-leases__list">
                    <For each={holding()}>{(l) => <LeaseRow lease={l} now={now()} />}</For>
                </ul>
            </section>
        </Show>
    );
}
