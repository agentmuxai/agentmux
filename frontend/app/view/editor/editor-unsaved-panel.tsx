// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The question under the tab strip before a close that would lose this Editor's unsaved text: Discard or Keep open. A panel in the pane, never a window modal.
 *  Below it, with a `blockId`, why the pane stayed when an agent's close of it was refused. */

import type { JSX } from "solid-js";
import { Show } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { EditorCloseRefused } from "./editor-close-refused";
import type { UnsavedQuestion } from "./editor-unsaved";

export function EditorUnsavedPanel(props: { question: UnsavedQuestion; blockId?: string }): JSX.Element {
    return (
        <>
            <Show when={props.question.names()}>
                {(names) => (
                    <div class="editor-unsaved" role="alert" data-zoom-scope="chrome">
                        <span class="editor-unsaved-text">{t("editor.unsavedClose.message", { names: names().join(", ") })}</span>
                        <span class="editor-unsaved-actions">
                            <Button density="compact" tone="danger" onClick={() => props.question.answer(true)}>
                                {t("editor.unsavedClose.discard")}
                            </Button>
                            <Button density="compact" onClick={() => props.question.answer(false)}>
                                {t("editor.unsavedClose.keep")}
                            </Button>
                        </span>
                    </div>
                )}
            </Show>
            <Show when={props.blockId}>{(blockId) => <EditorCloseRefused blockId={blockId()} />}</Show>
        </>
    );
}
