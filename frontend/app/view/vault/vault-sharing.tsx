// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sharing a Vault with the person's other machines on this network
// (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.2 to 2.4): the switch in the Vault's own form, the line that says where a
// Vault that arrived came from, and the card that tells the person a Vault arrived and that agents here cannot use it yet. Every
// question is a panel inside the element that asked, never a window over the pane.

import { createSignal, For, Show, type JSX } from "solid-js";

import { Button, ConfirmPanel, Field, Notice, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { getSettingsKeyAtom } from "@/app/store/global";
import type { JoinAsk } from "@/types/rpc/JoinAsk";
import type { VaultInfo } from "@/types/rpc/VaultInfo";
import { createAsyncAction } from "./vault-action";
import { allowJoin, shareLan, stopSync, updateVault, vaultList } from "./vault-store";

/** The name a Vault arrived under on the other machine: "Work" for "Work (from maple-laptop)". */
export function arrivedName(name: string): string {
    const at = name.lastIndexOf(" (from ");
    return at > 0 ? name.slice(0, at) : name;
}

type Asking = "share" | "stopOwn" | "stop" | null;

/** The Vault `id` as the list has it now (the form holds the Vault it was opened on, which a change leaves behind). */
const live = (id: string): VaultInfo | undefined => vaultList().find((v) => v.id === id);

/** The question for the one thing the person is doing to a Vault's sharing, with the answer's effect in its body. */
function SharingQuestion(props: { vault: VaultInfo; asking: Exclude<Asking, null>; onDone: () => void }): JSX.Element {
    const { error, run } = createAsyncAction({ keepError: true });
    const name = () => props.vault.name;
    const text = () => {
        switch (props.asking) {
            case "share":
                return { title: t("vault.sharing.turnOnTitle", { name: name() }), body: t("vault.sharing.turnOnBody", { name: name() }), confirm: t("vault.sharing.turnOnConfirm") };
            case "stopOwn":
                return { title: t("vault.sharing.stopOwnTitle", { name: name() }), body: t("vault.sharing.stopOwnBody", { name: name() }), confirm: t("vault.sharing.stopOwnConfirm") };
            default:
                return { title: t("vault.sharing.stopTitle", { name: name() }), body: t("vault.sharing.stopBody", { name: name() }), confirm: t("vault.sharing.stopConfirm") };
        }
    };
    const confirm = async () => {
        await run(async () => {
            if (props.asking === "share") await shareLan(props.vault.id);
            else await stopSync(props.vault.id);
            props.onDone();
        });
    };
    return (
        <>
            <ConfirmPanel title={text().title} confirmLabel={text().confirm} cancelLabel={t("vault.sharing.cancel")} destructive={props.asking === "stop"} onConfirm={confirm} onCancel={props.onDone}>
                <p>{text().body}</p>
            </ConfirmPanel>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </>
    );
}

/** Whether the person has turned Vault sharing on in the settings (`network:vault_sync`): until then no Vault gets a switch. */
const sharingOn = () => getSettingsKeyAtom("network:vault_sync")() === true;

/** In a Vault's own form: whether it is shared with the person's other machines, and turning that on or off. Not shown while Vault
 *  sharing is off, except for a Vault that is already shared, which can still be stopped. */
export function VaultSharingSection(props: { vaultId: string }): JSX.Element {
    const [asking, setAsking] = createSignal<Asking>(null);
    const shown = () => {
        const v = live(props.vaultId);
        return v && (sharingOn() || v.sharing) ? v : undefined;
    };
    return (
        <Show when={shown()}>
            {(vault) => (
                <section class={vault().sharing?.role === "replica" ? "vault-sharing vault-sharing--replica" : "vault-sharing"} aria-label={t("vault.sharing.switch")}>
                    <Show
                        when={vault().sharing?.role === "replica"}
                        fallback={
                            <Field label={t("vault.sharing.switch")} layout="compact" description={vault().sharing ? t("vault.sharing.originLine") : t("vault.sharing.switchHelp")}>
                                <Switch checked={vault().sharing !== null} onChange={(on) => setAsking(on ? "share" : "stopOwn")} />
                            </Field>
                        }
                    >
                        <p class="warden-manager-dim">{t("vault.sharing.from", { machine: vault().sharing?.from ?? "" })}</p>
                        <p class="warden-manager-dim">{t("vault.sharing.fromAbout")}</p>
                        <Button density="compact" onClick={() => setAsking("stop")}>
                            {t("vault.sharing.stopButton")}
                        </Button>
                    </Show>
                    <Show when={asking()}>{(a) => <SharingQuestion vault={vault()} asking={a()} onDone={() => setAsking(null)} />}</Show>
                </section>
            )}
        </Show>
    );
}

/** One Vault that arrived from another machine and that agents here cannot use yet. */
function ArrivalCard(props: { vault: VaultInfo }): JSX.Element {
    const [stopping, setStopping] = createSignal(false);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const allow = () => run(() => updateVault(props.vault.id, props.vault.name, { mode: "all" }));
    return (
        <>
            <Notice
                class="vault-arrival-card"
                title={t("vault.sharing.arrivedTitle", { name: arrivedName(props.vault.name), machine: props.vault.sharing?.from ?? "" })}
                actions={
                    <>
                        <Button density="compact" tone="accent" busy={busy()} onClick={() => allow()}>
                            {t("vault.sharing.allow")}
                        </Button>
                        <Button density="compact" disabled={busy()} onClick={() => setStopping(true)}>
                            {t("vault.sharing.stopButton")}
                        </Button>
                    </>
                }
            >
                {t("vault.sharing.arrivedBody")}
            </Notice>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
            <Show when={stopping()}>
                <SharingQuestion vault={props.vault} asking="stop" onDone={() => setStopping(false)} />
            </Show>
        </>
    );
}

/** A machine that asks to join a Vault that is shared: it is a machine of the person's (listed in the account, or paired) that has not been let in, so
 *  it waits for one yes on a machine that holds the Vault before it is given anything. "Not now" hides the ask here; it lapses by itself. */
function JoinCard(props: { vault: VaultInfo; ask: JoinAsk }): JSX.Element {
    const [hidden, setHidden] = createSignal(false);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const who = () => `${props.ask.name || t("vault.sharing.joinUnnamed")} (${props.ask.machine.slice(0, 8)})`;
    return (
        <Show when={!hidden()}>
            <Notice
                class="vault-arrival-card"
                title={t("vault.sharing.joinTitle", { machine: who(), name: arrivedName(props.vault.name) })}
                actions={
                    <>
                        <Button density="compact" tone="accent" busy={busy()} onClick={() => run(() => allowJoin(props.vault.id, props.ask.machine))}>
                            {t("vault.sharing.joinAllow")}
                        </Button>
                        <Button density="compact" disabled={busy()} onClick={() => setHidden(true)}>
                            {t("vault.sharing.joinNotNow")}
                        </Button>
                    </>
                }
            >
                {t("vault.sharing.joinBody", { name: arrivedName(props.vault.name) })}
            </Notice>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </Show>
    );
}

/** Under the Vaults row: a card for each machine that asks to join a Vault shared from here or from another machine of the person's. */
export function VaultJoinCards(): JSX.Element {
    const asks = () => vaultList().flatMap((v) => (v.sharing?.joins ?? []).map((ask) => ({ vault: v, ask })));
    return <For each={asks()}>{(a) => <JoinCard vault={a.vault} ask={a.ask} />}</For>;
}

/** Under the Vaults row: a card for each Vault that arrived from another machine and that no agent here may use yet. */
export function VaultArrivalCards(): JSX.Element {
    const arrived = () => vaultList().filter((v) => v.sharing?.role === "replica" && v.agents.mode === "none");
    return <For each={arrived()}>{(v) => <ArrivalCard vault={v} />}</For>;
}
