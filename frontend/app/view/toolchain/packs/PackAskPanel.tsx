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

function permissionList(permissions: string[]): JSX.Element {
    return (
        <Show when={permissions.length > 0} fallback={<p>{t("toolchain.packs.noPermissions")}</p>}>
            <ul class="pack-permissions">
                <For each={permissions}>{(p) => <li>{describePermission(p).text}</li>}</For>
            </ul>
        </Show>
    );
}

function paneEntry(w: PackAskWidget, showChange: boolean): JSX.Element {
    return (
        <div class="pack-pane">
            <strong>{w.name}</strong> <span class="pack-muted">{w.version}</span>
            <Show when={showChange}>
                {" "}
                <span class="pack-muted">{t(`toolchain.packs.pane.${w.change}`)}</span>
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

export function PackAskPanel(props: { ask: PackAsk; onDecide: (approve: boolean) => Promise<void> }): JSX.Element {
    const [error, setError] = createSignal<string | null>(null);
    let root: HTMLDivElement | undefined;
    onMount(() => root?.scrollIntoView?.({ block: "nearest" }));
    const answer = async (approve: boolean) => {
        try {
            setError(null);
            await props.onDecide(approve);
        } catch (e) {
            setError(e instanceof Error ? e.message : String(e));
        }
    };
    const changed = () => props.ask.change !== "install";
    const names = (ids: string[]) => ids.map((id) => props.ask.widgets.find((w) => w.id === id)?.name ?? id).join(", ");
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
                onConfirm={() => answer(true)}
                onCancel={() => void answer(false)}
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
                <For each={props.ask.widgets}>{(w) => paneEntry(w, changed())}</For>
                <For each={adopted()}>{(w) => <p>{t("toolchain.packs.adopts", { name: w.name })}</p>}</For>
                <Show when={props.ask.deletesData.length > 0}>
                    <p class="pack-warning">{t("toolchain.packs.deletesData", { names: names(props.ask.deletesData) })}</p>
                </Show>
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
                <Show when={error()}>
                    <p class="pack-warning" role="alert">
                        {error()}
                    </p>
                </Show>
            </ConfirmPanel>
        </div>
    );
}
