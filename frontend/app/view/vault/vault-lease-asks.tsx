// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The person's card for a real account's lease, in the Vault pane above the list of leases: an agent asked to sign in with a
// login without being asked each time. The person allows it with limits they may shorten, or declines. A panel in the
// pane, not a modal (docs/specs/SPEC_AGENT_SIGN_IN_AUTONOMY_2026_12_12.md §5.1). Never a value.

import { createMemo, createSignal, For, onCleanup, Show, type JSX } from "solid-js";

import { ConfirmPanel, Field, NumberInput } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { createAsyncAction } from "./vault-action";
import { allowLease, declineLease, vaultLeaseAsks, type VaultLeaseAsk } from "./vault-store";

/** A request waits this long for the person (srv's own keep time); after it the agent asks again. */
const KEEP_MS = 15 * 60_000;
const TICK_MS = 30_000;
const MAX_HOURS = 7 * 24;
const MAX_CAP = 200;

function LeaseAsk(props: { ask: VaultLeaseAsk }): JSX.Element {
    const a = () => props.ask;
    const [hours, setHours] = createSignal(props.ask.hours);
    const [cap, setCap] = createSignal(props.ask.cap);
    const action = createAsyncAction();
    return (
        <div class="vault-lease-ask" data-lease-ask={a().id}>
            <ConfirmPanel
                title={t("vault.leaseAsk.title", { agent: a().agent, label: a().label })}
                confirmLabel={t("vault.leaseAsk.allow")}
                cancelLabel={t("vault.leaseAsk.decline")}
                onConfirm={async () => {
                    await action.run(() => allowLease(a().id, hours(), cap()));
                }}
                onCancel={() => action.run(() => declineLease(a().id))}
            >
                <p>{t("vault.leaseAsk.what", { agent: a().agent, sites: a().sites.join(", ") })}</p>
                <p class="warden-manager-dim">{t("vault.leaseAsk.says", { agent: a().agent, reason: a().reason })}</p>
                <div class="vault-lease-ask__limits">
                    <Field label={t("vault.leaseAsk.hours")} description={t("vault.leaseAsk.hoursAbout")} layout="compact">
                        <NumberInput value={hours()} min={1} max={MAX_HOURS} step={1} parse="int" onChange={setHours} />
                    </Field>
                    <Field label={t("vault.leaseAsk.cap")} description={t("vault.leaseAsk.capAbout")} layout="compact">
                        <NumberInput value={cap()} min={1} max={MAX_CAP} step={1} parse="int" onChange={setCap} />
                    </Field>
                </div>
                <p class="warden-manager-dim">{t("vault.leaseAsk.cannot")}</p>
                <Show when={action.error()}>
                    {(message) => (
                        <div class="warden-manager-error" role="alert">
                            ⚠ {message()}
                        </div>
                    )}
                </Show>
            </ConfirmPanel>
        </div>
    );
}

/** The cards that wait; nothing while no agent has asked. */
export function VaultLeaseAsks(): JSX.Element {
    // A request that lapsed leaves the pane by itself: the agent asks again.
    const [now, setNow] = createSignal(Date.now());
    const timer = setInterval(() => setNow(Date.now()), TICK_MS);
    onCleanup(() => clearInterval(timer));
    // Each request keeps the one object it first arrived as: a refresh that brings the same request again must not rebuild its card,
    // which would put the limits the person typed back to the defaults and move focus.
    const seen = new Map<string, VaultLeaseAsk>();
    const waiting = createMemo(() => {
        const live = vaultLeaseAsks().filter((a) => a.asked_at + KEEP_MS > now());
        const ids = new Set(live.map((a) => a.id));
        for (const id of [...seen.keys()]) if (!ids.has(id)) seen.delete(id);
        return live.map((a) => {
            const first = seen.get(a.id);
            if (first) return first;
            seen.set(a.id, a);
            return a;
        });
    });
    return (
        <Show when={waiting().length > 0}>
            <section class="vault-manage vault-lease-asks" data-section="lease-asks">
                <For each={waiting()}>{(a) => <LeaseAsk ask={a} />}</For>
            </section>
        </Show>
    );
}
