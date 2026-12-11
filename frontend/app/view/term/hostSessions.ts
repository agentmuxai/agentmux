// Copyright 2026, AgentMux Corp.
// SPDX-License-Identifier: Apache-2.0

// Connectors → Remotes' "Sessions…" (SPEC_REMOTE_TERMINALS_AND_DURABLE_SESSIONS_2026_10_02.md
// §7.6): the durable sessions AgentMux's helper holds on an SSH host, so a
// session no pane holds any more (an orphan) can be opened again or ended.

import { t } from "@/app/i18n/i18n";
import { RpcApi } from "@/app/store/rpc-api";
import { ContextMenuModel } from "@/app/store/contextmenu";
import { createBlock } from "@/app/store/block-layout-actions";
import { TabRpcClient } from "@/app/store/rpc-util";
import { formatBytes } from "@/util/format-bytes";
import type { HostSession } from "@/types/rpc/HostSession";
import { MENU_ICON } from "@/app/util/menu-icons";

/** The backends a listed durable session can be held by (a pane's `remote:backend`). */
export type HostSessionBackend = "helper" | "tmux";

export type HostSessionActions = {
    /** Open the session in a new durable pane, on the backend that holds it. */
    open: (id: string, backend: HostSessionBackend) => void;
    /** End the session: its shell and everything it started. */
    end: (id: string) => void;
};

/** What the menu shows for one host's sessions, from the asking pane, under
 *  `notice` (what the last action did) if there is one. */
export function buildHostSessionsMenu(
    conn: string,
    sessions: HostSession[] | string,
    ownBlockId: string,
    actions: HostSessionActions,
    notice?: string
): ContextMenuItem[] {
    if (notice) {
        return [
            { label: notice, enabled: false },
            { type: "separator" },
            ...buildHostSessionsMenu(conn, sessions, ownBlockId, actions),
        ];
    }
    if (typeof sessions === "string") {
        return [{ label: t("hostSessions.listFailed", { conn, error: sessions }), enabled: false }];
    }
    if (sessions.length === 0) {
        return [{ label: t("hostSessions.none", { conn }), enabled: false }];
    }
    return sessions.map((s) => {
        const where =
            s.exited != null
                ? t("hostSessions.ended", { code: String(s.exited) })
                : s.blockid === ownBlockId
                  ? t("hostSessions.thisPane")
                  : s.blockid
                    ? t("hostSessions.anotherPane")
                    : t("myAgentsList.noPane");
        // A tmux session reports no output size: it is marked instead (§4.1, §4.4).
        const held = s.backend === "tmux" ? "tmux" : formatBytes(s.bytes);
        const label = `${s.id.slice(0, 12)} · ${held} · ${where}`;
        if (s.exited != null) {
            return { label, enabled: false };
        }
        const submenu: ContextMenuItem[] = [];
        // A listing has two backends; anything not marked tmux is the helper's.
        const backend: HostSessionBackend = s.backend === "tmux" ? "tmux" : "helper";
        if (!s.blockid) {
            submenu.push({
                label: t("hostSessions.openInNewPane"),
                icon: MENU_ICON.open,
                click: () => actions.open(s.id, backend),
            });
        }
        submenu.push({ label: t("hostSessions.end"), icon: MENU_ICON.endSession, click: () => actions.end(s.id) });
        return { label, submenu };
    });
}

/** List `conn`'s sessions and show them in a menu at the pane `blockId`,
 *  under `notice` if given. */
export async function showHostSessions(conn: string, blockId: string, notice?: string): Promise<void> {
    let sessions: HostSession[] | string;
    try {
        sessions = await RpcApi.ConnSessionsCommand(
            TabRpcClient,
            { connname: conn, blockid: blockId },
            // Over ssh, and ssh may ask the user something first (srv allows
            // 150 s for both).
            { timeout: 180_000 }
        );
    } catch (e) {
        sessions = String((e as Error)?.message ?? e);
    }
    const menu = buildHostSessionsMenu(conn, sessions, blockId, {
        open: (id, backend) => {
            // The backend is recorded so a tmux session is reattached in tmux, not replaced by a
            // new helper shell with the same id (§4.5).
            void createBlock({
                meta: {
                    view: "term",
                    controller: "shell",
                    connection: conn,
                    "term:durable": true,
                    "remote:session_id": id,
                    "remote:backend": backend,
                },
            });
        },
        end: (id) => {
            // srv asks the user to confirm in its own window first; then the
            // list again, saying what happened.
            void RpcApi.ConnSessionEndCommand(
                TabRpcClient,
                { connname: conn, sessionid: id, blockid: blockId },
                { timeout: 300_000 }
            )
                .then((ended) => t(ended ? "hostSessions.endedId" : "hostSessions.alreadyGone", { id }))
                .catch((e) => t("hostSessions.endFailed", { id, error: String((e as Error)?.message ?? e) }))
                .then((outcome) => showHostSessions(conn, blockId, outcome));
        },
    }, notice);
    // The list arrives after the menu that asked for it has closed: show it
    // over the pane itself.
    const pane = document.querySelector(`[data-blockid="${CSS.escape(blockId)}"]`);
    const rect = pane?.getBoundingClientRect(); // perf:allow-layout-read — once, after an RPC reply, never on the input path
    ContextMenuModel.showContextMenu(menu, {
        clientX: (rect?.left ?? 0) + 24,
        clientY: (rect?.top ?? 0) + 32,
        stopPropagation: () => {},
    } as unknown as MouseEvent);
}
