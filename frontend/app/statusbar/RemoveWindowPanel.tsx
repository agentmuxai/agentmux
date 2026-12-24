// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import type { RemoveQuestion } from "@/app/window/window-close";
import { onMount, Show, type Accessor, type JSX } from "solid-js";
import { notePress } from "./repeated-press";

/**
 * The confirm of removing a window an agent is working in, asked in the Instance panel itself (window-close.ts
 * hands it the words): it takes its place under the window list and covers nothing. `clear` ends the question,
 * on Cancel, on Escape and as the answer is taken. It scrolls itself into view: the popover has a height of its
 * own, and at a large chrome zoom the buttons would otherwise open below its visible part.
 */
export function RemoveWindowPanel(props: { question: Accessor<RemoveQuestion | null>; clear: () => void }): JSX.Element {
    return (
        <Show when={props.question()}>
            {(q) => (
                <ScrolledIntoView>
                    <ConfirmPanel
                        title={q().title}
                        confirmLabel={q().confirmLabel ?? t("windowClose.removeWindow")}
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
                </ScrolledIntoView>
            )}
        </Show>
    );
}

function ScrolledIntoView(props: { children: JSX.Element }): JSX.Element {
    let box: HTMLDivElement | undefined;
    onMount(() => {
        box?.scrollIntoView?.({ block: "nearest" });
        // Its buttons close it, which moves the lines too: noted before they act.
        box?.addEventListener("click", notePress, true);
    });
    return <div ref={box}>{props.children}</div>;
}
