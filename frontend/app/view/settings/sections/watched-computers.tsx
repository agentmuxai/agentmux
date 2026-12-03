// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// Computers you watch: the computers this one paired with to show their agents in remote panes (the Swarm's pairing
// panel), and Forget for each. The other side of Paired devices above it, which lists who watches this computer.
// Forgetting is at once: this computer drops its pairing and its key, and every pane showing that computer's agents
// ends now and says so (docs/specs/SPEC_REMOTE_PANES_WATCH_AND_DRIVE_AN_AGENT_ON_ANOTHER_COMPUTER_2026_11_20.md §5.1,
// "revoke at once"). The other computer keeps a record of this one until its person revokes it there.

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { RemoteComputerInfo } from "@/types/rpc/RemoteComputerInfo";
import { createSignal, For, onCleanup, onMount, Show, type JSX } from "solid-js";
import { createStore, reconcile } from "solid-js/store";
import { ago } from "./devices-section-state";

/** How often the list is read again while Settings shows it: a computer paired in the Swarm appears without a reopen. */
const REFRESH_MS = 5_000;

/** What the list reads and does, so a test can stand in for srv. */
export interface WatchedComputersApi {
    list(): Promise<RemoteComputerInfo[]>;
    forget(id: string): Promise<void>;
}

const srvApi: WatchedComputersApi = {
    list: async () => (await RpcApi.RemotePaneComputersCommand(TabRpcClient)).computers,
    forget: async (id) => {
        await RpcApi.RemotePaneForgetCommand(TabRpcClient, { id });
    },
};

/** The list of watched computers, loaded once and again after each forget. */
export function createWatchedComputers(api: WatchedComputersApi = srvApi) {
    // A store, reconciled by id: a read that finds the same computers keeps their rows, and the Forget button a
    // keyboard user is on, instead of making new ones every few seconds.
    const [held, setHeld] = createStore<{ list: RemoteComputerInfo[] | null }>({ list: null });
    const computers = () => held.list;
    const setComputers = (next: RemoteComputerInfo[]) => setHeld("list", reconcile(next, { key: "id" }));
    const [error, setError] = createSignal("");
    const [forgetting, setForgetting] = createSignal("");
    // The error showing is the list's own, so a read that works takes it away and a forget's failure stays.
    let loadFailed = false;
    const load = async () => {
        try {
            setComputers(await api.list());
            if (loadFailed) setError("");
            loadFailed = false;
        } catch (err) {
            loadFailed = true;
            setError(t("settings.devices.watched.loadFailed", { message: err instanceof Error ? err.message : String(err) }));
            if (held.list === null) setComputers([]);
        }
    };
    return {
        computers,
        error,
        forgetting,
        load,
        async forget(computer: RemoteComputerInfo) {
            if (forgetting()) return;
            setForgetting(computer.id);
            setError("");
            try {
                await api.forget(computer.id);
            } catch (err) {
                setError(t("settings.devices.watched.forgetFailed", { name: computer.hostname, message: err instanceof Error ? err.message : String(err) }));
            } finally {
                setForgetting("");
            }
            await load();
        },
    };
}

export type WatchedComputers = ReturnType<typeof createWatchedComputers>;

function WatchedRow(props: { s: WatchedComputers; computer: RemoteComputerInfo }): JSX.Element {
    const { s, computer } = props;
    return (
        <tr>
            <td class="setting-devices-name">{computer.hostname}</td>
            <td data-label={t("settings.devices.watched.address")}>{computer.address}</td>
            <td data-label={t("settings.devices.watched.paired")}>{ago(computer.paired_ms, Date.now())}</td>
            <td class="setting-devices-actions">
                <Button
                    tone="danger"
                    busy={s.forgetting() === computer.id}
                    disabled={!!s.forgetting() && s.forgetting() !== computer.id}
                    aria-label={t("settings.devices.watched.forgetAria", { name: computer.hostname })}
                    onClick={() => s.forget(computer)}
                >
                    {t("settings.devices.watched.forget")}
                </Button>
            </td>
        </tr>
    );
}

/** The Computers you watch row: what it is, what went wrong, and the table of computers (or that there are none). */
export function WatchedComputersList(props: { id: string; description: string; api?: WatchedComputersApi }): JSX.Element {
    const s = createWatchedComputers(props.api);
    onMount(() => {
        void s.load();
        // srv has no event for a pairing made elsewhere (the Swarm's panel), so the list reads again now and then.
        const timer = setInterval(() => void s.load(), REFRESH_MS);
        onCleanup(() => clearInterval(timer));
    });
    return (
        <div id={`setting-${props.id}`} class="setting-row">
            <div class="setting-devices-description">{props.description}</div>
            <Show when={s.error()}>
                <div class="settings-config-error" role="alert">
                    {s.error()}
                </div>
            </Show>
            <Show when={s.computers()} fallback={<div class="setting-devices-empty">{t("settings.devices.watched.loading")}</div>}>
                {(list) => (
                    <Show when={list().length > 0} fallback={<div class="setting-devices-empty">{t("settings.devices.watched.empty")}</div>}>
                        <table class="setting-devices setting-devices--watched">
                            <thead>
                                <tr>
                                    <th>{t("settings.devices.watched.name")}</th>
                                    <th>{t("settings.devices.watched.address")}</th>
                                    <th>{t("settings.devices.watched.paired")}</th>
                                    <th />
                                </tr>
                            </thead>
                            <tbody>
                                <For each={list()}>{(computer) => <WatchedRow s={s} computer={computer} />}</For>
                            </tbody>
                        </table>
                    </Show>
                )}
            </Show>
        </div>
    );
}
