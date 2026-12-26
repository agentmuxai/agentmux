// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Copy and move for the Files pane: the shared clipboard (Cut/Copy/Paste work
 * across Files panes), and the jobs srv runs (`fs.op.*`), followed through
 * their `files:op` events: progress, a conflict waiting for an answer, the
 * end. docs/specs/SPEC_FILE_BROWSER_PANE_2026_10_01.md §7.1, §7.2.
 */

import { t } from "@/app/i18n/i18n";
import { onReconnectRefresh } from "@/app/store/domain-store";
import { makeORef } from "@/app/store/mos";
import { onMuxEvent } from "@/app/store/mps";
import { WpsEvent } from "@/app/store/mps-events";
import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import type { FsOpEvent } from "@/types/rpc/FsOpEvent";
import { createSignal } from "solid-js";
import { baseName, crumbsOf } from "./files-path";

// ── Clipboard ───────────────────────────────────────────────────────────

interface FilesClipboard {
    kind: "copy" | "cut";
    paths: string[];
    /** The SSH connection the paths are on; absent for this computer. */
    connection?: string;
}

/** One clipboard for every Files pane in this window, like a file manager's. */
const [clipboard, setClipboardSignal] = createSignal<FilesClipboard | null>(null);
export { clipboard };

export function setClipboard(c: FilesClipboard | null): void {
    setClipboardSignal(c);
}

/** The drive or share a path is on: a move within one is a rename, across
 *  two it's a copy then delete. Case-insensitive, as Windows roots are. */
function rootOf(path: string): string {
    return (crumbsOf(path)[0]?.path ?? "").toLowerCase();
}

/** Whether every source is on the same drive as `dest`. */
export function sameVolume(sources: readonly string[], dest: string): boolean {
    const root = rootOf(dest);
    return sources.every((s) => rootOf(s) === root);
}

// ── Jobs ────────────────────────────────────────────────────────────────

export type OpView = FsOpEvent & {
    /** It ended while the app was disconnected: how it ended is not known. */
    unseen?: boolean;
    /** A short name for the status line: the one source, or "3 items". */
    label: string;
    /** What the caller handed to `start` for this op, kept until it ends (the model's undo for a move). */
    tag?: unknown;
    /** Its contents cross SSH, which carries no extended attributes (tags, comments, data streams). */
    attributesNotKept?: boolean;
};

/** Whether a job between these connections writes files anew over SSH. A move within one host is a rename there. */
function leavesAttributes(kind: "copy" | "move", from?: string, to?: string): boolean {
    return Boolean(from || to) && !(kind === "move" && from === to);
}

/** Follows the jobs started from one pane (the events are scoped to it). */
export class FilesOps {
    readonly ops: () => OpView[];
    private readonly setOps: (fn: (o: OpView[]) => OpView[]) => void;
    private readonly labels = new Map<string, string>();
    private readonly tags = new Map<string, unknown>();
    private readonly unkept = new Set<string>();
    /** `fs.op.start` calls awaiting their reply. srv starts the op before it
     *  answers, so its events, even the last, can arrive first (muxreview on
     *  #4221): they wait here until the reply names the op. */
    private pendingStarts = 0;
    private readonly early = new Map<string, FsOpEvent>();
    private unsubscribe: (() => void) | null;
    private readonly unsubscribeReconnect = onReconnectRefresh(() => void this.dropEnded());
    /** Called when an op ends, with what to tell the user. */
    onFinished: ((op: OpView) => void) | null = null;

    constructor(private readonly blockId: string) {
        const [ops, setOps] = createSignal<OpView[]>([]);
        this.ops = ops;
        this.setOps = setOps;
        this.unsubscribe = onMuxEvent(WpsEvent.FilesOp, (data) => this.onEvent(data), makeORef("block", blockId));
    }

    private onEvent(data: FsOpEvent | undefined): void {
        if (!data?.op_id) return;
        if (!this.labels.has(data.op_id) && this.pendingStarts > 0) {
            // Keep a final state over a later-looking progress tick.
            const held = this.early.get(data.op_id);
            if (!held || !isFinal(held.state)) this.early.set(data.op_id, data);
            return;
        }
        this.apply(data);
    }

    /** After a reconnect: an op that ended meanwhile sent its last event to nobody, so srv is asked which still run. */
    private async dropEnded(): Promise<void> {
        const asked = this.ops().map((o) => o.op_id);
        if (asked.length === 0) return;
        const running = await RpcApi.FsOpRunningCommand(TabRpcClient, { op_ids: asked }).then((r) => r.running, () => null);
        if (!running) return;
        for (const op of this.ops()) {
            if (asked.includes(op.op_id) && !running.includes(op.op_id)) this.apply({ ...op, state: "failed", unseen: true });
        }
    }

    private apply(data: FsOpEvent & { unseen?: boolean }): void {
        const view: OpView = { ...data, label: this.labels.get(data.op_id) ?? t("files.op.unnamed"), tag: this.tags.get(data.op_id), attributesNotKept: this.unkept.has(data.op_id) };
        const finished = isFinal(data.state);
        this.setOps((list) => {
            const rest = list.filter((o) => o.op_id !== data.op_id);
            return finished ? rest : [...rest, view];
        });
        if (finished) {
            this.labels.delete(data.op_id);
            this.tags.delete(data.op_id);
            this.unkept.delete(data.op_id);
            this.onFinished?.(view);
        }
    }

