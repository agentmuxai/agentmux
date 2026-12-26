// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// The question before a pack is installed, updated or put back to the version before. It asks inside the section and
// is the person's own to answer (`operatorOnly`); its buttons stay on screen however long the list above them is.

import { createSignal, For, onMount, Show, type JSX } from "solid-js";

import { ConfirmPanel } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { describePermission } from "@/app/view/settings/sections/widget-permissions";
import { packMaker } from "./pack-words";
import type { PackAsk, PackAskWidget } from "./packs-api";
import { packsWaiting, refreshPacks } from "./packs-store";
import { getApi } from "@/store/global";

export function permissionList(permissions: string[]): JSX.Element {
    return (
        <Show when={permissions.length > 0} fallback={<p>{t("toolchain.packs.noPermissions")}</p>}>
            <ul class="pack-permissions">
                <For each={permissions}>{(p) => <li>{describePermission(p).text}</li>}</For>
            </ul>
        </Show>
    );
}

/** What the question says happens to a pane, or null for a first install, where every pane is new. */
function changeOf(ask: PackAsk, w: PackAskWidget): string | null {
    if (ask.change === "install") return null;
    // Going back puts an older version there: "updated" would say the opposite.
    return ask.change === "downgrade" && w.change === "updated" ? "changed" : w.change;
}

function paneEntry(w: PackAskWidget, change: string | null): JSX.Element {
    return (
        <div class="pack-pane">
            <strong>{w.name}</strong> <span class="pack-muted">{w.version}</span>
            <Show when={change}>
                {(word) => (
                    <>
                        {" "}
                        <span class="pack-muted">{t(`toolchain.packs.pane.${word()}`)}</span>
                    </>
                )}
            </Show>
            {permissionList(w.permissions)}
        </div>
    );
}

function confirmLabel(ask: PackAsk): string {
    const label = t(`toolchain.packs.ask.${ask.change}.confirm`);
    return ask.signature?.state === "key_changed" ? t("settingsWidgetApproval.anyway", { label }) : label;
}

function title(ask: PackAsk): string {
    const values = { name: ask.name, version: ask.version, from: ask.fromVersion ?? "" };
    return t(`toolchain.packs.ask.${ask.change}.title`, values);
}

function PackAskPanel(props: {
    ask: PackAsk;
    /** Why the last answer about this pack was refused. */
    refused: string | null;
    onDecide: (approve: boolean) => Promise<void>;
}): JSX.Element {
    let root: HTMLDivElement | undefined;
    onMount(() => root?.scrollIntoView?.({ block: "nearest" }));
    const changed = () => props.ask.change !== "install";
    const gained = () => props.ask.widgets.filter((w) => changed() && w.addedPermissions.length > 0);
    const adopted = () => props.ask.widgets.filter((w) => w.replacesInstalledWidget);
    return (
        <div ref={root}>
            <ConfirmPanel
                class="pack-ask"
                operatorOnly
                title={title(props.ask)}
                confirmLabel={confirmLabel(props.ask)}
                cancelLabel={t("toolchain.packs.cancel")}
                onConfirm={() => props.onDecide(true)}
                onCancel={() => void props.onDecide(false)}
            >
                <Show when={props.ask.stagedBy}>
                    {(agent) => <p>{t("toolchain.packs.stagedBy", { agent: agent() })}</p>}
                </Show>
                <p classList={{ "pack-warning": packMaker(props.ask).warning }}>{packMaker(props.ask).text}</p>
                <p class="pack-muted">{props.ask.summary}</p>
                <Show when={props.ask.change === "downgrade"}>
                    <p class="pack-warning">{t("toolchain.packs.olderData")}</p>
                </Show>
                <Show when={gained().length > 0}>
                    <div class="pack-new-permissions">
                        <strong>{t("toolchain.packs.newPermissions")}</strong>
                        <For each={gained()}>
                            {(w) => (
                                <div>
                                    {w.name}
                                    {permissionList(w.addedPermissions)}
                                </div>
                            )}
                        </For>
                    </div>
                </Show>
                <For each={props.ask.widgets}>{(w) => paneEntry(w, changeOf(props.ask, w))}</For>
                <For each={adopted()}>{(w) => <p>{t("toolchain.packs.adopts", { name: w.name })}</p>}</For>
                <Show when={props.ask.removedWidgets.length > 0}>
                    <p>{t("toolchain.packs.removedPanes", { names: props.ask.removedWidgets.join(", ") })}</p>
                </Show>
                <Show when={props.ask.otherFiles.length > 0}>
                    <p class="pack-muted">
                        {t("toolchain.packs.otherFiles", { files: props.ask.otherFiles.join(", ") })}
                    </p>
                </Show>
                <Show when={props.ask.skipped.length > 0}>
                    <p class="pack-muted">{t("toolchain.packs.skipped", { files: props.ask.skipped.join(", ") })}</p>
                </Show>
                <Show when={props.refused}>
                    <p class="pack-warning" role="alert">
                        {props.refused}
                    </p>
                </Show>
            </ConfirmPanel>
        </div>
    );
}

/** The questions waiting for the person, each answered through the host. */
export function PackQuestions(): JSX.Element {
    // Why an answer was refused is held by pack, so it is still there under the question as it is now.
    const [refused, setRefused] = createSignal<{ id: string; why: string } | null>(null);
    const decide = async (ask: PackAsk, approve: boolean) => {
        setRefused(null);
        try {
            const signer = ask.signature?.fingerprint ?? "";
            await getApi().approvals.decidePack(ask.id, ask.question, ask.hash, approve, signer);
        } catch (e) {
            setRefused({ id: ask.id, why: e instanceof Error ? e.message : String(e) });
        }
        await refreshPacks();
    };
    return (
        <For each={packsWaiting()}>
            {(ask) => (
                <PackAskPanel
                    ask={ask}
                    refused={refused()?.id === ask.id ? refused()!.why : null}
                    onDecide={(approve) => decide(ask, approve)}
                />
            )}
        </For>
    );
}
