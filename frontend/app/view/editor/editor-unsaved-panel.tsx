// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The question under the tab strip before a close that would lose this Editor's unsaved text: Save, Discard or Keep editing. A panel in the pane, never a window modal.
 *  Below it, why the pane stayed when an agent's close of it was refused. */

import type { JSX } from "solid-js";
import { createEffect, Show } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { EditorCloseRefused } from "./editor-close-refused";
import type { EditorViewModel } from "./editor-model";
import { tabName } from "./editor-unsaved";

export function EditorUnsavedPanel(props: { model: EditorViewModel }): JSX.Element {
    const question = () => props.model.unsavedQuestion;
    const unsaved = () => props.model.tabsAtom().filter((tab) => tab.dirty).map(tabName);
    // Saved some other way (the keyboard) while asked: nothing is left to lose, and saving is not asking to close.
    createEffect(() => {
        if (question().names() && !question().saving() && unsaved().length === 0) question().answer(false);
    });
    return (
        <>
            <Show when={question().names()}>
                {(asked) => (
                    <div class="editor-unsaved" role="alert" data-zoom-scope="chrome">
                        <span class="editor-unsaved-text">
                            {t("editor.unsavedClose.message", { names: (unsaved().length ? unsaved() : asked()).join(", ") })}
                        </span>
                        <span class="editor-unsaved-actions">
                            <Button
                                density="compact"
                                tone="accent"
                                busy={question().saving()}
                                onClick={() => question().saveThenGo(() => props.model.saveUnsaved())}
                            >
                                {t("editor.unsavedClose.save")}
                            </Button>
                            <Button density="compact" tone="danger" disabled={question().saving()} onClick={() => question().answer(true)}>
                                {t("editor.unsavedClose.discard")}
                            </Button>
                            <Button density="compact" onClick={() => question().answer(false)}>
                                {t("editor.unsavedClose.keep")}
                            </Button>
                        </span>
                        <Show when={question().problem()}>{(why) => <span class="editor-unsaved-problem">{why()}</span>}</Show>
                    </div>
                )}
            </Show>
            <Show when={props.model.blockId}>{(blockId) => <EditorCloseRefused blockId={blockId()} />}</Show>
        </>
    );
}
