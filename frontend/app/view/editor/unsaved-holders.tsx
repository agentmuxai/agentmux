// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Typed text that is not an Editor file, held by the pane that shows it: `holdUnsaved` on the element that shows the
 * text, and `UnsavedHolderPanel` in the pane, which asks what the Editor asks, without a Save.
 */

import type { JSX } from "solid-js";
import { onCleanup, onMount, Show } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { heldQuestion, registerUnsavedHolder } from "./editor-unsaved";
import "./editor-view.scss";

/**
 * A ref: the pane around the element holds unsaved text while `name` says what it is. `discard`: for text that stays
 * when the element goes.
 */
export function holdUnsaved(name: () => string | null, discard?: () => void): (el: Element) => void {
    return (el) => {
        let stop: (() => void) | undefined;
        onMount(() => {
            const blockId = el.closest("[data-blockid]")?.getAttribute("data-blockid");
            if (blockId) stop = registerUnsavedHolder(blockId, name, discard);
        });
        onCleanup(() => stop?.());
    };
}

export function UnsavedHolderPanel(props: { blockId: string }): JSX.Element {
    const question = () => heldQuestion(props.blockId);
    return (
        <Show when={question()?.names()}>
            {(names) => (
                <div class="editor-unsaved editor-unsaved--pane" role="alert" data-zoom-scope="chrome">
                    <span class="editor-unsaved-text">{t("editor.unsavedClose.message", { names: names().join(", ") })}</span>
                    <span class="editor-unsaved-actions">
                        <Button density="compact" tone="danger" onClick={() => question()?.answer(true)}>
                            {t("editor.unsavedClose.discard")}
                        </Button>
                        <Button density="compact" onClick={() => question()?.answer(false)}>
                            {t("editor.unsavedClose.keep")}
                        </Button>
                    </span>
                </div>
            )}
        </Show>
    );
}