    /** Starts a copy or move of `sources` into `destDir`; either side may be
     *  an SSH host (`sourceConnection`, `connection`; remote terminals spec
     *  §6.3), this computer when absent. */
    async start(
        kind: "copy" | "move",
        sources: string[],
        destDir: string,
        where: { sourceConnection?: string; connection?: string } = {},
        tag?: unknown
    ): Promise<string> {
        this.pendingStarts++;
        let res: { op_id: string };
        try {
            const hosts = {
                ...(where.sourceConnection ? { source_connection: where.sourceConnection } : {}),
                ...(where.connection ? { connection: where.connection } : {}),
            };
            res = await RpcApi.FsOpStartCommand(
                TabRpcClient,
                { kind, sources, dest_dir: destDir, block_id: this.blockId, ...hosts },
                // Reaching a host may first ask the user something over ssh.
                Object.keys(hosts).length > 0 ? { timeout: 180_000 } : undefined
            );
        } finally {
            this.pendingStarts--;
        }
        const label = sources.length === 1 ? baseName(sources[0]) : t("files.op.items", { count: sources.length });
        this.labels.set(res.op_id, label);
        if (tag !== undefined) this.tags.set(res.op_id, tag);
        if (leavesAttributes(kind, where.sourceConnection, where.connection)) this.unkept.add(res.op_id);
        const held = this.early.get(res.op_id);
        this.early.delete(res.op_id);
        if (held) {
            // It already reported, maybe finished: replay that, named.
            this.apply(held);
        } else {
            this.showStarted(res.op_id, kind, sources.length, label);
        }
        this.flushUnclaimed();
        return res.op_id;
    }

    /** Events nobody's reply claimed (none should remain once no start is in
     *  flight) are shown as they are rather than dropped. */
    private flushUnclaimed(): void {
        if (this.pendingStarts > 0) return;
        for (const [id, ev] of this.early) {
            this.early.delete(id);
            this.apply(ev);
        }
    }

    /** Show a just-started op before its first event. */
    private showStarted(opId: string, kind: "copy" | "move", count: number, label: string): void {
        this.setOps((list) =>
            list.some((o) => o.op_id === opId)
                ? list.map((o) => (o.op_id === opId ? { ...o, label } : o))
                : [
                      ...list,
                      {
                          op_id: opId,
                          kind,
                          state: "running",
                          done_items: 0,
                          total_items: count,
                          done_bytes: 0,
                          total_bytes: 0,
                          label,
                      } as OpView,
                  ]
        );
    }

    async resolve(opId: string, question: number, choice: "replace" | "skip" | "keep_both", applyToAll: boolean): Promise<void> {
        await RpcApi.FsOpResolveCommand(TabRpcClient, { op_id: opId, question, choice, apply_to_all: applyToAll });
    }

    async cancel(opId: string): Promise<void> {
        await RpcApi.FsOpCancelCommand(TabRpcClient, { op_id: opId });
    }

    dispose(): void {
        this.unsubscribe?.();
        this.unsubscribe = null;
        this.unsubscribeReconnect();
    }
}

const isFinal = (state: FsOpEvent["state"]): boolean => state === "done" || state === "failed" || state === "canceled";

/** The progress line, "Copying report.pdf · 3 of 10 · 45%", in two parts: "Copying report.pdf", which may be cut short in a narrow pane, and " · 3 of 10 · 45%", which must stay readable. */
export function opProgressParts(op: OpView): { head: string; tail: string } {
    const name = op.label;
    const parts: string[] = [];
    if (op.total_items > 1) parts.push(t("files.op.progressItems", { current: Math.min(op.done_items + 1, op.total_items), total: op.total_items }));
    if (op.total_bytes > 0) parts.push(t("files.op.progressPercent", { percent: Math.floor((op.done_bytes / op.total_bytes) * 100) }));
    const head = op.kind === "move" ? t("files.op.moving", { name }) : t("files.op.copying", { name });
    return { head, tail: parts.map((p) => ` · ${p}`).join("") };
}

/** What the status line says when an op ends. */
export function opFinishedText(op: OpView): { text: string; tone: "info" | "error" } {
    const move = op.kind === "move";
    const name = op.label;
    if (op.unseen) return { text: move ? t("files.op.moveUnseen", { name }) : t("files.op.copyUnseen", { name }), tone: "info" };
    // srv gives a reason when it stopped the op itself (a conflict nobody
    // answered for an hour): say that, not just "canceled" (ReAgent on #4221).
    if (op.state === "canceled" && op.error) return { text: op.error, tone: "error" };
    if (op.state === "canceled") {
        const counts = { done: op.done_items, total: op.total_items };
        return { text: move ? t("files.op.moveCanceled", counts) : t("files.op.copyCanceled", counts), tone: "info" };
    }
    if (op.state === "failed") {
        const reason = op.error ?? t("files.op.itFailed");
        return { text: move ? t("files.op.moveFailed", { reason }) : t("files.op.copyFailed", { reason }), tone: "error" };
    }
    const failed = op.failures?.length ?? 0;
    // Said once something has landed without them.
    const unkept = op.attributesNotKept && op.done_items > failed ? `. ${t("filesModel.attributesNotKept")}` : "";
    if (failed > 0) {
        const first = op.failures![0];
        const values = { done: op.done_items - failed, total: op.total_items, name: baseName(first.path), reason: first.error ?? t("files.op.failed") };
        const summary = move ? t("files.op.movedPartly", values) : t("files.op.copiedPartly", values);
        const more = failed > 1 ? ` ${t("files.op.andMore", { count: failed - 1 })}` : "";
        return { text: `${summary}${more}${unkept}`, tone: "error" };
    }
    const done = move ? t("files.op.moved", { name }) : t("files.op.copied", { name });
    return { text: `${done}${unkept}`, tone: "info" };
}
