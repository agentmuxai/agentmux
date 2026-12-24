// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// An installed pack's open card: who made it, where it came from, what it brought and may do, and what can be done
// with it.

import { For, Show, type JSX } from "solid-js";

import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { describePermission } from "@/app/view/settings/sections/widget-permissions";
import { packMaker } from "./pack-words";
import { packsApi, type PackAsk, type PackRow } from "./packs-api";

interface PackDetailProps {
    pack: PackRow;
    /** Whether this host can carry the person's answer; without it nothing is offered. */
    inApp: boolean;
    busy: boolean;
    /** Read what a folder or the version before would install, and ask. */
    onStage: (read: () => Promise<{ ask: PackAsk }>) => Promise<void>;
    onRemove: () => void;
}

function PackActions(props: PackDetailProps): JSX.Element {
    return (
        <div class="toolchain-detail-row">
            <Show when={props.pack.newer}>
                {(newer) => (
                    <Button
                        tone="accent"
                        busy={props.busy}
                        onClick={() => props.onStage(() => packsApi.stage(props.pack.source))}
                    >
                        {t("toolchain.packs.update", { version: newer() })}
                    </Button>
                )}
            </Show>
            <Show when={props.pack.previous}>
                {(previous) => (
                    <Button busy={props.busy} onClick={() => props.onStage(() => packsApi.rollback(props.pack.id))}>
                        {t("toolchain.packs.goBack", { version: previous() })}
                    </Button>
                )}
            </Show>
            <Button onClick={() => props.onRemove()}>{t("toolchain.packs.remove.button")}</Button>
        </div>
    );
}

export function PackDetail(props: PackDetailProps): JSX.Element {
    return (
        <div class="toolchain-detail">
            <p class="toolchain-detail-note">{props.pack.summary}</p>
            <Show when={props.pack.error}>
                <p class="pack-warning">{props.pack.error}</p>
            </Show>
            <p classList={{ "pack-warning": packMaker(props.pack).warning }}>{packMaker(props.pack).text}</p>
            <span class="toolchain-detail-label">{t("toolchain.packs.source")}</span>
            <code class="toolchain-detail-value">{props.pack.source}</code>
            <Show when={props.pack.sourceProblem}>
                {(problem) => <p class="pack-warning">{t(`toolchain.packs.sourceProblem.${problem()}`)}</p>}
            </Show>
            <span class="toolchain-detail-label">{t("toolchain.packs.panes")}</span>
            <For each={props.pack.widgets}>
                {(w) => (
                    <div class="pack-pane">
                        <strong>{w.name}</strong> <span class="pack-muted">{w.version}</span>
                        <ul class="pack-permissions">
                            <For each={w.permissions}>{(p) => <li>{describePermission(p).text}</li>}</For>
                        </ul>
                    </div>
                )}
            </For>
            <Show when={props.inApp}>
                <PackActions {...props} />
            </Show>
        </div>
    );
}
