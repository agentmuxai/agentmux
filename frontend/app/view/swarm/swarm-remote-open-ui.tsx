// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The click and Enter on another computer's agent in the Swarm, and the small panel under the row when this computer
 * is not paired with that host yet (swarm-remote-open.ts). The panel is part of the row, not a modal over the window.
 */

import { t } from "@/app/i18n/i18n";
import { createSignal, Show, type Accessor, type JSX } from "solid-js";
import type { RemoteRow } from "./swarm-remote";
import { isOpenable, openRemoteRow, pairAndOpenRemoteRow, realOpenDeps, type RemoteOpenDeps } from "./swarm-remote-open";

export interface RemoteOpenState {
    openable: Accessor<boolean>;
    /** The row is asking for the host's pairing code. */
    pairing: Accessor<boolean>;
    busy: Accessor<boolean>;
    error: Accessor<string>;
    activate(): Promise<void>;
    pair(code: string): Promise<void>;
    cancel(): void;
}

/** One row's open-or-pair state. */
export function createRemoteOpen(row: Accessor<RemoteRow>, deps: RemoteOpenDeps = realOpenDeps): RemoteOpenState {
    const [pairing, setPairing] = createSignal(false);
    const [busy, setBusy] = createSignal(false);
    const [error, setError] = createSignal("");
    const run = async (work: () => Promise<void>) => {
        if (busy()) return;
        setBusy(true);
        setError("");
        try {
            await work();
        } catch (err) {
            setError(t("swarm.remote.failed", { message: err instanceof Error ? err.message : String(err) }));
        } finally {
            setBusy(false);
        }
    };
    return {
        openable: () => isOpenable(row()),
        pairing,
        busy,
        error,
        activate: () =>
            run(async () => {
                const outcome = await openRemoteRow(row(), deps);
                setPairing(outcome.kind === "unpaired");
            }),
        pair: (code) =>
            run(async () => {
                if (!code.trim()) return;
                await pairAndOpenRemoteRow(row(), code, deps);
                setPairing(false);
            }),
        cancel: () => {
            setPairing(false);
            setError("");
        },
    };
}

/** The agent's name on its row: a button (so Enter works) when the row can be opened, plain text when it can't. */
export function RemoteOpenName(props: { row: RemoteRow; open: RemoteOpenState; children: JSX.Element }): JSX.Element {
    return (
        <Show when={props.open.openable()} fallback={props.children}>
            <button
                type="button"
                class="swarm-remote-agent-open"
                title={t("swarm.remote.open", { agent: props.row.agent.name, host: props.row.section.host })}
                disabled={props.open.busy()}
                onClick={() => void props.open.activate()}
            >
                {props.children}
            </button>
        </Show>
    );
}

/** Under the row: what to do on the host, and where to enter the code it shows. */
export function RemotePairPanel(props: { row: RemoteRow; open: RemoteOpenState }): JSX.Element {
    let input: HTMLInputElement | undefined;
    const submit = (e: Event) => {
        e.preventDefault();
        void props.open.pair(input?.value ?? "");
    };
    return (
        <Show when={props.open.pairing() || props.open.error()}>
            <form class="swarm-remote-pair" onSubmit={submit} role="group">
                <Show when={props.open.pairing()}>
                    <p class="swarm-remote-pair-hint">{t("swarm.remote.pairHint", { host: props.row.section.host })}</p>
                    <div class="swarm-remote-pair-entry">
                        <input
                            ref={input}
                            class="swarm-remote-pair-input"
                            type="text"
                            autocomplete="off"
                            spellcheck={false}
                            placeholder={t("swarm.remote.pairPlaceholder")}
                            aria-label={t("swarm.remote.pairPlaceholder")}
                            disabled={props.open.busy()}
                        />
                        <button type="submit" class="swarm-remote-pair-go" disabled={props.open.busy()}>
                            {props.open.busy() ? t("swarm.remote.pairing") : t("swarm.remote.pairButton")}
                        </button>
                        <button type="button" class="swarm-remote-pair-cancel" onClick={() => props.open.cancel()}>
                            {t("swarm.remote.cancel")}
                        </button>
                    </div>
                </Show>
                <Show when={props.open.error()}>
                    <p class="swarm-remote-pair-error" role="alert">
                        {props.open.error()}
                    </p>
                </Show>
            </form>
        </Show>
    );
}
