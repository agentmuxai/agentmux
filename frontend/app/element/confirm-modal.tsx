// Copyright 2024-2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { Component, JSX, Show, createSignal } from "solid-js";

import { Modal, type ModalScope } from "./modal";
import { Button } from "./ui";
import { ModalBody, ModalFooter, ModalHeader } from "./modal-parts";
import { type PromptClass, promptTone } from "./ui/prompt-class";

// ── ConfirmModal preset ──────────────────────────────────────────────────────
// Common "title + body + Cancel / Confirm" pattern. `destructive` makes
// the confirm button the `danger` line tone and routes initial focus to Cancel
// so a stray Enter doesn't delete the thing the user was about to
// double-check. Composes around `Modal` — no new primitive concepts.
//
// The Cancel button carries `data-modal-dismiss` so a rejected backdrop
// click (`closeOnBackdropClick={false}`) nudges it (spec §9).

export interface ConfirmModalProps {
    open: boolean;
    title: string;
    description?: string;
    /** Locks the window by default; pass `tab`/`pane` to scope it. */
    scope?: ModalScope;
    /** Rendered inside the body above the footer buttons. */
    children?: JSX.Element;
    confirmLabel?: string;             // default "OK"
    cancelLabel?: string;              // default "Cancel"
    /** Destructive confirmation — red line button + initial focus on Cancel. */
    destructive?: boolean;
    /**
     * An agent waits on this answer. The button's tone is the class's (magenta is the Your turn class's alone), so this
     * no longer changes how it looks; the class does.
     */
    attention?: boolean;
    /** The class of the question (default: Confirm when `destructive`, otherwise Allow): the header's label, icon and colour, and the button's tone. */
    promptClass?: PromptClass;
    /** The answer is the person's own: agents' UI tool can't read or press it (see `Modal`). */
    operatorOnly?: boolean;
    onConfirm: () => void | Promise<void>;
    onCancel: () => void;
}

export const ConfirmModal: Component<ConfirmModalProps> = (props) => {
    const [pending, setPending] = createSignal(false);
    const cls = (): PromptClass => props.promptClass ?? (props.destructive ? "confirm" : "allow");
    let cancelBtnRef: HTMLButtonElement | undefined;

    const handleConfirm = async () => {
        if (pending()) return;
        try {
            setPending(true);
            await props.onConfirm();
        } finally {
            setPending(false);
        }
    };

    return (
        <Modal
            open={props.open}
            scope={props.scope}
            operatorOnly={props.operatorOnly}
            onClose={() => { if (!pending()) props.onCancel(); }}
            closeOnBackdropClick={!pending()}
            closeOnEscape={!pending()}
            size="sm"
            initialFocus={() => (props.destructive ? (cancelBtnRef ?? null) : null)}
        >
            <ModalHeader title={props.title} description={props.description} promptClass={cls()} />
            <Show when={props.children}>
                <ModalBody>{props.children}</ModalBody>
            </Show>
            <ModalFooter>
                <Button
                    ref={cancelBtnRef}
                    data-modal-dismiss
                    onClick={() => { if (!pending()) props.onCancel(); }}
                    disabled={pending()}
                >
                    {props.cancelLabel ?? t("confirmModal.cancel")}
                </Button>
                <Button
                    tone={promptTone(cls())}
                    busy={pending()}
                    onClick={() => void handleConfirm()}
                >
                    {props.confirmLabel ?? t("confirmModal.ok")}
                </Button>
            </ModalFooter>
        </Modal>
    );
};
