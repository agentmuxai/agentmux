// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Under the tab strip: the question when the file of a tab with unsaved edits changed on disk (Reload or Keep mine), or the
 *  notice that the tab's file is deleted. A panel in the pane, never a window modal. */

import type { JSX } from "solid-js";
import { Show } from "solid-js";
import { Button } from "@/app/element/ui";
import { t } from "@/app/i18n/i18n";
import { canWriteBack } from "./editor-disk-conflict";
import type { EditorViewModel } from "./editor-model";

export function EditorDiskConflictPanel(props: { model: EditorViewModel }): JSX.Element {
    const model = props.model;
    const tab = () => model.activeTabAtom();
    const name = (tb: { displayName?: string; filePath: string }) => tb.displayName ?? tb.filePath.split(/[\\/]/).pop();
    return (
        <Show when={tab()}>
            {(tb) => (
                <div class="editor-disk-conflict" role="alert" data-zoom-scope="chrome">
                    <Show
                        when={!model.diskConflicts.isGone(tb().id)}
                        fallback={<span class="editor-disk-conflict-text">{t(canWriteBack(tb()) ? "editor.diskConflict.deleted" : "editor.diskConflict.gone", { name: name(tb()) })}</span>}
                    >
                        <span class="editor-disk-conflict-text">{t("editor.diskConflict.message", { name: name(tb()) })}</span>
                        <span class="editor-disk-conflict-actions">
                            <Button density="compact" tone="danger" onClick={() => model.diskConflicts.reload(tb())}>
                                {t("editor.diskConflict.reload")}
                            </Button>
                            <Button density="compact" onClick={() => model.diskConflicts.keep(tb())}>
                                {t("editor.diskConflict.keepMine")}
                            </Button>
                        </span>
                    </Show>
                </div>
            )}
        </Show>
    );
}
