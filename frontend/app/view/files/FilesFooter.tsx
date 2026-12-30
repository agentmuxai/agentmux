// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/** Below the Files pane's list: the progress of running copies and moves, the conflict question, and the status line. */

import { Modal } from "@/app/element/modal";
import { ModalBody, ModalFooter, ModalHeader } from "@/app/element/modal-parts";
import { Button } from "@/app/element/ui";
import { tip } from "@/app/element/tip";
import { formatBytes } from "@/util/format-bytes";
import { createSignal, For, Show, type JSX } from "solid-js";
import type { FilesModel } from "./files-model";
import { opProgressParts } from "./files-ops";
import { gitSummary } from "./files-view-text";
import { t } from "@/app/i18n/i18n";

export function FilesFooter(props: { model: FilesModel; summary: () => string }): JSX.Element {
    const model = props.model;
    const summary = props.summary;
    return (
        <>
            <For each={model.ops.ops().filter((o) => o.state === "running" || o.state === "conflict")}>
                {(op) => (
                    <div class="files-op" role="status">
                        <span class="files-op-text">
                            <span class="files-op-name">{opProgressParts(op).head}</span>
                            <span class="files-op-tail">{opProgressParts(op).tail}</span>
                        </span>
                        <span class="files-op-bar" aria-hidden="true">
                            <span
                                class="files-op-fill"
                                style={{ width: `${op.total_bytes > 0 ? Math.floor((op.done_bytes / op.total_bytes) * 100) : op.total_items > 0 ? Math.floor((op.done_items / op.total_items) * 100) : 0}%` }}
                            />
                        </span>
                        <Button tone="quiet" class="files-status-undo" onClick={() => model.ops.cancel(op.op_id)}>
                            {t("filesFooter.cancel")}
                        </Button>
                    </div>
                )}
            </For>
            <Show when={model.ops.ops().find((o) => o.state === "conflict" && o.conflict)}>
                {(op) => <ConflictDialog op={op()} onResolve={(question, choice, all) => model.ops.resolve(op().op_id, question, choice, all)} onCancel={() => void model.ops.cancel(op().op_id)} />}
            </Show>
            <div class="files-status" role="status">
                <Show
                    when={model.status()}
                    fallback={
                        <span>
                            {summary()}
                            <Show when={model.git()}>
                                {(g) => (
                                    <span class="files-git-summary" {...tip(t("filesFooter.gitTip"))}>
                                        <i class="fa fa-code-branch" aria-hidden="true" /> {gitSummary(g())}
                                    </span>
                                )}
                            </Show>
                        </span>
                    }
                >
                    {(msg) => (
                        <span class="files-status-message" classList={{ "files-status-error": msg().tone === "error" }}>
                            {msg().text}
                            <Show when={msg().undo}>
                                <Button tone="quiet" class="files-status-undo" onClick={() => model.undo()}>
                                    {t("filesFooter.undo")}
                                </Button>
                            </Show>
                        </span>
                    )}
                </Show>
            </div>
        </>
    );
}

/** What is already at the destination, and, when it is not the same kind as what is being moved or copied, what is. */
function conflictText(destIsDir: boolean, sourceIsDir: boolean, moving: boolean): string {
    if (destIsDir === sourceIsDir) return destIsDir ? t("filesFooter.sameFolder") : t("filesFooter.sameFile");
    if (destIsDir) return moving ? t("filesFooter.folderMoved") : t("filesFooter.folderCopied");
    return moving ? t("filesFooter.fileMoved") : t("filesFooter.fileCopied");
}

/** A copy or move found something already at the destination (§7.2). */
function ConflictDialog(props: {
    op: import("./files-ops").OpView;
    onResolve: (question: number, choice: "replace" | "skip" | "keep_both", applyToAll: boolean) => Promise<void>;
    onCancel: () => void;
}): JSX.Element {
    const [all, setAll] = createSignal(false);
    const c = () => props.op.conflict!;
    // One answer per question: a second click would otherwise answer the next clash.
    const [answered, setAnswered] = createSignal<number | null>(null);
    const sent = () => answered() === c().question;
    const answer = (choice: "replace" | "skip" | "keep_both") => {
        if (sent()) return;
        setAnswered(c().question);
        props.onResolve(c().question, choice, all()).catch(() => setAnswered(null));
    };
    const name = () => c().dest.split(/[\\/]/).pop() ?? c().dest;
    const side = (size?: number, mtime?: number) =>
        [size != null ? formatBytes(size) : null, mtime != null ? new Date(mtime).toLocaleString() : null].filter(Boolean).join(", ");
    let first: HTMLButtonElement | undefined;
    return (
        <Modal open={true} scope="pane" size="sm" panelClass="files-conflict-panel" closeOnBackdropClick={false} onClose={props.onCancel} initialFocus={() => first ?? null}>
            <ModalHeader title={t("filesFooter.exists", { name: name() })} />
            <ModalBody>
                <div class="files-conflict-body">
                    <div>
                        {conflictText(c().dest_is_dir, c().source_is_dir, props.op.kind === "move")}
                    </div>
                    <Show when={!c().source_is_dir && !c().dest_is_dir}>
                        <div class="files-conflict-sides">
                            <div>{t("filesFooter.existing", { facts: side(c().dest_size ?? undefined, c().dest_mtime ?? undefined) })}</div>
                            <div>{t("filesFooter.incoming", { facts: side(c().source_size ?? undefined, c().source_mtime ?? undefined) })}</div>
                        </div>
                    </Show>
                    <label class="files-conflict-all">
                        <input type="checkbox" checked={all()} onChange={(e) => setAll(e.currentTarget.checked)} /> {t("filesFooter.all")}
                    </label>
                </div>
            </ModalBody>
            <ModalFooter>
                <Button ref={first} class="files-button" disabled={sent()} onClick={() => answer("keep_both")}>
                    {t("filesFooter.keepBoth")}
                </Button>
                <Button class="files-button" disabled={sent()} onClick={() => answer("skip")}>
                    {t("filesFooter.skip")}
                </Button>
                <Button tone="danger" class="files-button files-button-danger" disabled={sent()} onClick={() => answer("replace")}>
                    {t("filesFooter.replace")}
                </Button>
                <Button class="files-button" data-modal-dismiss onClick={props.onCancel}>
                    {t("filesFooter.stop")}
                </Button>
            </ModalFooter>
        </Modal>
    );
}
