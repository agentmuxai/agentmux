// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** The file tree's inline name editor: for a rename, and for the name of a new file or folder. */

import { createEffect, createSignal, type JSX } from "solid-js";
import { currentPress } from "./pointer-press";
import { t } from "@/app/i18n/i18n";

interface InlineInputProps {
    initialValue: string;
    placeholder?: string;
    onConfirm: (value: string) => void;
    onCancel: () => void;
    /**
     * A new entry's box: when it appears while a pointer button is down (a context menu runs its item on the press,
     * and the press's mousedown then moves the focus off the box), a blur with no name typed, before that button is
     * let go (a later press elsewhere is the person leaving, and ends it), is not the person leaving: the box takes the focus back and stays. After the button is up, or once
     * something is typed, a blur ends the box as ever.
     */
    keepFocusWhilePressed?: boolean;
}

export function InlineInput(props: InlineInputProps): JSX.Element {
    const [value, setValue] = createSignal(props.initialValue);
    let inputRef: HTMLInputElement | undefined;
    const openedInPress = props.keepFocusWhilePressed ? currentPress() : null;

    createEffect(() => {
        // Auto-focus and select-all on mount.
        if (inputRef) {
            inputRef.focus();
            inputRef.select();
        }
    });

    // Guard against Escape → onCancel unmounts the input → blur fires confirm.
    let committed = false;
    const confirm = () => {
        if (committed) return;
        committed = true;
        const v = value().trim();
        if (v) props.onConfirm(v);
        else props.onCancel();
    };
    const cancel = () => {
        if (committed) return;
        committed = true;
        props.onCancel();
    };

    return (
        <input
            ref={(el) => { inputRef = el; }}
            class="file-tree-inline-input"
            data-raw-text-field="the file tree's inline name editor: it sits in the row of the entry being named and ends on Enter, Escape or blur, not a form field"
            aria-label={props.placeholder ?? t("editorTree.newName")}
            type="text"
            value={value()}
            placeholder={props.placeholder}
            onInput={(e) => setValue(e.currentTarget.value)}
            onKeyDown={(e) => {
                e.stopPropagation();
                // Enter that confirms an input-method composition is not a commit (Safari: key code 229).
                if (e.isComposing || e.keyCode === 229) return;
                if (e.key === "Enter") confirm();
                if (e.key === "Escape") cancel();
            }}
            onBlur={() => {
                if (openedInPress != null && currentPress() === openedInPress && !committed && !value().trim()) {
                    setTimeout(() => inputRef?.isConnected && !committed && inputRef.focus(), 0);
                    return;
                }
                confirm();
            }}
            onClick={(e) => e.stopPropagation()}
        />
    );
}
