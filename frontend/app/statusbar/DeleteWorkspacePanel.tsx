// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

import { t } from "@/app/i18n/i18n";
import { Button } from "@/app/element/ui";
import { ConfirmPanel } from "@/app/element/ui/ConfirmPanel";
import type { UserWorkspaceInfo } from "@/app/store/services";
import { workspaceList, workspaceWindowsLine } from "@/app/store/user-workspace";
import { deleteWorkspaceText } from "@/app/window/workspace-modals";
import { createMemo, createSignal, For, onMount, Show, type JSX } from "solid-js";
import "@/app/window/workspace-modals.scss";

/**
 * Delete workspace…, asked in the Instance panel under the window list: the workspaces that are not open, then the
 * confirm for the one picked. It covers nothing; Cancel and Escape leave every workspace as it is. `done` ends it.
 */
export function DeleteWorkspacePanel(props: { done: () => void }): JSX.Element {
    const others = createMemo(() => workspaceList().filter((w) => !w.current));
    const [picked, setPicked] = createSignal<UserWorkspaceInfo | null>(null);
    let box: HTMLDivElement | undefined;
    // At a large chrome zoom the popover's own height would hide it below the fold.
    onMount(() => box?.scrollIntoView?.({ block: "nearest" }));
    const remove = async (w: UserWorkspaceInfo) => {
        props.done();
        const { deleteWorkspace } = await import("@/app/window/workspaces");
        await deleteWorkspace(w);
    };
    return (
        <div ref={box} class="instance-panel-delete-workspace">
            <Show
                when={picked()}
                fallback={
                    <>
                        <div class="instance-panel-section-title">{t("workspaceModals.delete.confirm")}</div>
                        <div class="workspace-picker" role="list">
                            <For each={others()}>
                                {(w) => (
                                    <Button class="workspace-picker-item" role="listitem" data-testid="workspace-picker-item" onClick={() => setPicked(w)}>
                                        <span class="workspace-picker-name">{w.name}</span>
                                        <span class="workspace-picker-detail">{workspaceWindowsLine(w)}</span>
                                    </Button>
                                )}
                            </For>
                        </div>
                        <Button onClick={props.done}>{t("workspaceModals.cancel")}</Button>
                    </>
                }
            >
                {(w) => (
                    <ConfirmPanel
                        title={deleteWorkspaceText(w()).title}
                        confirmLabel={t("workspaceModals.delete.confirm")}
                        cancelLabel={t("workspaceModals.cancel")}
                        destructive
                        onConfirm={() => remove(w())}
                        onCancel={props.done}
                    >
                        {deleteWorkspaceText(w()).description}
                    </ConfirmPanel>
                )}
            </Show>
        </div>
    );
}
