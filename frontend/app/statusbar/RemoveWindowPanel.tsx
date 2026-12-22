// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import type { RemoveQuestion } from "@/app/window/window-close";
import { Show, type Accessor, type JSX } from "solid-js";

/**
 * The confirm of removing a window an agent is working in, asked in the Instance panel itself (window-close.ts
 * hands it the words): it takes its place under the window list and covers nothing. `clear` ends the question,
 * on Cancel, on Escape and as the answer is taken.
 */
export function RemoveWindowPanel(props: { question: Accessor<RemoveQuestion | null>; clear: () => void }): JSX.Element {
    return (
        <Show when={props.question()}>
            {(q) => (
                <ConfirmPanel
                    title={q().title}
                    confirmLabel={t("windowClose.removeWindow")}
                    cancelLabel={t("confirmModal.cancel")}
                    destructive
                    onConfirm={async () => {
                        const remove = q().remove; // read before the panel goes
                        props.clear();
                        await remove();
                    }}
                    onCancel={props.clear}
                >
                    {q().description}
                </ConfirmPanel>
            )}
        </Show>
    );
}
