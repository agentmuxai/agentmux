// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's close of an Editor pane is checked again when its wait ends, and is refused if there is unsaved text by
 * then. The countdown was a system notification, so the pane says why it is still here, until saved or dismissed.
 * It is about that one refusal: once nothing is unsaved it is over, and later typing does not bring it back.
 */

import { createSignal, onCleanup, Show, type JSX } from "solid-js";
import { Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { onEditorSlotsChanged } from "@/app/store/editor-pane-state-store";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { unsavedNames } from "./editor-unsaved";

export function EditorCloseRefused(props: { blockId: string }): JSX.Element {
    // The files the refusal is about; empty when there is no notice.
    const [names, setNames] = createSignal<string[]>([]);
    onCleanup(
        onMuxEvent(
            WpsEvent.AgentShutdownPendingCleared,
            (cleared) => cleared.outcome === "failed" && setNames(unsavedNames(props.blockId)),
            `block:${props.blockId}`
        )
    );
    // The pane's state is not reactive: the store says when it changed. Read again only while the notice shows.
    onCleanup(onEditorSlotsChanged(() => names().length > 0 && setNames(unsavedNames(props.blockId))));
    return (
        <Show when={names().length > 0}>
            <Notice tone="warning" class="editor-close-refused" onDismiss={() => setNames([])}>
                {t("editor.closeRefused.message", { names: names().join(", ") })}
            </Notice>
        </Show>
    );
}
