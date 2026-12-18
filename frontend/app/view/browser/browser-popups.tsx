// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** What a browser pane says about popup windows: the list of its open popups, and where this pane's own popup came from. */

import { For, Show, type JSX } from "solid-js";
import { Button, CloseButton } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import type { BrowserViewModel } from "./browser-model";
import { t } from "@/app/i18n/i18n";
import { Rich } from "@/app/i18n/rich";

export function BrowserPopupNotes(props: { model: BrowserViewModel }): JSX.Element {
    const model = props.model;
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
                                        onClick={() => model.takeBackPopup(w.id).catch(() => {})}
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
