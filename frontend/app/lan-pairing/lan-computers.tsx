// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// What each of my other computers may do here
// (docs/specs/SPEC_ONE_LAN_PAIRING_WITH_A_FEATURE_LIST_2026_12_26.md sections 6 and 8). A computer's row opens a panel
// inside the row, never a modal. The person's ticks are the only thing sent: srv decides what each one allows. Drive
// asks first, inside the same panel, with the words Settings asks with: it is the same right.

import "./lan-pairing.scss";
import { Button, Field } from "@/app/element/ui";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import { Switch } from "@/app/element/ui/inputs";
import { Notice } from "@/app/element/ui/Notice";
import { t } from "@/app/i18n/i18n";
import { createDomainStore } from "@/app/store/domain-store";
import { lanInstancesAtom } from "@/app/store/global";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { LanComputerInfo } from "@/types/rpc/LanComputerInfo";
import type { LanComputersResult } from "@/types/rpc/LanComputersResult";
import { useTick } from "@/app/hook/useTick";
import { createEffect, createMemo, createSignal, For, on, Show, type JSX } from "solid-js";

const store = createDomainStore<LanComputersResult | null>({
    initial: null,
    events: ["ViewerDevicesChanged", "LanPairing"],
    load: () => RpcApi.LanComputersListCommand(TabRpcClient),
});

/** How often an open panel reads again what changes with no event: which computers still answer, and when. */
export const REREAD_MS = 15_000;

export interface Computers {
    all: () => LanComputerInfo[];
    blocked: () => boolean;
    byInstall: (installId: string) => LanComputerInfo | undefined;
    set: (c: LanComputerInfo, watch: boolean, drive: boolean) => Promise<void>;
}

/** My computers and their lists, kept current while the caller is mounted. Call under a component. */
export function createComputers(peers: () => readonly { install_id?: string }[] = lanInstancesAtom): Computers {
    store.follow();
    // A computer of my account is listed once the network shows it.
    const installs = createMemo(() =>
        peers()
            .map((p) => p.install_id ?? "")
            .sort()
            .join(" ")
    );
    createEffect(on(installs, () => void store.refresh(), { defer: true }));
    // A computer that quits says nothing: whether it still answers is read again while the panel is open.
    const tick = useTick(REREAD_MS);
    createEffect(on(tick, () => void store.refresh(), { defer: true }));
    const all = () => store.data()?.computers ?? [];
    return {
        all,
        blocked: () => store.data()?.blocked ?? false,
        byInstall: (installId) => all().find((c) => c.install_id === installId),
        set: async (c, watch, drive) => {
            await RpcApi.LanComputersSetCommand(TabRpcClient, { install_id: c.install_id, watch, drive });
            await store.refresh();
        },
    };
}

/** The line that says why a ticked computer cannot watch yet, by what srv knows stands in the way. */
const WHY_NOT: Record<string, string> = {
    away: "lanComputers.whyAway",
    too_old: "lanComputers.whyTooOld",
    unreached: "lanComputers.whyUnreached",
    not_listening: "lanComputers.whyNotListening",
};

