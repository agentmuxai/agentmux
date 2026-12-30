// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

/**
 * Session-lifecycle actions (archive / restore / export) and the meta reads
 * that gate them.
 *
 * Extracted from `AgentControlBar`, which used to own all of this inside the
 * Shell drawer. Two surfaces need them now, so neither can own them:
 * `AgentSessionNotices` (the banners, above the composer) and
 * `AgentSessionStats` (the context-stats popover) — see
 * `docs/specs/SPEC_AGENT_SHELL_DRAWER_INFO_PANEL_2026_09_19.md` §3.
 */

import { RpcApi } from "@/app/store/rpc-api";
import { TabRpcClient } from "@/app/store/rpc-util";
import { setBlockMeta } from "@/app/store/block-meta";
import { t } from "@/app/i18n/i18n";
import { pushNotification } from "@/app/store/flash-notifications";
import { sayActionFailed } from "@/app/notification/action-failed";
import { saveWithDialog } from "@/app/util/save-with-dialog";
import { hostHas } from "@/util/host-caps";
import type { SessionRestoreResult } from "@/types/rpc/SessionRestoreResult";

/** Line count at/above which the session is "large" and worth archiving. */
const LARGE_SESSION_THRESHOLD = 500_000;

export type BlockAccessor = () => Block | undefined;

export const sessionLineCount = (blockAtom: BlockAccessor): number =>
    (blockAtom()?.meta?.["session:line_count"] as number | undefined) ?? 0;

export const sessionArchivedAt = (blockAtom: BlockAccessor): number =>
    (blockAtom()?.meta?.["session:archived_at"] as number | undefined) ?? 0;

export const isSessionArchived = (blockAtom: BlockAccessor): boolean =>
    sessionArchivedAt(blockAtom) > 0;

export const isLargeSession = (blockAtom: BlockAccessor): boolean =>
    !isSessionArchived(blockAtom) && sessionLineCount(blockAtom) >= LARGE_SESSION_THRESHOLD;

export const sessionLastActivityMs = (blockAtom: BlockAccessor): number =>
    (blockAtom()?.meta?.["session:last_activity_ms"] as number | undefined) ?? 0;

export const wasInterrupted = (blockAtom: BlockAccessor): boolean =>
    (blockAtom()?.meta?.["session:was_interrupted"] as boolean | undefined) === true;

export const resumeFailed = (blockAtom: BlockAccessor): boolean =>
    (blockAtom()?.meta?.["session:resume_failed"] as boolean | undefined) === true;

/** Archives the session. A failure is shown, since the buttons that ask have no line of their own for it. */
export async function archiveSession(blockId: string): Promise<void> {
    try {
        await RpcApi.SessionArchiveCommand(TabRpcClient, { block_id: blockId });
    } catch (e) {
        sayActionFailed(t("session.archive.failedTitle"), e);
        throw e;
    }
}

/** The one line a Restore says about itself: what came back, or why nothing did. */
export function restoreMessage(result: SessionRestoreResult): { type: "info" | "warning"; text: string } {
    const date = result.archived_at_ms > 0 ? new Date(result.archived_at_ms).toLocaleDateString() : t("session.restore.anEarlierDate");
    if (result.outcome === "kept_live") {
        return { type: "warning", text: t("session.restore.keptLive", { lines: result.lines, date }) };
    }
    return { type: "info", text: t("session.restore.restored", { lines: result.lines, date }) };
}

const toast = (type: "info" | "warning" | "error", title: string, message: string): void =>
    pushNotification({
        icon: type === "info" ? "fa-check" : "fa-triangle-exclamation",
        title,
        message,
        timestamp: new Date().toISOString(),
        type,
        expiration: Date.now() + 8000,
    });

/** Restores the archive and says what happened: lines restored and from when, why the pane's own transcript was kept, or why it failed. A click never ends silently. */
export async function restoreSession(blockId: string): Promise<void> {
    try {
        const result = await RpcApi.SessionRestoreCommand(TabRpcClient, { block_id: blockId });
        const { type, text } = restoreMessage(result);
        toast(type, t("session.restore.title"), text);
    } catch (e) {
        toast("error", t("session.restore.title"), t("session.restore.failed", { reason: String((e as Error)?.message ?? e) }));
        throw e;
    }
}

/** Saves the session transcript as a `.jsonl` file: in the desktop app where the person chooses, else as a download. */
export async function exportSession(blockId: string): Promise<void> {
    const name = `session-${blockId.slice(0, 8)}-${Date.now()}.jsonl`;
    if (hostHas("nativeDialogs")) {
        await saveWithDialog(name, (path) => RpcApi.SessionExportCommand(TabRpcClient, { block_id: blockId, path }));
        return;
    }
    const result = await RpcApi.SessionExportCommand(TabRpcClient, { block_id: blockId });
    // Decode base64 and trigger a browser download
    const raw = atob(result.content);
    const bytes = new Uint8Array(raw.length);
    for (let i = 0; i < raw.length; i++) bytes[i] = raw.charCodeAt(i);
    const blob = new Blob([bytes], { type: "application/x-ndjson" });
    const url = URL.createObjectURL(blob);
    const a = document.createElement("a");
    a.href = url;
    a.download = name;
    a.click();
    URL.revokeObjectURL(url);
}

/** Clears a one-shot session notice flag (`session:was_interrupted` etc.). */
export async function clearSessionFlag(blockId: string, key: string): Promise<void> {
    await setBlockMeta(blockId, { [key]: null } as MetaType);
}
