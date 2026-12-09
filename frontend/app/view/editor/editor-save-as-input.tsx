// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * The inline Save As box: it takes a scratch tab's label in the strip
 * (DocTabStrip's `renderLabel`) when Ctrl+S or Ctrl+Shift+S is pressed on it.
 * Enter saves to the typed path, Escape or leaving the box cancels.
 */

import { createSignal, onMount, type JSX } from "solid-js";
import { t } from "@/app/i18n/i18n";

export function SaveAsInput(props: { onConfirm: (path: string) => void; onCancel: () => void }): JSX.Element {
    let inputRef: HTMLInputElement | undefined;
    const [value, setValue] = createSignal("~/");
    let committed = false;

    onMount(() => {
        inputRef?.focus();
        // Place cursor at end
        const len = inputRef?.value.length ?? 0;
        inputRef?.setSelectionRange(len, len);
    });

    const confirm = () => {
        if (committed) return;
        committed = true;
        props.onConfirm(value().trim());
    };
    const cancel = () => {
        if (committed) return;
        committed = true;
        props.onCancel();
    };

    return (
        <input
            ref={inputRef}
            class="editor-tab-saveas-input"
            data-raw-text-field="the Save As path box in the editor tab: it replaces the tab's name in place and ends on Enter, Escape or blur, not a form field"
            aria-label={t("editorSaveAs.aria")}
            type="text"
            value={value()}
            onInput={(e) => setValue(e.currentTarget.value)}
            onKeyDown={(e) => {
                e.stopPropagation();
                // Enter that confirms an input-method composition is not a commit (Safari: key code 229).
                if (e.isComposing || e.keyCode === 229) return;
                if (e.key === "Enter") { e.preventDefault(); confirm(); }
                if (e.key === "Escape") { e.preventDefault(); cancel(); }
            }}
            onClick={(e) => e.stopPropagation()}
            onBlur={cancel}
            placeholder={t("editorSaveAs.placeholder")}
            title={t("editorSaveAs.tip")}
        />
    );
}