/** The ticks of one computer, inside its row. It names the computer, whatever its row is headed with: the ticks are the computer's. */
export function GrantPanel(props: { c: LanComputerInfo; computers: Computers }): JSX.Element {
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal("");
    const set = async (watch: boolean, drive: boolean) => {
        setBusy(true);
        setError("");
        try {
            await props.computers.set(props.c, watch, drive);
        } catch (err) {
            setError(err instanceof Error ? err.message : String(err));
        } finally {
            setBusy(false);
        }
    };
    // Drive is ticked only once the question under it is answered; the switch stays off until then.
    const [asking, setAsking] = createSignal(false);
    const drive = (on: boolean) => {
        if (asking()) setAsking(false);
        else if (on) setAsking(true);
        else void set(props.c.watch, false);
    };
    const watch = (on: boolean) => {
        setAsking(false);
        void set(on, on && props.c.drive);
    };
    const ask = () => t("lanComputers.ask", { name: props.c.name });
    const whyNot = () => WHY_NOT[props.c.why_not ?? ""];
    return (
        <div class="lan-pair-panel" role="group" aria-label={ask()} data-testid="lan-computer-grants">
            <div class="lan-pair-ask">{ask()}</div>
            {/* The notes are `hint`, not `description`: what a switch gives away is read without hovering. */}
            <Field layout="compact" label={t("lanComputers.watch")} hint={t("lanComputers.watchNote")}>
                <Switch checked={props.c.watch} disabled={busy()} ariaLabel={t("lanComputers.watch")} onChange={watch} />
            </Field>
            <Field layout="compact" label={t("lanComputers.drive")} hint={t("lanComputers.driveNote")}>
                <Switch checked={props.c.drive} disabled={busy() || !props.c.watch} ariaLabel={t("lanComputers.drive")} onChange={drive} />
            </Field>
            <Show when={asking() && props.c.watch && !props.c.drive}>
                {/* The network panel may be too short to show it where it opens: it is brought into view. */}
                <div ref={(el) => requestAnimationFrame(() => el.scrollIntoView?.({ block: "nearest" }))}>
                <ConfirmPanel
                    title={t("settings.devices.driveConfirm.title", { name: props.c.name })}
                    confirmLabel={t("settings.devices.driveConfirm.confirm")}
                    cancelLabel={t("settings.devices.driveConfirm.cancel")}
                    onConfirm={async () => {
                        await set(props.c.watch, true);
                        setAsking(false);
                    }}
                    onCancel={() => setAsking(false)}
                >
                    {t("settings.devices.driveConfirm.body", { name: props.c.name })}
                </ConfirmPanel>
                </div>
            </Show>
            <Show when={whyNot()}>
                {(key) => (
                    <div class="lan-pair-note" role="status" data-testid="lan-computer-why-not">
                        {t(key(), { name: props.c.name })}
                    </div>
                )}
            </Show>
            <Show when={props.computers.blocked()}>
                <Notice tone="warning">{t("lanComputers.blocked")}</Notice>
            </Show>
            <Show when={error()}>
                <Notice tone="danger" onDismiss={() => setError("")}>
                    {error()}
                </Notice>
            </Show>
        </div>
    );
}

/** The computers of my account that were never paired: one row each, which opens its ticks. */
export function AccountComputers(props: { computers: Computers }): JSX.Element {
    // By id, so a fresh read keeps a row's panel open.
    const ids = createMemo(() =>
        props.computers
            .all()
            .filter((c) => c.relation === "account")
            .map((c) => c.install_id)
    );
    const [open, setOpen] = createSignal("");
    return (
        <Show when={ids().length > 0}>
            <div class="lan-pair-heading">{t("lanComputers.accountHeading")}</div>
            <For each={ids()}>
                {(id) => (
                    <Show when={props.computers.byInstall(id)}>
                        {(c) => (
                            <div class="lan-pair-row" data-testid="lan-computer-row">
                                <div class="lan-pair-line">
                                    <span class="lan-pair-who">{c().name}</span>
                                    <Show when={c().same_name}>
                                        <span class="lan-pair-note">{t("lanComputers.sameName", { fingerprint: c().fingerprint })}</span>
                                    </Show>
                                    <Show when={!c().on_network}>
                                        <span class="lan-pair-note">{t("lanComputers.away")}</span>
                                    </Show>
                                    <span class="lan-pair-spacer" />
                                    <Button variant="link" aria-expanded={open() === id} onClick={() => setOpen(open() === id ? "" : id)}>
                                        {t("lanComputers.onAccount")} {open() === id ? "▾" : "▸"}
                                    </Button>
                                </div>
                                <Show when={open() === id}>
                                    <GrantPanel c={c()} computers={props.computers} />
                                </Show>
                            </div>
                        )}
                    </Show>
                )}
            </For>
        </Show>
    );
}
