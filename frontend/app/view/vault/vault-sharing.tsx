// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Sharing a Vault with the person's other machines on this network
// (docs/specs/SPEC_VAULT_SYNC_WITH_CONSENT_2026_11_21.md 2.2 to 2.4): the switch in the Vault's own form, the line that says where a
// Vault that arrived came from, and the card that tells the person a Vault arrived and that agents here cannot use it yet. Every
// question is a panel inside the element that asked, never a window over the pane.

import { createResource, createSignal, For, onCleanup, Show, type JSX } from "solid-js";

import { Button, ConfirmPanel, Field, Notice, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { getSettingsKeyAtom } from "@/app/store/global";
import type { JoinAsk } from "@/types/rpc/JoinAsk";
import type { LetBackLine } from "@/types/rpc/LetBackLine";
import type { MachineLine } from "@/types/rpc/MachineLine";
import type { HistoryLine } from "@/types/rpc/HistoryLine";
import type { VaultInfo } from "@/types/rpc/VaultInfo";
import type { VaultSharing } from "@/types/rpc/VaultSharing";
import { createAsyncAction } from "./vault-action";
import { formatWhen } from "./vault-format";
import { VaultQuestion } from "./vault-question";
import { allowJoin, askRejoin, keepMachine, removeMachine, shareLan, stopPreview, stopSync, updateVault, vaultList, type MachineRemoved } from "./vault-store";

/** The name a Vault arrived under on the other machine: "Work" for "Work (from maple-laptop)". */
export function arrivedName(name: string): string {
    const at = name.lastIndexOf(" (from ");
    return at > 0 ? name.slice(0, at) : name;
}

type Asking = "share" | "stopOwn" | "stop" | null;

/** The Vault `id` as the list has it now (the form holds the Vault it was opened on, which a change leaves behind). */
const live = (id: string): VaultInfo | undefined => vaultList().find((v) => v.id === id);

/** A Vault also in AgentMux Cloud is only no longer synced over the network: nothing of it is deleted, and it is said so. */
const stopButtonText = (v: VaultInfo): string => t(v.sharing?.cloud ? "vault.sharing.stopCloudButton" : "vault.sharing.stopButton");

/** The question for the one thing the person is doing to a Vault's sharing, with the answer's effect in its body. */
function SharingQuestion(props: { vault: VaultInfo; asking: Exclude<Asking, null>; onDone: () => void }): JSX.Element {
    const { error, run } = createAsyncAction({ keepError: true });
    const name = () => props.vault.name;
    const cloudStop = () => props.asking !== "share" && !!props.vault.sharing?.cloud;
    // Asked when the question opens. One that can't be answered leaves the question without the count.
    const [preview] = createResource(
        () => (props.asking === "stop" && !cloudStop() ? props.vault.id : undefined),
        (id) => stopPreview(id).catch(() => undefined),
    );
    const text = () => {
        if (cloudStop()) return { title: t("vault.sharing.stopCloudTitle", { name: name() }), body: t("vault.sharing.stopCloudBody", { name: name() }), confirm: t("vault.sharing.stopConfirm") };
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
            <ConfirmPanel operatorOnly title={text().title} confirmLabel={text().confirm} cancelLabel={t("vault.sharing.cancel")} destructive={props.asking === "stop" && !cloudStop()} onConfirm={confirm} onCancel={props.onDone}>
                <p>{text().body}</p>
                <Show when={preview()}>{(p) => <p>{t("vault.sharing.stopStays", { stay: String(p().stay), count: p().entries })}</p>}</Show>
                <Show when={props.asking !== "share"}>
                    <p>{t("vault.sharing.stopNot", { name: name() })}</p>
                </Show>
            </ConfirmPanel>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </>
    );
}

/** What a machine is called in the list: its name (or that it has none) and the start of its id, which tells two of the same name apart. */
const machineName = (m: MachineLine): string => `${m.name || t("vault.sharing.machineUnnamed")} (${m.id.slice(0, 8)})`;

/** One machine of a shared Vault, with the question that comes before it is removed (a panel here, not a window). */
function MachineRow(props: { vault: VaultInfo; machine: MachineLine; onRemoved: (done: MachineRemoved) => void }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const vaultName = () => arrivedName(props.vault.name);
    const confirm = async () => {
        await run(async () => {
            const done = await removeMachine(props.vault.id, props.machine.id);
            setAsking(false);
            props.onRemoved({ ...done, machine: machineName(props.machine) });
        });
    };
    return (
        <li class="vault-machine">
            <div class="vault-machine-row">
                <span class="vault-machine-name">{props.machine.here ? t("vault.sharing.machineHere", { name: machineName(props.machine) }) : machineName(props.machine)}</span>
                <Show when={!props.machine.here}>
                    <Button density="compact" disabled={busy() || asking()} onClick={() => setAsking(true)}>
                        {t("vault.sharing.removeButton")}
                    </Button>
                </Show>
            </div>
            <Show when={asking()}>
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.sharing.removeTitle", { machine: machineName(props.machine), name: vaultName() })}
                    confirmLabel={t("vault.sharing.removeConfirm")}
                    cancelLabel={t("vault.sharing.cancel")}
                    destructive
                    onConfirm={confirm}
                    onCancel={() => setAsking(false)}
                >
                    <p>{t("vault.sharing.removeBody", { machine: machineName(props.machine), name: vaultName() })}</p>
                </ConfirmPanel>
            </Show>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </li>
    );
}

const SHOWN_HELD = 8;

/** After a machine was removed: what it could read, so the person can change what matters. */
function RemovedNotice(props: { vault: VaultInfo; done: MachineRemoved; onDone: () => void }): JSX.Element {
    const labels = () => props.done.held.slice(0, SHOWN_HELD).map((h) => h.label);
    const more = () => Math.max(0, props.done.held.length - SHOWN_HELD);
    return (
        <Notice
            class="vault-arrival-card"
            title={t("vault.sharing.removedTitle", { machine: props.done.machine, name: arrivedName(props.vault.name) })}
            actions={
                <Button density="compact" onClick={() => props.onDone()}>
                    {t("vault.sharing.removedDone")}
                </Button>
            }
        >
            {t("vault.sharing.removedBody", { count: props.done.held.length })}
            <Show when={labels().length > 0}>
                <ul class="vault-machine-held">
                    <For each={labels()}>{(label) => <li>{label}</li>}</For>
                </ul>
                <Show when={more() > 0}>
                    <p class="warden-manager-dim">{t("vault.sharing.removedMore", { count: String(more()) })}</p>
                </Show>
            </Show>
        </Notice>
    );
}

/** How often the line's "5 min ago" is counted again while it stays on screen. */
const COUNT_EVERY_MS = 30_000;

/** How this computer stands with the others, from the last rounds: in sync, behind, or the others not reached. */
function SyncLine(props: { sharing: VaultSharing }): JSX.Element {
    const [tick, setTick] = createSignal(0);
    const timer = setInterval(() => setTick((n) => n + 1), COUNT_EVERY_MS);
    onCleanup(() => clearInterval(timer));
    const ago = (at: number) => {
        tick();
        return formatWhen(at);
    };
    return (
        <Show when={props.sharing.sync}>
            {(line) => (
                <p class="vault-sync-line warden-manager-dim" data-state={line().state}>
                    <Show when={line().state === "in_sync"}>{t("vault.sharing.syncInSync", { when: ago(line().at) })}</Show>
                    <Show when={line().state === "behind"}>{t("vault.sharing.syncBehind", { count: line().behind })}</Show>
                    <Show when={line().state === "unsent"}>{t("vault.sharing.syncUnsent", { count: line().behind })}</Show>
                    <Show when={line().state === "unreachable"}>{t("vault.sharing.syncUnreachable", { when: ago(line().at) })}</Show>
                    <Show when={line().state === "no_agent"}>{t("vault.sharing.syncNoAgent")}</Show>
                    <Show when={line().state === "no_key"}>{t("vault.sharing.syncNoKey")}</Show>
                    <Show when={line().state === "clock"}>{t("vault.sharing.syncClock")}</Show>
                    <Show when={line().state === "refused"}>{t("vault.sharing.syncRefused")}</Show>
                    <Show when={line().state === "unreadable"}>{t("vault.sharing.syncUnreadable", { count: line().behind })}</Show>
                    <Show when={line().state === "stalled"}>{t("vault.sharing.syncStalled")}</Show>
                    <Show when={line().state === "waiting"}>{t("vault.sharing.syncWaiting", { count: line().behind })}</Show>
                    <Show when={line().state === "review"}>{t("vault.sharing.syncReview", { count: line().behind })}</Show>
                    <Show when={line().state === "paused"}>{t("vault.sharing.syncPaused")}</Show>
                    <Show when={line().state === "holding"}>{t("vault.sharing.syncHolding")}</Show>
                    <Show when={line().state === "not_reached"}>{t("vault.sharing.syncNotReached", { machine: line().machine || t("vault.sharing.machineUnnamed") })}</Show>
                    <Show when={line().state === "not_listed"}>{t("vault.sharing.syncNotListed", { machine: line().machine || t("vault.sharing.machineUnnamed") })}</Show>
                    <Show when={line().state === "peer_review"}>{t("vault.sharing.syncPeerReview", { machine: line().machine || t("vault.sharing.machineUnnamed") })}</Show>
                    <Show when={line().state === "new_key"}>
                        {t("vault.sharing.syncNewKey", { count: line().behind, machine: line().machine || t("vault.sharing.machineUnnamed") })}
                    </Show>
                    <Show when={line().state === "full"}>
                        {t("vault.sharing.syncFull", { machine: line().machine || t("vault.sharing.machineUnnamed") })}
                    </Show>
                    <Show when={line().state === "unshared" && !line().stuck_id}>
                        {t("vault.sharing.syncUnshared", { count: line().behind, machine: line().machine || t("vault.sharing.machineUnnamed") })}
                    </Show>
                </p>
            )}
        </Show>
    );
}

/** Removing a machine didn't go through and the computer that asked is gone, so nobody signs it again: the person removes it, or keeps
 *  it and shares what waited. One that is no member any more can only be removed. The question is a panel in the line. */
function StuckRemoval(props: { vault: VaultInfo; sharing: VaultSharing; onRemoved: (done: MachineRemoved) => void }): JSX.Element {
    const [asking, setAsking] = createSignal<"remove" | "keep" | null>(null);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const id = () => props.sharing.sync?.stuck_id;
    const machine = () => `${props.sharing.sync?.stuck_name || t("vault.sharing.machineUnnamed")} (${id()?.slice(0, 8)})`;
    const words = () => ({ machine: machine(), name: arrivedName(props.vault.name) });
    const remove = async () => {
        await run(async () => {
            const done = await removeMachine(props.vault.id, id()!);
            setAsking(null);
            props.onRemoved({ ...done, machine: machine() });
        });
    };
    const keep = async () => {
        await run(async () => {
            await keepMachine(props.vault.id, id()!);
            setAsking(null);
        });
    };
    return (
        <Show when={id()}>
            <p class="vault-sync-line warden-manager-dim" data-state="unshared">
                {props.sharing.sync?.stuck_gone ? t("vault.sharing.stuckGone", words()) : t("vault.sharing.stuck", words())}
            </p>
            <div class="vault-machine-row">
                <Button density="compact" disabled={busy() || asking() !== null} onClick={() => setAsking("remove")}>
                    {t("vault.sharing.stuckRemove", words())}
                </Button>
                <Show when={!props.sharing.sync?.stuck_gone}>
                    <Button density="compact" disabled={busy() || asking() !== null} onClick={() => setAsking("keep")}>
                        {t("vault.sharing.stuckKeep", words())}
                    </Button>
                </Show>
            </div>
            <Show when={asking() === "remove"}>
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.sharing.removeTitle", words())}
                    confirmLabel={t("vault.sharing.removeConfirm")}
                    cancelLabel={t("vault.sharing.cancel")}
                    destructive
                    onConfirm={remove}
                    onCancel={() => setAsking(null)}
                >
                    <p>{t("vault.sharing.removeBody", words())}</p>
                </ConfirmPanel>
            </Show>
            <Show when={asking() === "keep"}>
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.sharing.stuckKeepTitle", words())}
                    confirmLabel={t("vault.sharing.stuckKeepConfirm")}
                    cancelLabel={t("vault.sharing.cancel")}
                    onConfirm={keep}
                    onCancel={() => setAsking(null)}
                >
                    <p>{t("vault.sharing.stuckKeepBody", words())}</p>
                </ConfirmPanel>
            </Show>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </Show>
    );
}

/** A computer this one removed is in the Vault again, let in by another that had removed it too: said, with Remove beside it. */
function LetBackLines(props: { vault: VaultInfo; sharing: VaultSharing; onRemoved: (done: MachineRemoved) => void }): JSX.Element {
    return <For each={props.sharing.let_back ?? []}>{(line) => <LetBack vault={props.vault} line={line} onRemoved={props.onRemoved} />}</For>;
}

function LetBack(props: { vault: VaultInfo; line: LetBackLine; onRemoved: (done: MachineRemoved) => void }): JSX.Element {
    const [asking, setAsking] = createSignal(false);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const machine = () => machineName({ id: props.line.id, name: props.line.machine, here: false });
    const words = () => ({ machine: machine(), name: arrivedName(props.vault.name) });
    const remove = async () => {
        await run(async () => {
            const done = await removeMachine(props.vault.id, props.line.id);
            setAsking(false);
            props.onRemoved({ ...done, machine: machine() });
        });
    };
    return (
        <>
            <p class="vault-sync-line warden-manager-dim" data-state="let_back">
                {t("vault.sharing.letBack", { machine: machine(), by: props.line.by || t("vault.sharing.machineUnnamed") })}
            </p>
            <div class="vault-machine-row">
                <Button density="compact" disabled={busy() || asking()} onClick={() => setAsking(true)}>
                    {t("vault.sharing.stuckRemove", words())}
                </Button>
            </div>
            <Show when={asking()}>
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.sharing.removeTitle", words())}
                    confirmLabel={t("vault.sharing.removeConfirm")}
                    cancelLabel={t("vault.sharing.cancel")}
                    destructive
                    onConfirm={remove}
                    onCancel={() => setAsking(false)}
                >
                    <p>{t("vault.sharing.removeBody", words())}</p>
                </ConfirmPanel>
            </Show>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </>
    );
}

/** Which machines sent records this computer refused, and how many: a record for a place it already holds another record for. */
function RefusedLines(props: { vault: VaultInfo; sharing: VaultSharing }): JSX.Element {
    return (
        <For each={props.sharing.forks ?? []}>
            {(line) => (
                <p class="vault-sync-line warden-manager-dim" data-state="refused">
                    {t("vault.sharing.refused", { count: line.count, machine: line.machine || t("vault.sharing.machineUnnamed"), name: arrivedName(props.vault.name) })}
                </p>
            )}
        </For>
    );
}

/** A round found this computer restored from a backup and took back the changes of its own that it had lost: how many, and from whom. */
function RestoredLine(props: { vault: VaultInfo; sharing: VaultSharing }): JSX.Element {
    return (
        <Show when={props.sharing.restored}>
            {(restored) => (
                <p class="vault-sync-line warden-manager-dim" data-state="restored">
                    {t("vault.sharing.restoredBody", {
                        count: restored().count,
                        name: arrivedName(props.vault.name),
                        from: restored().by ? t("vault.sharing.restoredFrom", { machine: restored().by }) : "",
                    })}
                </p>
            )}
        </Show>
    );
}

/** This computer's changes to the Vault wait for records of its own that another computer still holds: how many, who shows them, and the way
 *  out, which is the removal from another computer that is already there. */
function HeldNotice(props: { vault: VaultInfo; sharing: VaultSharing }): JSX.Element {
    return (
        <Show when={props.sharing.held}>
            {(held) => (
                <Notice tone="warning" class="vault-arrival-card" title={t("vault.sharing.heldTitle", { name: arrivedName(props.vault.name) })}>
                    {t("vault.sharing.heldBody", { count: held().missing, name: arrivedName(props.vault.name) })}
                    <Show when={held().by}>{" " + t("vault.sharing.heldBy", { machine: held().by })}</Show>
                    <p>{t("vault.sharing.heldWayOut", { name: arrivedName(props.vault.name) })}</p>
                </Notice>
            )}
        </Show>
    );
}

const SHOWN_HISTORY = 10;

const historyText = (l: HistoryLine): string => {
    const machine = l.machine || t("vault.sharing.machineUnnamed");
    if (l.kind === "clock") return t("vault.sharing.historyClock", { machine, when: formatWhen(l.at) });
    if (l.kind === "clockHere") return t("vault.sharing.historyClockHere", { when: formatWhen(l.at) });
    if (l.kind === "kept") return t("vault.sharing.historyKept", { machine, when: formatWhen(l.at) });
    if (l.kind === "leftOut") return t("vault.sharing.historyLeftOut", { machine });
    if (l.kind === "letBack") return t("vault.sharing.historyLetBack", { machine, by: l.by || t("vault.sharing.machineUnnamed"), when: formatWhen(l.at) });
    return l.kind === "removed" ? t("vault.sharing.historyRemoved", { machine, by: l.by || t("vault.sharing.machineUnnamed") }) : t("vault.sharing.historyJoined", { machine, when: formatWhen(l.at) });
};

/** Which machines joined, which were removed and whose changes were refused for their date. */
function MachineHistory(props: { vault: VaultInfo; lines: HistoryLine[] }): JSX.Element {
    return (
        <Show when={props.lines.length > 0}>
            <p class="warden-manager-dim">{t("vault.sharing.history", { name: arrivedName(props.vault.name) })}</p>
            <ul class="vault-machine-history">
                <For each={props.lines.slice(-SHOWN_HISTORY)}>{(l) => <li data-kind={l.kind}>{historyText(l)}</li>}</For>
            </ul>
        </Show>
    );
}

/** What a machine that was removed from a shared Vault reads, and what it can do: ask to join again, which a person on a machine that is in it allows. */
function RemovedLine(props: { vault: VaultInfo; sharing: VaultSharing }): JSX.Element {
    const { busy, error, run } = createAsyncAction({ keepError: true });
    return (
        <>
            <p class="warden-manager-dim">{t("vault.sharing.removedHere", { name: arrivedName(props.vault.name) })}</p>
            <Show
                when={props.sharing.rejoining}
                fallback={
                    <Button class="vault-rejoin-button" density="compact" busy={busy()} onClick={() => run(() => askRejoin(props.vault.id))}>
                        {t("vault.sharing.rejoinButton")}
                    </Button>
                }
            >
                <p class="warden-manager-dim">{t("vault.sharing.rejoinAsked", { name: arrivedName(props.vault.name) })}</p>
                <Show when={props.sharing.sync?.state === "rejoin_short"}>
                    <p class="warden-manager-error" role="alert">
                        {t("vault.sharing.rejoinShort")}
                    </p>
                </Show>
            </Show>
            <Show when={error()}>
                <div class="warden-manager-error" role="alert">
                    {error()}
                </div>
            </Show>
        </>
    );
}

/** In a shared Vault's form: the machines in it, each with Remove (never this machine: that is Stop syncing), what the last removal let
 *  that machine read, and the line a machine that was removed reads. */
function VaultMachines(props: { vault: VaultInfo }): JSX.Element {
    const [done, setDone] = createSignal<MachineRemoved | null>(null);
    return (
        <Show when={props.vault.sharing}>
            {(sharing) => (
                <div class="vault-machines">
                    <Show when={sharing().removed}>
                        <RemovedLine vault={props.vault} sharing={sharing()} />
                    </Show>
                    <Show when={!sharing().removed}>
                        <SyncLine sharing={sharing()} />
                        <StuckRemoval vault={props.vault} sharing={sharing()} onRemoved={setDone} />
                        <VaultQuestion vault={props.vault} sharing={sharing()} />
                        <LetBackLines vault={props.vault} sharing={sharing()} onRemoved={setDone} />
                        <RefusedLines vault={props.vault} sharing={sharing()} />
                        <HeldNotice vault={props.vault} sharing={sharing()} />
                        <RestoredLine vault={props.vault} sharing={sharing()} />
                    </Show>
                    <Show when={!sharing().removed && sharing().machines.length > 1}>
                        <p class="warden-manager-dim">{t("vault.sharing.machines", { name: arrivedName(props.vault.name) })}</p>
                        <ul class="vault-machine-list">
                            <For each={sharing().machines}>{(m) => <MachineRow vault={props.vault} machine={m} onRemoved={setDone} />}</For>
                        </ul>
                    </Show>
                    <Show when={done()}>{(d) => <RemovedNotice vault={props.vault} done={d()} onDone={() => setDone(null)} />}</Show>
                    <MachineHistory vault={props.vault} lines={sharing().history ?? []} />
                </div>
            )}
        </Show>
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
                            <Field label={t("vault.sharing.switch")} layout="inline" description={vault().sharing ? t("vault.sharing.originLine") : t("vault.sharing.switchHelp")}>
                                <Switch checked={vault().sharing !== null} onChange={(on) => setAsking(on ? "share" : "stopOwn")} />
                            </Field>
                        }
                    >
                        <p class="warden-manager-dim">{t("vault.sharing.from", { machine: vault().sharing?.from ?? "" })}</p>
                        <p class="warden-manager-dim">{t("vault.sharing.fromAbout")}</p>
                        <Button density="compact" onClick={() => setAsking("stop")}>
                            {stopButtonText(vault())}
                        </Button>
                    </Show>
                    <VaultMachines vault={vault()} />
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
            <div data-operator-only="" data-operator-item="">
                <Notice
                    class="vault-arrival-card"
                    title={t("vault.sharing.arrivedTitle", { name: arrivedName(props.vault.name), machine: props.vault.sharing?.from ?? "" })}
                    actions={
                        <>
                            <Button density="compact" tone="accent" busy={busy()} onClick={() => allow()}>
                                {t("vault.sharing.allow")}
                            </Button>
                            <Button density="compact" disabled={busy()} onClick={() => setStopping(true)}>
                                {stopButtonText(props.vault)}
                            </Button>
                        </>
                    }
                >
                    {t("vault.sharing.arrivedBody")}
                </Notice>
            </div>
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
 *  it waits for one yes on a machine that holds the Vault before it is given anything. "Not now" hides the ask here; it lapses by itself.
 *  One that was let in by a change that didn't go through can also be refused for good ("Don't allow"), which takes it out of the Vault. */
function JoinCard(props: { vault: VaultInfo; ask: JoinAsk; onRefused: (done: MachineRemoved) => void }): JSX.Element {
    const [hidden, setHidden] = createSignal(false);
    const [refusing, setRefusing] = createSignal(false);
    const { busy, error, run } = createAsyncAction({ keepError: true });
    const who = () => `${props.ask.name || t("vault.sharing.joinUnnamed")} (${props.ask.machine.slice(0, 8)})`;
    const words = () => ({ machine: who(), name: arrivedName(props.vault.name) });
    const refuse = async () => {
        // Read before the call: the list is read again when it answers, and this card goes with the ask.
        const machine = who();
        const onRefused = props.onRefused;
        await run(async () => {
            const done = await removeMachine(props.vault.id, props.ask.machine);
            setRefusing(false);
            onRefused({ ...done, machine });
        });
    };
    return (
        <Show when={!hidden()}>
            <div data-operator-only="" data-operator-item="">
                <Notice
                    class="vault-arrival-card"
                    title={t("vault.sharing.joinTitle", { machine: who(), name: arrivedName(props.vault.name) })}
                    actions={
                        <>
                            <Button density="compact" tone="accent" busy={busy()} disabled={refusing()} onClick={() => run(() => allowJoin(props.vault.id, props.ask.machine))}>
                                {t("vault.sharing.joinAllow")}
                            </Button>
                            <Show when={props.ask.left_out}>
                                <Button density="compact" disabled={busy() || refusing()} onClick={() => setRefusing(true)}>
                                    {t("vault.sharing.joinDeny")}
                                </Button>
                            </Show>
                            <Button density="compact" disabled={busy() || refusing()} onClick={() => setHidden(true)}>
                                {t("vault.sharing.joinNotNow")}
                            </Button>
                        </>
                    }
                >
                    {t("vault.sharing.joinBody", { name: arrivedName(props.vault.name) })}
                </Notice>
            </div>
            <Show when={refusing()}>
                <ConfirmPanel
                    operatorOnly
                    title={t("vault.sharing.joinDenyTitle", words())}
                    confirmLabel={t("vault.sharing.joinDeny")}
                    cancelLabel={t("vault.sharing.cancel")}
                    destructive
                    onConfirm={refuse}
                    onCancel={() => setRefusing(false)}
                >
                    <p>{t("vault.sharing.joinDenyBody", words())}</p>
                </ConfirmPanel>
            </Show>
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
    // Kept here, not in the card: the card goes with the ask, and what the refused machine could read is still to be said.
    const [refused, setRefused] = createSignal<{ vault: VaultInfo; done: MachineRemoved } | null>(null);
    return (
        <>
            <For each={asks()}>{(a) => <JoinCard vault={a.vault} ask={a.ask} onRefused={(done) => setRefused({ vault: a.vault, done })} />}</For>
            <Show when={refused()}>{(r) => <RemovedNotice vault={r().vault} done={r().done} onDone={() => setRefused(null)} />}</Show>
        </>
    );
}

/** Under the Vaults row: a card for each Vault that arrived from another machine and that no agent here may use yet. */
export function VaultArrivalCards(): JSX.Element {
    const arrived = () => vaultList().filter((v) => v.sharing?.role === "replica" && v.agents.mode === "none");
    return <For each={arrived()}>{(v) => <ArrivalCard vault={v} />}</For>;
}
