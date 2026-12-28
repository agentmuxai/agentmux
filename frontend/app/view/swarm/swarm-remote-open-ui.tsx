// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The click and Enter on another computer's agent in the Swarm, and the small panel under the row when this computer
 * can't watch that host yet (swarm-remote-open.ts). The panel is part of the row, not a modal over the window.
 */

import { tip } from "@/app/element/tip";
import { Button, TextInput } from "@/app/element/ui";
import { createPendingPress } from "@/app/element/ui/pending-press";
import { UiIcon } from "@/app/element/ui/shared";
import { t } from "@/app/i18n/i18n";
import clsx from "clsx";
import { createEffect, createMemo, createSignal, on, Show, type Accessor, type JSX } from "solid-js";
import type { RemoteRow } from "./swarm-remote";
import { isOpenable, openRemoteComputer, openRemoteRow, pairRemoteRow, realOpenDeps, type RemoteOpenDeps, type RemoteOpenOutcome } from "./swarm-remote-open";

interface RemoteOpenState {
    openable: Accessor<boolean>;
    /** The row is asking for the host's pairing link. */
    pairing: Accessor<boolean>;
    /** The row is my own computer's and can't be watched now: what stands in the way, in words. Empty when nothing is. */
    standing: Accessor<string>;
    busy: Accessor<boolean>;
    error: Accessor<string>;
    activate(): Promise<void>;
    pair(code: string): Promise<void>;
    cancel(): void;
}

function standingWords(outcome: RemoteOpenOutcome | undefined, host: string): string {
    if (outcome?.kind === "not_ticked") return t("swarm.remote.tickThere", { host });
    if (outcome?.kind === "blocked") return t("swarm.remote.blocked", { host });
    if (outcome?.kind !== "unreached") return "";
    const cant = t("connectivity.cantReach", { list: host });
    return outcome.port ? `${cant} ${t("lanPairing.allowPort", { port: String(outcome.port) })}` : cant;
}

/** One row's open-or-pair state. */
export function createRemoteOpen(row: Accessor<RemoteRow>, deps: RemoteOpenDeps = realOpenDeps): RemoteOpenState {
    const [pairing, setPairing] = createSignal(false);
    const [stood, setStood] = createSignal<RemoteOpenOutcome>();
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
    // A pairing that appears ends what stood in the way, for good: a later Forget does not bring the old line back.
    const paired = createMemo(() => row().section.pairedComputer);
    createEffect(on(paired, (computer) => computer && setStood(undefined), { defer: true }));
    return {
        openable: () => isOpenable(row()),
        pairing,
        standing: () => standingWords(stood(), row().section.host),
        busy,
        error,
        activate: () =>
            run(async () => {
                const outcome = await openRemoteRow(row(), deps);
                setPairing(outcome.kind === "unpaired");
                setStood(outcome);
            }),
        pair: (code) =>
            run(async () => {
                if (!code.trim()) return;
                const computer = await pairRemoteRow(code, deps);
                // The link is spent: the panel closes at once, so a failed open is retried from the row, not by pasting it again.
                setPairing(false);
                await openRemoteComputer(row(), computer.id, deps);
            }),
        cancel: () => {
            setPairing(false);
            setStood(undefined);
            setError("");
        },
    };
}

/**
 * The agent's name on its row: a button (Enter and Space work) when the row can be opened, plain text when it can't.
 * An inline element with the button role and the kit's link look, not a `<button>`: a button is one box that cannot
 * break across lines, and a long name has to wrap like a local one.
 */
export function RemoteOpenName(props: { row: RemoteRow; open: RemoteOpenState; children: JSX.Element }): JSX.Element {
    // What the kit's button does while its action runs, without its element: locked at once, a spinner when the open
    // is slow, and a word for a screen reader when it is slower still.
    const press = createPendingPress(
        () => () => (props.open.busy() ? undefined : props.open.activate()),
        () => undefined,
        () => false
    );
    const activate = (e: Event) => press.click(e as unknown as Parameters<typeof press.click>[0]);
    return (
        <Show when={props.open.openable()} fallback={props.children}>
            <span
                role="button"
                tabIndex={0}
                class={clsx(
                    "ui-button ui-tone-quiet ui-button--link ui-button--opens swarm-remote-agent-open",
                    press.spinning() && "ui-button--spin-over"
                )}
                {...tip(t("swarm.remote.open", { agent: props.row.agent.name, host: props.row.section.host }))}
                aria-disabled={props.open.busy() ? "true" : undefined}
                aria-busy={props.open.busy() || press.pending() ? "true" : undefined}
                onClick={activate}
                onKeyDown={(e) => {
                    if (e.key !== "Enter" && e.key !== " ") return;
                    e.preventDefault();
                    e.stopPropagation();
                    if (!e.repeat) activate(e);
                }}
            >
                <Show when={press.spinning()}>
                    <span class="ui-button-spinner" aria-hidden="true">
                        <UiIcon name="spinner" spin />
                    </span>
                </Show>
                {props.children}
                <Show when={press.slow()}>
                    <span class="ui-button-working" role="status">
                        {t("ui.button.working")}
                    </span>
                </Show>
            </span>
        </Show>
    );
}

/** Under the row: what to do on the host, and where to paste the link it shows. */
export function RemotePairPanel(props: { row: RemoteRow; open: RemoteOpenState }): JSX.Element {
    let input: HTMLInputElement | undefined;
    const submit = (e: Event) => {
        e.preventDefault();
        void props.open.pair(input?.value ?? "");
    };
    return (
        <Show when={props.open.pairing() || props.open.standing() || props.open.error()}>
            <form class="swarm-remote-pair" onSubmit={submit} role="group">
                <Show when={props.open.standing()}>
                    <p class="swarm-remote-pair-hint">{props.open.standing()}</p>
                    <div class="swarm-remote-pair-entry">
                        <Button type="button" onClick={() => props.open.cancel()}>
                            {t("swarm.remote.close")}
                        </Button>
                    </div>
                </Show>
                <Show when={props.open.pairing()}>
                    <p class="swarm-remote-pair-hint">{t("swarm.remote.pairHint", { host: props.row.section.host })}</p>
                    <div class="swarm-remote-pair-entry">
                        <TextInput
                            ref={input}
                            detached
                            class="swarm-remote-pair-input"
                            autocomplete="off"
                            spellcheck={false}
                            placeholder={t("swarm.remote.pairPlaceholder")}
                            aria-label={t("swarm.remote.pairPlaceholder")}
                            disabled={props.open.busy()}
                        />
                        <Button type="submit" tone="accent" busy={props.open.busy()}>
                            {props.open.busy() ? t("swarm.remote.pairing") : t("swarm.remote.pairButton")}
                        </Button>
                        <Button type="button" onClick={() => props.open.cancel()}>
                            {t("swarm.remote.cancel")}
                        </Button>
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
