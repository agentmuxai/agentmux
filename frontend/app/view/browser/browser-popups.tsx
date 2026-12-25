// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What a browser pane says about popup windows: the list of its open popups, and where this pane's own popup came from. */

import { createSignal, For, Show, type JSX } from "solid-js";
import { Button, CloseButton } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import type { BrowserViewModel } from "./browser-model";
import { plainError } from "./plain-error";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

export function BrowserPopupNotes(props: { model: BrowserViewModel }): JSX.Element {
    const model = props.model;
    // A refused Take back leaves the window with the agent: say so, until the next try.
    const [refused, setRefused] = createSignal<string | undefined>();
    const takeBack = (id: string) => {
        setRefused(undefined);
        model.takeBackPopup(id).catch((err) => setRefused(plainError(err, "take it back", (m) => t("browserPopups.takeBackFailed", { error: m }))));
    };
    return (
        <>
            <Show when={model.popupWindowsAtom().length > 0}>
                <div class="browser-popup-windows" role="list" aria-label={t("browserPopups.listAria")}>
                    <For each={model.popupWindowsAtom()}>
                        {(w) => (
                            <div class="browser-popup-window" role="listitem">
                                <i class="fa-solid fa-window-restore" aria-hidden="true" />
                                <span class="browser-popup-window-url" {...tip(w.url)}>
                                    {t("browserPopups.popup", { url: w.url })}
                                </span>
                                <Button
                                    density="compact"
                                    title={t("browserPopups.showTip")}
                                    onClick={() => model.showPopup(w.id).catch(() => {})}
                                >
                                    {t("browserPopups.show")}
                                </Button>
                                <Show when={w.owner}>
                                    <Button
                                        density="compact"
                                        title={t("browserPopups.takeBackTip")}
                                        onClick={() => takeBack(w.id)}
                                    >
                                        {t("browserPopups.takeBack")}
                                    </Button>
                                </Show>
                                <CloseButton
                                    size="sm"
                                    text={t("browserPopups.close")}
                                    title={t("browserPopups.closeTip")}
                                    onClick={() => model.closePopup(w.id).catch(() => {})}
                                />
                            </div>
                        )}
                    </For>
                </div>
                <Show when={refused()}>
                    <div class="browser-popup-error" role="alert">
                        {refused()}
                    </div>
                </Show>
            </Show>
            <Show when={model.popupFromAtom()}>
                {(from) => (
                    <div class="browser-popup-from" role="note">
                        <i class="fa-solid fa-window-restore" aria-hidden="true" />
                        <span>
                            <Rich k="browserPopups.from" params={{ origin: from() }} />
                        </span>
                    </div>
                )}
            </Show>
        </>
    );
}
