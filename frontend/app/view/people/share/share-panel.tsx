// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0
//
// The share panel: your people, each with a switch for this one thing. Switching on shares it read-only; switching off stops
// it from the next request, with an Undo for ten seconds. It is the same grant the person's page lists (one table), so
// there is nothing to keep in step.

import { For, Show, type JSX } from "solid-js";
import { Button, Switch } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { initialOf, personName } from "../people-model";
import { stoppedLine, type ShareState } from "./share-state";

export function SharePanel(props: { title: string; state: ShareState }): JSX.Element {
    const s = props.state;
    return (
        <div class="share-panel" data-testid="share-panel">
            <div class="share-panel__title">{t("people.share.title", { what: props.title })}</div>
            <div class="share-panel__note">{t("people.share.readOnly")}</div>
            <Show when={s.error()}>
                <div class="share-panel__error" role="alert">
                    {s.error()}
                </div>
            </Show>
            <Show when={s.loaded()} fallback={<div class="share-panel__note">{t("people.loading")}</div>}>
                <Show when={s.people().length > 0} fallback={<div class="share-panel__note">{t("people.share.none")}</div>}>
                    <ul class="share-panel__list">
                        <For each={s.people()}>
                            {(p) => (
                                <li class="share-panel__row">
                                    <span class="share-face" aria-hidden="true">
                                        {initialOf(p)}
                                    </span>
                                    <span class="share-panel__name">{personName(p)}</span>
                                    <Switch
                                        density="compact"
                                        checked={s.sharedIds().has(p.person_id)}
                                        onChange={() => void s.toggle(p)}
                                        ariaLabel={t("people.share.with", { name: personName(p) })}
                                    />
                                </li>
                            )}
                        </For>
                    </ul>
                </Show>
            </Show>
            <Show when={s.undo()}>
                {(who) => (
                    <div class="share-panel__undo" role="status">
                        <span>{stoppedLine(who())}</span>
                        <Button density="compact" onClick={() => s.restore()}>
                            {t("people.share.undo")}
                        </Button>
                    </div>
                )}
            </Show>
        </div>
    );
}
