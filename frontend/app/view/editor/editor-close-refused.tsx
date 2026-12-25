// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * An agent's close of an Editor pane is checked again when its wait ends, and is refused if there is unsaved text by
 * then. The countdown was a system notification, so the pane says why it is still here, until saved or dismissed.
 */

import { createSignal, onCleanup, Show, type JSX } from "solid-js";
import { Notice } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { unsavedNames } from "./editor-unsaved";

export function EditorCloseRefused(props: { blockId: string }): JSX.Element {
    const [refused, setRefused] = createSignal(false);
    const held = () => (refused() ? unsavedNames(props.blockId) : []);
    onCleanup(
        onMuxEvent(
            WpsEvent.AgentShutdownPendingCleared,
            (cleared) => cleared.outcome === "failed" && setRefused(true),
            `block:${props.blockId}`
        )
    );
    return (
        <Show when={held().length > 0}>
            <Notice tone="warning" onDismiss={() => setRefused(false)}>
                {t("editor.closeRefused.message", { names: held().join(", ") })}
            </Notice>
        </Show>
    );
}
